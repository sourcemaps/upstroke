mod judge;
mod types;

use std::path::PathBuf;

use crate::agent::AdapterSource;
use crate::error::UpstrokeError;
use crate::events::ReviewRecord;
use crate::ladder::AttemptFailure;
use crate::review;
use crate::rundir::RunPaths;
use crate::runner::{InvocationId, Runner};
use crate::topology::events::{
    AttemptInterrupted4, AttemptNumber, AttemptStarted4, TopologyEventBody,
};
use crate::workspace::{RepositoryAnswer, WayTo, Workspace};
use crate::workspace_manager::{
    DeclaredResolution, ManifestName, ObjectId, ResolutionKind, ResolutionManifest, Slot,
    WorkspaceManager,
};

use super::dispatch::{self, Dispatched, EventEmitter};
use super::identity::{AttemptIdentities, InvocationLedger};
use super::preflight::{Carried, Registrar};
use super::seams::TopologyHooks;
use super::select::Standing;

pub use self::judge::{
    Judge, JudgeError, JudgeIdentities, JudgeNames, SnapshotDisposal, SnapshotOf, Subject,
};
pub use self::types::{
    AttemptPlan, AttemptPlans, AttemptRun, AttemptSpend, Capture, GatePlan, InputsRequest,
    NoReviewAccount, PlanRequest, ReviewAccount, ReviewInputPolicy, ReviewInputs, ReviewPasses,
    ReviewerPlan, SpendAccount, VerificationPlan, VerificationRequest,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct ResolutionPlan {
    staged: Vec<DeclaredResolution>,
    refused: Vec<String>,
}

/// The worker's manifest reconciled with the paths it governs: `unmerged`,
/// the index's conflicted entries, every one of which must be declared, and
/// `resolved`, the entries a previous capture of this generation resolved and
/// the index still holds, which a declaration may revise and silence leaves to
/// the ordinary `add -A`, which stages the path's edits or deletion like any
/// other's. A declaration naming a path in neither list does nothing.
///
/// Per governed path: declared one way as the index spells it, staged that
/// way; declared both ways, refused; declared one way exactly and the other
/// way in another case (`Declaration::names_in_another_case`, a spelling that
/// governs nothing itself), refused as a contradiction, since a
/// case-insensitive filesystem reads the two as one file; declared only in
/// another case, refused naming the index's spelling; undeclared, refused if
/// unmerged and left to the `add -A` if already resolved. A malformed manifest refuses
/// every governed path and quotes the line. The refusal list is what the
/// worker is told (`classify::unresolved_conflict_failure`).
fn plan_resolutions(
    unmerged: &[String],
    resolved: &[String],
    manifest: &ResolutionManifest,
) -> ResolutionPlan {
    use crate::workspace_manager::{DELETED_KEYWORD, RESOLVED_KEYWORD};

    let governed: Vec<(&String, bool)> = unmerged
        .iter()
        .map(|path| (path, true))
        .chain(
            resolved
                .iter()
                .filter(|path| !unmerged.contains(path))
                .map(|path| (path, false)),
        )
        .collect();
    let declarations = match manifest {
        ResolutionManifest::Absent => &[][..],
        ResolutionManifest::Declared(declarations) => declarations.as_slice(),
        ResolutionManifest::Malformed { detail } => {
            let mut refused: Vec<String> =
                governed.iter().map(|(path, _)| (*path).clone()).collect();
            refused.push(format!("({detail})"));
            return ResolutionPlan {
                staged: Vec::new(),
                refused,
            };
        }
    };
    let keyword = |kind: ResolutionKind| match kind {
        ResolutionKind::Resolved => RESOLVED_KEYWORD,
        ResolutionKind::Deleted => DELETED_KEYWORD,
    };
    let mut plan = ResolutionPlan::default();
    for &(path, unmerged_now) in &governed {
        let exact = |kind: ResolutionKind| {
            declarations
                .iter()
                .any(|declaration| declaration.kind == kind && declaration.names(path))
        };
        // A declaration in another case whose own spelling governs no path is
        // an alias of this one on a case-insensitive filesystem, and nothing on
        // a case-sensitive one; either way it is refused, never matched.
        let alias = |kind: ResolutionKind| {
            declarations
                .iter()
                .find(|declaration| {
                    declaration.kind == kind
                        && declaration.names_in_another_case(path)
                        && !governed.iter().any(|(other, _)| declaration.names(other))
                })
                .map(|declaration| declaration.path.clone())
        };
        let resolved_exactly = exact(ResolutionKind::Resolved);
        let deleted_exactly = exact(ResolutionKind::Deleted);
        let contradiction = match (resolved_exactly, deleted_exactly) {
            (true, true) => Some(format!(
                "{path} (declared both `{RESOLVED_KEYWORD}` and `{DELETED_KEYWORD}`)"
            )),
            (true, false) => alias(ResolutionKind::Deleted).map(|spelling| {
                format!(
                    "{path} (declared `{RESOLVED_KEYWORD}`, and `{DELETED_KEYWORD}` as \
                     `{spelling}`, a spelling that differs only by case)"
                )
            }),
            (false, true) => alias(ResolutionKind::Resolved).map(|spelling| {
                format!(
                    "{path} (declared `{DELETED_KEYWORD}`, and `{RESOLVED_KEYWORD}` as \
                     `{spelling}`, a spelling that differs only by case)"
                )
            }),
            (false, false) => None,
        };
        if let Some(refusal) = contradiction {
            plan.refused.push(refusal);
            continue;
        }
        if resolved_exactly || deleted_exactly {
            plan.staged.push(DeclaredResolution {
                path: path.clone(),
                kind: if resolved_exactly {
                    ResolutionKind::Resolved
                } else {
                    ResolutionKind::Deleted
                },
            });
            continue;
        }
        let only_in_another_case = [ResolutionKind::Resolved, ResolutionKind::Deleted]
            .into_iter()
            .find_map(|kind| alias(kind).map(|spelling| (kind, spelling)));
        if let Some((kind, spelling)) = only_in_another_case {
            plan.refused.push(format!(
                "{path} (declared `{}` only as `{spelling}`, which differs from the index's \
                 spelling by case alone; spell the path as the index does)",
                keyword(kind)
            ));
        } else if unmerged_now {
            plan.refused.push(path.clone());
        }
    }
    plan
}

fn captured_object_id(source: &str, value: String) -> Result<ObjectId, UpstrokeError> {
    ObjectId::new(value).map_err(|refusal| UpstrokeError::Git {
        message: format!("{source} did not yield an object id: {refusal}"),
    })
}

#[derive(Debug, Clone)]
pub struct Assessment {
    pub outcome: crate::ir::Outcome,
    pub failure: Option<AttemptFailure>,
}

#[derive(Debug, Clone, Copy)]
pub struct AttemptSite<'a> {
    pub key: crate::topology::registry::TaskKey,
    pub generation: crate::topology::events::GenerationId,
    pub base: &'a crate::topology::events::CommitSha,
    pub slot: &'a Slot,
    pub worktree: &'a std::path::Path,
}

