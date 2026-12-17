//! Durable slot-intent funnels (`Worktree.WriteIntent`, `Worktree.RemoveIntent`,
//! `Worktree.WriteStagingIntent`, `Worktree.RemoveStagingIntent`, `Snapshot.WriteIntent`,
//! `Snapshot.RemoveIntent`) and intent enumeration/reclaim.

// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause. `effect_site_inventory.mechanism` (2).
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]
#![forbid(clippy::disallowed_macros)]

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use crate::error::UpstrokeError;
use crate::topology::effects::{EffectSiteId, SnapshotSite, WorktreeSite};
use crate::util::{DurabilityLedger, DurableStep};

use super::{
    Again, EffectHooks, InstanceTag, IntentRecord, Leaf, Primitive, Reclaimed, RegistryHold, Slot,
    SlotInstance, WorkspaceManager, canonical_prefix, funnel, instance_under,
    refuse_reparse_points, registration_checkout, sleep_for, staging_kind, staging_name,
    sync_directory, tolerant_registry_access, trim_gitdir,
};

impl WorkspaceManager {
    // -----------------------------------------------------------------------
    // Intents (R9 / R10 / R24)
    // -----------------------------------------------------------------------

    /// `Worktree.WriteIntent` / `Worktree.WriteStagingIntent` /
    /// `Snapshot.WriteIntent`.
    ///
    /// `slice_contract.invariants_introduced[1]`: "worktree and snapshot
    /// intents **synced before add**". The record is written to a staging
    /// file under a fresh `.stage-<kind>-<ULID>.tmp` name — the slot's kind
    /// (`task`, `staging` or `snapshot`) and a ULID as this crate's generator
    /// spells it, at most 46 bytes whatever the slot is called, so no valid
    /// slot name is narrowed against `NAME_MAX` — fsynced, renamed, and the
    /// directory fsynced, so an interrupted write leaves either nothing, a
    /// complete record, or a staging file, never a half-parsed record that
    /// reclaim would refuse. **The recovery rule for that leftover lives
    /// here.** A file of exactly the staging shape is never an intent:
    /// [`Self::intents`] ignores it, so it cannot poison recovery, and
    /// [`Self::reclaim_intents`] reports it on its outcome and leaves it in
    /// place, because no filename proves who wrote a file and this crate
    /// deletes nothing it cannot prove it owns (§8). A retried write stages
    /// under a fresh name beside it.
    ///
    /// # Errors
    ///
    /// A slot refusal, the containment refusals, or an I/O error.
    pub fn write_intent(
        &self,
        hooks: &mut dyn EffectHooks,
        slot: &Slot,
    ) -> Result<(), UpstrokeError> {
        slot.validate()?;
        self.revalidate_pausing(hooks)?;
        let path = self.intent_path(slot);
        // Owned snapshots: the record is persisted, and serde owns its
        // fields.
        let record = IntentRecord::new(
            slot,
            Some(&self.tag),
            self.run_id.clone(),
            self.incarnation.clone(),
        )?;
        let ledger = hooks.durability_ledger();
        funnel(hooks, slot.write_intent_site(), || {
            self.revalidate_acted_through(Primitive::WriteIntent, Some(slot), None)?;
            let bytes = serde_json::to_vec(&record).map_err(|error| UpstrokeError::Git {
                message: format!("serializing the {} intent: {error}", slot.kind()),
            })?;
            write_synced(&path, &bytes, &ledger, slot.kind())
        })
    }

