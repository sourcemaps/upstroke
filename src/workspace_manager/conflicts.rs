//! Read-only proposal-state, conflict, and resolution-manifest inspection.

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

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::path::Path;

use crate::error::UpstrokeError;

use super::{
    EffectHooks, ManifestName, NoHooks, ProposalState, RESOLUTION_MANIFEST, ResolutionManifest,
    Slot, WorkspaceManager, decode_changed_paths, name_spelling, parsers,
};

impl WorkspaceManager {
    /// What a failed `Object.ProposalCherryPick` left in its staging worktree,
    /// read after the fact.
    ///
    /// A read, like [`Self::changed_paths`]: it takes no hooks and names no
    /// effect site, because it creates no object, moves no ref and touches no
    /// index. Git reports an already-present change and a textual conflict
    /// the same way — a non-zero exit with `CHERRY_PICK_HEAD` left behind —
    /// and the two are opposite dispositions (`DESIGN.md` §26.3), so the
    /// worktree is inspected rather than the message parsed:
    ///
    /// * unmerged index entries (`git diff-files --name-status
    ///   --diff-filter=U`, NUL-delimited and decoded byte-safely) are a
    ///   conflict, and their paths are what the repair lineage takes a lease
    ///   on;
    ///
    /// **`diff-files` rather than the porcelain `git diff`, so that the
    /// paragraph above is true.** Porcelain `git diff` against the working
    /// tree silently runs `update-index --refresh` first — `diff.autoRefreshIndex`,
    /// which defaults to true — and that refresh *writes*: measured on git
    /// 2.43, `open(index.lock, O_RDWR|O_CREAT|O_EXCL)` then
    /// `rename(index.lock, index)`, changing the 209-byte index's hash after
    /// nothing but an unchanged file's timestamp moved. A function that claims
    /// to touch no index and takes no hooks was therefore writing one outside
    /// the effect funnel, which is the observation
    /// `decisions.effect_site_inventory.{mechanism,identity,claim_scope}`
    /// exists to make impossible. The read is made genuinely read-only rather
    /// than routed through the funnel because there is no site to route it to:
    /// the frozen `EffectSiteId` names no classification read, and adding one
    /// is a change under the `src/topology/**` freeze for a function that
    /// creates nothing to account for. `diff.autoRefreshIndex`'s own
    /// documentation is what makes `diff-files` the answer rather than a
    /// configuration override — it "affects only `git diff` Porcelain, not
    /// lower level `diff` commands such as `git diff-files`" — and the two
    /// produce byte-identical `--name-status --diff-filter=U -z` records for
    /// the same unmerged entries, measured. The `--cached` diff below compares
    /// the index with `HEAD` and never consults the working tree, so no
    /// refresh applies to it; the regression test hashes the index across the
    /// whole call and so covers both.
    /// * no unmerged entry, `HEAD` still at `head`, this checkout's own
    ///   `CHERRY_PICK_HEAD` at exactly `picked` and the index equal to `HEAD` is
    ///   the empty pick — measured on git 2.43, "The previous cherry-pick is now
    ///   empty", exit 1. `picked` is the full object ID that
    ///   [`Self::proposal_cherry_pick`] was given. Git resolves a branch, a tag
    ///   or another ref called `CHERRY_PICK_HEAD` by that name too, also when no
    ///   pick is in progress. So what `rev-parse --verify` prints is compared,
    ///   unpeeled, and then the full name Git gives for it
    ///   (`--symbolic-full-name`). `core.warnAmbiguousRefs` is off for that
    ///   question: with it on, Git prints no name while such a ref stands beside
    ///   the checkout's own. Any other object, and any name but
    ///   `CHERRY_PICK_HEAD` itself, is not the empty pick. A command that writes
    ///   that state file itself into the staging checkout's own Git folder is
    ///   not told apart;
    /// * anything else is reported as [`ProposalState::Unclassified`] with
    ///   what was seen, so the caller can surface the pick's own error;
    /// * an answer read while the staging checkout's worktree registration is
    ///   not whole is [`UpstrokeError::RegistryRefused`], not an answer: Git
    ///   reads a deleted `index` as an empty one without failing, so a
    ///   modify/delete conflict on an integration head whose tree is empty reads
    ///   as the empty pick, and a conflict on any other head as unclassified
    ///   (executed on Git 2.43.0 and 2.55.0). Closure 1's check
    ///   ([`super::registration_whole`]) follows the last of the reads, whichever it
    ///   is, and the refusal leaves the integration through its `?`.
    ///
    /// # Errors
    ///
    /// The containment refusals or a Git error from the inspections, which is
    /// [`UpstrokeError::RegistryRefused`] instead while the staging checkout's
    /// worktree registration is not whole; and that refusal for an answer read
    /// while it is not whole.
    pub fn proposal_state(
        &self,
        slot: &Slot,
        head: &str,
        picked: &str,
    ) -> Result<ProposalState, UpstrokeError> {
        self.proposal_state_pausing(&mut NoHooks, slot, head, picked)
    }