impl Dispatched {
    #[must_use]
    pub fn site(&self) -> AttemptSite<'_> {
        AttemptSite {
            key: self.key,
            generation: self.generation,
            base: &self.base,
            slot: &self.slot,
            worktree: &self.worktree,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Judging<'a> {
    pub run: &'a AttemptRun,
    pub capture: &'a Capture,
    pub assessed: &'a Assessment,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub output_limited: bool,
    pub timed_out: bool,
    pub log: String,
    pub invocation: InvocationId,
    pub workspace: PathBuf,
    pub code: Option<i32>,
}

impl Verdict {
    #[must_use]
    pub fn passed(&self) -> bool {
        self.code == Some(0)
    }
}

#[derive(Debug, Clone)]
pub struct Judgement {
    pub gates: Vec<Verdict>,
    pub reviews: Vec<ReviewRecord>,
    pub failure: Option<AttemptFailure>,
}

impl Judgement {
    #[must_use]
    pub fn accepted(&self) -> bool {
        self.failure.is_none()
    }

    #[must_use]
    pub fn timed_out_gate(&self) -> Option<&Verdict> {
        self.gates.iter().find(|verdict| verdict.timed_out)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttemptOutcome {
    Interrupted,
    Cancelled,
}

impl AttemptOutcome {
    const fn detail(self) -> &'static str {
        match self {
            Self::Interrupted => {
                "a coordinator died holding this attempt; what it spent beyond any \
                 `attempt_charged` before this is unknown, and no judgement of the attempt was \
                 recorded"
            }
            Self::Cancelled => {
                "the run halted while this attempt was in flight; its invocations were cancelled \
                 and what it spent beyond any `attempt_charged` before this is unknown"
            }
        }
    }
}

pub struct AttemptContext<'a> {
    pub manager: &'a WorkspaceManager,
    pub hooks: &'a mut dyn TopologyHooks,
    pub emitter: &'a mut dyn EventEmitter,
    pub runner: &'a dyn Runner,
    pub ledger: &'a mut InvocationLedger,
    pub adapters: &'a dyn AdapterSource,
    pub paths: &'a RunPaths,
    pub reviews: &'a dyn ReviewPasses,
    pub input_policy: &'a dyn ReviewInputPolicy,
}

impl AttemptContext<'_> {
    fn emit(&mut self, body: TopologyEventBody) -> Result<(), UpstrokeError> {
        self.emitter
            .emit(body, self.hooks)
            .map_err(|failure| failure.discharging(self.ledger))
    }

