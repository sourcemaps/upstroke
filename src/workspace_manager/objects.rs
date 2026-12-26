//! Git object creation funnels (`Object.CandidateStage`, `Object.CandidateWriteTree`,
//! `Object.SnapshotCommitTree`, `Object.CandidateCommitTree`, `Object.ProposalCherryPick`,
//! `Object.RepairMaterialize`).

// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause. `effect_site_inventory.mechanism` (2).
#![allow(clippy::disallowed_methods)]
#![forbid(clippy::disallowed_types, clippy::disallowed_macros)]

use std::ffi::OsString;
use std::fs;
use std::path::Path;

use crate::error::UpstrokeError;
use crate::topology::effects::{EffectSiteId, HookPhase, ObjectSite, SubEffectPoint};
use crate::workspace::{WayTo, Workspace};

use super::{
    DeclaredResolution, EffectHooks, ManifestName, Materialized, Primitive, ResolutionKind, Slot,
    WorkspaceManager, consult, funnel, point,
};

impl WorkspaceManager {
    // -----------------------------------------------------------------------
    // Object creation funnels and sampled Git argv constants (R9 / R10 / R27)
    // -----------------------------------------------------------------------

    /// The fixed argv of the four Git commands the residue kill sampler drives
    /// (Fable's `PR5-CONF-004`).
    ///
    /// `command_internal_sub_effects` (ii) is "real-command kill sampling — the
    /// Git child of the site is killed at uncontrolled points **through the
    /// process funnel** across N runs". The sampler spawns its own `git` child
    /// with an argv it transcribed from these funnels. The transcription was
    /// faithful, and nothing made it stay faithful: changing a funnel's argv —
    /// adding a flag to the stage, say — would leave the sampler silently
    /// sampling a stale command with every assertion green, and the
    /// recovery-proven evidence would no longer describe the funnel's real
    /// child.
    ///
    /// So the transcription is gone. There is one list per command, and the
    /// funnel and the sampler both read it, which is what makes a divergence
    /// impossible *by transcription*. What it does not make impossible is a
    /// funnel appending an argument beside the list:
    /// `no_sampled_funnel_builds_its_argv_from_a_literal` is a tripwire over
    /// this file's and `worktree_ops.rs`'s source that catches a careless inline literal and can be
    /// walked around three ways, which that test documents in full and PR
    /// #136's rows record. **It is not a guarantee that the sampled child runs
    /// the funnel's argv**, and this comment previously said it was. It does
    /// **not** make the kill go through the process funnel either — that is
    /// `PR5D-PROCESS-FUNNEL-TAKES-NO-SITE` in `findings/`, owned by
    /// PR6/PR7 with `src/runner/**` frozen — and this comment does not claim it
    /// does.
    ///
    /// This list is the whole argv of an ordinary capture. [`Self::candidate_stage`]
    /// appends one pathspec beside it in one case only — an untracked,
    /// unignored regular file holds the manifest's name —
    /// [`Self::CANDIDATE_STAGE_MANIFEST_EXCLUSION`] followed by the spelling
    /// the checkout lists that file by; the two whole lists it runs beside
    /// this one in the manifest's states
    /// ([`Self::CANDIDATE_STAGE_DISPLACED_DIRECTORY_ARGV`], and
    /// [`Self::CANDIDATE_STAGE_MANIFEST_CLEAN_ARGV`] with
    /// [`Self::CANDIDATE_STAGE_MANIFEST_CLEAN_PATHSPEC`] and the same
    /// spelling) are separate children of the same funnel, not arguments of
    /// this one. Those two spelled pathspecs are the two dynamic arguments the
    /// argv tripwire declares for the funnel. The sampler's populated worktree
    /// holds no such file, so the child it runs is the child the funnel runs
    /// there.
    pub(crate) const CANDIDATE_STAGE_ARGV: [&str; 4] = ["add", "-A", "--", "."];
    /// The magic of the pathspec [`Self::candidate_stage`] appends to
    /// [`Self::CANDIDATE_STAGE_ARGV`] to keep the worker's resolution manifest
    /// ([`super::RESOLUTION_MANIFEST`]) out of the candidate, completed by the
    /// spelling the checkout lists the file by ([`ManifestName::Manifest`]):
    /// `:(exclude,top)` names the root-level path whatever the working
    /// directory, `literal` takes the spelling as itself. Appended only when
    /// [`ManifestName::Manifest`] holds the name and the ignore rules do not
    /// already keep it out. The second repair round's version was
    /// unconditional, in the shared list, under a comment claiming "an
    /// exclusion that matches nothing excludes nothing": it also matched a
    /// tracked file of that name (whose edit an ordinary capture then dropped
    /// from the tree with no refusal), every descendant of a directory of that
    /// name (a pathspec is a directory prefix too), and, exactly naming an
    /// ignored path, made `add` fail — PR #249's third-round regression and
    /// manifest-contract reviews, one witness each. Until the fifth round it
    /// spelt the name as written, and on the Windows guest excluded nothing
    /// when the directory held the worker's file as `.Upstroke-Resolved`.
    /// `CANDIDATE_STAGE_ARGV`'s doc records why the exclusion is not in the
    /// list.
    pub(crate) const CANDIDATE_STAGE_MANIFEST_EXCLUSION: &str = ":(exclude,top,literal)";
    /// The `add -u` [`Self::candidate_stage`] runs first when the worker's
    /// manifest displaces a directory of the repository's
    /// ([`ManifestName::Manifest`] with `displaces_directory`): the index
    /// still holds entries under the manifest's name, the working tree holds a
    /// regular file there, and [`Self::CANDIDATE_STAGE_MANIFEST_EXCLUSION`] —
    /// a directory prefix as well as a name — would keep every one of their
    /// deletions out of the candidate (PR #249's fourth-round manifest-contract
    /// review: `.upstroke-resolved/data.txt` deleted with its directory, a
    /// manifest written at the name, the captured tree still holding the
    /// file). `-u` and not `-A`: what this command stages is what the index
    /// held under the name — deletions and modifications of tracked entries —
    /// and `-u` walks the index alone, while `-A` also walks the directory
    /// collecting untracked paths its pathspec names, and a pathspec
    /// `<name>/` names an ignored regular file at `<name>` as a path under
    /// it (git's `exclude_matches_pathspec`: an item longer than an ignored
    /// path with `/` at the path's length collects it), so the fourth
    /// round's `add -A` staged the deletion and then exited 1 "The following
    /// paths are ignored", and `git_ok` aborted the capture with the declared
    /// resolution already staged (PR #249's fifth-round regression review;
    /// measured on git 2.43, `-u` exits 0 in the same state). The trailing
    /// slash matches the index's entries under the name and never the regular
    /// file at it — a pathspec longer than a name cannot match that name — and
    /// `icase` matches the directory in another case on a checkout that folds
    /// case, while on one that does not it stages what changed in a directory
    /// beside the manifest, which the `add -A -- .` would stage anyway. The
    /// second case can leave the index with no file under a directory that is
    /// still there, and a repository in it is then one to Git, so the capture's
    /// questions are asked again after this command, whatever was asked before
    /// it ([`Self::problem_after_resolutions`]). Measured on git 2.43: with
    /// nothing under the name in the index the pathspec matches nothing and
    /// `add -u` exits 128, which is why the command runs only in that state.
    pub(crate) const CANDIDATE_STAGE_DISPLACED_DIRECTORY_ARGV: [&str; 4] =
        ["add", "-u", "--", ":(top,literal,icase).upstroke-resolved/"];
    /// The removal of the worker's manifest [`Self::candidate_stage`] runs
    /// after the `add -A` whenever the name holds the worker's manifest
    /// ([`ManifestName::Manifest`]), read or not: `git clean` of the one
    /// untracked path, `-x` so that an ignored manifest goes the same way,
    /// `--force` because `clean.requireForce` defaults on, and the pathspec
    /// [`Self::CANDIDATE_STAGE_MANIFEST_CLEAN_PATHSPEC`] completed by the
    /// spelling the checkout lists the file by. A tracked file of the name
    /// never reaches it (a conflict repair refused before staging; an ordinary
    /// capture's `manifest_name` reads `Tracked`), and `clean` would not touch
    /// one.
    pub(crate) const CANDIDATE_STAGE_MANIFEST_CLEAN_ARGV: [&str; 5] =
        ["clean", "--quiet", "--force", "-x", "--"];
    /// The magic of the pathspec that completes
    /// [`Self::CANDIDATE_STAGE_MANIFEST_CLEAN_ARGV`]: the root-level path,
    /// taken as itself, spelt as the checkout lists it. Until PR #249's fifth
    /// round the pathspec spelt the name as written, and on the Windows guest
    /// left a manifest the directory held as `.Upstroke-Resolved` in place.
    pub(crate) const CANDIDATE_STAGE_MANIFEST_CLEAN_PATHSPEC: &str = ":(top,literal)";
    /// See [`Self::CANDIDATE_STAGE_ARGV`]. Takes the `:(literal)` pathspec of
    /// one declared resolution ([`DeclaredResolution::argv`]); run inside the
    /// same `Object.CandidateStage` funnel, before the list above, and not
    /// sampled — the sampled child of that site is the `add -A`.
    pub(crate) const RESOLUTION_ADD_ARGV: [&str; 2] = ["add", "--"];
    /// See [`Self::RESOLUTION_ADD_ARGV`]: the resolution by deletion.
    /// `--force` overrides `rm`'s up-to-date check, which refuses a path with
    /// changes staged in the index — the state a retained retry revising an
    /// earlier attempt's `resolved` to `deleted` finds the path in (measured
    /// on git 2.43: "the following file has changes staged in the index",
    /// exit 1). An unmerged path needed no override; the flag changes nothing
    /// there.
    pub(crate) const RESOLUTION_RM_ARGV: [&str; 4] = ["rm", "--quiet", "--force", "--"];
    /// See [`Self::RESOLUTION_RM_ARGV`]: the same resolution where the plain
    /// form could remove a file outside the worktree or would fail, so it
    /// takes the path out of the index alone and touches no file. A plain
    /// `git rm` removes the file a link on the way to the path leads to, and
    /// exits 128 when a folder stands at the path (measured on git 2.43 and
    /// 2.55).
    pub(crate) const RESOLUTION_RM_CACHED_ARGV: [&str; 5] =
        ["rm", "--quiet", "--force", "--cached", "--"];
    /// See [`Self::CANDIDATE_STAGE_ARGV`]. Takes no dynamic argument.
    pub(crate) const CANDIDATE_WRITE_TREE_ARGV: [&str; 1] = ["write-tree"];
    /// See [`Self::CANDIDATE_STAGE_ARGV`]. Takes the commit to pick. The
    /// strategy is named because the configuration can name another
    /// (`pull.twohead`, which a pick without one takes). The pick is not
    /// signed because the new commit is a function of its inputs, and
    /// `commit.gpgSign` would start the signing program it names.
    pub(crate) const PROPOSAL_CHERRY_PICK_ARGV: [&str; 3] =
        ["cherry-pick", "--strategy=ort", "--no-gpg-sign"];

