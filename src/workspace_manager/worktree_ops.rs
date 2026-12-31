//! Detached linked-worktree and exact-snapshot funnels (`Worktree.Add`,
//! `Worktree.AddStaging`, `Worktree.Verify`, `Worktree.Remove`, `Worktree.RemoveStaging`,
//! `Snapshot.Add`, `Snapshot.Remove`).

// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause. `effect_site_inventory.mechanism` (2).
#![allow(clippy::disallowed_methods)]
#![forbid(clippy::disallowed_types, clippy::disallowed_macros)]

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::UpstrokeError;
use crate::topology::effects::{EffectSiteId, WorktreeSite};
use crate::util::{DurabilityLedger, DurableStep, EntryObserved};

#[cfg(windows)]
use super::refuse_git_dir_over_budget;
use super::{
    Again, Destination, EffectHooks, InstanceTag, Leaf, ObjectId, Primitive, Quiescence, Refusal,
    RegistrationStore, RegistryHold, RemovalBinding, Slot, Snapshot, SnapshotHead, SnapshotInput,
    SnapshotName, SnapshotObject, VerifyFailure, WorkspaceManager, WriterProof,
    barriers_once_handles_close, canonical_prefix, funnel, funnel_lending, refuse_reparse_points,
    remove_tree_once_handles_close, tolerant_registry_access,
};

/// Refuses a checkout argument that Git could read as an option. `-` alone is no option.
fn refuse_an_option(commit: &str) -> Result<(), UpstrokeError> {
    if commit.len() > 1 && commit.starts_with('-') {
        return Err(UpstrokeError::Refused {
            message: format!(
                "checkout argument `{commit}` begins with `-`. Of such arguments, only `-` alone \
                 passes this check"
            ),
        });
    }
    Ok(())
}

impl WorkspaceManager {
    /// See [`Self::CANDIDATE_STAGE_ARGV`]. Takes the path and the commit.
    pub(crate) const WORKTREE_ADD_ARGV: [&str; 4] = ["worktree", "add", "--detach", "--quiet"];