    pub fn announce(
        &mut self,
        site: AttemptSite<'_>,
        plan: &AttemptPlan,
    ) -> Result<(), UpstrokeError> {
        self.emit(TopologyEventBody::AttemptStarted {
            data: AttemptStarted4 {
                key: site.key,
                generation: site.generation,
                attempt: plan.attempt,
                rung: plan.rung,
                binding: plan.binding.clone(),
                pool: plan.pool.clone(),
                resume_session: plan.resume_session.clone(),
                materialization_observed: plan.materialization_observed,
            },
        })
    }

    pub fn start(
        &mut self,
        site: AttemptSite<'_>,
        plan: &AttemptPlan,
    ) -> Result<AttemptRun, UpstrokeError> {
        self.announce(site, plan)?;
        self.run_worker(site, plan)
    }

    pub fn run_worker(
        &mut self,
        site: AttemptSite<'_>,
        plan: &AttemptPlan,
    ) -> Result<AttemptRun, UpstrokeError> {
        let standing = self
            .emitter
            .standing(&AttemptIdentities::new(site.key, site.generation, plan.attempt).worker());
        let ledger = std::sync::Mutex::new(&mut *self.ledger);
        let carried = Carried::default();
        let mut judge = Judge {
            manager: self.manager,
            hooks: &mut *self.hooks,
            runner: self.runner,
            standing,
            registrar: &ledger,
            carried: &carried,
            adapters: self.adapters,
            paths: self.paths,
            reviews: self.reviews,
        };
        judge.run_worker(site, plan)
    }

    pub fn capture(&mut self, site: AttemptSite<'_>) -> Result<Capture, UpstrokeError> {
        capture_tree(self.manager, &mut *self.hooks, site)
    }