    /// `Worktree.RemoveIntent` / `Worktree.RemoveStagingIntent` /
    /// `Snapshot.RemoveIntent`. Idempotent.
    ///
    /// **A torn registration another intent names is repaired before the
    /// intent goes** (`PR5-RD-002-ENGINE-RECLAIM-LOOPS`). The revalidation
    /// here runs Git's enumeration, which dies on a registration whose
    /// `commondir` a killed `git worktree add` left zero-length. Every reclaim
    /// the engine makes removes a slot's worktree and then its intent, one
    /// slot at a time and one slot kind at a time, so a torn registration of
    /// a slot the loop has not reached, or of a kind it does not reclaim,
    /// refused it here on every attempt, and the forced removal that repairs
    /// the store ([`Self::remove_worktree_proving`]) was never reached. So
    /// when the enumeration refuses, [`Self::repair_torn_registrations`] runs
    /// that forced removal for every instance of every *other* slot whose
    /// registration's `commondir` holds no bytes — that instance's checkout
    /// and registration go, its intent stays, and no other instance of its
    /// slot is touched — and the enumeration runs again; its answer then
    /// stands. Nothing is enumerated around the torn entry: the
    /// repair only removes, and every containment check still reads the list
    /// Git itself returns. When the repair finds nothing it may remove, the
    /// enumeration's refusal is returned as it was.
    ///
    /// **Every instance's intent goes** (naming's module doc): this
    /// incarnation's, and every other incarnation's intent of the same slot
    /// the intents directory holds, tagged or not, in one execution of the
    /// site, so a caller that counts the site's hooks counts one. Each is
    /// walked at its own path before it is removed, and the directory is
    /// synced once after the last.
    ///
    /// # Errors
    ///
    /// A slot refusal, the containment refusals, or an I/O error. The name is
    /// validated here too: `intent_name` joins the slot's components with `.`
    /// into a *file name*, so an unvalidated name carrying a separator would
    /// make this `remove_file` a deletion outside the intents directory.
    pub fn remove_intent(
        &self,
        hooks: &mut dyn EffectHooks,
        slot: &Slot,
    ) -> Result<(), UpstrokeError> {
        slot.validate()?;
        if let Err(refused) = self.revalidate_pausing(hooks) {
            if !self.repair_torn_registrations(hooks, Some(slot))? {
                return Err(refused);
            }
            self.revalidate_pausing(hooks)?;
        }
        let directory = self.execution_root.join("intents");
        let tags = self.intent_tags_of(slot)?;
        let ledger = hooks.durability_ledger();
        funnel(hooks, slot.remove_intent_site(), || {
            let mut removed = false;
            for tag in &tags {
                self.revalidate_acted_through_instance(
                    Primitive::RemoveIntent,
                    Some((slot, tag.as_ref())),
                    None,
                )?;
                let path = self.instance_intent_path(slot, tag.as_ref());
                match fs::remove_file(&path) {
                    Ok(()) => removed = true,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(source) => {
                        return Err(UpstrokeError::Filesystem {
                            operation: "remove",
                            path,
                            source,
                        });
                    }
                }
            }
            if removed {
                sync_directory(&directory, &ledger)
            } else {
                Ok(())
            }
        })
    }

    /// The tags of every intent of `slot` the intents directory holds, this
    /// incarnation's first and always, whether its intent is there or not;
    /// `None` is an untagged intent. A name that is not an intent of this
    /// slot is not this removal's: [`Self::intents`] is where a malformed
    /// name refuses.
    ///
    /// # Errors
    ///
    /// An I/O error reading the directory.
    fn intent_tags_of(&self, slot: &Slot) -> Result<Vec<Option<InstanceTag>>, UpstrokeError> {
        let mut others = std::collections::BTreeSet::new();
        for name in self.intent_file_names()? {
            if let Some(instance) = SlotInstance::from_intent_name(&name) {
                if instance.slot() == slot && instance.tag() != Some(&self.tag) {
                    others.insert(instance.tag().cloned());
                }
            }
        }
        let mut tags = vec![Some(self.tag.clone())];
        tags.extend(others);
        Ok(tags)
    }

