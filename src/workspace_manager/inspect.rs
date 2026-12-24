//! Read-only repository, worktree, quiescence, changed-path, and object inspections.

// **This child states its own lint level and inherits nothing.** A Rust lint
// level is scoped by the module tree rather than by the file, so an out-of-line
// child of `src/workspace_manager.rs` would otherwise inherit that file's inner
// `#![allow(clippy::disallowed_methods, clippy::disallowed_types)]` silently
// (`PR6-LANEF-004`). Nothing here reaches a governed primitive, so all three
// are forbidden and this module takes no `effects/allowlist.toml` row.
#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::UpstrokeError;
use crate::topology::paths::PathSet;

use super::conflicts::INDEX_AGAINST_HEAD_ARGV;
use super::{
    Again, EffectHooks, InstanceTag, NoHooks, ObjectId, Quiescence, ReadAt, Refusal, RegistryHold,
    Slot, SlotInstance, SnapshotObject, VerifyFailure, Whole, WorkspaceManager, WorktreeRecord,
    administrative_residue_at, canonical_prefix, decode_changed_paths, decode_path, holds_anything,
    parse_worktree_records, read_only_git, read_only_git_ok, registration_whole, sleep_for,
    strip_verbatim, tolerant_registry_access,
};

impl WorkspaceManager {
    /// The body of [`Self::verify_worktree`], so the sampling harness can ask
    /// the same question without a second hook execution.
    ///
    /// # Errors
    ///
    /// A Git error, or [`UpstrokeError::RegistryRefused`] when the worktree
    /// list, or a path it names, cannot be read by the registry access's
    /// deadline ([`Self::visit_resolved_records`]).
    pub fn quiescence(
        &self,
        path: &Path,
        expected: &Quiescence,
    ) -> Result<Result<(), VerifyFailure>, UpstrokeError> {
        self.quiescence_with(path, expected, &mut sleep_for)
    }

    pub(super) fn quiescence_with(
        &self,
        path: &Path,
        expected: &Quiescence,
        pause_for: &mut dyn FnMut(std::time::Duration) -> Result<(), UpstrokeError>,
    ) -> Result<Result<(), VerifyFailure>, UpstrokeError> {
        let Some(record) = self.worktree_record(path, pause_for)? else {
            return Ok(Err(VerifyFailure::NotRegistered));
        };
        if record.is_initializing() {
            return Ok(Err(VerifyFailure::Unpopulated));
        }
        if !path.is_dir() {
            return Ok(Err(VerifyFailure::Missing));
        }
        let Some(git_dir) = self.worktree_git_dir(path)? else {
            return Ok(Err(VerifyFailure::Missing));
        };
        match common_git_dir(
            ReadAt::WorkTree {
                checkout: &self.base,
            },
            path,
        ) {
            Ok(common) if common == self.common_git_dir => {}
            Ok(_) => return Ok(Err(VerifyFailure::ForeignRepository)),
            Err(_) => return Ok(Err(VerifyFailure::Missing)),
        }
        if let Some(element) = administrative_residue_at(&git_dir)?.first() {
            return Ok(Err(VerifyFailure::Residue(*element)));
        }
        match expected {
            Quiescence::AtBase(base) => {
                let head = self.git_line(path, &["rev-parse", "HEAD"])?;
                if !head.eq_ignore_ascii_case(base) {
                    return Ok(Err(VerifyFailure::HeadMismatch {
                        expected: base.clone(),
                        actual: head,
                    }));
                }
            }
            Quiescence::HoldsTree(tree) => {
                // Read-only, and now literally (`PR5-CONF-002`). This ran
                // `git write-tree`, under a comment claiming it "creates no
                // object that is not already implied by the index it reads" —
                // and "implied by" is not "already present". Measured against
                // git 2.43.0: an index carrying staged content whose tree object
                // was never written gains **two loose objects**, and the index's
                // own bytes are rewritten 104 → 165 with the `TREE` cache-tree
                // extension added. That reachable prefix is exactly the one
                // `Object.CandidateStage` leaves before `Object.CandidateWriteTree`
                // runs. `identity` calls `Worktree.Verify` "a read-only
                // quiescence observation (no effect)" and
                // `WorktreeSite::Verify::is_read_only()` lives in a frozen file,
                // so the code is what had to move.
                if let Some(difference) = self.index_differs_from(path, tree)? {
                    return Ok(Err(VerifyFailure::TreeMismatch {
                        expected: tree.clone(),
                        difference,
                    }));
                }
            }
        }
        Ok(Ok(()))
    }