    /// The fixed words of the two commit-tree sites' one Git child, shared
    /// with the kill sampler that runs the same command (PR10's ST-07 residue
    /// evidence for `Object.SnapshotCommitTree` and
    /// `Object.CandidateCommitTree`), so the sampler runs the command the
    /// funnel runs rather than a transcription of it: the command, the parent
    /// flag and the message flag, each followed by its dynamic argument.
    pub(crate) const COMMIT_TREE_ARGV: [&str; 1] = ["commit-tree"];
    pub(crate) const COMMIT_TREE_PARENT_FLAG: &str = "-p";
    pub(crate) const COMMIT_TREE_MESSAGE_FLAG: &str = "-m";

    /// The fixed words of `Object.RepairMaterialize`'s sampled Git child, the
    /// cherry-pick, shared with the kill sampler for the same reason. The
    /// strategy is named because the configuration can name another
    /// (`pull.twohead`, which a pick without one takes).
    pub(crate) const REPAIR_CHERRY_PICK_ARGV: [&str; 3] =
        ["cherry-pick", "--strategy=ort", "--no-commit"];

    // -----------------------------------------------------------------------
    // The Object group (R9 / R10 / R24 / R27)
    // -----------------------------------------------------------------------

    /// `Object.CandidateStage` — the worker's declared conflict resolutions
    /// staged one by one, then `git add -A` in the task worktree, then the
    /// worker's manifest removed.
    ///
    /// The blob objects it writes are referenced by that worktree's index: R9,
    /// which is exactly what `ObjectSite::CandidateStage.row()` answers.
    ///
    /// # The engine stages the worker's resolutions
    ///
    /// `resolutions` is what the capture reconciled between the index's
    /// conflicted entries and the worker's manifest ([`super::RESOLUTION_MANIFEST`]):
    /// each is staged by its own `git add -- :(literal)<path>` or `git rm
    /// --quiet --force -- :(literal)<path>` ([`DeclaredResolution::argv`])
    /// before the `add -A`, the paths that only leave the index first
    /// ([`Self::stage_resolutions`]) — a deletion as `git rm --quiet --force
    /// --cached` unless every folder on the way to its path is a real one and
    /// none stands at the path ([`Self::resolution_argv`]) — because `add -A`
    /// collapses every unmerged entry unconditionally — an untouched conflicted
    /// file is staged with its markers inside — and so destroys the very record
    /// of what was still conflicted. The engine runs these and the worker never
    /// does: §4, "the engine creates branches, stages, commits". The caller stages
    /// nothing while any unmerged entry is undeclared
    /// (`AttemptContext::capture` refuses first), so an ordinary capture passes
    /// an empty list and runs the one `add -A` it always ran.
    ///
    /// # The capture's questions are asked again
    ///
    /// The capture asks its four questions of the worktree before it calls
    /// this (`Workspace::repository_problem`, then `Workspace::filter_problem`
    /// without the paths declared deleted and, if there are any, without the
    /// untracked files). Staging the declared resolutions changes the index they
    /// were answered from: a resolution's
    /// `git add` records a conflicted path that a repository now stands in as
    /// one; a path declared deleted leaves the index, and a directory in which
    /// the index then records no file is a repository to Git when it holds
    /// one; an ignore file or an attributes file declared deleted no longer
    /// hides or unsets anything. The staging under a directory the manifest
    /// displaced (below) takes that directory's removed files out of the index
    /// the same way. So after both, and before the `add -A`, the question is
    /// asked again ([`Self::problem_after_resolutions`]) — all four when
    /// either changed the index, and otherwise only whether the index records
    /// a repository, since the capture has just asked the rest. When both are
    /// to run, all four are asked between them as well, because the displaced
    /// staging reads each changed file of its directory, and an attributes file
    /// declared deleted can have uncovered a filter there. Nothing of the
    /// engine's changes the index between the last question and the `add -A`. A
    /// hit is returned as the sentence for the person, never as an error, and
    /// nothing more is staged: neither the `add -A`, which would look inside
    /// that repository or store a filtered file as it stands, nor the
    /// manifest's removal.
    ///
    /// The declared resolutions are staged in two steps
    /// ([`Self::stage_resolutions`]): first the paths that only leave the
    /// index, each declared deletion and each path declared resolved where
    /// nothing stands, then the others, whose `git add` can walk a folder. When
    /// both steps have a path, all four questions are asked between them,
    /// because an ignore or attributes file that left the index in the first
    /// decides nothing any more. None is asked between two paths of one step,
    /// or inside one command, so an attributes file that leaves the index there
    /// can uncover a filter for a file that a later resolution of that step, or
    /// the same command, then reads. No configured filter starts: each of these
    /// commands runs with every filter and merge driver the configuration names
    /// switched off by name ([`Self::program_switches`]), so the file is staged
    /// as it stands. The question that follows then refuses the worktree, or,
    /// after the `add -A`, the captured tree names the filter and the task
    /// parks.
    ///
    /// # The manifest stays out of the candidate
    ///
    /// The `add -A` gets [`Self::CANDIDATE_STAGE_MANIFEST_EXCLUSION`] appended,
    /// completed by the spelling the checkout lists the file by, exactly when
    /// [`Self::manifest_name`] reads the worker's manifest at the root — an
    /// untracked regular file the ignore rules do not already keep out
    /// ([`ManifestName::Manifest`] with `ignored: false`). In every other
    /// state of that name the list runs bare, which is what an ordinary
    /// capture always ran: an absent name needs no exclusion; an ignored
    /// manifest is kept out by the ignore rules, and an exclusion exactly
    /// naming it would make `add` fail; a tracked file of that name — as
    /// spelt, or in another case — is the repository's data and its edit is
    /// staged like any other; a directory of that name holds ordinary paths
    /// and a pathspec exclusion would have excluded every one of them. The
    /// exclusion is a directory prefix as well as a name, so when the worker's
    /// manifest stands where a directory of the repository's was (`Manifest`
    /// with `displaces_directory`) what the index still holds under the name
    /// is staged first, by [`Self::CANDIDATE_STAGE_DISPLACED_DIRECTORY_ARGV`],
    /// their deletions included, before the capture's questions are asked
    /// again. So the candidate never carries the worker's manifest, and never
    /// silently omits a path of the repository's own.
    ///
    /// # The manifest does not outlive the capture
    ///
    /// When the name holds the worker's manifest, the file is removed after
    /// the `add -A` by [`Self::CANDIDATE_STAGE_MANIFEST_CLEAN_ARGV`] — whether
    /// the caller read it and is staging what it declared, or found nothing
    /// for it to govern and did not read it. A declaration is applied once, by
    /// the capture of the attempt that wrote it. The manifest is the worker's
    /// message to that capture, and a message left standing after it was
    /// reread by a later capture of a retained generation as if freshly
    /// written: PR #249's fourth-round regression and manifest-contract
    /// reviews each declared `deleted c.txt` in attempt 1, recreated `c.txt`
    /// with a file write in attempt 2 (an ordinary addition — a settled
    /// deletion governs nothing) and edited another file in attempt 3, and the
    /// third capture, finding the recreated path governed again (the index's
    /// resolve-undo record survives the deletion, and the addition put an
    /// entry back beside it), reread the standing declaration and removed the
    /// file from the disk and the candidate, reporting success. The fourth
    /// round removed the manifest a capture *acted on*, and its adequacy and
    /// manifest-contract reviews then declared the settled deletion again in
    /// attempt 2 — nothing governed, the manifest not read and kept —
    /// recreated the file in attempt 3 and lost it in attempt 4 the same way.
    /// Nothing in the index distinguishes a recreated path from one a retry is
    /// revising to a deletion; what distinguishes them is whether the
    /// declaration is the current attempt's, and the manifest's presence is
    /// that record exactly when no completed capture leaves one behind. A
    /// capture that refuses the worktree before anything is staged, or refuses
    /// the manifest, never reaches this funnel and leaves it standing with
    /// nothing staged; one that this funnel refuses after a declared resolution
    /// leaves it standing with at most those staged, and the changes
    /// under a directory it displaced; one that fails inside this funnel before
    /// the removal — the declared staging, the displaced staging or the `add
    /// -A` returning a Git error — leaves it standing with whatever was staged.
    /// A further capture of the
    /// worktree would read it again; the driver makes none, because each
    /// outcome closes the generation
    /// ([`super::RESOLUTION_MANIFEST`]'s doc, `design/26` §26.4). Until PR #249's
    /// sixth repair round this paragraph said the next capture reads a refused
    /// manifest.
    ///
    /// # Returns and errors
    ///
    /// `None` when it staged the candidate; `Some` with the sentence for the
    /// person when a question asked again found something, the worktree then
    /// holding at most the declared resolutions staged, and, when it was the one
    /// before the `add -A`, the changes under a directory the manifest
    /// displaced. A stop is no error: the caller parks the attempt with the
    /// sentence.
    ///
    /// The errors are the containment refusals or a Git error, which is
    /// [`UpstrokeError::RegistryRefused`] instead while the slot's worktree
    /// registration is not whole ([`Self::refused_if_pruned`]); and the
    /// refusal of an answer read while it is not whole, the question's own
    /// ([`Self::problem_after_resolutions`]) or the manifest name's
    /// ([`Self::manifest_name`]).
    ///
    /// A declared resolution's `git add` runs before those reads, and it
    /// writes a deleted `index` again, so a deletion that lands before it is
    /// not seen there (R-REWRITE-index, with the engine's own command as the
    /// writer).
    pub fn candidate_stage(
        &self,
        hooks: &mut dyn EffectHooks,
        slot: &Slot,
        resolutions: &[DeclaredResolution],
    ) -> Result<Option<String>, UpstrokeError> {
        self.revalidate_pausing(hooks)?;
        let path = self.slot_target(slot)?;
        funnel(
            hooks,
            EffectSiteId::Object(ObjectSite::CandidateStage),
            || {
                self.revalidate_acted_through(Primitive::CandidateStage, Some(slot), None)?;
                if let Some(problem) = self.stage_resolutions(&path, resolutions)? {
                    return Ok(Some(problem));
                }
                let name = self.manifest_name(&path)?;
                let displaces = matches!(
                    &name,
                    ManifestName::Manifest {
                        displaces_directory: true,
                        ..
                    }
                );
                if displaces {
                    if !resolutions.is_empty() {
                        if let Some(problem) = self.problem_after_resolutions(&path, &name, true)? {
                            return Ok(Some(problem));
                        }
                    }
                    let displaced: Vec<OsString> = Self::CANDIDATE_STAGE_DISPLACED_DIRECTORY_ARGV
                        .iter()
                        .map(OsString::from)
                        .collect();
                    self.git_ok(&path, &displaced)?;
                }
                let index_changed = displaces || !resolutions.is_empty();
                if let Some(problem) =
                    self.problem_after_resolutions(&path, &name, index_changed)?
                {
                    return Ok(Some(problem));
                }
                let mut argv: Vec<OsString> = Self::CANDIDATE_STAGE_ARGV
                    .iter()
                    .map(OsString::from)
                    .collect();
                if let ManifestName::Manifest {
                    spelling,
                    ignored: false,
                    ..
                } = &name
                {
                    let mut exclusion = OsString::from(Self::CANDIDATE_STAGE_MANIFEST_EXCLUSION);
                    exclusion.push(spelling);
                    argv.push(exclusion);
                }
                self.git_ok(&path, &argv)?;
                if let ManifestName::Manifest { spelling, .. } = &name {
                    let mut clean: Vec<OsString> = Self::CANDIDATE_STAGE_MANIFEST_CLEAN_ARGV
                        .iter()
                        .map(OsString::from)
                        .collect();
                    let mut pathspec =
                        OsString::from(Self::CANDIDATE_STAGE_MANIFEST_CLEAN_PATHSPEC);
                    pathspec.push(spelling);
                    clean.push(pathspec);
                    self.git_ok(&path, &clean)?;
                }
                Ok(None)
            },
        )
        .map_err(|error| self.refused_if_pruned(&path, error))
    }