    /// The names in `intents/`, staging leftovers excepted (see
    /// [`Self::staging_leftovers`]), in directory order; nothing when the
    /// directory does not exist.
    ///
    /// # Errors
    ///
    /// An I/O error, or a name that is not UTF-8.
    pub(super) fn intent_file_names(&self) -> Result<Vec<String>, UpstrokeError> {
        let directory = self.execution_root.join("intents");
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(source) => {
                return Err(UpstrokeError::Io {
                    path: directory,
                    source,
                });
            }
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|source| UpstrokeError::Io {
                path: directory.clone(),
                source,
            })?;
            let name = entry.file_name();
            let name = name.to_str().ok_or_else(|| UpstrokeError::Git {
                message: format!("intent {} has a non-UTF-8 name", entry.path().display()),
            })?;
            // A staging file of the exact shape `write_intent` produces is
            // never an intent; terminal finalization removes it.
            if staging_kind(name).is_some() {
                continue;
            }
            names.push(name.to_owned());
        }
        Ok(names)
    }

    /// Every slot the execution root holds an instance of that a walk must
    /// reach, as **logical** slots, each once, sorted.
    ///
    /// Three sources (the follow-up C record, §4.3):
    /// 1. every intent of every incarnation, tagged or not;
    /// 2. every directory `<root>/<namespace>/<instance>` that is not this
    ///    incarnation's, an untagged name counting as another incarnation's;
    /// 3. every registration whose `gitdir` names such a directory, read
    ///    through the tolerant registry access ([`Self::registered_instances`]).
    ///
    /// An earlier incarnation's Git writer that had not yet run when its slot
    /// was reclaimed recreates its instance's checkout and registration but
    /// not its intent (executed, the record's §4.3), so a walk that read the
    /// intents alone would never reach it again; every walk enumerates this,
    /// so each meets such an instance as it meets one with an intent, and
    /// removes it with the slot (see [`Self::remove_worktree_proving`]).
    ///
    /// **This incarnation's own instances count only through their intent.**
    /// It creates an instance only after writing its intent, so an intentless
    /// instance at its own tag is none of its dead instances, and the rule
    /// that "a torn registration that no intent names is not this reclaim's to
    /// remove" stands for it (frozen `finalize.rs`'s
    /// `scrub_slots_still_refuses_a_torn_registration_no_intent_names`).
    ///
    /// **It takes no hooks, so the registry read's waits sleep on the calling
    /// thread.** That is the form a caller with none takes: a resume's
    /// recovery walks, which run before any coordinator exists. Every walk that
    /// holds hooks enumerates through [`Self::intents_pausing`] instead: the
    /// reclaims, a closure's snapshot reclaim, and — under the proposed frozen
    /// hunk C-R1, conditional on the owner's freeze ruling — the finalizer's
    /// scrub and the merge module's snapshot reclaim (the follow-up C record,
    /// §6.11).
    ///
    /// # Errors
    ///
    /// An I/O error, an intent file whose name no instance renders, an intent
    /// whose slot is refused, or [`UpstrokeError::RegistryRefused`] from the
    /// registry's read.
    pub fn intents(&self) -> Result<Vec<Slot>, UpstrokeError> {
        self.logical_slots(self.registered_instances(&mut sleep_for)?)
    }

    /// [`Self::intents`], its registry read waiting out its pauses through
    /// `hooks` ([`EffectHooks::registry_pause`]): the form a walk that holds
    /// the call's hooks takes, so that on the topology coordinator a store
    /// the read cannot finish keeps no pipeline from its grants (the
    /// follow-up B record's §9.13; the follow-up C record's §6.11).
    ///
    /// # Errors
    ///
    /// As [`Self::intents`], and the error of a wait `hooks` ended.
    pub fn intents_pausing(&self, hooks: &mut dyn EffectHooks) -> Result<Vec<Slot>, UpstrokeError> {
        self.logical_slots(self.registered_instances(&mut |pause| hooks.registry_pause(pause))?)
    }

    /// [`Self::intents`] over `registered`, the registry's instances as one
    /// read of it found them: the torn-registration plan reads them inside its
    /// own registry access, and every other caller through
    /// [`Self::registered_instances`].
    pub(super) fn logical_slots(
        &self,
        registered: Vec<SlotInstance>,
    ) -> Result<Vec<Slot>, UpstrokeError> {
        let mut slots = std::collections::BTreeSet::new();
        for name in self.intent_file_names()? {
            // Anything in `intents/` that is not an intent name is the
            // malformed file it is.
            let instance =
                SlotInstance::from_intent_name(&name).ok_or_else(|| UpstrokeError::Git {
                    message: format!(
                        "unexpected file `{name}` in the intent directory of {}",
                        self.execution_root.display()
                    ),
                })?;
            instance.slot().validate()?;
            slots.insert(instance.slot().clone());
        }
        for instance in self.earlier_instances(registered)? {
            slots.insert(instance.slot().clone());
        }
        Ok(slots.into_iter().collect())
    }

    /// Every instance sources 2 and 3 of [`Self::intents`] find that is not
    /// this incarnation's, `registered` being source 3: the instances of
    /// earlier incarnations, and the untagged names written before instances
    /// existed, sorted and each once.
    ///
    /// # Errors
    ///
    /// An I/O error reading a namespace.
    pub(super) fn earlier_instances(
        &self,
        registered: Vec<SlotInstance>,
    ) -> Result<Vec<SlotInstance>, UpstrokeError> {
        let mut found = std::collections::BTreeSet::new();
        for instance in self.namespace_instances()?.into_iter().chain(registered) {
            if instance.tag() != Some(&self.tag) {
                found.insert(instance);
            }
        }
        Ok(found.into_iter().collect())
    }

    /// Every directory under the three slot namespaces whose name is an
    /// instance of a valid slot, whoever created it.
    ///
    /// Read with `symlink_metadata`, so a link at an instance's name is not a
    /// directory and is not followed: it is not an instance, and it keeps the
    /// execution root, as any entry the walks do not own does. An entry that
    /// vanishes while it is read is skipped.
    ///
    /// # Errors
    ///
    /// An I/O error reading a namespace or an entry.
    pub(super) fn namespace_instances(&self) -> Result<Vec<SlotInstance>, UpstrokeError> {
        let mut found = Vec::new();
        for namespace in ["tasks", "merge", "snapshots"] {
            let directory = self.execution_root.join(namespace);
            let entries = match fs::read_dir(&directory) {
                Ok(entries) => entries,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(source) => {
                    return Err(UpstrokeError::Io {
                        path: directory,
                        source,
                    });
                }
            };
            for entry in entries {
                let entry = entry.map_err(|source| UpstrokeError::Io {
                    path: directory.clone(),
                    source,
                })?;
                let name = entry.file_name();
                let Some(instance) = name
                    .to_str()
                    .and_then(|name| SlotInstance::from_entry(namespace, name))
                    .filter(|instance| instance.slot().validate().is_ok())
                else {
                    continue;
                };
                match fs::symlink_metadata(entry.path()) {
                    Ok(metadata) if metadata.is_dir() => found.push(instance),
                    Ok(_) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(source) => {
                        return Err(UpstrokeError::Io {
                            path: entry.path(),
                            source,
                        });
                    }
                }
            }
        }
        Ok(found)
    }

    /// Every registration of the repository's store whose `gitdir` names a
    /// checkout directly under one of this execution root's slot namespaces,
    /// as the instance that checkout is, whoever created it.
    ///
    /// **A tolerant registry access** ([`tolerant_registry_access`], no
    /// hold), read the way the forced removal's scan reads the store and
    /// never through Git's enumeration, which dies on a torn `commondir`: each
    /// entry's `gitdir` by bytes, bound through `registration_checkout` and
    /// canonical prefixes. An entry or a `gitdir` that vanishes while it is
    /// read is skipped, and so is an entry with no `gitdir` or an empty one:
    /// it names no path (an add of this process in flight is one, and names
    /// no other incarnation's instance). Anything else that fails is attempted
    /// again until the access's deadline and then refuses, resumably.
    ///
    /// Its waits are `pause_for`'s: the caller's hooks' pause where it holds
    /// them, so that on the topology coordinator they answer its messages
    /// (the follow-up C record, §6.11).
    ///
    /// # Errors
    ///
    /// [`UpstrokeError::RegistryRefused`], or the error of a wait `pause_for`
    /// ended.
    pub(super) fn registered_instances(
        &self,
        pause_for: &mut dyn FnMut(std::time::Duration) -> Result<(), UpstrokeError>,
    ) -> Result<Vec<SlotInstance>, UpstrokeError> {
        tolerant_registry_access(
            &self.common_git_dir,
            RegistryHold::Unheld,
            pause_for,
            &mut || Again::Attempt,
            &mut || self.registered_instances_once(),
        )
    }

    /// One attempt of [`Self::registered_instances`].
    pub(super) fn registered_instances_once(&self) -> Result<Vec<SlotInstance>, UpstrokeError> {
        let store = self.common_git_dir.join("worktrees");
        let entries = match fs::read_dir(&store) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(source) => {
                return Err(UpstrokeError::Io {
                    path: store,
                    source,
                });
            }
        };
        let root = canonical_prefix(&self.execution_root)?;
        let mut found = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|source| UpstrokeError::Io {
                path: store.clone(),
                source,
            })?;
            let admin = entry.path();
            let gitdir = admin.join("gitdir");
            let bytes = match fs::read(&gitdir) {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(source) => {
                    return Err(UpstrokeError::Io {
                        path: gitdir,
                        source,
                    });
                }
            };
            if trim_gitdir(&bytes).is_empty() {
                continue;
            }
            let checkout = canonical_prefix(&registration_checkout(&admin, &bytes)?)?;
            if let Some(instance) = instance_under(&root, &checkout) {
                found.push(instance);
            }
        }
        Ok(found)
    }

    /// Reclaim every intent this execution root carries: forced removal of
    /// every intent's worktree, then of every intent; staging leftovers are
    /// reported, not removed.
    ///
    /// `enforcement_domains.external_physical`: intents are "reclaimed at
    /// process start (never 'empty')".
    /// `transaction_fault_matrix[T-DISPATCH].resume_action` and
    /// `[T-PROPOSAL].resume_action` both remove "intent then worktree" with
    /// force, and `decisions.workspace_candidates.snapshots` says an
    /// "interrupted add leaves a registered-but-unpopulated worktree that the
    /// intent-based reclaim removes and prunes".
    ///
    /// **Every worktree before any intent** (`PR5-RD-002`). A `git worktree
    /// add` killed while it writes `commondir` leaves that file zero-length,
    /// and Git's enumeration then dies before it emits any record. The repair
    /// that does not ask Git is in the torn slot's own forced removal
    /// ([`Self::remove_worktree`]), which deletes only the administrative
    /// directory it has bound to that slot; [`Self::remove_intent`]
    /// revalidates through Git's enumeration before it acts. Before that
    /// removal learnt to repair a torn registration another intent names
    /// (`PR5-RD-002-ENGINE-RECLAIM-LOOPS`), removing each intent straight
    /// after its worktree refused at the first intent sorting before a torn
    /// slot, on every attempt, and never reached the removal that would have
    /// repaired the store. The worktree removals never run Git's enumeration,
    /// so running all of them first still reaches the torn registration of
    /// every slot an intent names through that slot's own removal, which
    /// takes the checkout with it, before the first enumeration: here the
    /// intent removal's repair finds nothing to do. A torn registration that
    /// no intent names is not this reclaim's to remove: the enumeration still
    /// dies on it and the reclaim refuses at the first intent's removal, as
    /// it did before — now after every intent's worktree has gone through its
    /// own removal funnel and revalidation, where before only the first had.
    ///
    /// Each slot keeps its own order: its intent is removed only after its
    /// worktree's removal has returned, the checkout's deletion made durable
    /// inside that funnel. So no checkout is left without the intent that
    /// names it, and a reclaim stopped anywhere is taken up from the start by
    /// the next, whose removals are idempotent.
    ///
    /// # Errors
    ///
    /// The containment refusals or a Git or I/O error.
    pub fn reclaim_intents(&self, hooks: &mut dyn EffectHooks) -> Result<Reclaimed, UpstrokeError> {
        let slots = self.intents_pausing(hooks)?;
        // Revalidate even when there are no intents: callers rely on reclaim
        // as a fresh containment check. With nothing to remove, Git's ordinary
        // enumeration is safe and a repository with no linked-worktree store
        // is an ordinary empty state. Every non-empty case is revalidated by
        // `remove_worktree`, where a missing store must refuse before deletion.
        if slots.is_empty() {
            self.revalidate_pausing(hooks)?;
        }
        // Two passes, not one: an intent's removal enumerates, so every slot's
        // worktree, a torn registration included, goes through its own removal
        // before the first one.
        for slot in &slots {
            self.remove_worktree(hooks, slot)?;
        }
        for slot in &slots {
            self.remove_intent(hooks, slot)?;
        }
        let staging_leftovers = self.staging_leftovers()?;
        Ok(Reclaimed {
            slots,
            staging_leftovers,
        })
    }

    /// Remove every staging leftover of `intents/` (see
    /// [`Self::staging_leftovers`]) through the intent-removal funnel of its
    /// kind, and return what was removed.
    ///
    /// For terminal finalization only: the finalizer holds the run lock and
    /// the run's cleanup lease, so no writer of this execution root is alive
    /// and the ownership proof the reclaim rule lacks is in hand. A leftover
    /// the emptied root would otherwise keep is what blocked R18's pruning
    /// (the round-2 crash lens of PR10, P2-3).
    ///
    /// # Errors
    ///
    /// An I/O error other than a leftover already gone, or a funnel refusal.
    pub fn remove_staging_leftovers(
        &self,
        hooks: &mut dyn EffectHooks,
    ) -> Result<Vec<PathBuf>, UpstrokeError> {
        self.revalidate_pausing(hooks)?;
        let directory = self.execution_root.join("intents");
        let leftovers = self.staging_leftovers()?;
        for path in &leftovers {
            let site = match path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(staging_kind)
            {
                Some("staging") => EffectSiteId::Worktree(WorktreeSite::RemoveStagingIntent),
                Some("snapshot") => EffectSiteId::Snapshot(SnapshotSite::RemoveIntent),
                _ => EffectSiteId::Worktree(WorktreeSite::RemoveIntent),
            };
            let ledger = hooks.durability_ledger();
            funnel(hooks, site, || {
                refuse_reparse_points(&self.private_root, &directory, Leaf::Directory)?;
                refuse_reparse_points(&self.private_root, path, Leaf::Entry)?;
                match fs::remove_file(path) {
                    Ok(()) => sync_directory(&directory, &ledger),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(source) => Err(UpstrokeError::Filesystem {
                        operation: "remove",
                        path: path.clone(),
                        source,
                    }),
                }
            })?;
        }
        Ok(leftovers)
    }

    /// Every file of the staging shape `write_intent` produces that is still
    /// in `intents/`, in directory order — reported by reclaim, removed only
    /// by terminal finalization ([`Self::remove_staging_leftovers`]).
    ///
    /// The §8 staging protocol's recovery rule (see `staging_kind`): a write
    /// interrupted before its rename was not durable, so its leftover is not
    /// an intent and [`Self::intents`] never lists it; and no filename proves
    /// who wrote a file, so reclaim does not delete it either. Reclaim
    /// reports the names on its outcome and leaves them where they are.
    fn staging_leftovers(&self) -> Result<Vec<PathBuf>, UpstrokeError> {
        let directory = self.execution_root.join("intents");
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(source) => {
                return Err(UpstrokeError::Io {
                    path: directory,
                    source,
                });
            }
        };
        let mut leftovers = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|source| UpstrokeError::Io {
                path: directory.clone(),
                source,
            })?;
            if entry.file_name().to_str().and_then(staging_kind).is_some() {
                leftovers.push(entry.path());
            }
        }
        leftovers.sort();
        Ok(leftovers)
    }
}