    pub fn assess(
        &mut self,
        site: AttemptSite<'_>,
        plan: &AttemptPlan,
        run: &AttemptRun,
        capture: &Capture,
        diff: &str,
        kind: crate::ir::TaskKind,
    ) -> Result<Assessment, UpstrokeError> {
        let worked = Worked::parsed(self.adapters, plan, run)?;
        Assessor {
            manager: self.manager,
            input_policy: self.input_policy,
            checkout: self.manager.base(),
        }
        .assess(site, plan, worked, capture, diff, kind)
    }

    pub fn judge(
        &mut self,
        site: AttemptSite<'_>,
        plan: &AttemptPlan,
        judging: Judging<'_>,
        inputs: &ReviewInputs,
        invocations: &dyn Fn(u32) -> review::ReviewInvocations,
    ) -> Result<Judgement, UpstrokeError> {
        let standing = self.emitter.standing(&judging.run.identities.worker());
        let ledger = std::sync::Mutex::new(&mut *self.ledger);
        let carried = Carried::default();
        let mut judge = Judge {
            manager: self.manager,
            hooks: &mut *self.hooks,
            runner: self.runner,
            standing,
            registrar: &ledger,
            carried: &carried,
            adapters: self.adapters,
            paths: self.paths,
            reviews: self.reviews,
        };
        judge.judge_attempt(
            site,
            plan,
            judging,
            inputs,
            invocations,
            &mut NoReviewAccount,
        )
    }

    pub fn settle_interrupted(
        &mut self,
        dispatched: &Dispatched,
        attempt: AttemptNumber,
        outcome: AttemptOutcome,
    ) -> Result<(), UpstrokeError> {
        self.emit(TopologyEventBody::AttemptInterrupted {
            data: AttemptInterrupted4 {
                key: dispatched.key,
                generation: dispatched.generation,
                attempt,
                lease: dispatched.closing_disposition(),
                detail: outcome.detail().to_owned(),
            },
        })?;
        self.discard_residue(dispatched, attempt)
    }

    // Called between synchronous Runner invocations, after their children exit.
    // This context cancels remaining registrations, which releases every held slot
    // pair, before appending the terminal event and reclaiming the attempt's residue.
    pub fn cancel_in_flight(
        &mut self,
        dispatched: &Dispatched,
        attempt: AttemptNumber,
    ) -> Result<usize, UpstrokeError> {
        let cancelled = self.ledger.cancel_all_running();
        self.settle_interrupted(dispatched, attempt, AttemptOutcome::Cancelled)?;
        Ok(cancelled)
    }

    fn discard_residue(
        &mut self,
        dispatched: &Dispatched,
        attempt: AttemptNumber,
    ) -> Result<(), UpstrokeError> {
        let names = JudgeNames::Attempt {
            key: dispatched.key.0,
            generation: dispatched.generation.0,
            attempt: attempt.0,
        };
        for slot in self.manager.intents_pausing(self.hooks.effects())? {
            let Slot::Snapshot { name } = &slot else {
                continue;
            };
            if names.owns(name) {
                self.manager.remove_worktree(self.hooks.effects(), &slot)?;
                self.manager.remove_intent(self.hooks.effects(), &slot)?;
            }
        }
        dispatch::scrub(self.manager, self.hooks, &dispatched.slot)
    }
}

/// The tree of the base the worktree started from: what a capture carries that
/// stages nothing, or only the declared resolutions and the changes under a
/// directory the manifest displaced before it is refused.
fn base_tree(manager: &WorkspaceManager, site: AttemptSite<'_>) -> Result<String, UpstrokeError> {
    manager
        .commit_tree_sha(site.base.as_str())?
        .ok_or_else(|| UpstrokeError::Git {
            message: format!(
                "the recorded base {} has no tree; a capture that stages nothing, or only the \
                 declared resolutions and the changes under a directory the manifest displaced \
                 before it is refused, cannot name the tree the worktree started from",
                site.base
            ),
        })
}