    /// How the worktree's **index** differs from `tree`, or `None` when it holds
    /// exactly that tree — computed **without writing anything**
    /// (`PR5-CONF-002`).
    ///
    /// `diff-index --cached` asks the question `write-tree` was being used to
    /// answer — *does the index hold this exact tree* — and answers it by
    /// reading. What makes that read-only rather than nearly is
    /// `--no-optional-locks`, which [`read_only_git`] now passes for every read
    /// the manager makes: without it `diff-index` takes the index lock to write
    /// back a refreshed stat cache, which is a write to `.git/index`. It is
    /// passed there and not also here, so that dropping it is a single change
    /// a test can witness.
    ///
    /// Three outcomes, because `--quiet` implies `--exit-code`: 0 is "holds it",
    /// 1 is "differs", and anything else is a Git failure — of which one case is
    /// ordinary rather than exceptional and is answered rather than propagated:
    /// a recorded tree that is not an object in this repository at all. A
    /// worktree cannot hold a tree the repository does not have, so that is a
    /// mismatch, which is also what the pre-repair code reported for it.
    ///
    /// # Errors
    ///
    /// A Git error other than "the index differs" or "the tree is absent".
    fn index_differs_from(&self, path: &Path, tree: &str) -> Result<Option<String>, UpstrokeError> {
        let quiet = read_only_git(
            ReadAt::WorkTree {
                checkout: &self.base,
            },
            path,
            &["diff-index", "--cached", "--quiet", tree, "--"],
        )?;
        match quiet.status.code() {
            Some(0) => return Ok(None),
            Some(1) => {}
            _ => {
                let present = read_only_git(
                    ReadAt::WorkTree {
                        checkout: &self.base,
                    },
                    path,
                    &["cat-file", "-e", &format!("{tree}^{{tree}}")],
                )?;
                if present.status.success() {
                    return Err(UpstrokeError::Git {
                        message: format!(
                            "git diff-index against {tree} failed in {}: {}",
                            path.display(),
                            String::from_utf8_lossy(&quiet.stderr).trim()
                        ),
                    });
                }
                return Ok(Some(
                    "that tree is not an object in this repository".to_owned(),
                ));
            }
        }

        // NUL-separated, because a path may contain a newline and a diagnostic
        // that split on one would name paths that do not exist.
        let names = read_only_git_ok(
            ReadAt::WorkTree {
                checkout: &self.base,
            },
            path,
            &["diff-index", "--cached", "--name-only", "-z", tree, "--"],
        )?;
        let differing: Vec<String> = String::from_utf8_lossy(&names)
            .split('\0')
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect();
        let listed: Vec<&String> = differing.iter().take(8).collect();
        let more = differing.len().saturating_sub(listed.len());
        let mut message = format!(
            "{} path(s) differ: {}",
            differing.len(),
            listed
                .iter()
                .map(|name| name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
        if more > 0 {
            message.push_str(&format!(" and {more} more"));
        }
        Ok(Some(message))
    }

    /// Every instance of `slot` this manager's removal reaches
    /// ([`Self::instance_tags_of`], the reach of
    /// [`Self::remove_worktree_proving`]) that holds anything while its
    /// worktree registration is not whole (closure 1's check,
    /// [`registration_whole`], files only), with what the check found. A read:
    /// it removes, writes and starts nothing. Its read of the store is one
    /// tolerant registry access, whose waits go through `hooks`.
    ///
    /// The external-prune follow-up's guard and closure 2's live boundaries
    /// read it immediately before the removal they would make, and refuse,
    /// removing nothing, while it names an instance: what such an instance
    /// holds may be an attempt's unpinned output, and a prune no engine
    /// process started can delete the registration of a checkout that holds
    /// it. Its reach is the removal's by construction, so a later change to
    /// the one moves the other. A deletion that lands between this read and
    /// the removal is not seen.
    ///
    /// # Errors
    ///
    /// [`Refusal::SlotName`], [`UpstrokeError::RegistryRefused`] when the
    /// store cannot be read by the access's deadline, the error of a wait
    /// `hooks` ended, or an I/O error reading an instance's directory.
    pub fn kept_instances(
        &self,
        hooks: &mut dyn EffectHooks,
        slot: &Slot,
    ) -> Result<Vec<(PathBuf, String)>, UpstrokeError> {
        slot.validate()?;
        let tags = tolerant_registry_access(
            &self.common_git_dir,
            RegistryHold::Unheld,
            &mut |pause| hooks.registry_pause(pause),
            &mut || Again::Attempt,
            &mut || self.instance_tags_of(slot),
        )?;
        let mut kept = Vec::new();
        for tag in tags {
            let path = self.instance_path(slot, tag.as_ref());
            if !holds_anything(&path)? {
                continue;
            }
            if let Whole::No(found) = registration_whole(
                &path,
                &self.common_git_dir,
                &self.composed_common_dir(&path),
            ) {
                kept.push((path, found));
            }
        }
        Ok(kept)
    }

    /// The tags of every instance of `slot` the execution root holds, this
    /// incarnation's first and always, whether it exists or not; `None` is
    /// the untagged name. Found the three ways [`Self::intents`] finds an
    /// instance: an intent, a directory under the slot's namespace, and a
    /// registration whose `gitdir` names one (read once, not through its own
    /// registry access: the caller's attempt is one).
    ///
    /// # Errors
    ///
    /// An I/O error, or a failure of the registry's read, which the caller's
    /// registry access attempts again.
    pub(super) fn instance_tags_of(
        &self,
        slot: &Slot,
    ) -> Result<Vec<Option<InstanceTag>>, UpstrokeError> {
        let mut others = std::collections::BTreeSet::new();
        for name in self.intent_file_names()? {
            if let Some(instance) = SlotInstance::from_intent_name(&name) {
                if instance.slot() == slot {
                    others.insert(instance.tag().cloned());
                }
            }
        }
        for instance in self
            .namespace_instances()?
            .into_iter()
            .chain(self.registered_instances_once()?)
        {
            if instance.slot() == slot {
                others.insert(instance.tag().cloned());
            }
        }
        let own = Some(self.tag.clone());
        others.remove(&own);
        let mut tags = vec![own];
        tags.extend(others);
        Ok(tags)
    }

    /// `rev-parse --verify --quiet <id><peel>` in the base, accepted only when
    /// the answer is `id` itself.
    ///
    /// The peel is the role's ([`SnapshotObject::peel`]), so a commit offered
    /// as the tree peels to that commit's tree and is refused. A full id of
    /// the repository's own format that names an object of the required type
    /// resolves to itself, even when a ref of the same spelling exists (Git
    /// prefers the object and warns on stderr, which `--verify` tolerates).
    ///
    /// **Both kinds of wrong type are the caller's mistake, and both refuse**
    /// with this refusal (§7: the classification follows the decision the
    /// caller can make, not Git's stderr behaviour). A peel Git can perform to
    /// another object -- a commit offered as the tree -- answers with that
    /// other id and is refused directly. A peel it cannot perform at all -- a
    /// tree offered where a commit is required -- is a Git failure that
    /// speaks: measured on git 2.43, `rev-parse --verify --quiet
    /// <tree>^{commit}` exits non-zero with "expected commit type, but the
    /// object dereferences to tree type" on stderr, which is not the silent
    /// exit 1 [`Self::quiet_object_lookup`] reads as absence. That failure is
    /// therefore classified rather than propagated: the object's type is asked
    /// for once (`cat-file -t`), and an answer that is not the type this role
    /// requires makes it the same refusal, naming the type the value does
    /// name. Only a repository that will not say -- no such object, or a Git
    /// failure of any other kind -- keeps the Git error, which is Git
    /// misbehaving or a value naming nothing rather than a decision the caller
    /// can act on differently. A bare `rev-parse --verify --quiet <full id>`
    /// cannot make this distinction: measured, it echoes an absent id and
    /// exits 0. Nothing has run either way.
    ///
    /// # Errors
    ///
    /// [`Refusal::SnapshotInputResolvesElsewhere`], carrying what the
    /// repository peeled the value to and, for the unpeelable case, the type
    /// it does name; or a Git failure this cannot classify, which
    /// [`Self::quiet_object_lookup`] reports as the error it is.
    pub(super) fn refuse_unless_resolves_to_itself(
        &self,
        role: SnapshotObject,
        id: &ObjectId,
    ) -> Result<(), UpstrokeError> {
        let argv = [
            OsString::from("rev-parse"),
            OsString::from("--verify"),
            OsString::from("--quiet"),
            OsString::from(format!("{id}{}", role.peel())),
        ];
        let resolved = match self.quiet_object_lookup(&argv) {
            Ok(resolved) => resolved,
            Err(error) => {
                // The peel failed with something to say. If the repository
                // names the object's type and it is not this role's, the
                // caller offered the wrong kind of object and gets the
                // refusal; otherwise the Git error stands.
                let Some(found) = self.object_type(id)? else {
                    return Err(error);
                };
                if found == role.object_type() {
                    return Err(error);
                }
                return Err(Refusal::SnapshotInputResolvesElsewhere {
                    role,
                    value: id.as_str().to_owned(),
                    resolved: None,
                    found_type: Some(found),
                }
                .into());
            }
        };
        if resolved.as_deref() == Some(id.as_str()) {
            return Ok(());
        }
        Err(Refusal::SnapshotInputResolvesElsewhere {
            role,
            value: id.as_str().to_owned(),
            resolved,
            found_type: None,
        }
        .into())
    }

    /// The type of the object `id` names, or `None` when the repository will
    /// not say.
    ///
    /// `cat-file -t` on a full id, so no revision syntax is involved: an
    /// absent object exits 128 (measured, git 2.43), which is the `None` here
    /// rather than an error, because the caller of this is already reporting a
    /// failure and this only sharpens it.
    fn object_type(&self, id: &ObjectId) -> Result<Option<String>, UpstrokeError> {
        let argv = [
            OsString::from("cat-file"),
            OsString::from("-t"),
            OsString::from(id.as_str()),
        ];
        let output = self.git(self.base(), &argv)?;
        if !output.status.success() {
            return Ok(None);
        }
        let text = String::from_utf8(output.stdout).map_err(|error| UpstrokeError::Git {
            message: format!("`git cat-file -t` returned non-UTF-8: {error}"),
        })?;
        let text = text.trim();
        Ok((!text.is_empty()).then(|| text.to_owned()))
    }

    /// Whether `object` is an object this repository has.
    ///
    /// Read-only, and the read `T-DISPATCH`'s "source candidate object missing"
    /// refusal is made of: a repair is materialized from a *protected* candidate
    /// commit, and the alternative to asking is letting `git cherry-pick` fail
    /// with a message about a revision rather than about a lost candidate.
    ///
    /// `^{}` is the peel: it makes the question "is there an object here",
    /// following a tag to what it names, rather than "is there a ref by this
    /// spelling".
    ///
    /// # Errors
    ///
    /// A Git error other than "no such object", which is the `false` answer.
    pub fn object_exists(&self, object: &str) -> Result<bool, UpstrokeError> {
        object_exists(&self.base, object)
    }

    // -----------------------------------------------------------------------
    // Byte-safe changed paths
    // -----------------------------------------------------------------------

    /// The paths a worktree's index changed against `base`, byte-safely.
    ///
    /// `topology::paths::PathSet::RepoWide` is "the classification for an
    /// absent, unsafe, unparsable, or **undecodable** answer", and
    /// `GitPath`'s own documentation says "paths that did not decode are never
    /// stored". So the capture reads `-z` bytes, never lines, and one
    /// undecodable path makes the whole answer repo-wide rather than a silently
    /// shorter list.
    ///
    /// # Why `--name-status -M` and not `--name-only`
    ///
    /// `decisions.admission_and_leases.path_policy.actual` is "`git diff-tree
    /// -r -z -M --name-status base tree`; **both rename endpoints**", and
    /// `--name-only` cannot satisfy that sentence. Rename detection is Git's
    /// **default** (`diff.renames` has been true since 2.9), and a detected
    /// rename under `--name-only` prints the destination alone — measured on
    /// git 2.43, where staging `src/auth.rs -> archive/auth.rs` printed
    /// `archive/auth.rs` and nothing else. The old endpoint is the one another
    /// owner may hold a lease on, so dropping it lets two overlapping edits be
    /// admitted at once, which is exactly what `overlap` exists to prevent
    /// (`PR5-CORRECTNESS-005`).
    ///
    /// `-M` is passed explicitly rather than left to configuration, so the
    /// records do not depend on the operator's `diff.renames`, and the status
    /// field is what tells a two-endpoint record from a one-endpoint one.
    /// `--ignore-submodules=none` is passed for the same reason: a gitmodules
    /// file's `ignore = all`, or `diff.ignoreSubmodules`, would otherwise leave
    /// a submodule's change out of the records while the review diff
    /// ([`crate::workspace::REVIEW_DIFF_FLAGS`]) shows it.
    ///
    /// `git diff --cached <base>` rather than the passage's `diff-tree base
    /// tree`: this primitive is asked what a worktree's *index* holds, which is
    /// the tree that has not been written yet. The two produce byte-identical
    /// `-z --name-status` records for the same content — measured — and `-r` is
    /// a `diff-tree` option only, because `git diff` always recurses.
    ///
    /// **Read only while the registration is whole.** With the slot's `index`
    /// deleted, Git reads an empty index, and the base's paths read as
    /// deletions while the additions are lost (executed on Git 2.43.0 and
    /// 2.55.0); the promotion records the answer as the candidate's lease
    /// region, so it is checked as it is returned ([`Self::answered_whole`]).
    ///
    /// # Errors
    ///
    /// The containment refusals or a Git error, which is
    /// [`UpstrokeError::RegistryRefused`] instead while the slot's worktree
    /// registration is not whole; and that refusal for an answer read while it
    /// is not whole.
    pub fn changed_paths(&self, slot: &Slot, base: &str) -> Result<PathSet, UpstrokeError> {
        self.changed_paths_pausing(&mut NoHooks, slot, base)
    }

    /// [`Self::changed_paths`], its revalidation's registry list waiting out its pauses through `hooks`
    /// ([`EffectHooks::registry_pause`]): the form the topology coordinator's
    /// own calls take (`48f2af7a:reviews/2026-10-01-pr11-follow-up-b-record.md`, §9.13).
    ///
    /// # Errors
    ///
    /// As [`Self::changed_paths`].
    pub fn changed_paths_pausing(
        &self,
        hooks: &mut dyn EffectHooks,
        slot: &Slot,
        base: &str,
    ) -> Result<PathSet, UpstrokeError> {
        self.revalidate_pausing(hooks)?;
        let path = self.slot_target(slot)?;
        let output = self
            .git_ok(
                &path,
                &[
                    OsString::from("diff"),
                    OsString::from("--cached"),
                    OsString::from("--name-status"),
                    OsString::from("-M"),
                    OsString::from("--ignore-submodules=none"),
                    OsString::from("-z"),
                    OsString::from(base),
                ],
            )
            .map_err(|error| self.refused_if_pruned(&path, error))?;
        self.answered_whole(
            &path,
            "the promotion's read of the changed paths",
            decode_changed_paths(&output),
        )
    }

    /// The diff of a captured candidate tree against the commit it is judged
    /// against.
    ///
    /// **A read, so it takes no hooks and names no effect site.** It creates no
    /// object, moves no ref and touches no worktree — the same reason
    /// [`Self::changed_paths`] is not a funnel. The frozen `ObjectSite` enum
    /// has no diff variant, and it should not: every variant there documents
    /// "the row that references the created object immediately after the
    /// effect", and a diff creates nothing to reference.
    ///
    /// The flags come from [`crate::workspace::REVIEW_DIFF_FLAGS`], shared with
    /// the schema-3 capture, because both produce the text a reviewer judges
    /// and `classify::diff_failure` reads. Two flag lists would be two
    /// definitions of what a reviewable diff is.
    ///
    /// Run from the task worktree so the object names resolve in the repository
    /// that holds them.
    ///
    /// It reads two trees and no index, so it answers truly whatever the
    /// slot's registration; its Git error is closure 1's error arm's
    /// ([`Self::refused_if_pruned`]).
    ///
    /// # Errors
    ///
    /// The containment refusals, a Git error, or a diff whose bytes are not
    /// UTF-8 — which is not a diff any reviewer can be shown; either Git error
    /// is [`UpstrokeError::RegistryRefused`] instead while the slot's worktree
    /// registration is not whole.
    pub fn candidate_diff(
        &self,
        slot: &Slot,
        parent: &str,
        tree: &str,
    ) -> Result<String, UpstrokeError> {
        self.revalidate()?;
        let path = self.slot_target(slot)?;
        let mut argv: Vec<OsString> = crate::workspace::REVIEW_DIFF_FLAGS
            .iter()
            .map(OsString::from)
            .collect();
        argv.extend([
            OsString::from(parent),
            OsString::from(tree),
            OsString::from("--"),
        ]);
        self.git_ok(&path, &argv)
            .and_then(|output| {
                String::from_utf8(output).map_err(|_| UpstrokeError::Git {
                    message: format!(
                        "the diff of {tree} against {parent} is not valid UTF-8; a reviewer \
                         cannot be shown it and a gate would not agree with what it says"
                    ),
                })
            })
            .map_err(|error| self.refused_if_pruned(&path, error))
    }

    /// A commit's first parent, or `None` when the object is not a commit.
    ///
    /// **A read**, like its neighbours. `rev-parse <sha>^` answers with the
    /// parent and errors for a blob or a tree, so "not a commit" and "a commit
    /// with no parent" both arrive here as `None` — which is the same answer
    /// for the caller's purpose: neither is a candidate on a recorded base.
    ///
    /// # Errors
    ///
    /// The containment refusals, the hooks path's among them, a Git failure
    /// other than "no such object", or non-UTF-8 output.
    pub fn commit_parent(&self, commit: &str) -> Result<Option<String>, UpstrokeError> {
        self.commit_parent_pausing(&mut NoHooks, commit)
    }

    /// [`Self::commit_parent`], its revalidation's registry list waiting out its pauses through `hooks`
    /// ([`EffectHooks::registry_pause`]): the form the topology coordinator's
    /// own calls take (the record's §9.13).
    ///
    /// # Errors
    ///
    /// As [`Self::commit_parent`].
    pub fn commit_parent_pausing(
        &self,
        hooks: &mut dyn EffectHooks,
        commit: &str,
    ) -> Result<Option<String>, UpstrokeError> {
        self.revalidate_pausing(hooks)?;
        let argv = [
            OsString::from("rev-parse"),
            OsString::from("--verify"),
            OsString::from("--quiet"),
            OsString::from(format!("{commit}^{{commit}}^")),
        ];
        self.quiet_object_lookup(&argv)
    }

    /// The tree a commit points at, or `None` if it is not a commit.
    ///
    /// The sibling of [`Self::commit_parent`] and deliberately the same shape:
    /// `rev-parse --verify --quiet` with a peel, so a missing object, a
    /// non-commit and a malformed id all arrive as `None` rather than as three
    /// different errors the caller would have to tell apart. What the caller
    /// does with `None` is refuse, and it refuses the same way for all three.
    ///
    /// Added for candidate adoption: `DESIGN.md` §15 requires resume to adopt
    /// only the exact judged object, and the parent alone does not say what the
    /// commit *contains*.
    ///
    /// # Errors
    ///
    /// The containment refusals, the hooks path's among them, a Git failure
    /// other than "no such object", or non-UTF-8 output.
    pub fn commit_tree_sha(&self, commit: &str) -> Result<Option<String>, UpstrokeError> {
        self.commit_tree_sha_pausing(&mut NoHooks, commit)
    }

    /// [`Self::commit_tree_sha`], its revalidation's registry list waiting out its pauses through `hooks`
    /// ([`EffectHooks::registry_pause`]): the form the topology coordinator's
    /// own calls take (the record's §9.13).
    ///
    /// # Errors
    ///
    /// As [`Self::commit_tree_sha`].
    pub fn commit_tree_sha_pausing(
        &self,
        hooks: &mut dyn EffectHooks,
        commit: &str,
    ) -> Result<Option<String>, UpstrokeError> {
        self.revalidate_pausing(hooks)?;
        let argv = [
            OsString::from("rev-parse"),
            OsString::from("--verify"),
            OsString::from("--quiet"),
            OsString::from(format!("{commit}^{{commit}}^{{tree}}")),
        ];
        self.quiet_object_lookup(&argv)
    }

    /// `rev-parse --verify --quiet <spec>`, as an object lookup: the object's
    /// id, `None` when Git says there is no such object, and every other
    /// failure as the error it is.
    ///
    /// `--verify --quiet` answers a missing or unpeelable object with exit
    /// status 1 and nothing on stderr; that, and only that, is absence. A
    /// containment refusal from the runner (the hooks path exchanged or
    /// holding a hook), a spawn failure, or a Git failure that speaks is
    /// propagated, where `git_ok(..).ok()` used to fold all of them into
    /// `None` and a candidate check read a refusal as "not a commit".
    pub(super) fn quiet_object_lookup(
        &self,
        argv: &[OsString],
    ) -> Result<Option<String>, UpstrokeError> {
        let output = self.git(self.base(), argv)?;
        if !output.status.success() {
            if output.status.code() == Some(1) && output.stderr.is_empty() {
                return Ok(None);
            }
            return Err(UpstrokeError::Git {
                message: format!(
                    "git {} failed in {}: {}",
                    argv.iter()
                        .map(|arg| arg.to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join(" "),
                    self.base().display(),
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
            });
        }
        let text = String::from_utf8(output.stdout).map_err(|error| UpstrokeError::Git {
            message: format!("`git rev-parse` returned non-UTF-8: {error}"),
        })?;
        let text = text.trim();
        Ok((!text.is_empty()).then(|| text.to_owned()))
    }

    /// Every registered worktree of the managed repository.
    ///
    /// A tolerant registry access ([`tolerant_registry_access`], no hold): one
    /// attempt is `git worktree list --porcelain -z` **and** the parse of its
    /// output, so output the parser refuses — Git 2.43 exits 0 over a
    /// registration half written, printing a record the parser rejects — is a
    /// failed attempt like Git's own failure, and is attempted again. Output
    /// the parser accepts is a success, even when an entry in it is still
    /// being written: no consumer reads a foreign record's `HEAD`.
    ///
    /// # Errors
    ///
    /// [`UpstrokeError::RegistryRefused`] when no attempt succeeded by the
    /// access's deadline.
    pub fn worktree_records(&self) -> Result<Vec<WorktreeRecord>, UpstrokeError> {
        self.worktree_records_with(&mut sleep_for)
    }

    pub(super) fn worktree_records_with(
        &self,
        pause_for: &mut dyn FnMut(std::time::Duration) -> Result<(), UpstrokeError>,
    ) -> Result<Vec<WorktreeRecord>, UpstrokeError> {
        tolerant_registry_access(
            &self.common_git_dir,
            RegistryHold::Unheld,
            pause_for,
            &mut || Again::Attempt,
            &mut || self.list_worktree_records(),
        )
    }

    /// One reading of the registry: `git worktree list --porcelain -z` and the
    /// parse of its output. The whole attempt of [`Self::worktree_records`]'s
    /// access, and the first step of [`Self::visit_resolved_records`]'s.
    fn list_worktree_records(&self) -> Result<Vec<WorktreeRecord>, UpstrokeError> {
        let output = self.git_ok(
            &self.base,
            &[
                OsString::from("worktree"),
                OsString::from("list"),
                OsString::from("--porcelain"),
                OsString::from("-z"),
            ],
        )?;
        parse_worktree_records(&output)
    }

    /// Visit the registered worktrees in the list's order, each with its path
    /// resolved ([`canonical_prefix`]), until `visit` answers; `None` when it
    /// answers for none.
    ///
    /// One tolerant registry access ([`tolerant_registry_access`], no hold),
    /// and its attempt is the list, its parse **and the resolution of each
    /// path the visit reaches** (the record's §9.14, R7). A path that cannot
    /// be read fails the attempt, as a list Git could not finish does, and the
    /// access attempts again until its deadline: nothing in the error tells a
    /// read that met another removal's deletion in progress from any other.
    /// On Windows a directory whose deletion is pending — a sibling's checkout
    /// that a removal of this process, or of another, has deleted while a
    /// handle on it is still open — answers `ERROR_ACCESS_DENIED` to the open
    /// that resolving it makes, as a directory its access list denies does.
    /// When the last handle closes the name is gone, and the next attempt
    /// reads it as absent, or lists no record for it once the removal has
    /// taken its registration. A path still unreadable at the deadline refuses
    /// as [`UpstrokeError::RegistryRefused`], which carries the read's own
    /// error, and never as that I/O error.
    ///
    /// A path the resolution read and refused — a link on it whose target is
    /// absent — is not a failure to read: that refusal is the access's answer
    /// at once, as it was before the resolution joined the attempt. Each
    /// attempt visits from the list's start again, so `visit` answers from its
    /// arguments alone.
    ///
    /// # Errors
    ///
    /// The refusal a resolution made, or [`UpstrokeError::RegistryRefused`]
    /// when no attempt completed by the access's deadline.
    pub(super) fn visit_resolved_records<T>(
        &self,
        pause_for: &mut dyn FnMut(std::time::Duration) -> Result<(), UpstrokeError>,
        visit: &dyn Fn(WorktreeRecord, &Path) -> Option<T>,
    ) -> Result<Option<T>, UpstrokeError> {
        tolerant_registry_access(
            &self.common_git_dir,
            RegistryHold::Unheld,
            pause_for,
            &mut || Again::Attempt,
            &mut || {
                for record in self.list_worktree_records()? {
                    let resolved = match canonical_prefix(record.path()) {
                        Ok(resolved) => resolved,
                        Err(unread @ UpstrokeError::Io { .. }) => return Err(unread),
                        Err(refused) => return Ok(Err(refused)),
                    };
                    if let Some(answer) = visit(record, &resolved) {
                        return Ok(Ok(Some(answer)));
                    }
                }
                Ok(Ok(None))
            },
        )?
    }

    pub(super) fn worktree_record(
        &self,
        path: &Path,
        pause_for: &mut dyn FnMut(std::time::Duration) -> Result<(), UpstrokeError>,
    ) -> Result<Option<WorktreeRecord>, UpstrokeError> {
        let wanted = canonical_prefix(path)?;
        self.visit_resolved_records(pause_for, &|record, resolved| {
            (resolved == wanted.as_path()).then_some(record)
        })
    }
}

/// Every object `git fsck --unreachable` reports, and nothing else.
///
/// **A failed `fsck` is an error, never an empty listing**
/// (`PR128-RESIDUE-UNREACHABLE-OBJECTS-IGNORES-THE-EXIT-STATUS`; the decision
/// appendix's FUC-D5-SPLITREAD). `fsck` reads every worktree's index and
/// `HEAD`, so it fails on a registration a killed add left torn, and on a
/// split index whose shared base a late writer expired between its two reads;
/// a listing taken from such a run's standard output is whatever it printed
/// before it stopped. So a non-zero exit returns the command and its standard
/// error, and the callers pass it on: a failed observation refuses rather
/// than certifying "no residue" or "published".
///
/// # Errors
///
/// A Git error: `git` could not be run, or `fsck` exited non-zero.
pub fn unreachable_objects(worktree: &Path) -> Result<Vec<String>, UpstrokeError> {
    let args = [
        "fsck",
        "--unreachable",
        "--no-progress",
        "--no-dangling",
        "--connectivity-only",
    ];
    let output = read_only_git(ReadAt::Base, worktree, &args)?;
    if !output.status.success() {
        return Err(UpstrokeError::Git {
            message: format!(
                "git {} failed in {} ({}): {}",
                args.join(" "),
                worktree.display(),
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        });
    }
    let listing = String::from_utf8_lossy(&output.stdout);
    Ok(listing
        .lines()
        .filter_map(|line| line.strip_prefix("unreachable "))
        .filter_map(|rest| rest.split_whitespace().nth(1))
        .map(std::borrow::ToOwned::to_owned)
        .collect())
}

/// Whether Git's own temporary object files are present.
///
/// `resource_accounting[R27]` accounts for them and says "Git prunes temporary
/// object files itself", so **the set this answers for is the set Git prunes**,
/// and `git prune` is what says which that is. Measured on git 2.43.0 by
/// planting one candidate name in each plausible place and reading
/// `git prune -n` (`~/tactus-artifacts/tmpobj-evidence/03-git-prune-own-set.log`
/// and `21-r5-git-prune-producers-outside-the-sample.log`):
///
/// | planted | `git prune` calls it |
/// |---|---|
/// | `objects/tmp_obj_root`, `objects/tmp_other_root` | a stale temporary file |
/// | `objects/tmp_objdir-incoming-AbCdEf/`, a directory | a stale temporary **directory** |
/// | `objects/pack/tmp_pack_p`, `objects/pack/tmp_idx_p`, `objects/pack/tmp_rev_p` | a stale temporary file |
/// | `objects/00/tmp_obj_first`, `objects/ab/tmp_obj_fanout`, `objects/ff/tmp_obj_last` | a stale temporary file |
/// | `objects/ab/tmp_other_fanout` | a bad sha1 file, left as garbage |
/// | `objects/info/tmp_info` | nothing; left alone |
/// | `objects/.tmp-1-pack-x.pack`, `objects/pack/.tmp-1-pack-y.pack` | nothing; not named |
///
/// So this answers `true` for a `tmp_` name in the object root or in `pack`,
/// and for a `tmp_obj_` name in a fan-out directory. A `tmp_` name in a
/// fan-out that is not `tmp_obj_` is Git's *garbage*, not its temporary file,
/// and is deliberately not one of these; nor is `repack`'s
/// `.tmp-<pid>-pack-*`, which `prune -n` did not name and R27's sentence does
/// not cover. The root arm reads names, not entry types, so it also matches a
/// directory such as `receive-pack`'s quarantine, `tmp_objdir-incoming-*`,
/// planted here by `mkdir` and named by `prune -n` a stale temporary
/// directory; upstroke runs no `push`, `fetch`, `clone` or `receive-pack`
/// (`PR258-ROOT-ARM-MATCHES-QUARANTINE-DIRECTORY`).
///
/// **Git was traced writing in three places, which is why there are three arms.**
/// Measured with `strace -f -e trace=openat,link,rename` on git 2.43.0
/// (`02-strace-where-git-writes.log`,
/// `20-r5-strace-git-writes-in-three-places.log`):
///
/// - the common loose write goes to the **fan-out** the object's final name
///   will live in: `hash-object -w` opens `objects/20/tmp_obj_XybLdf` and
///   links it to `objects/20/f5eb9d…`, and `write-tree` opens
///   `objects/65/tmp_obj_2Kql8B`. Neither wrote at the root in those
///   traces;
/// - a **streamed** loose write — an object above `core.bigFileThreshold`,
///   whose oid, and so whose fan-out, is unknown until the stream ends —
///   goes to the **object root**: `unpack-objects` with the threshold at 512
///   opened `objects/tmp_obj_KSwW4k` and linked it to `objects/88/fb3fef…`.
///   `unpack-objects` is the producer traced to the root; `index-pack --stdin`
///   fed the same 200 000-byte object at the same threshold opened only
///   `pack/tmp_pack_*`, `pack/tmp_idx_*` and `pack/tmp_rev_*`
///   (`33-r6-strace-index-pack-vs-unpack-objects.log`), so exceeding the
///   threshold does not by itself send a producer to the root, and fetch and
///   clone were not traced. The store is the one the engine shares with the
///   user's own git;
/// - bulk checkin above the threshold goes to **`pack`**: `hash-object -w`
///   and `git add` of a 100 000-byte file at the same threshold opened
///   `objects/pack/tmp_pack_2bgAj0` and `objects/pack/tmp_idx_HebZJG` and
///   renamed them to `pack-156f22…`.
///
/// Scanning the root and `pack` alone therefore never saw the file the
/// common write leaves: a real `SIGKILL` requested at half of a separately
/// measured 3.878 s loose-object write left `objects/b7/tmp_obj_ybqfZf`,
/// `git prune -n` named it a stale temporary file, and this function answered
/// `false` — so no element was observed, the interrupted materialization
/// classified
/// [`ObjectResidue::None`](crate::topology::effects::ObjectResidue::None)
/// rather than `Internal`, and no tabled recovery was owed for it
/// (`G4-TEMP-OBJECT-FANOUT-UNSCANNED`; `01-real-kill-frozen.log`).
///
/// Fan-out discovery probes Git's 256 canonical names, `00` through `ff`,
/// with `fs::metadata` — bounded at 256 lookups whatever the object root
/// holds — and reads only a name that resolves to a directory, one `read_dir`
/// each, stopping at the first match ([`fan_out_directories`]). The walk is
/// made on the residue classifier's path, beside the
/// `git fsck --connectivity-only` that [`unreachable_objects`] runs for the
/// same classification; it is not on `Worktree.Verify`'s path, which reads
/// neither. The store it reads is the repository's, which a linked worktree
/// shares with every other worktree of the repository, so a sibling task's
/// healthy in-flight write is a temporary object file here for as long as it
/// lasts — as an unreachable object anywhere in the shared store already is
/// for [`unreachable_objects`] (`PR258-SHARED-STORE-PREDICATE-READS-SIBLINGS`).
///
/// # Errors
///
/// A Git error resolving the object directory, or an I/O error naming the
/// path that could not be inspected: only an actual not-found is absence
/// (§7). A fan-out this process cannot read is `PermissionDenied`; a fan-out
/// symlink that loops is `FilesystemLoop`, and one that leads through a
/// regular file is `NotADirectory`. On Windows a directory another process
/// is deleting is delete-pending and answers `ERROR_ACCESS_DENIED` —
/// `PermissionDenied`, not `NotFound` — until that process's handle closes,
/// the shape [`super::remove_tree_once_handles_close`] and `runner::container`'s
/// `RACING_ACCESS_ATTEMPTS` measured; a fan-out that a concurrent `git gc` is
/// removing is therefore an inspection error there rather than the skip it
/// is on Unix.
pub fn temporary_object_files(worktree: &Path) -> Result<bool, UpstrokeError> {
    let object_dir = object_directory(worktree)?;
    if directory_holds_name_prefixed(&object_dir, "tmp_")?
        || directory_holds_name_prefixed(&object_dir.join("pack"), "tmp_")?
    {
        return Ok(true);
    }
    for fan_out in fan_out_directories(&object_dir) {
        if directory_holds_name_prefixed(&fan_out?, "tmp_obj_")? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `directory` holds an entry whose name starts with `prefix`.
///
/// A directory that is not there holds nothing: `NotFound` answers `false`,
/// for a fan-out directory and for `pack` alike, because absence is not an
/// inspection failure — not because a store without packs lacks a `pack`
/// (`git init` on git 2.43.0 creates `pack` and `info` empty,
/// `32-r6-git-init-directories.log`). Other failures — opening the
/// directory, or listing it part-way through — are the caller's to see.
fn directory_holds_name_prefixed(directory: &Path, prefix: &str) -> Result<bool, UpstrokeError> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(source) => {
            return Err(UpstrokeError::Io {
                path: directory.to_path_buf(),
                source,
            });
        }
    };
    holds_name_prefixed(
        entries.map(|entry| entry.map(|entry| entry.file_name())),
        prefix,
    )
    .map_err(|source| UpstrokeError::Io {
        path: directory.to_path_buf(),
        source,
    })
}

/// Whether one of `names` starts with `prefix`, stopping at the first that
/// does.
///
/// The names are what [`fs::read_dir`] yields, and a listing can fail
/// part-way through as well as at the open. That failure is an answer nobody
/// has, not the end of the listing, so it is returned rather than read as
/// "no more names" (§7). It is kept apart from the open so that the
/// part-way failure has a witness: no filesystem the suite runs on fails a
/// `readdir` to order, so the test constructs the listing.
pub(super) fn holds_name_prefixed(
    names: impl Iterator<Item = std::io::Result<std::ffi::OsString>>,
    prefix: &str,
) -> std::io::Result<bool> {
    for name in names {
        if name?.to_string_lossy().starts_with(prefix) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Git's canonical `00` through `ff` fan-out paths that resolve to a
/// directory, each yielded as it is probed.
///
/// Git opens these lower-case paths regardless of their stored spelling. On
/// a case-insensitive filesystem `ab` can resolve to a directory stored as
/// `AB`; filtering `read_dir` names would miss a temporary object Git writes
/// there. On a case-sensitive filesystem a distinct `AB` is not traversed.
/// The lookup is bounded at 256 metadata calls, independent of store size,
/// and it is lazy: the caller reads each directory before the next name is
/// probed, so an inspection failure at a later name cannot discard the
/// answer an earlier fan-out has already given — collected up front, a
/// symlink loop at `objects/ff` turned a store whose `objects/00` held
/// residue from `Ok(true)` into an error
/// (`PR258-EAGER-FANOUT-PROBE-DISCARDS-A-KNOWN-TRUE`).
///
/// **Directory targets are followed, because Git follows them.** The type is
/// read with [`fs::metadata`], which resolves symbolic links, and not with
/// `DirEntry::file_type`, which reports the link itself: a store whose
/// `objects/93` is a symlink to a directory is one Git writes
/// `objects/93/tmp_obj_*` into and prunes from, and reading the link's own
/// type answered "not a directory" and walked past it. That was this scan's
/// original defect surviving its own repair, found by the class review of
/// #258 with a real `SIGKILL` inside a `hash-object -w` — `git prune -n`
/// named the file and this function still answered `false`.
///
/// A name that is gone by the time it is asked about is skipped: on Unix
/// that is what a store Git is pruning concurrently looks like, and a name
/// that is gone holds no temporary object file. (On Windows a name being
/// deleted is delete-pending and answers `PermissionDenied` until the
/// deleter's handle closes; [`temporary_object_files`] says so.) A name that
/// resolves to something other than a directory is not a fan-out and is not
/// read. Every other inspection failure — a name this process may not
/// resolve, a symlink loop, a link through a regular file — is the caller's
/// to see (§7) rather than a silent `false`.
fn fan_out_directories(object_dir: &Path) -> impl Iterator<Item = Result<PathBuf, UpstrokeError>> {
    (0_u8..=255).filter_map(move |prefix| {
        let candidate = object_dir.join(format!("{prefix:02x}"));
        match fs::metadata(&candidate) {
            Ok(metadata) if metadata.is_dir() => Some(Ok(candidate)),
            Ok(_) => None,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(source) => Some(Err(UpstrokeError::Io {
                path: candidate,
                source,
            })),
        }
    })
}

/// The repository's object directory.
///
/// # Errors
///
/// A Git error.
pub fn object_directory(worktree: &Path) -> Result<PathBuf, UpstrokeError> {
    let output = read_only_git_ok(
        ReadAt::Base,
        worktree,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "objects",
        ],
    )?;
    let text = String::from_utf8(output).map_err(|error| UpstrokeError::Git {
        message: format!("`git rev-parse --git-path objects` returned non-UTF-8: {error}"),
    })?;
    Ok(PathBuf::from(text.trim()))
}

pub(super) fn object_exists(worktree: &Path, object: &str) -> Result<bool, UpstrokeError> {
    let output = read_only_git(
        ReadAt::Base,
        worktree,
        &["cat-file", "-e", &format!("{object}^{{}}")],
    )?;
    Ok(output.status.success())
}

pub(super) fn head_commit(
    checkout: &Path,
    worktree: &Path,
) -> Result<Option<String>, UpstrokeError> {
    let output = read_only_git(
        ReadAt::WorkTree { checkout },
        worktree,
        &["rev-parse", "--verify", "--quiet", "HEAD"],
    )?;
    if !output.status.success() {
        return Ok(None);
    }
    Ok(Some(
        String::from_utf8_lossy(&output.stdout).trim().to_owned(),
    ))
}

/// Whether anything in the working tree is not yet in the index. Of a
/// repository the index records, only its commit counts.
pub(super) fn worktree_has_unstaged_changes(
    checkout: &Path,
    worktree: &Path,
) -> Result<bool, UpstrokeError> {
    // `--no-renames` is load-bearing, not tidiness: `status --porcelain -z`
    // detects renames by default and then emits `R  <new>\0<old>\0`, so the
    // *old path* arrives as a bare field whose second byte is a path character
    // and would be read as an unstaged status.
    // Without `--ignore-submodules=dirty` Git starts a child inside every
    // repository the index records, and that child obeys the repository's own
    // configuration, which can name a program (measured on Git 2.43.0, 2.50.1,
    // 2.54.0 and 2.55.0). With it Git starts nothing there and only looks up
    // the repository's commit, for which it still reads that repository's
    // `HEAD`, a ref and its `config`. That is all the answer needs: `git add
    // -A` can stage a commit made there, but no file's content. `all` reads the
    // same files and would hide that commit.
    let output = read_only_git_ok(
        ReadAt::WorkTree { checkout },
        worktree,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--no-renames",
            "--untracked-files=all",
            "--ignore-submodules=dirty",
        ],
    )?;
    for entry in output.split(|byte| *byte == 0) {
        // The empty field after the last NUL has no status.
        if entry.get(1).is_some_and(|status| *status != b' ') {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the index has anything staged against HEAD.
pub(super) fn index_differs_from_head(
    checkout: &Path,
    worktree: &Path,
) -> Result<bool, UpstrokeError> {
    let output = read_only_git(
        ReadAt::WorkTree { checkout },
        worktree,
        &INDEX_AGAINST_HEAD_ARGV,
    )?;
    Ok(!output.status.success())
}

/// The repository's canonical common git dir.
///
/// Git's answer is read as the bytes it is, through the decoder the
/// registration store's reader uses (`parsers::decode_path`): on Unix every
/// byte string is a path, and a repository whose path holds a byte no UTF-8
/// spells is a valid repository — read as text here until PR10's round 4,
/// an absent add target in such a repository errored where the merge base
/// classified it (the round-4 regression lens, P2-2; §8).
pub(super) fn common_git_dir(at: ReadAt<'_>, inside: &Path) -> Result<PathBuf, UpstrokeError> {
    let output = read_only_git_ok(
        at,
        inside,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    let path = decode_path(output.trim_ascii()).map_err(|error| UpstrokeError::Git {
        message: format!(
            "`git rev-parse --git-common-dir` returned a path that is not UTF-8 from byte {}, \
             which this platform cannot represent exactly",
            error.valid_up_to()
        ),
    })?;
    fs::canonicalize(&path)
        .map(strip_verbatim)
        .map_err(|source| UpstrokeError::Io { path, source })
}