/// Write `bytes` durably: temporary, fsync, rename, fsync the directory.
///
/// Every one of those four steps that is a *durability* step records itself in
/// `ledger`, fused with the primitive it records — the sync and its entry are
/// one call, so a mutation that removes a step from this sequence removes its
/// evidence with it. The residual boundary is the same one the Event lane
/// states in writing: deleting the `sync_all` line *inside* the fused helper is
/// still undetectable by any test on a machine that does not lose power.
fn write_synced(
    path: &Path,
    bytes: &[u8],
    ledger: &DurabilityLedger,
    kind: &'static str,
) -> Result<(), UpstrokeError> {
    let parent = path.parent().ok_or_else(|| UpstrokeError::Git {
        message: format!("{} has no parent directory", path.display()),
    })?;
    fs::create_dir_all(parent).map_err(|source| UpstrokeError::Filesystem {
        operation: "create",
        path: parent.to_path_buf(),
        source,
    })?;
    // A per-call unique staging name of bounded length, and `create_new`: a
    // fixed name is a name anyone can plant, and `File::create` follows a
    // link planted there to whatever it names; `create_new` refuses an
    // existing name of any kind, link included, so the staged file is this
    // call's alone. The name carries the record's kind and a ULID, and no
    // part of the record's own name, so it is at most 46 bytes whatever the
    // slot is called and narrows no valid slot name against `NAME_MAX`;
    // `staging_kind` is what recognises it again, and only it.
    let staged = parent.join(staging_name(kind));
    let written = {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)
            .map_err(|source| UpstrokeError::Filesystem {
                operation: "create",
                path: staged.clone(),
                source,
            })?;
        file.write_all(bytes)
            .map_err(|source| UpstrokeError::Filesystem {
                operation: "write",
                path: staged.clone(),
                source,
            })
            .and_then(|()| sync_file_recorded(&file, &staged, ledger))
    };
    let landed = written.and_then(|()| {
        fs::rename(&staged, path).map_err(|source| UpstrokeError::Filesystem {
            operation: "rename",
            path: path.to_path_buf(),
            source,
        })
    });
    if let Err(error) = landed {
        // The staged file is ours alone, so a refused attempt leaves nothing
        // behind — or names what it left.
        return Err(match fs::remove_file(&staged) {
            Ok(()) => error,
            Err(gone) if gone.kind() == std::io::ErrorKind::NotFound => error,
            Err(cleanup) => UpstrokeError::Filesystem {
                operation: "remove",
                path: staged,
                source: std::io::Error::new(
                    cleanup.kind(),
                    format!("{error}; and the staged file could not be removed: {cleanup}"),
                ),
            },
        });
    }
    let length = fs::metadata(path)
        .map(|meta| meta.len())
        .map_err(|source| UpstrokeError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    ledger.record(DurableStep::Renamed, path, length);
    sync_directory(parent, ledger)
}

/// fsync `file` and record what was made durable, in one call.
fn sync_file_recorded(
    file: &fs::File,
    path: &Path,
    ledger: &DurabilityLedger,
) -> Result<(), UpstrokeError> {
    let io = |source| UpstrokeError::Io {
        path: path.to_path_buf(),
        source,
    };
    let outcome = crate::util::fsync_file(file);
    let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    ledger.record(DurableStep::SyncedFile, path, len);
    outcome.map_err(io)
}