/// The capture of a worktree refused with `refusal`: the base's tree, the
/// site's parent, nothing unresolved.
fn refused_capture(
    manager: &WorkspaceManager,
    site: AttemptSite<'_>,
    refusal: String,
) -> Result<Capture, UpstrokeError> {
    Ok(Capture {
        tree: base_tree(manager, site)?,
        parent: site.base.0.clone(),
        unresolved: Vec::new(),
        refused: Some(refusal),
    })
}

/// The refusal of a declaration the engine cannot stage because the way to its
/// path in `worktree` leads through a link; `None` for every other.
///
/// Git stages nothing behind a symbolic link, so a path declared `resolved`
/// there goes back to the worker, while one declared `deleted` only leaves the
/// index. On Windows Git goes through a junction, and both go back: what is
/// staged behind one is a file outside the worktree, and a path taken out of
/// the index there comes back with the `add -A`.
fn refused_behind_a_link(
    worktree: &Workspace,
    resolution: &DeclaredResolution,
) -> Result<Option<String>, UpstrokeError> {
    use crate::workspace_manager::{DELETED_KEYWORD, RESOLVED_KEYWORD};

    let keyword = match resolution.kind {
        ResolutionKind::Resolved => RESOLVED_KEYWORD,
        ResolutionKind::Deleted if cfg!(windows) => DELETED_KEYWORD,
        ResolutionKind::Deleted => return Ok(None),
    };
    let path = &resolution.path;
    let WayTo::Link(link) = worktree.way_to(path)? else {
        return Ok(None);
    };
    Ok(Some(if cfg!(windows) {
        format!(
            "{path} (declared `{keyword}`, but `{link}` is a link, and Upstroke takes no \
             declaration for a path behind a link on Windows: put a real folder back)"
        )
    } else {
        format!(
            "{path} (declared `{keyword}`, but `{link}` is a link, and Git stages nothing behind \
             a link: put a real folder back and write the file there, or declare the path \
             `{DELETED_KEYWORD}`)"
        )
    }))
}

/// What the worker's manifest resolves in the site's worktree
/// ([`plan_resolutions`]), a declaration whose path lies behind a link refused
/// ([`refused_behind_a_link`]).
///
/// What the manifest governs: the index's unmerged entries, and the entries a
/// previous capture of this generation resolved (a retained retry revising
/// one). When the index holds neither, the manifest is not read, and whatever
/// the file says has no effect on this capture — nor on a later one: the
/// staging removes the worker's manifest whether or not it was read
/// (`candidate_stage`), so that a declaration is applied once, by the capture
/// of the attempt that wrote it.
fn planned_resolutions(
    manager: &WorkspaceManager,
    site: AttemptSite<'_>,
    worktree: &Workspace,
) -> Result<ResolutionPlan, UpstrokeError> {
    let unmerged = manager.unresolved_conflicts(site.slot)?;
    let resolved = manager.resolved_conflicts(site.slot)?;
    if unmerged.is_empty() && resolved.is_empty() {
        return Ok(ResolutionPlan::default());
    }
    let manifest = manager.resolution_manifest(site.slot)?;
    let mut plan = plan_resolutions(&unmerged, &resolved, &manifest);
    let mut staged = Vec::new();
    for resolution in std::mem::take(&mut plan.staged) {
        match refused_behind_a_link(worktree, &resolution)? {
            Some(refusal) => plan.refused.push(refusal),
            None => staged.push(resolution),
        }
    }
    plan.staged = staged;
    Ok(plan)
}