    /// `Worktree.Add` / `Worktree.AddStaging` / `Snapshot.Add`: a **detached**
    /// linked worktree at `commit`.
    ///
    /// The intent must already be durable, and this funnel **refuses** if it is
    /// not. `write_intent` is a separate site rather than a step inside this
    /// one because the cancellation clause is per clause: "an interrupted
    /// worktree or snapshot add leaves a durable intent that reclaim removes".
    /// Separate sites make the *ordering* a caller's obligation, so the
    /// obligation is checked here — see [`Refusal::AddWithoutIntent`].
    ///
    /// **The add is a tolerant registry access** ([`tolerant_registry_access`],
    /// R-X shared). After the add's gate has listed the registry, its
    /// destination is made as an empty directory before Git's add runs
    /// ([`Destination::prepare`]), and a destination that is anything but an
    /// empty directory is Git state at once, before `git worktree add` runs. A
    /// store the gate's list fails on refuses as the registry's first,
    /// whatever is at the destination. After a failed `git worktree add`, the
    /// destination answers whether another attempt is safe
    /// ([`Destination::untouched`]): an empty directory the access can remove
    /// holds nothing to lose — Git's junk removal would have removed it after a
    /// failure of Git's own past its takeover — so it is made again and the add
    /// attempted again; anything else refuses at once, resumably, as
    /// [`UpstrokeError::RegistryRefused`]. So this funnel returns Git state only
    /// for a destination that could not be made or was not an empty directory
    /// when it began, and neither depends on the registry
    /// (`48f2af7a:reviews/2026-10-01-pr11-follow-up-b-record.md`, §7.2, §7.3, §8.2). A
    /// refused add removes the destination it made, when that is still an
    /// empty directory.
    ///
    /// # Errors
    ///
    /// A slot refusal, [`Refusal::AddWithoutIntent`], the containment refusals,
    /// [`UpstrokeError::Io`] for intent metadata errors other than `NotFound`,
    /// a Git error for a destination that could not be made or was not an empty
    /// directory, or [`UpstrokeError::RegistryRefused`].
    ///
    /// Worktree add accepts Git's `-` shorthand for the previous checkout.
    /// Upstroke refuses other dash-leading arguments with
    /// [`UpstrokeError::Refused`] before checking the slot or its intent.
    pub fn add_worktree(
        &self,
        hooks: &mut dyn EffectHooks,
        slot: &Slot,
        commit: &str,
    ) -> Result<PathBuf, UpstrokeError> {
        refuse_an_option(commit)?;
        let path = self.slot_target(slot)?;
        #[cfg(windows)]
        refuse_git_dir_over_budget(&path, crate::runner::host::GitdirRule::Windows)?;
        self.revalidate_pausing(hooks)?;
        let intent = self.intent_path(slot);
        funnel_lending(hooks, slot.add_site(), move |hooks| {
            self.revalidate_acted_through(Primitive::AddWorktree, Some(slot), None)?;
            // Inside the funnel, after the `Before` hook: an intent removed
            // between a check outside and the add would leave a worktree that
            // `reclaim_intents` can never find. Absent is the refusal;
            // anything that is not a regular file is the same refusal, since
            // only a file is a durable record; a metadata failure — a loop
            // planted at the intent's name, permission — is an error, not
            // "no intent".
            let durable = match fs::symlink_metadata(&intent) {
                Ok(metadata) => metadata.is_file(),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
                Err(source) => {
                    return Err(UpstrokeError::Io {
                        path: intent,
                        source,
                    });
                }
            };
            if !durable {
                return Err(Refusal::AddWithoutIntent {
                    slot: slot
                        .instance_relative(Some(&self.tag))
                        .display()
                        .to_string(),
                    intent,
                }
                .into());
            }
            // Inside the funnel, not before it (`PR5-CONF-003`). `identity` says
            // "the funnel itself calls hook(Before, site) -> primitive ->
            // hook(After, site)" and `scope` requires "every effect through
            // typed funnel APIs taking a site"; this scaffolding `create_dir_all`
            // sat outside the call, so a hook armed to refuse at
            // `Before(Worktree.Add)` returned its refusal *after* the directory
            // had already been created. Measured: against a slot whose
            // scaffolding directory was removed, the refusal arrived and the
            // directory existed.
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|source| UpstrokeError::Filesystem {
                    operation: "create",
                    path: parent.to_path_buf(),
                    source,
                })?;
            }
            let mut argv: Vec<OsString> =
                Self::WORKTREE_ADD_ARGV.iter().map(OsString::from).collect();
            argv.push(path.as_os_str().to_os_string());
            argv.push(OsString::from(commit));
            let mut destination = Destination::prepare(&path)?;
            let added = tolerant_registry_access(
                &self.common_git_dir,
                RegistryHold::Shared,
                &mut |pause| hooks.registry_pause(pause),
                &mut || destination.untouched(),
                &mut || self.git_ok(&self.base, &argv).map(|_quiet| ()),
            );
            if added.is_err() {
                destination.settle();
            }
            added?;
            Ok(path)
        })
    }

    /// `Worktree.Verify` — the read-only quiescence observation.
    ///
    /// The site is `is_read_only()`, so it performs nothing at either phase;
    /// its hooks still fire, because ST-07 requires every site observed
    /// executed and a read-only site is still a site.
    ///
    /// **A torn registration an intent names is repaired first**, as
    /// [`Self::remove_intent`] repairs one (`PR5-RD-002-ENGINE-RECLAIM-LOOPS`),
    /// and here the slot being verified is not excepted. A resume verifies
    /// each open generation's worktree before it reuses or recreates it, and
    /// the add a killed conductor left torn may be that generation's own;
    /// with nothing reclaimed before that verification, no removal had
    /// repaired the store, and the revalidation here refused on every attempt.
    /// A torn instance's forced removal takes its checkout and registration
    /// and leaves its intent, so a slot whose own instance was the torn one
    /// reads as [`VerifyFailure::NotRegistered`], which routes to the forced
    /// removal and fresh add its caller makes of any worktree that is not
    /// quiescent. The repair removes only the instances it proved torn, each
    /// under its slot's removal site; this site stays read-only.
    ///
    /// # Errors
    ///
    /// The containment refusals or a Git error, which is
    /// [`UpstrokeError::RegistryRefused`] instead while the slot's worktree
    /// registration is not whole ([`Self::refused_if_pruned`]). A worktree that
    /// is *not* quiescent is `Ok(Err(VerifyFailure))`, not an error: its
    /// failure routes to forced removal and a fresh add, which is a decision the
    /// caller makes.
    pub fn verify_worktree(
        &self,
        hooks: &mut dyn EffectHooks,
        slot: &Slot,
        expected: &Quiescence,
    ) -> Result<Result<(), VerifyFailure>, UpstrokeError> {
        if let Err(refused) = self.revalidate_pausing(hooks) {
            if !self.repair_torn_registrations(hooks, None)? {
                return Err(refused);
            }
            self.revalidate_pausing(hooks)?;
        }
        let path = self.slot_target(slot)?;
        funnel_lending(
            hooks,
            EffectSiteId::Worktree(WorktreeSite::Verify),
            |hooks| {
                self.revalidate_acted_through(Primitive::VerifyWorktree, Some(slot), None)?;
                self.quiescence_with(&path, expected, &mut |pause| hooks.registry_pause(pause))
            },
        )
        .map_err(|error| self.refused_if_pruned(&path, error))
    }

    /// `Worktree.Remove` / `Worktree.RemoveStaging` / `Snapshot.Remove` —
    /// **forced**, and idempotent.
    ///
    /// `decisions.workspace_candidates.cleanup`: "every worktree, staging, and
    /// snapshot removal is forced (`git worktree remove --force` semantics, or
    /// contained expected-path deletion followed by `git worktree prune`) so
    /// Git administrative residue left by an interrupted command (index.lock,
    /// CHERRY_PICK_HEAD, MERGE_HEAD, MERGE_MSG, ORIG_HEAD, sequencer state, **a
    /// registered-but-unpopulated worktree**) never blocks reclaim".
    ///
    /// The contained-deletion form is the one implemented, because it is the
    /// only one that works when the checkout is already gone — and because it
    /// is the form whose containment is checkable. **Its registration is
    /// removed directly, and no `git worktree prune` runs** (#329, the record's
    /// §2.5 and §3.5): the registration the removal's scan bound to this slot's
    /// checkout is removed, `locked` first and then its directory, and then the
    /// store itself when that left it empty, as Git's prune removed an emptied
    /// store: the repository's own store, never one pinned at derivation
    /// (`RegistrationStore`). Git's prune deletes *every* entry with neither `locked` nor
    /// `gitdir`, and `git worktree add` makes its entry before it writes
    /// `locked`, so an engine prune could delete another process's add in
    /// flight; removal bound to the instance's own registration deletes no
    /// other process's entry. The `locked` marker `git worktree add` leaves
    /// behind is cleared as part of the removal: measured, `git worktree prune`
    /// skips a locked entry and `git worktree remove --force` refuses one, so
    /// a removal that did not clear it would leave exactly the residue this
    /// sentence promises never blocks reclaim.
    ///
    /// A registration the store holds that names no checkout — `locked`
    /// beside an empty `gitdir`, or `locked` with no `gitdir` at all, the two
    /// states an add killed inside its first two writes leaves — **refuses**
    /// here, before any mutation,
    /// whichever slot is being removed: the plain funnel proves nothing about
    /// writers of the root, and on disk that state is an add in flight. See
    /// [`WriterProof`]; [`Self::remove_worktree_proving`] is the form a caller
    /// with the proof uses. The scan is a tolerant registry access, so that
    /// refusal is attempted past until its deadline, and a registration still
    /// in that state then refuses as [`UpstrokeError::RegistryRefused`],
    /// carrying the scan's own text.
    ///
    /// **Every instance of the slot goes** (naming's module doc): this
    /// incarnation's, and every other incarnation's the execution root holds
    /// — found through its intent, its directory under the slot's namespace,
    /// or a registration whose `gitdir` names it — each bound to its own
    /// registration and removed in turn, in one execution of the site. An
    /// earlier incarnation's instance that cannot be removed refuses the
    /// removal as any removal does, resumably: nothing retains it
    /// (the follow-up C record, §4.5).
    ///
    /// # Errors
    ///
    /// The containment refusals, [`UpstrokeError::RegistryRefused`], or a Git
    /// or I/O error.
    pub fn remove_worktree(
        &self,
        hooks: &mut dyn EffectHooks,
        slot: &Slot,
    ) -> Result<(), UpstrokeError> {
        self.remove_worktree_proving(hooks, slot, WriterProof::Unknown)
            .map(|_| ())
    }

    /// [`Self::remove_worktree`] with the caller's [`WriterProof`], returning
    /// the registrations the removal passed over — every entry of the store
    /// that names no checkout, sorted, whichever slot they were left by —
    /// which is empty under [`WriterProof::Unknown`], since that proof
    /// refuses the first such entry instead.
    ///
    /// The checkout's deletion is made durable inside the site, before the
    /// funnel returns: its parent directory — the slot kind's directory under
    /// the execution root — is synced through [`sync_checkout_removed`] and
    /// recorded as the ledger's `SyncedDirectory`, the barrier every other
    /// directory change of this module takes, with the checkout's absence
    /// observed in the statement before the barrier and carried on the record.
    /// Every caller removes the slot's intent after this removal has returned
    /// ([`Self::remove_intent`], which syncs the intents directory) — next,
    /// except in [`Self::reclaim_intents`], which removes every other intent's
    /// worktree in between — and a power loss after that intent's removal
    /// could otherwise roll the checkout's deletion back while the intent's
    /// persisted, leaving a checkout no terminal resume enumerates — resumes
    /// read the intents — so the execution root would never empty and R9/R18
    /// residue would outlive every later resume (the round-8 crash lens, P2).
    /// The barrier is taken whether or not the checkout was there to remove:
    /// a checkout already absent is not proof that the attempt which removed
    /// it finished its barrier — that attempt may have died before it, or had
    /// its sync refused — and a retry that read absence as proof would remove
    /// the intent behind an unproven deletion (the round-9 crash lens, P2).
    /// Syncing a directory whose entry is already gone is the proof the first
    /// attempt did not give; where the slot kind's directory is itself absent
    /// — a root an older engine or a fixture made without the scaffolding
    /// [`Self::create_execution_root`] lays down — the execution root above
    /// it is synced instead, so the directory's own absence, and the
    /// checkout's with it, is what is made durable. One barrier here covers
    /// the three slot kinds and both callers' orders, the terminal
    /// finalization's scrub and the live loop's; its error is the funnel's,
    /// never absorbed.
    ///
    /// The registration's deletion is made durable the same way, by a barrier
    /// on the store that held it, one on the directory above that store and one
    /// on the common git directory ([`Self::sync_registration_removed`]), taken
    /// after the checkout's and before the emptied store is removed.
    ///
    /// **The scan is a tolerant registry access, and nothing holds R-X.** The
    /// registration scan runs before any hook, through
    /// [`tolerant_registry_access`] with no hold: it binds the registration the
    /// removal will act through, so a scan refusal comes first and a
    /// registration exchanged at the `Before` hook is refused by the
    /// acted-through check inside the funnel; a scan that meets another
    /// process's registration half written is attempted again until its
    /// deadline, and refuses resumably after it. The mutation, inside the
    /// funnel, removes the checkout and then exactly the registration the scan
    /// bound, and the store only when that left it empty; it enumerates nothing
    /// and takes no lock, because removals of one process act on different
    /// slots and the store's removal is an `rmdir`, which fails on a store that
    /// is not empty. An add of this process that has not yet made its entry
    /// and meets a store removed under it fails before Git takes its
    /// destination over, and is attempted again. An observer may list the
    /// worktrees, or wait on another thread's registry access, from either hook
    /// (the PR11 record, §13, round R1, `R1-REG-1`).
    ///
    /// # Errors
    ///
    /// The containment refusals, [`UpstrokeError::RegistryRefused`], or a Git
    /// or I/O error.
    pub fn remove_worktree_proving(
        &self,
        hooks: &mut dyn EffectHooks,
        slot: &Slot,
        proof: WriterProof,
    ) -> Result<Vec<PathBuf>, UpstrokeError> {
        slot.validate()?;
        let bound = tolerant_registry_access(
            &self.common_git_dir,
            RegistryHold::Unheld,
            &mut |pause| hooks.registry_pause(pause),
            &mut || Again::Attempt,
            &mut || self.bind_instances(slot, proof),
        )?;
        let ledger = hooks.durability_ledger();
        funnel(hooks, slot.remove_site(), || {
            for (tag, path, binding) in &bound {
                self.remove_bound(slot, tag.as_ref(), path, binding.admin.as_deref(), &ledger)?;
            }
            Ok(())
        })?;
        let mut passed_over: Vec<PathBuf> = bound
            .into_iter()
            .flat_map(|(_, _, binding)| binding.passed_over)
            .collect();
        passed_over.sort();
        passed_over.dedup();
        Ok(passed_over)
    }

    /// One attempt of [`Self::remove_worktree_proving`]'s scan: every
    /// instance of `slot` ([`Self::instance_tags_of`]), each with its path and
    /// the registration the removal's scan binds to it.
    fn bind_instances(
        &self,
        slot: &Slot,
        proof: WriterProof,
    ) -> Result<Vec<(Option<InstanceTag>, PathBuf, RemovalBinding)>, UpstrokeError> {
        let mut bound = Vec::new();
        for tag in self.instance_tags_of(slot)? {
            let path = self.instance_path(slot, tag.as_ref());
            let binding = self.revalidate_removal_proving(&path, proof)?;
            bound.push((tag, path, binding));
        }
        Ok(bound)
    }

    /// The forced removal of the one instance of `slot` that `tag` names,
    /// under `proof`: its registration bound by the removal's scan, a
    /// tolerant registry access with no hold, and then the checkout and that
    /// registration removed ([`Self::remove_bound`]) inside one execution of
    /// the slot's removal site. No other instance of the slot is bound or
    /// touched, so a removal made on what is known of one instance never
    /// reaches another's: the torn-registration repair removes the instance
    /// its plan proved torn ([`Self::repair_torn_registrations`]), and the
    /// final sweep each earlier instance it found
    /// ([`Self::sweep_earlier_instances`]). A slot's retirement removes every
    /// instance ([`Self::remove_worktree_proving`]).
    ///
    /// The scan's waits go through `hooks`, as the slot's own removal's do,
    /// so on the topology coordinator they answer its messages (the follow-up
    /// C record, §6.11).
    ///
    /// # Errors
    ///
    /// The containment refusals, [`UpstrokeError::RegistryRefused`], the error
    /// of a wait `hooks` ended, or a Git or I/O error.
    pub(super) fn remove_instance_proving(
        &self,
        hooks: &mut dyn EffectHooks,
        slot: &Slot,
        tag: Option<&InstanceTag>,
        proof: WriterProof,
    ) -> Result<(), UpstrokeError> {
        let path = self.instance_path(slot, tag);
        let binding = tolerant_registry_access(
            &self.common_git_dir,
            RegistryHold::Unheld,
            &mut |pause| hooks.registry_pause(pause),
            &mut || Again::Attempt,
            &mut || self.revalidate_removal_proving(&path, proof),
        )?;
        let ledger = hooks.durability_ledger();
        funnel(hooks, slot.remove_site(), || {
            self.remove_bound(slot, tag, &path, binding.admin.as_deref(), &ledger)
        })
    }

    /// [`Self::remove_worktree_proving`]'s mutation for one instance of
    /// `slot`, the one `tag` names, with `registration` bound by its scan: the
    /// checkout removed and its deletion made durable, then that registration
    /// removed directly — `locked`, then its directory — and its deletion made
    /// durable too, and then the store removed, when that left it empty and it
    /// is the repository's own. A registration bound under a store pinned at
    /// derivation is spelled below the pinned target first
    /// ([`Self::registration_spelled`]), before anything is touched, and
    /// refused there if the pin no longer holds; it is walked and removed
    /// below the target. With no registration bound, the store the barrier
    /// opens is proven in the same place ([`Self::registration_unbound`]). No
    /// `git worktree prune` runs, and no entry the scan did not bind to this
    /// instance is touched.
    fn remove_bound(
        &self,
        slot: &Slot,
        tag: Option<&InstanceTag>,
        path: &Path,
        registration: Option<&Path>,
        ledger: &DurabilityLedger,
    ) -> Result<(), UpstrokeError> {
        let admin = match registration {
            Some(admin) => self.registration_spelled(admin)?,
            None => barriers_once_handles_close(|| self.registration_unbound(path))?,
        };
        self.revalidate_acted_through_instance(
            Primitive::RemoveWorktree,
            Some((slot, tag)),
            registration.is_some().then_some(admin.as_path()),
        )?;
        let present = match fs::symlink_metadata(path) {
            Ok(_) => true,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(source) => {
                return Err(UpstrokeError::Io {
                    path: path.to_path_buf(),
                    source,
                });
            }
        };
        let checkout = if present {
            let contained = self.contained(path)?;
            if let Err(source) = remove_tree_once_handles_close(&contained) {
                return Err(UpstrokeError::Filesystem {
                    operation: "remove",
                    path: contained,
                    source,
                });
            }
            contained
        } else {
            canonical_prefix(path)?
        };
        let parent = checkout.parent().ok_or_else(|| UpstrokeError::Git {
            message: format!("{} has no parent directory", checkout.display()),
        })?;
        sync_checkout_removed(&checkout, parent, ledger)?;
        if registration.is_none() {
            // No registration names this slot: nothing of the store is this
            // removal's to touch. That is also what an attempt that deleted
            // the registration and ended before its barrier leaves, so the
            // store is synced here too.
            return self.sync_registration_removed(&admin, ledger);
        }
        if !self.registration_still_names(&admin, path)? {
            // Its identity metadata is already absent: forced cleanup
            // converges without inferring or deleting an admin path.
            return self.sync_registration_removed(&admin, ledger);
        }
        let locked = admin.join("locked");
        match fs::remove_file(&locked) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(source) => {
                return Err(UpstrokeError::Filesystem {
                    operation: "remove",
                    path: locked,
                    source,
                });
            }
        }
        // `revalidate_removal_proving` bound this admin directory to the
        // exact, contained slot from its byte-safe `gitdir` before the
        // checkout was deleted, and `registration_still_names` re-read that
        // identity just now: only that proved registration is removed, and
        // the same way whether its `commondir` was written or a killed add
        // left it empty, which Git can enumerate nothing past.
        if let Err(source) = remove_tree_once_handles_close(&admin) {
            return Err(UpstrokeError::Filesystem {
                operation: "remove",
                path: admin,
                source,
            });
        }
        self.sync_registration_removed(&admin, ledger)?;
        // The store itself, when this removal left it empty, as `git worktree
        // prune` removed an emptied store; an `rmdir`, so it fails on a store
        // another registration still holds, and best effort, as Git's is. The
        // frozen `finalize.rs` test
        // `scrub_slots_converges_when_git_has_pruned_the_emptied_registration_store`
        // pins the store's absence after its slots' removals. Only the
        // repository's own store: a store pinned at derivation is a link the
        // operator made, and neither the link nor its target is this
        // removal's. On Unix an `rmdir` of the link fails and leaves both, but
        // on Windows an `rmdir` of a junction removes the junction.
        if self.store == RegistrationStore::Own {
            let _ = fs::remove_dir(self.common_git_dir.join("worktrees"));
        }
        Ok(())
    }

    /// What a removal with no registration bound observes when it syncs the
    /// store: the entry Git names first for a checkout at `path`, the
    /// checkout's own last component. Nothing is deleted by it: Git suffixes
    /// the name when another checkout holds it, so it does not identify a
    /// registration.
    ///
    /// The store is proven here, before anything is touched, because the walk
    /// of a bound registration does not reach it: an earlier attempt may have
    /// deleted the registration there and been refused its barrier, and a
    /// barrier taken through a link to another directory would answer for that
    /// directory. A store pinned at derivation must still resolve to its
    /// target, below which the entry is spelled
    /// ([`Self::registration_spelled`]); the repository's own must not be a
    /// link.
    ///
    /// A store that is gone behind its link holds no registration, whichever it
    /// was, and refusing it would refuse every resume until an operator
    /// repaired the link. The entry is then spelled below the place where the
    /// store was ([`Self::store_gone_behind_link`]). That is asked only of a
    /// store that could not be proven, because it may go while it is being
    /// proven.
    fn registration_unbound(&self, path: &Path) -> Result<PathBuf, UpstrokeError> {
        let name = path.file_name().ok_or_else(|| UpstrokeError::Git {
            message: format!("{} has no final component", path.display()),
        })?;
        let store = self.common_git_dir.join("worktrees");
        let proven = || {
            if self.store == RegistrationStore::Own {
                refuse_reparse_points(&self.common_git_dir, &store, Leaf::Directory)?;
            }
            self.registration_spelled(&store.join(name))
        };
        proven().or_else(|refused| {
            let place = self.store_gone_behind_link()?;
            place.map(|place| place.join(name)).ok_or(refused)
        })
    }

    /// Make a registration's removal durable: [`sync_checkout_removed`]'s
    /// barrier taken on the store that held `admin`, before the caller removes
    /// the intent that names the slot. Without it a power loss could keep the
    /// intent's removal and bring the registration back, with nothing left to
    /// name its slot; one an interrupted add left torn then stops Git's
    /// enumeration until an operator deletes it.
    ///
    /// It is taken whether or not this attempt deleted the registration, as
    /// the checkout's is: a registration already gone is not proof that the
    /// attempt which deleted it finished its barrier.
    ///
    /// The store itself can go too: every removal takes away its repository's
    /// own store when it emptied it, and the next add makes another at the same
    /// path. The store synced here is then not the one the registration was
    /// deleted from, and what made that deletion durable is the old store's own
    /// removal, held by the directory above it. That directory is therefore
    /// synced as well, and after the store: a store taken away before the
    /// first barrier is covered by the second. A store that is gone and was
    /// not made again is synced there by [`sync_checkout_removed`]. For the
    /// repository's own store that directory is the common git directory. This
    /// manager takes no store pinned at derivation away, but one that is
    /// another repository's own goes with that repository's removals, so the
    /// directory above the pinned target is synced the same way.
    ///
    /// The common git directory comes last, unless it was that directory. It
    /// holds the link to a pinned store, and the store synced here is the one
    /// that link names now: an operator may have pointed it elsewhere since an
    /// attempt whose barrier was refused, and a power loss that brought the old
    /// link back would bring back the registration deleted below it.
    ///
    /// A store can also go between the look at the registration's name and the
    /// store's own barrier, which then finds nothing to open. It is gone like
    /// one that went before: the directory above it is synced.
    ///
    /// Behind a link that names nothing, the directory above the store may be
    /// gone as well, and then holds nothing to sync. Everywhere else its
    /// absence is the barrier's error.
    ///
    /// Another removal may be taking the store away meanwhile, which on Windows
    /// refuses every open of it until that removal's handle closes: the
    /// barriers wait for that ([`barriers_once_handles_close`]).
    fn sync_registration_removed(
        &self,
        admin: &Path,
        ledger: &DurabilityLedger,
    ) -> Result<(), UpstrokeError> {
        let store = admin.parent().ok_or_else(|| UpstrokeError::Git {
            message: format!("{} has no parent directory", admin.display()),
        })?;
        barriers_once_handles_close(|| {
            let settled = match sync_checkout_removed(admin, store, ledger) {
                // A store at the root of its volume has nothing above it.
                Ok(true) if store.parent().is_some() => sync_directory_entry(store, ledger),
                Ok(_) => Ok(()),
                Err(UpstrokeError::Io { path, source })
                    if path == store
                        && source.kind() == std::io::ErrorKind::NotFound
                        && store.parent().is_some() =>
                {
                    sync_directory_entry(store, ledger)
                }
                Err(error) => Err(error),
            };
            match settled {
                Err(UpstrokeError::Io { source, .. })
                    if source.kind() == std::io::ErrorKind::NotFound
                        && self.store_gone_behind_link()?.is_some() => {}
                settled => settled?,
            }
            if store.parent() != Some(self.common_git_dir.as_path()) {
                sync_directory_entry(&self.common_git_dir.join("worktrees"), ledger)?;
            }
            Ok(())
        })
    }

    // -----------------------------------------------------------------------
    // The exact snapshot store (R24)
    // -----------------------------------------------------------------------

    /// Add an exact snapshot: a detached checkout of exactly the tree under
    /// judgment.
    ///
    /// `decisions.workspace_candidates.snapshots`: "for a tree-only candidate
    /// input the snapshot funnel first creates an ephemeral commit of that tree
    /// on the recorded parent (Object.SnapshotCommitTree: unreferenced, R27,
    /// until the worktree add makes it the snapshot HEAD, R24 …), while
    /// integration snapshots check out the proposal or head commit and create
    /// no object; **intent synced before `git worktree add`**".
    ///
    /// The order is therefore: commit-tree (when the input is a tree) → intent
    /// → add. That is also the order the cancellation clause depends on — "an
    /// ephemeral snapshot commit created *before* the intent is left to Git" —
    /// so the object exists before anything durable claims it.
    ///
    /// **The input is resolved first.** An [`ObjectId`] is a spelling, and a
    /// ref spelt as hexadecimal of the other object format's length is one
    /// Git follows (see [`Refusal::SnapshotInputResolvesElsewhere`]). Each id
    /// of the input is resolved against the repository, peeled to the object
    /// type its role requires, and accepted only when the answer is the input
    /// itself; the check runs before the ephemeral commit and before the
    /// intent, so a refused input leaves nothing behind.
    ///
    /// # Errors
    ///
    /// [`Refusal::SnapshotInputResolvesElsewhere`] for an input the
    /// repository does not resolve to itself, a slot refusal, the containment
    /// refusals, or a Git error.
    pub fn add_snapshot(
        &self,
        hooks: &mut dyn EffectHooks,
        name: &SnapshotName,
        input: &SnapshotInput,
    ) -> Result<Snapshot, UpstrokeError> {
        self.revalidate_pausing(hooks)?;
        match input {
            SnapshotInput::Commit(commit) => {
                self.refuse_unless_resolves_to_itself(SnapshotObject::Commit, commit)?;
            }
            SnapshotInput::Tree { tree, parent } => {
                self.refuse_unless_resolves_to_itself(SnapshotObject::Tree, tree)?;
                self.refuse_unless_resolves_to_itself(SnapshotObject::Parent, parent)?;
            }
        }
        // The name is cloned twice, and both are small owned values (§6): the
        // intent and the add take the slot before the snapshot exists, and
        // the snapshot builds its own slot from the name so that it is a
        // snapshot slot by construction.
        let slot = Slot::Snapshot { name: name.clone() };
        let head = match input {
            // The input is borrowed and the snapshot owns its HEAD (§6).
            SnapshotInput::Commit(commit) => SnapshotHead::Existing(commit.clone()),
            SnapshotInput::Tree { tree, parent } => {
                let commit = self.snapshot_commit_tree(hooks, tree.as_str(), parent.as_str())?;
                // `git commit-tree` prints the id of the object it wrote, and
                // that line is checked to be one before anything is checked
                // out at it. A line that is not is Git misbehaving, so it is
                // reported as a Git error naming the command, not as a refusal
                // of a caller's value.
                let commit = ObjectId::new(commit).map_err(|refusal| UpstrokeError::Git {
                    message: format!(
                        "`git commit-tree` printed something other than an object id: {refusal}"
                    ),
                })?;
                SnapshotHead::Ephemeral(commit)
            }
        };
        self.write_intent(hooks, &slot)?;
        let path = self.add_worktree(hooks, &slot, head.id().as_str())?;
        Ok(Snapshot::new(name.clone(), path, head))
    }

    /// Remove an exact snapshot: forced worktree removal, then the intent.
    ///
    /// # Errors
    ///
    /// The containment refusals, or a Git or I/O error.
    pub fn remove_snapshot(
        &self,
        hooks: &mut dyn EffectHooks,
        snapshot: &Snapshot,
    ) -> Result<(), UpstrokeError> {
        self.remove_worktree(hooks, snapshot.slot())?;
        self.remove_intent(hooks, snapshot.slot())
    }
}