    /// [`Self::candidate_stage`]'s staging of the declared resolutions; `Some`
    /// with the sentence for the person when the question between its two steps
    /// found something.
    ///
    /// First come the paths that only leave the index: each declared deletion,
    /// and each path declared resolved where nothing stands. No untracked file
    /// is read there. Then all four questions are asked, because an ignore or
    /// attributes file among those paths decides nothing any more, and because
    /// the capture leaves the untracked files to this question when a deletion
    /// is declared. Only then does `git add` read what stands at the others.
    fn stage_resolutions(
        &self,
        path: &Path,
        resolutions: &[DeclaredResolution],
    ) -> Result<Option<String>, UpstrokeError> {
        if resolutions.is_empty() {
            return Ok(None);
        }
        let worktree = Workspace::open_work_tree(path, &self.base)?;
        let (leaving, staying): (Vec<&DeclaredResolution>, Vec<&DeclaredResolution>) =
            resolutions.iter().partition(|resolution| {
                resolution.kind == ResolutionKind::Deleted
                    || worktree.nothing_stands_at(&resolution.path)
            });
        for resolution in &leaving {
            self.git_ok(path, &self.resolution_argv(path, resolution)?)?;
        }
        if !leaving.is_empty() && !staying.is_empty() {
            let name = self.manifest_name(path)?;
            if let Some(problem) = self.problem_after_resolutions(path, &name, true)? {
                return Ok(Some(problem));
            }
        }
        for resolution in staying {
            self.git_ok(path, &resolution.argv())?;
        }
        Ok(None)
    }