fn capture_tree(
    manager: &WorkspaceManager,
    hooks: &mut dyn TopologyHooks,
    site: AttemptSite<'_>,
) -> Result<Capture, UpstrokeError> {
    // Before any Git runs there, the worktree's `.git` file must still name
    // this run's registration, which is read from files alone. Git obeys the
    // configuration of whatever repository that file names. The questions below
    // run no filter, but one can read an ignore file from the index, and for a
    // blob that is missing there Git starts the program a remote names.
    super::dispatch::read_in_whole_checkout(manager, site.worktree, "the capture", Ok(()))?;
    // What a capture asks Git first is whether a Git repository stands in the
    // worktree (`Workspace::repository_problem`). The question comes before
    // every other Git command because the staging's `git add -A` starts Git
    // inside each repository it meets there, which obeys that repository's own
    // configuration, on the host and after the worker is gone; the reads that
    // open the worktree and the question's own enter no nested repository. A
    // hit stages nothing and reads no manifest.
    let (worktree, answer) = super::dispatch::read_in_whole_checkout(
        manager,
        site.worktree,
        "the capture's read of the repositories in its worktree",
        Workspace::open_work_tree(site.worktree, manager.base()).and_then(|worktree| {
            let answer = worktree.repository_problem()?;
            Ok((worktree, answer))
        }),
    )?;
    let held = match answer {
        RepositoryAnswer::Problem(refusal) => return refused_capture(manager, site, refusal),
        RepositoryAnswer::Held(held) => held,
    };
    // Then whether a path the staging would read is under a filter
    // (`Workspace::filter_problem`), because the `git add -A` runs any clean
    // filter that covers a path. A path the worker declared deleted is only
    // removed, and the staging leaves the manifest itself out, so the
    // conflicts and the manifest are read first, and what holds the manifest's
    // name. A read that fails leaves nothing out, and its error, like a
    // refusal of what the manifest says, is the answer only when no path is
    // under a filter. The staging changes the index both answers were read
    // from, so it asks again (`candidate_stage`), and a hit there is refused
    // the same way with at most the declared resolutions staged, and the
    // changes under a directory the manifest displaced.
    //
    // Four captures leave a manifest standing: one refused before anything is
    // staged, for a repository before the manifest is looked for or for a path
    // under a filter after it was read; one whose manifest is refused, which
    // stages nothing either; one the staging refuses after a declared
    // resolution, which stages at most those and the changes under a directory
    // the manifest displaced; and one that fails before the manifest's
    // removal. A further capture of this worktree would read the manifest
    // again, and the driver makes none — no refusal is resumable and a
    // capture error interrupts the attempt, and each closes the generation
    // (`RESOLUTION_MANIFEST`'s doc, `design/26` §26.4).
    let plan = planned_resolutions(manager, site, &worktree);
    let deleted: Vec<&str> = plan
        .iter()
        .flat_map(|plan| &plan.staged)
        .filter(|resolution| resolution.kind == ResolutionKind::Deleted)
        .map(|resolution| resolution.path.as_str())
        .collect();
    let name = manager.manifest_name(site.worktree);
    // With a declared deletion the staging asks about the untracked files
    // itself, after the deletions and before its first `git add`: a deleted
    // ignore or attributes file can have decided about them, and nothing before
    // that question reads one. A tracked file is asked about here all the same,
    // because each deletion writes the index, and Git can then read it again.
    let deletions_come_first =
        !deleted.is_empty() && plan.as_ref().is_ok_and(|plan| plan.refused.is_empty());
    let held = if deletions_come_first {
        held.recorded_only()
    } else {
        held
    };
    if let Some(refusal) = super::dispatch::read_in_whole_checkout(
        manager,
        site.worktree,
        "the capture's read of the filters in its worktree",
        worktree.filter_problem(
            &held,
            name.as_ref().unwrap_or(&ManifestName::Absent),
            &deleted,
        ),
    )? {
        return refused_capture(manager, site, refusal);
    }
    let plan = plan?;
    name?;
    if !plan.refused.is_empty() {
        return Ok(Capture {
            tree: base_tree(manager, site)?,
            parent: site.base.0.clone(),
            unresolved: plan.refused,
            refused: None,
        });
    }
    let resolutions = plan.staged;
    if let Some(refusal) = manager.candidate_stage(hooks.effects(), site.slot, &resolutions)? {
        return refused_capture(manager, site, refusal);
    }
    if !resolutions.is_empty() {
        let left = manager.unresolved_conflicts(site.slot)?;
        if !left.is_empty() {
            return Err(UpstrokeError::Git {
                message: format!(
                    "the capture staged every declared resolution and the index of {} \
                     still holds unmerged entries: {}",
                    site.worktree.display(),
                    left.join(", ")
                ),
            });
        }
    }
    let tree = manager.candidate_write_tree(hooks.effects(), site.slot)?;
    Ok(Capture {
        tree,
        parent: site.base.0.clone(),
        unresolved: Vec::new(),
        refused: None,
    })
}