/// Make a checkout's removal durable: the directory barrier of `parent`,
/// with the checkout's presence read by `symlink_metadata` in the statement
/// immediately before the barrier and carried on the ledger's
/// `SyncedDirectory` record as the entry observed ([`EntryObserved`]), so a
/// test can hold the barrier to having followed the deletion rather than
/// merely to having happened between two hook phases (the round-9 fix-check
/// lens, P1: with the sync moved ahead of the removal the round-8 guard still
/// passed, since it read the synced directories at the phases and never what
/// the barrier had seen). The record is written whether or not the barrier
/// held, one entry per attempt, and the barrier's error is returned to the
/// funnel — a refused barrier ends the removal, and the intent that names
/// the checkout is left for the retry to take the barrier again.
///
/// `checkout` is the path the removal bound, in its canonical form on both
/// branches (`canonical_prefix`, which resolves what exists of it).
///
/// A `parent` that is not there to sync, with the checkout absent, is the one
/// state in which this barrier has no entry to make durable: the slot kind's
/// directory was never made — [`WorkspaceManager::create_execution_root`]
/// lays the four down, and [`WorkspaceManager::remove_execution_root`]
/// removes one only when empty and only after every intent is gone, so under
/// this tree's own protocol the directory outlives every intent beneath it;
/// a root an older engine or a fixture made by hand lacks it. Nothing can roll
/// a checkout back into a directory that does not exist, and a rollback of
/// the directory's own removal restores an empty one; what is made durable
/// then is the directory's absence, in the execution root above it
/// ([`sync_directory_entry`]), recorded the same way with the directory
/// as the entry observed. A `parent` absent while the checkout is present is
/// impossible and is left to the error.
///
/// Answers whether `parent` was there to sync: `false` when its absence was
/// synced above it instead.
fn sync_checkout_removed(
    checkout: &Path,
    parent: &Path,
    ledger: &DurabilityLedger,
) -> Result<bool, UpstrokeError> {
    let present = match fs::symlink_metadata(checkout) {
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(source) => {
            return Err(UpstrokeError::Io {
                path: checkout.to_path_buf(),
                source,
            });
        }
    };
    let outcome = crate::util::fsync_dir(parent);
    ledger.record_entry(
        DurableStep::SyncedDirectory,
        parent,
        EntryObserved {
            path: checkout.to_path_buf(),
            present,
        },
    );
    match outcome {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && !present => {
            sync_directory_entry(parent, ledger)?;
            Ok(false)
        }
        Err(source) => Err(UpstrokeError::Io {
            path: parent.to_path_buf(),
            source,
        }),
    }
}