    /// The command that stages `resolution` in the worktree at `path`:
    /// [`DeclaredResolution::argv`], except for a declared deletion whose way
    /// is not real (`Workspace::way_to`), which takes
    /// [`Self::RESOLUTION_RM_CACHED_ARGV`] with the same pathspec.
    ///
    /// `git rm` removes the file it finds at the path, and through a link on
    /// the way that is a file outside the worktree. So the file is removed only
    /// when every folder on the way is a real one. Otherwise the path leaves
    /// the index alone, and the `add -A` after it stages what the worktree
    /// holds there: the link as a link, a folder at the path with its files.
    ///
    /// The limit: the look comes before the command. On the host runner a
    /// process that outlives its worker can put a link in a folder's place
    /// between the two.
    fn resolution_argv(
        &self,
        path: &Path,
        resolution: &DeclaredResolution,
    ) -> Result<Vec<OsString>, UpstrokeError> {
        let mut argv = resolution.argv();
        if resolution.kind == ResolutionKind::Deleted {
            let worktree = Workspace::open_work_tree(path, &self.base)?;
            if !matches!(worktree.way_to(&resolution.path)?, WayTo::Real) {
                let pathspec = argv.pop();
                argv = Self::RESOLUTION_RM_CACHED_ARGV
                    .iter()
                    .map(OsString::from)
                    .chain(pathspec)
                    .collect();
            }
        }
        Ok(argv)
    }