    /// [`Self::proposal_state`], its revalidation's registry list waiting out its pauses through `hooks`
    /// ([`EffectHooks::registry_pause`]): the form the topology coordinator's
    /// own calls take (`48f2af7a:reviews/2026-10-01-pr11-follow-up-b-record.md`, §9.13).
    ///
    /// # Errors
    ///
    /// As [`Self::proposal_state`].
    pub fn proposal_state_pausing(
        &self,
        hooks: &mut dyn EffectHooks,
        slot: &Slot,
        head: &str,
        picked: &str,
    ) -> Result<ProposalState, UpstrokeError> {
        self.revalidate_pausing(hooks)?;
        let path = self.slot_target(slot)?;
        let state = self
            .read_proposal_state(&path, head, picked)
            .map_err(|error| self.refused_if_pruned(&path, error))?;
        self.answered_whole(
            &path,
            "the classification of a failed proposal cherry-pick",
            state,
        )
    }

    /// [`Self::proposal_state`]'s reads, in their order: unmerged entries,
    /// `HEAD`, `CHERRY_PICK_HEAD` against `picked`, its full name, the index
    /// against `HEAD`. Closure 1's check follows them
    /// ([`Self::proposal_state_pausing`]), because a deleted index reads as an
    /// empty one and a conflict then reads as an empty pick.
    fn read_proposal_state(
        &self,
        path: &Path,
        head: &str,
        picked: &str,
    ) -> Result<ProposalState, UpstrokeError> {
        let unmerged = self.git_ok(
            path,
            &[
                OsString::from("diff-files"),
                OsString::from("--name-status"),
                OsString::from("--diff-filter=U"),
                OsString::from("-z"),
            ],
        )?;
        let paths = decode_changed_paths(&unmerged);
        let conflicted = paths.prefixes().is_none_or(|prefixes| !prefixes.is_empty());
        if conflicted {
            return Ok(ProposalState::Conflict { paths });
        }
        let at = self.git_line(path, &["rev-parse", "HEAD"])?;
        if at != head {
            return Ok(ProposalState::Unclassified {
                detail: format!("no unmerged entry, and HEAD is {at} where the head was {head}"),
            });
        }
        let picking = self.git(
            path,
            &[
                OsString::from("rev-parse"),
                OsString::from("--verify"),
                OsString::from("--quiet"),
                OsString::from("CHERRY_PICK_HEAD"),
            ],
        )?;
        if !picking.status.success() {
            return Ok(ProposalState::Unclassified {
                detail: "no unmerged entry and no CHERRY_PICK_HEAD".to_owned(),
            });
        }
        let picking = String::from_utf8_lossy(&picking.stdout);
        let picking = picking.trim();
        if !picking.eq_ignore_ascii_case(picked) {
            return Ok(ProposalState::Unclassified {
                detail: format!(
                    "no unmerged entry, and CHERRY_PICK_HEAD is {picking} where the picked commit \
                     was {picked}"
                ),
            });
        }
        let named = self.git(
            path,
            &[
                OsString::from("-c"),
                OsString::from("core.warnAmbiguousRefs=false"),
                OsString::from("rev-parse"),
                OsString::from("--verify"),
                OsString::from("--quiet"),
                OsString::from("--symbolic-full-name"),
                OsString::from("CHERRY_PICK_HEAD"),
            ],
        )?;
        let name = String::from_utf8_lossy(&named.stdout);
        let name = name.trim();
        if !named.status.success() || name != "CHERRY_PICK_HEAD" {
            return Ok(ProposalState::Unclassified {
                detail: format!(
                    "no unmerged entry, and Git's full name for CHERRY_PICK_HEAD is `{name}`"
                ),
            });
        }
        let index_clean = self
            .git(
                path,
                &[
                    OsString::from("diff"),
                    OsString::from("--cached"),
                    OsString::from("--quiet"),
                ],
            )?
            .status
            .success();
        if !index_clean {
            return Ok(ProposalState::Unclassified {
                detail: "no unmerged entry, CHERRY_PICK_HEAD present, and the index differs \
                         from HEAD"
                    .to_owned(),
            });
        }
        Ok(ProposalState::Empty)
    }