/// A worker's run and the outcome its adapter read in the run's output, with the price as unknown
/// if it is no amount. The attempt's settlement, its charge and the live totals all start from
/// that price.
struct Worked<'a> {
    run: &'a AttemptRun,
    outcome: crate::ir::Outcome,
}

impl<'a> Worked<'a> {
    fn parsed(
        adapters: &dyn AdapterSource,
        plan: &AttemptPlan,
        run: &'a AttemptRun,
    ) -> Result<Self, UpstrokeError> {
        let adapter = adapters
            .get(plan.agent.as_str())
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!(
                    "this attempt ran as agent `{}` and no adapter answers to that name",
                    plan.agent.as_str()
                ),
            })?;
        let mut outcome = adapter.parse(&run.worker)?;
        outcome.cost_usd = crate::ir::usable_price(outcome.cost_usd);
        Ok(Self { run, outcome })
    }
}

struct Assessor<'a> {
    manager: &'a WorkspaceManager,
    input_policy: &'a dyn ReviewInputPolicy,
    checkout: &'a std::path::Path,
}

impl Assessor<'_> {
    fn assess(
        &self,
        site: AttemptSite<'_>,
        plan: &AttemptPlan,
        worked: Worked<'_>,
        capture: &Capture,
        diff: &str,
        kind: crate::ir::TaskKind,
    ) -> Result<Assessment, UpstrokeError> {
        let Worked { run, mut outcome } = worked;
        outcome.diff = diff.to_owned();

        // The worker's own end (an error exit, a timeout, a question it asked) is
        // reported as what it is; a completed worker that left conflicted paths is
        // reported as that, before the diff is looked at, since an unresolved capture
        // carries the base's tree and the diff-shaped verdicts would misdescribe it.
        let mut failure = if outcome.status == crate::ir::OutcomeStatus::Completed
            && !capture.unresolved.is_empty()
        {
            Some(crate::engine::classify::unresolved_conflict_failure(
                &capture.unresolved,
            ))
        } else {
            crate::engine::attempt::evaluate_outcome(&outcome, &run.worker)
        };
        // A worktree the capture refused staged nothing, or only the declared
        // resolutions and the changes under a directory the manifest
        // displaced, and the capture carries the base's tree, so its diff is
        // empty and says nothing: the refusal is reported in place of no
        // failure or of the empty diff, the worker's own end stands, and
        // neither the diff's verdicts nor the review-input read is asked of
        // it.
        if let Some(refusal) = &capture.refused {
            if failure
                .as_ref()
                .is_none_or(|failure| failure.kind == crate::ladder::FailureKind::EmptyDiff)
            {
                failure = Some(crate::engine::classify::review_input_failure(
                    refusal.clone(),
                ));
            }
            return Ok(Assessment { outcome, failure });
        }
        if failure.is_none() {
            failure = crate::engine::classify::diff_failure(
                &outcome.diff,
                kind,
                !plan.reviewers.is_empty(),
            );
        }
        if failure.is_none() {
            if let Some(problem) = super::dispatch::read_in_whole_checkout(
                self.manager,
                site.worktree,
                "the attempt's review-input read",
                self.input_policy
                    .problem_in_work_tree(site.worktree, self.checkout, &capture.tree),
            )? {
                failure = Some(crate::engine::classify::review_input_failure(problem));
            }
        }
        Ok(Assessment { outcome, failure })
    }
}