    /// [`Self::candidate_stage`]'s question after the declared resolutions
    /// and the staging under a directory the manifest displaced, right before
    /// the `add -A` in the worktree at `path`, between the two when both are to
    /// run, and between the two steps of the declared resolutions
    /// ([`Self::stage_resolutions`]), as a sentence for the person who is
    /// asked; `None` when it finds nothing.
    ///
    /// When any of them ran (`index_changed`) it asks all four of the
    /// capture's questions again (`Workspace::capture_problem`), because they
    /// changed the index those questions were answered from: a path taken out
    /// of the index leaves behind a directory that is a repository to Git when
    /// it holds one and the index records no file in it any more, and an
    /// ignore file or an attributes file declared deleted no longer hides or
    /// unsets anything.
    /// `name` is what holds the manifest's name, which the filter question
    /// leaves out exactly when the `add -A` does. When none ran it asks only
    /// whether the index records a repository of its own
    /// (`Workspace::recorded_repository_problem`), because the capture has just
    /// asked the rest of the same index. None of these reads starts Git inside
    /// a nested repository or runs a filter.
    ///
    /// The answer is read from the slot's index, so it is checked as it is
    /// returned ([`Self::answered_whole`]).
    fn problem_after_resolutions(
        &self,
        path: &Path,
        name: &ManifestName,
        index_changed: bool,
    ) -> Result<Option<String>, UpstrokeError> {
        let worktree = crate::workspace::Workspace::open_work_tree(path, &self.base)?;
        let problem = if index_changed {
            worktree.capture_problem(name)?
        } else {
            worktree.recorded_repository_problem()?
        };
        self.answered_whole(
            path,
            "the staging's read of the repositories and filters in its worktree",
            problem,
        )
    }