    /// Whether the worktree's index differs from its `HEAD`.
    ///
    /// `git diff --cached --quiet` implies `--exit-code`: 0 is "no difference",
    /// 1 is "there is one", and anything else is a failure to answer, which is
    /// reported rather than read as either. The `--cached` form compares the
    /// index with `HEAD` and never consults the working tree, so no refresh
    /// applies to it ([`Self::proposal_state`] records the measurement).
    pub(super) fn staged_against_head(&self, cwd: &Path) -> Result<bool, UpstrokeError> {
        let argv = [
            OsString::from("diff"),
            OsString::from("--cached"),
            OsString::from("--quiet"),
        ];
        let output = self.git(cwd, &argv)?;
        match output.status.code() {
            Some(0) => Ok(false),
            Some(1) => Ok(true),
            code => Err(UpstrokeError::Git {
                message: format!(
                    "git diff --cached --quiet in {} answered {code:?} rather than 0 or 1: {}",
                    cwd.display(),
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
            }),
        }
    }

    /// The index's unmerged entries as `--name-status --diff-filter=U -z`
    /// records: the read [`Self::proposal_state`] makes, shared so that the two
    /// conflict readers cannot disagree about what an unmerged entry is.
    ///
    /// `diff-files` rather than the porcelain `git diff`, for the reason
    /// [`Self::proposal_state`] records: porcelain `diff` refreshes the index
    /// and that refresh writes.
    pub(super) fn unmerged_records(&self, cwd: &Path) -> Result<Vec<u8>, UpstrokeError> {
        self.git_ok(
            cwd,
            &[
                OsString::from("diff-files"),
                OsString::from("--name-status"),
                OsString::from("--diff-filter=U"),
                OsString::from("-z"),
            ],
        )
    }

    /// The conflicted paths of a repair worktree the worker left unresolved:
    /// every path the index still holds unmerged.
    ///
    /// **A read, so it takes no hooks and names no effect site**, like
    /// [`Self::changed_paths`]: it stages nothing, writes no index and creates
    /// no object.
    ///
    /// `repairs.dispatch`: "unresolved index entries fail capture before gates";
    /// DESIGN §26.4: the engine "reads the index's unmerged entries as the
    /// sole record of what is still conflicted — no file is scanned for
    /// markers". The rule is read where it is stated, in the index: an entry
    /// is conflicted while its stage entries remain, whatever the working-tree
    /// file looks like, and it stops being one when the engine stages the
    /// resolution the worker declared for it ([`RESOLUTION_MANIFEST`],
    /// [`Self::candidate_stage`]). This deliberately does **not** read the
    /// file for conflict markers: PR #249's conformance review materialized a
    /// conflict under a legitimate `conflict-marker-size=8` attribute, and
    /// another under `-merge`, which leaves the current side in place with no
    /// marker at all; a marker scan read both as resolved, the capture staged
    /// them, and unresolved work reached the gates. The index has no formats.
    ///
    /// A path that does not decode is reported as one unresolved entry naming
    /// the reason, because it cannot be inspected and a capture must not pass
    /// on a list it could not read.
    ///
    /// **Read only while the registration is whole.** With the slot's `index`
    /// deleted, Git reads an empty index and answers no unmerged entry, hiding
    /// an unresolved conflict (executed on Git 2.43.0 and 2.55.0), so the answer
    /// is checked as it is returned ([`Self::answered_whole`]).
    ///
    /// # Errors
    ///
    /// The containment refusals or a Git error from the unmerged read, which is
    /// [`UpstrokeError::RegistryRefused`] instead while the slot's worktree
    /// registration is not whole; and that refusal for an answer read while it
    /// is not whole.
    pub fn unresolved_conflicts(&self, slot: &Slot) -> Result<Vec<String>, UpstrokeError> {
        self.revalidate()?;
        let path = self.slot_target(slot)?;
        let records = self
            .unmerged_records(&path)
            .map_err(|error| self.refused_if_pruned(&path, error))?;
        let answer = match parsers::changed_path_records(&records) {
            Ok(paths) => paths
                .into_iter()
                .map(|entry| entry.as_str().to_owned())
                .collect(),
            Err(error) => vec![format!(
                "(an unmerged entry this process cannot inspect: {error})"
            )],
        };
        self.answered_whole(&path, "the capture's read of unresolved conflicts", answer)
    }

    /// The worker's resolution manifest, read from the root of the slot's
    /// worktree ([`RESOLUTION_MANIFEST`]).
    ///
    /// **A read, so it takes no hooks and names no effect site**, like
    /// [`Self::unresolved_conflicts`]. An absent name is
    /// [`ResolutionManifest::Absent`]; a file that is not UTF-8 is
    /// [`ResolutionManifest::Malformed`], the worker's failure rather than
    /// this process's; any other failure to read it is the I/O error it is.
    ///
    /// **A name the repository has taken is refused, not read.** The capture
    /// calls this only when the index holds a conflicted entry for the
    /// manifest to govern, and then the manifest must be the worker's:
    /// [`Self::manifest_name`] reading [`ManifestName::Tracked`] — the
    /// repository tracks a file of this name, as spelt or in another case — or
    /// [`ManifestName::Other`] — a directory or a link holds it — is a refusal
    /// naming what holds the name,
    /// before anything is staged, because the repository's own bytes are not
    /// declarations and a conflict repair cannot be declared in a repository
    /// that has taken the name (`RESOLUTION_MANIFEST`'s boundary; PR #249's
    /// third-round record review materialized a source candidate that tracked
    /// the name and found the file in the captured tree).
    ///
    /// # Errors
    ///
    /// The containment refusals, the taken-name refusal, a Git error from the
    /// index read, which is [`UpstrokeError::RegistryRefused`] instead while the
    /// slot's worktree registration is not whole ([`Self::refused_if_pruned`]),
    /// the manifest name's own refusal of an answer read while it is not whole
    /// ([`Self::manifest_name`]), or an I/O error other than the file's absence.
    pub fn resolution_manifest(&self, slot: &Slot) -> Result<ResolutionManifest, UpstrokeError> {
        self.revalidate()?;
        let worktree = self.slot_target(slot)?;
        self.read_resolution_manifest(&worktree)
            .map_err(|error| self.refused_if_pruned(&worktree, error))
    }

    /// [`Self::resolution_manifest`]'s reads in the worktree at `worktree`.
    fn read_resolution_manifest(
        &self,
        worktree: &Path,
    ) -> Result<ResolutionManifest, UpstrokeError> {
        let spelling = match self.manifest_name(worktree)? {
            ManifestName::Absent => return Ok(ResolutionManifest::Absent),
            ManifestName::Manifest { spelling, .. } => spelling,
            ManifestName::Tracked { spelling } if spelling == RESOLUTION_MANIFEST => {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "the repository tracks `{RESOLUTION_MANIFEST}` at the root of {}, the \
                         name the resolution manifest reserves, so the worker's declarations \
                         cannot be read from it: a conflict repair cannot be declared in this \
                         repository while a tracked file holds that name",
                        worktree.display()
                    ),
                });
            }
            ManifestName::Tracked { spelling } => {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "the repository tracks `{spelling}` at the root of {}, which differs \
                         from `{RESOLUTION_MANIFEST}`, the name the resolution manifest \
                         reserves, by case alone; on a checkout that folds case the worker's \
                         manifest is that file, so the worker's declarations cannot be read \
                         from the name: a conflict repair cannot be declared in this \
                         repository while a tracked file holds that name in any case",
                        worktree.display()
                    ),
                });
            }
            ManifestName::Other { what } => {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "`{RESOLUTION_MANIFEST}` at the root of {} is {what}, not the worker's \
                         resolution manifest, so the worker's declarations cannot be read: a \
                         conflict repair cannot be declared in this repository while {what} \
                         holds that name",
                        worktree.display()
                    ),
                });
            }
        };
        let path = worktree.join(spelling);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(ResolutionManifest::Absent);
            }
            Err(source) => return Err(UpstrokeError::Io { path, source }),
        };
        Ok(match String::from_utf8(bytes) {
            Ok(text) => ResolutionManifest::parse(&text),
            Err(_) => ResolutionManifest::Malformed {
                detail: format!("`{RESOLUTION_MANIFEST}` is not UTF-8"),
            },
        })
    }

    /// The conflicted paths of a repair worktree a previous capture of the
    /// same generation already resolved: every path the index records as
    /// resolved from unmerged stages and still holds.
    ///
    /// **A read, so it takes no hooks and names no effect site**, like
    /// [`Self::unresolved_conflicts`], and its companion: together they are
    /// the set of paths the worker's manifest governs. A same-generation
    /// retry re-enters the worktree the previous attempt left, index
    /// included, and that attempt's capture staged the resolutions it
    /// declared, so nothing is unmerged any more — yet the retry may need to
    /// revise one, and `deleted <path>` exists for a worker whose file tools
    /// cannot delete. PR #249's third-round regression review declared
    /// `resolved c.txt`, retained the generation on a gate failure, declared
    /// `deleted c.txt` and captured: nothing was unmerged, the manifest went
    /// unread and `c.txt` survived. What records that `c.txt` was conflicted
    /// is Git's own index: staging a resolution over unmerged stages writes
    /// the resolve-undo extension (`REUC`; `git ls-files --resolve-undo`),
    /// the record `git checkout -m <path>` recreates a conflict from. It is
    /// written by both `git add` and `git rm` over unmerged stages, survives
    /// `add -A` and `write-tree`, and is cleared by the `read-tree --reset`
    /// every fresh materialization runs first, so it holds exactly the
    /// entries a capture of this generation resolved (measured on git 2.43;
    /// the extension has been written since git 1.7.0).
    ///
    /// **And still holds**: a path resolved by deletion has no index entry to
    /// re-stage or remove, so a declaration naming it again would make `git
    /// add` or `git rm` fail on a pathspec that matches nothing. Such a path
    /// governs nothing: the deletion stands, a re-declared deletion does
    /// nothing, and a file the worker recreates there is an ordinary addition
    /// the `add -A` stages — after which the index holds the path again
    /// beside the resolve-undo record that still names it, and the path is
    /// governed once more, by whatever the *next* manifest says. No earlier
    /// manifest is there to be reread by then: the capture that acted on one
    /// removed it, and a capture that found nothing for one to govern removed
    /// it unread ([`Self::candidate_stage`]), which is what keeps a settled
    /// deletion from being applied to the recreated file — PR #249's
    /// fourth-round regression and manifest-contract reviews found the
    /// acted-on declaration reread, and its fifth-round adequacy and
    /// manifest-contract reviews the unread one, re-declared while the path
    /// had no entry and read two attempts later once it had one again.
    ///
    /// The paths still held are read from the whole index (`ls-files --stage
    /// -z`, unfiltered) and intersected here, rather than passed to Git as
    /// arguments: the recorded paths are unbounded in number and length, and
    /// PR #249's fourth-round regression review ran the earlier form against
    /// a valid index of 13,000 resolved paths of 180 characters each and had
    /// `Argument list too long (os error 7)` abort the capture before any
    /// gate, while `add -A`, `write-tree` and the unfiltered reads all
    /// succeeded (Windows caps a command line lower still). The whole index is
    /// what `add -A` walks anyway.
    ///
    /// A record this process cannot decode is a Git error — these are paths
    /// the engine itself staged from a list it decoded — rather than an entry
    /// the worker is told about.
    ///
    /// **Read only while the registration is whole.** With the slot's `index`
    /// deleted, Git reads an empty index, which holds no resolve-undo record,
    /// and answers that nothing was resolved (executed on Git 2.43.0 and
    /// 2.55.0), so the answer is checked as it is returned
    /// ([`Self::answered_whole`]).
    ///
    /// # Errors
    ///
    /// The containment refusals or a Git error, which is
    /// [`UpstrokeError::RegistryRefused`] instead while the slot's worktree
    /// registration is not whole; and that refusal for an answer read while it
    /// is not whole.
    pub fn resolved_conflicts(&self, slot: &Slot) -> Result<Vec<String>, UpstrokeError> {
        self.revalidate()?;
        let path = self.slot_target(slot)?;
        let resolved = self
            .read_resolved_conflicts(&path)
            .map_err(|error| self.refused_if_pruned(&path, error))?;
        self.answered_whole(&path, "the capture's read of resolved conflicts", resolved)
    }

    /// [`Self::resolved_conflicts`]'s reads in the worktree at `path`.
    fn read_resolved_conflicts(&self, path: &Path) -> Result<Vec<String>, UpstrokeError> {
        let recorded = self.git_ok(
            path,
            &[
                OsString::from("ls-files"),
                OsString::from("--resolve-undo"),
                OsString::from("-z"),
            ],
        )?;
        let mut resolved: Vec<String> = parsers::stage_record_paths(&recorded)
            .into_iter()
            .map(|record| {
                parsers::decode_index_path(record).map_err(|reason| UpstrokeError::Git {
                    message: format!(
                        "a resolve-undo record of the index of {} cannot be read: {reason}",
                        path.display()
                    ),
                })
            })
            .collect::<Result<_, _>>()?;
        resolved.sort();
        resolved.dedup();
        if resolved.is_empty() {
            return Ok(resolved);
        }
        let held = self.git_ok(
            path,
            &[
                OsString::from("ls-files"),
                OsString::from("--stage"),
                OsString::from("-z"),
            ],
        )?;
        let held: HashSet<&[u8]> = parsers::stage_record_paths(&held).into_iter().collect();
        resolved.retain(|entry| held.contains(entry.as_bytes()));
        Ok(resolved)
    }

    /// What holds the root-level name the resolution manifest reserves in the
    /// worktree at `path` ([`ManifestName`]), read only while the worktree's
    /// registration is whole: [`Self::read_manifest_name`]'s reads, then
    /// closure 1's check ([`Self::answered_whole`]) after the last of them,
    /// whichever it is. With the `index` deleted, Git reads an empty index,
    /// and the repository's own tracked file of this name reads as the
    /// worker's untracked manifest (executed on Git 2.43.0 and 2.55.0).
    ///
    /// A declared resolution's `git add`, which [`Self::candidate_stage`] runs
    /// before this read, writes a deleted `index` again, so the check cannot
    /// see a deletion that landed before it (R-REWRITE-index).
    pub(super) fn manifest_name(&self, path: &Path) -> Result<ManifestName, UpstrokeError> {
        let name = self.read_manifest_name(path)?;
        self.answered_whole(path, "the read of the resolution manifest's name", name)
    }

    /// [`Self::manifest_name`]'s reads in the worktree at `path`.
    ///
    /// Four reads, in the order the answer depends on them: the index by
    /// name in any case (`ls-files --stage -- :(top,literal,icase)<name>`,
    /// which lists an entry at the name, one at a case variant of it, and the
    /// entries under either — a pathspec is a directory prefix too; an entry
    /// at the name or a variant, at any stage, is [`ManifestName::Tracked`]
    /// with the index's spelling, whatever the working tree holds, and the
    /// entries under the name are remembered for the regular-file answer);
    /// then the working tree without following a link (`symlink_metadata`:
    /// absent, a regular file, or something else); then, for a regular file,
    /// the spelling the checkout lists it by (`ls-files --others --
    /// :(top,literal,icase)<name>`, every untracked entry at the name in any
    /// case, ignored or not, of which the one spelt as written is the file
    /// when it is listed and the one case variant is otherwise — a checkout
    /// that folds case holds one entry for the name, and the worker's write
    /// landed in it); then whether `add -A` would stage that entry (`ls-files
    /// --others --exclude-standard` with the same pathspec lists it exactly
    /// when it is untracked and not ignored). `icase` folds ASCII case, which
    /// is all the name has, and [`name_spelling`] is the one rule that picks
    /// the entry, for the index and for the directory alike. The
    /// exact-spelling reads answered nothing for a tracked
    /// `.UPSTROKE-RESOLVED` while the lowercase name, on Windows, was that
    /// very file (PR #249's fourth-round manifest-contract review, natively on
    /// the guest), which read the repository's file as the worker's manifest
    /// and staged it; and nothing for an untracked `.Upstroke-Resolved` the
    /// worker had written its declaration into through the lowercase name
    /// (the fifth round's, the same way), which classified the worker's
    /// manifest as ignored, staged it into the candidate under that spelling
    /// and left it on disk. A regular file at the name that the directory
    /// walk lists under no spelling of it is Git and the filesystem
    /// disagreeing, and is reported as a Git error rather than guessed at.
    fn read_manifest_name(&self, path: &Path) -> Result<ManifestName, UpstrokeError> {
        let name = RESOLUTION_MANIFEST.as_bytes();
        let tracked = self.git_ok(
            path,
            &[
                OsString::from("ls-files"),
                OsString::from("--stage"),
                OsString::from("-z"),
                OsString::from("--"),
                OsString::from(format!(":(top,literal,icase){RESOLUTION_MANIFEST}")),
            ],
        )?;
        let records = parsers::stage_record_paths(&tracked);
        if let Some(spelling) = name_spelling(&records, name) {
            return Ok(ManifestName::Tracked {
                spelling: String::from_utf8_lossy(spelling).into_owned(),
            });
        }
        let displaces_directory = records.iter().any(|record| {
            record
                .get(..name.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(name))
                && record.get(name.len()) == Some(&b'/')
        });
        let file = path.join(RESOLUTION_MANIFEST);
        let kind = match fs::symlink_metadata(&file) {
            Ok(metadata) => metadata.file_type(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(ManifestName::Absent);
            }
            Err(source) => return Err(UpstrokeError::Io { path: file, source }),
        };
        if !kind.is_file() {
            return Ok(ManifestName::Other {
                what: if kind.is_dir() {
                    "a directory"
                } else if kind.is_symlink() {
                    "a symbolic link"
                } else {
                    "neither a regular file nor a directory"
                },
            });
        }
        let listed = self.git_ok(
            path,
            &[
                OsString::from("ls-files"),
                OsString::from("--others"),
                OsString::from("-z"),
                OsString::from("--"),
                OsString::from(format!(":(top,literal,icase){RESOLUTION_MANIFEST}")),
            ],
        )?;
        let listed = parsers::plain_record_paths(&listed);
        let Some(spelling) = name_spelling(&listed, name) else {
            return Err(UpstrokeError::Git {
                message: format!(
                    "`{RESOLUTION_MANIFEST}` at the root of {} is a regular file the working \
                     tree holds and `git ls-files --others` lists under no spelling of the \
                     name, so the worker's manifest cannot be told from the repository's \
                     files",
                    path.display()
                ),
            });
        };
        let stageable = self.git_ok(
            path,
            &[
                OsString::from("ls-files"),
                OsString::from("--others"),
                OsString::from("--exclude-standard"),
                OsString::from("-z"),
                OsString::from("--"),
                OsString::from(format!(":(top,literal,icase){RESOLUTION_MANIFEST}")),
            ],
        )?;
        Ok(ManifestName::Manifest {
            spelling: String::from_utf8_lossy(spelling).into_owned(),
            ignored: !parsers::plain_record_paths(&stageable)
                .into_iter()
                .any(|record| record == spelling),
            displaces_directory,
        })
    }
}