#[derive(Debug, Clone)]
pub struct AttemptJob {
    pub key: crate::topology::registry::TaskKey,
    pub generation: crate::topology::events::GenerationId,
    pub base: crate::topology::events::CommitSha,
    pub slot: Slot,
    pub worktree: PathBuf,
    pub plan: AttemptPlan,
    pub entry: crate::topology::registry::TaskEntry,
    /// The task's human decisions when the attempt was prepared, for its review (J2).
    pub decisions: Vec<String>,
}

impl AttemptJob {
    #[must_use]
    pub fn site(&self) -> AttemptSite<'_> {
        AttemptSite {
            key: self.key,
            generation: self.generation,
            base: &self.base,
            slot: &self.slot,
            worktree: &self.worktree,
        }
    }

    #[must_use]
    pub const fn identities(&self) -> AttemptIdentities {
        AttemptIdentities::new(self.key, self.generation, self.plan.attempt)
    }
}

#[derive(Debug, Clone)]
pub struct Judged {
    pub capture: Capture,
    pub assessed: Assessment,
    pub judgement: Judgement,
}

pub struct Work<'a> {
    pub manager: &'a WorkspaceManager,
    pub hooks: &'a mut dyn TopologyHooks,
    pub runner: &'a dyn Runner,
    pub standing: Standing,
    pub registrar: &'a dyn Registrar,
    pub carried: &'a Carried,
    pub adapters: &'a dyn AdapterSource,
    pub paths: &'a RunPaths,
    pub plans: &'a dyn AttemptPlans,
    pub reviews: &'a dyn ReviewPasses,
    pub input_policy: &'a dyn ReviewInputPolicy,
}

impl Work<'_> {
    pub fn judge(&mut self) -> Judge<'_> {
        Judge {
            manager: self.manager,
            hooks: &mut *self.hooks,
            runner: self.runner,
            standing: self.standing,
            registrar: self.registrar,
            carried: self.carried,
            adapters: self.adapters,
            paths: self.paths,
            reviews: self.reviews,
        }
    }
}

/// Runs one attempt's worker and judges what it left. The worker's price is in `spend` as soon as
/// the worker's output is parsed, and each review pass as soon as one of its processes has
/// returned, so a caller that gets an error from a later step still has them.
pub fn attempt_body(
    work: &mut Work<'_>,
    job: &AttemptJob,
    spend: &mut AttemptSpend,
) -> Result<Judged, UpstrokeError> {
    let site = job.site();
    let run = work.judge().run_worker(site, &job.plan)?;
    let worked = Worked::parsed(work.adapters, &job.plan, &run)?;
    spend.worker_reported(worked.outcome.cost_usd);
    let capture = capture_tree(work.manager, &mut *work.hooks, site)?;
    let diff = work
        .manager
        .candidate_diff(site.slot, &capture.parent, &capture.tree)?;
    let assessed = Assessor {
        manager: work.manager,
        input_policy: work.input_policy,
        checkout: work.manager.base(),
    }
    .assess(
        site,
        &job.plan,
        worked,
        &capture,
        &diff,
        job.entry.spec.kind,
    )?;
    let inputs = work.plans.inputs(&InputsRequest {
        entry: &job.entry,
        diff,
        decisions: &job.decisions,
    })?;
    let identities = run.identities;
    let judgement = work.judge().judge_attempt(
        site,
        &job.plan,
        Judging {
            run: &run,
            capture: &capture,
            assessed: &assessed,
        },
        &inputs,
        &move |pass| review::ReviewInvocations {
            pass: identities.review_pass(pass, 0),
            reask: identities.review_reask(pass, 0),
        },
        spend,
    )?;
    Ok(Judged {
        capture,
        assessed,
        judgement,
    })
}

#[cfg(test)]
mod tests;