    /// `Object.CandidateWriteTree` — `git write-tree` in the task worktree.
    ///
    /// **The registration is read before the tree is written.** With the
    /// slot's `index` deleted, `write-tree` writes the empty tree and writes the
    /// index again, so no check after it can see the deletion (executed on Git
    /// 2.43.0 and 2.55.0). Closure 1's check therefore runs inside the funnel,
    /// immediately before the `write-tree` child ([`Self::answered_whole`]); a
    /// deletion that lands after that check and before `write-tree` reads the
    /// index is not seen (R-REWRITE-index, with this command as the writer).
    ///
    /// # Errors
    ///
    /// The containment refusals or a Git error, which is
    /// [`UpstrokeError::RegistryRefused`] instead while the slot's worktree
    /// registration is not whole, as the check before the write is.
    pub fn candidate_write_tree(
        &self,
        hooks: &mut dyn EffectHooks,
        slot: &Slot,
    ) -> Result<String, UpstrokeError> {
        self.revalidate_pausing(hooks)?;
        let path = self.slot_target(slot)?;
        funnel(
            hooks,
            EffectSiteId::Object(ObjectSite::CandidateWriteTree),
            || {
                self.revalidate_acted_through(Primitive::CandidateWriteTree, Some(slot), None)?;
                self.answered_whole(&path, "the capture's write-tree", ())?;
                self.git_line(&path, &Self::CANDIDATE_WRITE_TREE_ARGV)
            },
        )
        .map_err(|error| self.refused_if_pruned(&path, error))
    }

    /// `Object.SnapshotCommitTree` — the ephemeral commit of a tree-only
    /// snapshot input, on the recorded parent.
    ///
    /// Unreferenced when it is written (R27), and only `Snapshot.Add` moves it
    /// into R24.
    ///
    /// # Errors
    ///
    /// The containment refusals, the hooks path's among them, or a Git error.
    pub fn snapshot_commit_tree(
        &self,
        hooks: &mut dyn EffectHooks,
        tree: &str,
        parent: &str,
    ) -> Result<String, UpstrokeError> {
        self.commit_tree(
            hooks,
            EffectSiteId::Object(ObjectSite::SnapshotCommitTree),
            Primitive::SnapshotCommitTree,
            tree,
            parent,
            "upstroke: ephemeral snapshot input",
        )
    }

    /// `Object.CandidateCommitTree` — the candidate commit.
    ///
    /// Unreferenced when it is written (R27), and only
    /// `Ref.PinCandidatePrepared` moves it into R23.
    ///
    /// # Errors
    ///
    /// The containment refusals, the hooks path's among them, or a Git error.
    pub fn candidate_commit_tree(
        &self,
        hooks: &mut dyn EffectHooks,
        tree: &str,
        parent: &str,
        message: &str,
    ) -> Result<String, UpstrokeError> {
        self.commit_tree(
            hooks,
            EffectSiteId::Object(ObjectSite::CandidateCommitTree),
            Primitive::CandidateCommitTree,
            tree,
            parent,
            message,
        )
    }