/// The barrier of the directory above `directory`, with `directory`'s presence
/// read by `symlink_metadata` in the statement immediately before the barrier
/// and carried on the record. The record is written whether or not the barrier
/// held, and the barrier's error is the funnel's.
///
/// [`sync_checkout_removed`] takes it on the execution root when the slot
/// kind's directory is absent along with the checkout, so the directory's
/// absence — and the checkout's with it — is durable before the intent that
/// names the checkout is removed.
/// [`WorkspaceManager::sync_registration_removed`] takes it on the directory
/// above the registration store whether or not the store is there: a store
/// another removal took away may have been made again since. It also takes it
/// on the common git directory, for the link that names a store elsewhere.
fn sync_directory_entry(directory: &Path, ledger: &DurabilityLedger) -> Result<(), UpstrokeError> {
    let root = directory.parent().ok_or_else(|| UpstrokeError::Git {
        message: format!("{} has no parent directory", directory.display()),
    })?;
    let present = match fs::symlink_metadata(directory) {
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(source) => {
            return Err(UpstrokeError::Io {
                path: directory.to_path_buf(),
                source,
            });
        }
    };
    let outcome = crate::util::fsync_dir(root);
    ledger.record_entry(
        DurableStep::SyncedDirectory,
        root,
        EntryObserved {
            path: directory.to_path_buf(),
            present,
        },
    );
    outcome.map_err(|source| UpstrokeError::Io {
        path: root.to_path_buf(),
        source,
    })
}