    /// The two commit-tree sites, including the parent-side `IdUnread` point
    /// they both expose.
    ///
    /// `effect_site_inventory.identity`: "the two commit-tree sites
    /// additionally expose the parent-side sub-effect point IdUnread (the child
    /// has exited with the object written; the coordinator has not yet read or
    /// recorded the printed id — R27 residue)".
    ///
    /// The point is consulted *after* `wait_with_output` and *before* the
    /// printed id is parsed. Buffering the child's stdout is not reading the
    /// id: the durable claim is that the coordinator has not **recorded** it,
    /// and a kill here leaves an object nothing names.
    fn commit_tree(
        &self,
        hooks: &mut dyn EffectHooks,
        site: EffectSiteId,
        primitive: Primitive,
        tree: &str,
        parent: &str,
        message: &str,
    ) -> Result<String, UpstrokeError> {
        consult(hooks, site, HookPhase::Before)?;
        // The in-funnel walk, as every other primitive's funnel makes it and
        // these two did not until this pull request: the managed base is
        // still a real directory, and the hooks path is still real, link-free
        // and empty. The base is what the Git child below runs in, and
        // `revalidate` proved it a real directory *before* the `Before` hook,
        // so without this a base exchanged for a link at the hook was
        // followed (`PR120-TABLE-OMITS-GIT-DISCOVERY-PATHS`). What the walk
        // still does not cover is the discovery below `<base>/.git`
        // ([`Primitive::git_working_dirs`]).
        self.revalidate_acted_through(primitive, None, None)?;
        let output = self.git_with_identity(
            &self.base,
            &[
                OsString::from(Self::COMMIT_TREE_ARGV[0]),
                OsString::from(tree),
                OsString::from(Self::COMMIT_TREE_PARENT_FLAG),
                OsString::from(parent),
                OsString::from(Self::COMMIT_TREE_MESSAGE_FLAG),
                OsString::from(message),
            ],
        )?;
        if !output.status.success() {
            return Err(UpstrokeError::Git {
                message: format!(
                    "`git commit-tree` failed: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
            });
        }
        // The child has exited with the object written and the id is not yet
        // recorded. This is the whole of `IdUnread`.
        point(hooks, site, SubEffectPoint::IdUnread)?;
        let id = String::from_utf8(output.stdout)
            .map_err(|error| UpstrokeError::Git {
                message: format!("`git commit-tree` printed a non-UTF-8 id: {error}"),
            })?
            .trim()
            .to_owned();
        consult(hooks, site, HookPhase::After)?;
        Ok(id)
    }

    /// `Object.ProposalCherryPick` — the proposal commit and its merge objects
    /// in the staging worktree of a stale candidate.
    ///
    /// Never executed for an exact-base fast sequence: `snapshots` and
    /// `resource_accounting[R10]` both say the staging worktree is "never
    /// created for an exact-base fast sequence", and the fast path's
    /// no-execution entry is asserted against that.
    ///
    /// # Errors
    ///
    /// The containment refusals or a Git error, which is
    /// [`UpstrokeError::RegistryRefused`] instead while the slot's worktree
    /// registration is not whole ([`Self::refused_if_pruned`]).
    pub fn proposal_cherry_pick(
        &self,
        hooks: &mut dyn EffectHooks,
        slot: &Slot,
        commit: &str,
    ) -> Result<String, UpstrokeError> {
        self.revalidate_pausing(hooks)?;
        let path = self.slot_target(slot)?;
        funnel(
            hooks,
            EffectSiteId::Object(ObjectSite::ProposalCherryPick),
            || {
                self.revalidate_acted_through(Primitive::ProposalCherryPick, Some(slot), None)?;
                let mut argv: Vec<OsString> = Self::PROPOSAL_CHERRY_PICK_ARGV
                    .iter()
                    .map(OsString::from)
                    .collect();
                argv.push(OsString::from(commit));
                self.git_ok_as_engine(&path, &argv)?;
                self.git_line(&path, &["rev-parse", "HEAD"])
            },
        )
        .map_err(|error| self.refused_if_pruned(&path, error))
    }

    /// `Object.RepairMaterialize` — `git cherry-pick --strategy=ort --no-commit`
    /// ([`Self::REPAIR_CHERRY_PICK_ARGV`]) in a repair worktree, and what it
    /// left there.
    ///
    /// The merge objects it writes are referenced by that worktree's index: R9.
    ///
    /// # Why a conflict is a result and not an error
    ///
    /// `attempt_started.materialization_observed` is
    /// `Clean | Conflict | Empty | Retained`, and a repair of a
    /// `RejectionDisposition::Conflict` is *expected* to conflict: leaving the
    /// conflict in the worktree is what gives the agent something to resolve,
    /// and [`Self::unresolved_conflicts`] is the rule that catches a worker
    /// that resolves nothing, or declares nothing resolved
    /// ([`super::RESOLUTION_MANIFEST`]). So a non-zero exit whose index
    /// carries unmerged entries is [`Materialized::Conflict`], and only a
    /// non-zero exit *without* them is the Git error it was before.
    ///
    /// # The three shapes, measured
    ///
    /// git 2.43.0 on `x86_64-unknown-linux-gnu`, on purpose-built repositories
    /// (2026-09-08):
    ///
    /// | case | exit | `ls-files --unmerged` | `diff --cached --quiet` |
    /// |---|---|---|---|
    /// | the change applies | 0 | empty | 1 |
    /// | the change is already present | 0 | empty | 0 |
    /// | the change conflicts | 1 | three stage entries | — |
    /// | the commit is not an object | 128 | — | — |
    ///
    /// The last is defence in depth only: `T-DISPATCH` refuses a dispatch whose
    /// source candidate object is missing before this is reached, and R11
    /// protects it for as long as the run can resume.
    ///
    /// **`--no-commit` does not leave `CHERRY_PICK_HEAD` behind** in any of the
    /// three cases on git 2.43; it leaves `MERGE_MSG` and `AUTO_MERGE`. This
    /// funnel removes both once the pick has ended, whatever it ended as: the
    /// engine never commits in the worktree, so neither file serves anything,
    /// and `MERGE_MSG` is one of the names `Worktree.Verify` reads as
    /// administrative residue — left in place it would make every same-session
    /// retry of a repair generation fail its `HoldsTree` verification and close
    /// the generation, which `ST-15` (repair) forbids. The after phase of this
    /// site is therefore the index holding the pick and no state file, which is
    /// why the residue classifier reads the *index* for it. A kill before the
    /// removal leaves one of five states
    /// (`48f2af7a:reviews/2026-09-08-pr9-record.md`, §8, measured on the kill
    /// sampler): nothing; `index.lock`; the merged index with no state
    /// file; the merged index with `MERGE_MSG.lock` held; the merged index
    /// with `MERGE_MSG`. The two lock forms and `MERGE_MSG` fail the
    /// quiescence check and the worktree is recreated; the merged index with
    /// no state file — the index published and unlocked, the process dead
    /// before `MERGE_MSG.lock` — is indistinguishable from a completed
    /// materialization and verifies `Reuse::Verified` exactly as one does
    /// (`a_materialization_killed_after_its_index_write_converges_from_both_of_its_states`),
    /// and both converge because the next materialization restores the base's
    /// tree before it picks (below). (This paragraph once said every such kill
    /// leaves `MERGE_MSG` or its lock and is recreated from; PR #249's
    /// fourth-round record review found the copy.)
    ///
    /// # The pick starts from the base's tree, every time
    ///
    /// A worktree that verified at its base may still hold a pick: the
    /// packet's quiescence rule reads `HEAD`, the index lock and the state
    /// files, not the index against the base's tree, so a materialization
    /// that completed before its process died passes `Worktree.Verify` with
    /// its merged index in place. A cherry-pick onto that index is **not** a
    /// no-op — it is a three-way merge, and PR #249's crash review measured it
    /// applying its hunk a second time (`a a y c b c a` picked with
    /// `c b -> c c b x` gave `a a y c c b x c a`, and a second pick onto that
    /// `a a y c c c b x c a`; one more line per resume). So the funnel first
    /// restores the index and working tree to `HEAD`'s tree with
    /// `git read-tree --reset -u HEAD` — which also discards unmerged entries
    /// and any edit, and touches no ref, no `ORIG_HEAD`, and no untracked file
    /// — and only then picks. Every materialization is therefore one pick
    /// onto the base's tree, whatever the worktree held, which is what makes
    /// re-running it after a kill deterministic
    /// (`a_continuation_after_a_completed_pick_hands_the_worker_the_tree_one_pick_produces`,
    /// `a_materialization_killed_after_its_index_write_converges_from_both_of_its_states`).
    /// A kill inside the restore leaves `index.lock` (this site's `IndexLock`
    /// element) or an index at the base with a partly rewritten checkout, and
    /// the next materialization restores again.
    ///
    /// # Errors
    ///
    /// The containment refusals, or a Git error that is not a conflict, which
    /// is [`UpstrokeError::RegistryRefused`] instead while the slot's worktree
    /// registration is not whole ([`Self::refused_if_pruned`]); and that refusal
    /// for an observation read while it is not whole: with the `index` deleted
    /// after the pick, Git reads the already-present change as a clean one and
    /// an empty head's change as an empty one (executed on Git 2.43.0 and
    /// 2.55.0), so the observation is checked as it is returned
    /// ([`Self::answered_whole`]).
    pub fn repair_materialize(
        &self,
        hooks: &mut dyn EffectHooks,
        slot: &Slot,
        commit: &str,
    ) -> Result<Materialized, UpstrokeError> {
        self.revalidate_pausing(hooks)?;
        let path = self.slot_target(slot)?;
        let observed = funnel(
            hooks,
            EffectSiteId::Object(ObjectSite::RepairMaterialize),
            || {
                self.revalidate_acted_through(Primitive::RepairMaterialize, Some(slot), None)?;
                self.git_ok(
                    &path,
                    &[
                        OsString::from("read-tree"),
                        OsString::from("--reset"),
                        OsString::from("-u"),
                        OsString::from("HEAD"),
                    ],
                )?;
                let mut pick: Vec<OsString> = Self::REPAIR_CHERRY_PICK_ARGV
                    .iter()
                    .map(OsString::from)
                    .collect();
                pick.push(OsString::from(commit));
                let output = self.git(&path, &pick)?;
                if output.status.success() {
                    let observed = if self.staged_against_head(&path)? {
                        Materialized::Clean
                    } else {
                        Materialized::Empty
                    };
                    self.clear_pick_state(&path)?;
                    return Ok(observed);
                }
                if !self.unmerged_records(&path)?.is_empty() {
                    self.clear_pick_state(&path)?;
                    return Ok(Materialized::Conflict);
                }
                Err(UpstrokeError::Git {
                    message: format!(
                        "git {} {commit} failed in {} and left no unmerged entry, so it is not \
                         the conflict a repair materializes through: {}",
                        Self::REPAIR_CHERRY_PICK_ARGV.join(" "),
                        path.display(),
                        String::from_utf8_lossy(&output.stderr).trim()
                    ),
                })
            },
        )
        .map_err(|error| self.refused_if_pruned(&path, error))?;
        self.answered_whole(&path, "a repair's materialization observation", observed)
    }

    /// The state files `cherry-pick --no-commit` leaves in the worktree's git
    /// dir once it has ended, removed so the worktree is quiescent again
    /// ([`Self::repair_materialize`] says why). Absence is the ordinary case
    /// for a pick that never got as far as writing them.
    fn clear_pick_state(&self, path: &Path) -> Result<(), UpstrokeError> {
        let Some(git_dir) = self.worktree_git_dir(path)? else {
            return Ok(());
        };
        for name in ["MERGE_MSG", "AUTO_MERGE"] {
            let file = git_dir.join(name);
            match fs::remove_file(&file) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(source) => {
                    return Err(UpstrokeError::Filesystem {
                        operation: "remove",
                        path: file,
                        source,
                    });
                }
            }
        }
        Ok(())
    }
}
