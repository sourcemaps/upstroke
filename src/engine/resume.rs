// LEGACY-EFFECT: this module is in the frozen legacy section of
// `effects/allowlist.toml`, which carries its justification.
#![allow(clippy::disallowed_methods)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::agent::proc::NoHooks;
use crate::agent::{AdapterSource, BuiltinAdapters};
use crate::capacity;
use crate::config;
use crate::error::UpstrokeError;
use crate::events::{self, EventBody, EventLog, RunState, TaskState};
use crate::interaction::{self, RealSleeper};
use crate::ir::{Answer, Plan, QuestionId, ResolvedEffortPolicy};
use crate::ladder::FailureKind;
use crate::rundir::{self, RunLock, RunPaths, WorktreeLock};
use crate::runner::Runner;
use crate::runner::host::{Contained, HostRunner, contain_write_command};
use crate::util;
use crate::workspace::{KEPT_PIN_SUFFIX, KeptCopies, KeptPin, Workspace};

use super::coordinator::{Run, prepared_pin_ref};
use super::options::{Harness, ResumeOptions, RunOptions};
use super::preflight::{
    Preflight, Recorded, RecordedRouting, chain_summaries, normalized_plan_bytes,
    preflight_with_recorded, validate_inputs,
};
use super::report::{RunReport, last_reason};
use super::run_exclusion::{
    make_missing_run_exclusion, refuse_a_private_folder_in_the_checkout, refuse_links_on_the_way,
};
use super::topology::recover::RootDerived;
use crate::topology::effects::EventSite;

/// Resumes a run with the built-in adapters.
///
/// # Errors
///
/// What [`resume_harness`] refuses or fails with.
pub fn resume(opts: &ResumeOptions) -> Result<RunReport, UpstrokeError> {
    resume_with(opts, &BuiltinAdapters)
}

/// Resumes a run with the caller's own adapters.
///
/// # Errors
///
/// What [`resume_harness`] refuses or fails with.
pub fn resume_with(
    opts: &ResumeOptions,
    adapters: &dyn AdapterSource,
) -> Result<RunReport, UpstrokeError> {
    resume_harness(opts, &Harness::new(adapters))
}

/// Resumes a run with the caller's own harness.
///
/// The folder the run recorded is compared before this resume takes its worktree lease or run lock
/// or writes anything. Preparing an amendment offer may already have taken and released an
/// observation lock. The folder is compared with [`ResumeOptions::private_root`], or with the one
/// today's home gives when that is `None`.
///
/// # Errors
///
/// [`UpstrokeError::Refused`] when the run recorded another folder, or when no private root is
/// given and there is no usable home folder. Otherwise what stops the resume itself: an unknown or
/// finished run, a changed plan or configuration, a lock another process holds, or a failure of
/// Git, an agent or the file system.
///
/// Schema-4 resume can refuse the public or private layout, the checkout-root ignore entry, or
/// recorded recovery operands. Some checks run after lock acquisition, and recorded-operand refusals
/// can occur after recovery has written to the log.
pub fn resume_harness(
    opts: &ResumeOptions,
    harness: &Harness<'_>,
) -> Result<RunReport, UpstrokeError> {
    // An id is looked up once: for an amendment when the offer was read, otherwise here. The
    // beginning of an id can lead to another run when the checkout changes between two lookups, and
    // the resume or its refusal would then be about that run.
    let looked_up = opts.with_full_id()?;
    let opts = looked_up.as_ref().unwrap_or(opts);
    let Some(given) = &opts.private_root else {
        let (opts, root) = super::topology::prelock::under_todays_home(opts)?;
        return resume_from(&opts, harness, root);
    };
    // `route_resume` compares a run of schema 4 with the given root itself; an older one is
    // compared here.
    match super::topology::entry::route_resume(opts)? {
        None => {
            let opts = super::topology::prelock::older_run_under_given_root(opts, given)?;
            resume_from(&opts, harness, None)
        }
        root => resume_from(opts, harness, root),
    }
}

/// Resumes the run from the one reading of its log that chose it. `root` is what
/// [`route_resume`](super::topology::entry::route_resume) answered, and `None` means a run of
/// the sequential engine. The log is not read again to decide the folder, because it lies in
/// the checkout and can have changed since.
fn resume_from(
    opts: &ResumeOptions,
    harness: &Harness<'_>,
    root: Option<RootDerived>,
) -> Result<RunReport, UpstrokeError> {
    if let Some(root) = root {
        let _contained = contain_write_command(&mut NoHooks)?;
        refuse_links_on_the_way(&opts.repo_root, Some(root.run_id()))?;
        // Keep the recorded path for the checkout-containment check after `verify`.
        let private_dir = root.private_dir().to_path_buf();
        let prepared = super::topology::entry::prepare_resume(opts, harness, root)?;
        let verified = prepared.verify(opts)?;
        let workspace = Workspace::open(&opts.repo_root)?;
        refuse_a_private_folder_in_the_checkout(&workspace, &private_dir)?;
        make_missing_run_exclusion(&workspace, &opts.repo_root, || {
            workspace.ensure_run_exclusions()
        })?;
        let repository = workspace.recorded_objects_scope(Some(verified.private_root()))?;
        return verified.run(opts, harness, repository);
    }
    if !opts.resumes_a_legacy_run() {
        // Not looked up again: `opts` names the run whose log was read.
        let log = rundir::public_dir(&opts.repo_root, &opts.run_id).join(rundir::EVENT_LOG);
        return Err(UpstrokeError::Refused {
            message: format!(
                "`{}` isn't the log of a schema 4 run. It is from an older build (event schema 1 \
                 to 3), and this version doesn't resume such a run. Start a new run. This command \
                 started no worker and wrote nothing.",
                log.display()
            ),
        });
    }
    let home_root;
    let private_root: &Path = match &opts.private_root {
        Some(root) => root,
        None => {
            home_root = super::topology::prelock::home_private_root()?;
            &home_root
        }
    };
    let repository =
        Workspace::open(&opts.repo_root)?.recorded_objects_scope(Some(private_root))?;
    resume_harness_on(opts, harness, &HostRunner::for_legacy_workspace(repository))
}

pub(super) fn resume_harness_on(
    opts: &ResumeOptions,
    harness: &Harness<'_>,
    runner: &dyn Runner,
) -> Result<RunReport, UpstrokeError> {
    resume_contained(opts, harness, runner, || {
        contain_write_command(&mut NoHooks)
    })
}

pub(super) fn resume_contained(
    opts: &ResumeOptions,
    harness: &Harness<'_>,
    runner: &dyn Runner,
    contain: impl FnOnce() -> Result<Contained, UpstrokeError>,
) -> Result<RunReport, UpstrokeError> {
    let contained = contain()?;
    resume_harness_inner_on(opts, harness, runner, &contained).map(|(report, _)| report)
}

#[cfg(test)]
pub(super) fn resume_harness_inner(
    opts: &ResumeOptions,
    harness: &Harness<'_>,
) -> Result<(RunReport, RunState), UpstrokeError> {
    let contained = crate::runner::host::contain_write_command(&mut crate::agent::proc::NoHooks)?;
    let repository =
        Workspace::open(&opts.repo_root)?.recorded_objects_scope(opts.private_root.as_deref())?;
    resume_harness_inner_on(
        opts,
        harness,
        &crate::runner::host::HostRunner::for_legacy_workspace(repository),
        &contained,
    )
}

/// The resume as most tests of the engine ask for it. With no private root given it goes on in
/// the folder the log records and does not compare that folder with today's home, because a test
/// cannot set a home folder in its own process.
#[cfg(test)]
pub(super) fn resume_harness_where_recorded(
    opts: &ResumeOptions,
    harness: &Harness<'_>,
) -> Result<RunReport, UpstrokeError> {
    if opts.private_root.is_some() {
        return resume_harness(opts, harness);
    }
    let root = super::topology::entry::route_resume(opts)?;
    resume_from(opts, harness, root)
}

/// [`resume_from`] after the log of an older run was read, for a test in which the folder of that
/// run is gone by then.
#[cfg(test)]
pub(super) fn resume_from_an_older_log(
    opts: &ResumeOptions,
    harness: &Harness<'_>,
) -> Result<RunReport, UpstrokeError> {
    resume_from(opts, harness, None)
}

pub(super) fn resume_harness_inner_on(
    opts: &ResumeOptions,
    harness: &Harness<'_>,
    runner: &dyn Runner,
    _contained: &crate::runner::host::Contained,
) -> Result<(RunReport, RunState), UpstrokeError> {
    let run_id = rundir::resolve_run_id(&opts.repo_root, &opts.run_id)?;
    // A private root stands here only with the full id of the run it was compared for. When that
    // run's folder is gone by now, the same id can be the beginning of another run's.
    if opts.private_root.is_some() && run_id != opts.run_id {
        return Err(UpstrokeError::Resume {
            run_id: opts.run_id.clone(),
            message: format!(
                "the folder of this run is gone since this resume checked it, and the id now \
                 leads to the run `{run_id}`. No agent was started and no event was written. To \
                 go on with that run, resume it by its full id."
            ),
        });
    }
    let public = rundir::public_dir(&opts.repo_root, &run_id);
    let refuse = |message: String| UpstrokeError::Resume {
        run_id: run_id.clone(),
        message,
    };
    let events_path = public.join(rundir::EVENT_LOG);

    // This unlocked header read only selects the inputs for read-only refusal.
    // Resume adopts the authoritative log only after both leases are held below.
    let mut header_warnings = Vec::new();
    let header_events = events::read_all(&events_path, &mut header_warnings)?;
    let header = events::started_of(&header_events, &events_path)?;
    let header_schema = events::ensure_supported_schema(header, &header_events, &events_path)?;

    let mut run_opts = RunOptions::new(
        opts.repo_root.join(&header.plan_path),
        opts.repo_root.clone(),
    );
    run_opts.config_path = opts
        .config_path
        .clone()
        .or_else(|| header.config_path.as_ref().map(|p| opts.repo_root.join(p)));
    run_opts.pools_path = opts.pools_path.clone();
    run_opts.interaction = opts.interaction;
    run_opts.attempt_timeout = opts.attempt_timeout;
    run_opts.defer_backoff = opts.defer_backoff;
    run_opts.max_defers = opts.max_defers;
    run_opts.private_root = opts.private_root.clone();
    run_opts.wait_on_block = opts.wait_on_block;
    run_opts.budget_usd = opts.budget_usd;
    let wait_on_block = opts.wait_on_block;

    // This run's ceilings were fixed when it started. Today's `[engine]` keys
    // are read for the same reason today's gates are — the file is what is
    // here — but a value this engine cannot honour is a statement about some
    // future run, not an instruction to this one, so it warns rather than
    // stranding a run whose only fault is that someone edited a file it reads.
    let limits = config::EngineLimits::for_resume(
        header_schema,
        events::recorded_gates(&header_events).is_some(),
    );
    let validated = validate_inputs(&run_opts, limits)?;
    if let Some(limit) = opts.budget_usd {
        config::check_budget("--budget", limit)
            .map_err(|message| UpstrokeError::Refused { message })?;
    }

    let workspace = Workspace::open(&opts.repo_root)?;
    let worktree_git_dir = workspace.worktree_git_dir()?;
    // Acquire the physical worktree before the per-run lease, as a fresh run
    // does. Success grants this conductor ownership of the shared Git state;
    // a competing holder is refused before replay or branch mutation. Keep
    // both guards for the whole resume and release them in reverse order on
    // return or unwinding. The OS releases primary holds if the process dies;
    // the lock implementation also refuses while prior agents are cleaning up.
    let _worktree_lock = WorktreeLock::acquire_in(workspace.root(), &worktree_git_dir)?;

    // Claim the run before acting on its log, so two resumes cannot race into
    // the same branch. The lock is in the known public directory; the private
    // directory comes from the authoritative run_started read under this hold.
    let _lock = RunLock::acquire(&public)?;
    let _cleanup_scope = _lock.enter_cleanup_scope();

    let mut warnings = Vec::new();
    let events = events::read_all(&events_path, &mut warnings)?;
    let started = events::started_of(&events, &events_path)?;
    let effective_schema = events::ensure_supported_schema(started, &events, &events_path)?;
    // The folder was accepted by a reading before `header`, and `header` chose the inputs above.
    // All three have to hold the same opening record, because an older log has no digest to ask.
    let accepted = opts.accepted_opening.as_ref().unwrap_or(header);
    if started != header || started != accepted {
        return Err(refuse(
            "this run's opening record changed after this resume first read it. No agent was \
             started and no event was written. Preserve this log for recovery and start a new run \
             rather than continuing against a record that moved."
                .to_owned(),
        ));
    }
    // The log lies in the checkout, and this reading under the locks is the one the resume goes
    // on with.
    if let Some(root) = &opts.private_root {
        let recorded = Path::new(&started.private_dir);
        let private = RunPaths::with_private_root(&opts.repo_root, &run_id, root).private;
        if recorded != private {
            return Err(refuse(format!(
                "this run's opening record names `{}` as its private folder, and this resume was \
                 to go on in `{}`. Either the record changed while the resume was waiting for the \
                 worktree lease, or the caller named another private root. No agent was started \
                 and no event was written. Preserve this log for recovery and start a new run.",
                recorded.display(),
                private.display()
            )));
        }
    }
    let analysis = validated.confirm_under_lease(
        &run_opts,
        config::EngineLimits::for_resume(
            effective_schema,
            events::recorded_gates(&events).is_some(),
        ),
    )?;
    let recorded_normalized_plan_digest = events::recorded_normalized_plan_digest(&events);
    let frozen_plan_path = public.join(rundir::PLAN);
    let frozen_plan_bytes = fs::read(&frozen_plan_path).map_err(|source| UpstrokeError::Io {
        path: frozen_plan_path.clone(),
        source,
    })?;
    let frozen_plan_digest = events::normalized_plan_digest(&frozen_plan_bytes);
    if let Some(recorded) = recorded_normalized_plan_digest {
        if frozen_plan_digest != recorded {
            return Err(refuse(format!(
                "the exact bytes at {} no longer match this run's recorded normalized-plan digest ({recorded}, now {frozen_plan_digest}). Restore the frozen snapshot or start a new run.",
                frozen_plan_path.display()
            )));
        }
    }
    if let Some(failure) = events::legacy_unsettled_failure(started.schema, &events) {
        let detail = match failure.kind {
            events::LegacyUnsettledFailureKind::MissingDecision => {
                "without its durable ladder or parking decision"
            }
            events::LegacyUnsettledFailureKind::MissingSpendParking => {
                "after raising an ApproveSpend question but before durably parking the task"
            }
        };
        return Err(refuse(format!(
            "legacy event schema {} records failed attempt {} for `{}` on rung {} {detail}. The old writer may have stopped between two appends, so resuming could repeat paid work, choose the wrong rung, or bypass required spend approval. Preserve this log for recovery and start a new run rather than guessing.",
            started.schema, failure.attempt, failure.task, failure.rung,
        )));
    }
    // The preflight takes these by value, and the replay below takes the events, so each is
    // copied out once.
    let recorded_gates = events::recorded_gates(&events).cloned();
    let recorded_reviews = events::recorded_reviews(&events).cloned();
    let recorded_chains = events::recorded_chains(&events).cloned();
    let recorded_structure = started.chains.clone();
    let recorded_effort_policy = events::recorded_effort_policy(&events);
    // The preflight takes the recorded values, so what the log lacks is noted before it.
    let complete_reviews_missing = events::recorded_complete_reviews(&events).is_none();
    let reviews_missing = recorded_reviews.is_none();
    let gates_missing = recorded_gates.is_none();
    let chains_missing = recorded_chains.is_none();
    let legacy_review_timeout_missing = recorded_reviews
        .as_ref()
        .is_some_and(|plan| plan.pass_timeout_secs.is_none());

    let Preflight {
        analysis,
        caps,
        review_plan,
        review_pass_timeout,
        gates,
        gate_cmds,
        warnings: preflight_warnings,
        mode,
        notifiers,
        budgets,
    } = preflight_with_recorded(
        &run_opts,
        harness,
        runner,
        analysis,
        Recorded {
            reviews: recorded_reviews,
            gates: recorded_gates,
            legacy_review_timeout_missing,
            gates_from_config: started.gates_from_config,
            routing: Some(RecordedRouting {
                run_id: run_id.clone(),
                structure: recorded_structure,
                bindings: recorded_chains,
            }),
        },
    )?;
    if reviews_missing {
        warnings.push(
            "this run's log predates the review record (step 9), so who reviews was re-derived \
             from today's config rather than read from the run — earlier tasks may have been \
             judged differently"
                .to_owned(),
        );
    }
    if gates_missing {
        let names_now: Vec<String> = gates.iter().map(|gate| gate.name.clone()).collect();
        if names_now != started.gates {
            warnings.push(format!(
                "this run's log predates the gate record, so its gates were re-derived from \
                 today's config — and the gate names have moved, so the tasks it already \
                 committed were verified differently: it recorded [{}], today resolves [{}]",
                render_names(&started.gates),
                render_names(&names_now),
            ));
        } else if !names_now.is_empty() {
            warnings.push(format!(
                "this run's log predates the gate record, so its gates were re-derived from \
                 today's config rather than rebuilt from the run. The names still match what it \
                 recorded ([{}]), but a log this old cannot show whether a command behind one of \
                 them changed",
                render_names(&names_now),
            ));
        }
    }
    let current_effort_policy = analysis.config.resolved_effort_policy();
    let effort_policy = recorded_effort_policy.unwrap_or(current_effort_policy);
    match recorded_effort_policy {
        None => warnings.push(
            "this run's log predates the effort-policy record, so implementation and review \
             effort were re-derived from today's config rather than read from the run — earlier \
             attempts may have used a different effort standard"
                .to_owned(),
        ),
        Some(recorded) if recorded != current_effort_policy => warnings.push(format!(
            "today's effort policy ({}) differs from the one this run recorded ({}). This \
             resume keeps the recorded policy so one run has one execution and review standard. \
             Start a new run to adopt today's policy.",
            render_effort_policy(current_effort_policy),
            render_effort_policy(recorded),
        )),
        Some(_) => {}
    }
    warnings.extend(preflight_warnings);

    if analysis.plan.source.hash != started.plan_hash {
        return Err(refuse(format!(
            "the plan at {} has changed since this run froze it (recorded {}, now {}). Task \
             progress is recorded per task, so replaying it against a different plan would \
             attribute work to the wrong tasks. Restore the plan, or start a new run.",
            run_opts.plan_path.display(),
            started.plan_hash,
            analysis.plan.source.hash
        )));
    }
    let canonical_plan_bytes = normalized_plan_bytes(&analysis.plan, &frozen_plan_path)?;
    let canonical_plan_digest = events::normalized_plan_digest(&canonical_plan_bytes);
    let established_normalized_plan_digest = if let Some(recorded) = recorded_normalized_plan_digest
    {
        if canonical_plan_digest != recorded {
            return Err(refuse(format!(
                "the validated source plan now normalizes to digest {canonical_plan_digest}, but this run recorded {recorded}. Restore the source plan semantics or start a new run."
            )));
        }
        None
    } else {
        if canonical_plan_bytes != frozen_plan_bytes {
            return Err(refuse(format!(
                "legacy frozen plan {} does not exactly match the canonical serialization of the validated source plan. Refusing to bless a mutable legacy snapshot during the schema-3 upgrade; restore it or start a new run.",
                frozen_plan_path.display()
            )));
        }
        Some(frozen_plan_digest)
    };

    let task_ids: Vec<String> = analysis
        .plan
        .tasks
        .iter()
        .map(|task| task.id.to_string())
        .collect();
    let replayed = events::replay(events, task_ids, &events_path)?;
    let started = &replayed.started;

    match replayed.state.finished.as_ref().map(|f| &f.outcome) {
        Some(events::RunOutcome::Complete) => {
            return Err(refuse(
                "this run already completed; there is nothing left to continue".to_owned(),
            ));
        }
        Some(events::RunOutcome::Halted) => {
            return Err(refuse(format!(
                "this run halted at `{}` under `on_task_failure = \"halt\"`. Nothing can run \
                 while it is halted — fix what failed and start a new run.",
                replayed.state.halted_at.as_deref().unwrap_or("?")
            )));
        }
        Some(events::RunOutcome::Parked | events::RunOutcome::BudgetExceeded) | None => {}
    }

    let defect_questions: BTreeSet<QuestionId> = replayed
        .events
        .iter()
        .filter_map(|event| match &event.body {
            EventBody::DesignDefect { data } => Some(data.question.clone()),
            _ => None,
        })
        .collect();
    let missing_answer_defects: Vec<_> = replayed
        .state
        .questions
        .iter()
        .filter_map(|record| {
            let answer = record.answer.as_ref()?;
            (!defect_questions.contains(&record.question.id)).then(|| {
                (
                    record.question.id.clone(),
                    util::head(record.question.context.trim(), 600),
                    match answer {
                        Answer::Answered { text } => text.clone(),
                        _ => "declined".to_owned(),
                    },
                )
            })
        })
        .collect();
    let decline_halt_policies: BTreeMap<_, _> = replayed
        .events
        .iter()
        .filter_map(|event| match &event.body {
            EventBody::QuestionAnswered { data } if data.answer == Answer::Declined => {
                Some((data.question.clone(), data.decline_halts_run))
            }
            _ => None,
        })
        .collect();
    let mut declined_questions = Vec::new();
    for record in replayed
        .state
        .questions
        .iter()
        .filter(|record| record.answer.as_ref() == Some(&Answer::Declined))
    {
        let affected: Vec<_> = record
            .question
            .affected_tasks
            .iter()
            .filter(|task_id| {
                replayed
                    .state
                    .index_of(task_id.as_str())
                    .is_some_and(|index| {
                        matches!(
                            replayed.state.states.get(index),
                            Some(TaskState::AwaitingInput(open)) if open == &record.question.id
                        )
                    })
            })
            .cloned()
            .collect();
        if affected.is_empty() {
            continue;
        }
        let Some(halts_run) = decline_halt_policies
            .get(&record.question.id)
            .copied()
            .flatten()
        else {
            return Err(refuse(format!(
                "legacy declined answer {} stopped before settling its affected task, but the log does not record the contemporaneous on_task_failure policy. Today's config cannot safely decide an old answer; preserve this log for recovery and start a new run.",
                record.question.id
            )));
        };
        declined_questions.push((record.question.id.clone(), affected, halts_run));
    }

    let paths = match &opts.private_root {
        Some(root) => RunPaths::with_private_root(&opts.repo_root, &run_id, root),
        None => RunPaths::from_parts(public, PathBuf::from(&started.private_dir)),
    };
    paths.create()?;

    let reclaimed = workspace.reclaim_gate_workspaces(&paths.gate_worktrees())?;
    if reclaimed > 0 {
        warnings.push(format!(
            "reclaimed {reclaimed} gate/review snapshot worktree(s) left by the interrupted run"
        ));
    }
    workspace.ensure_execution_prerequisites()?;
    workspace.ensure_run_exclusions()?;
    if !workspace.branch_exists(&started.branch)? {
        return Err(refuse(format!(
            "the run branch `{}` no longer exists. Its commits are what this run's record \
             refers to; without it there is nothing to continue onto.",
            started.branch
        )));
    }
    if workspace.current_branch()? != started.branch {
        if !workspace.is_clean()? {
            return Err(refuse(format!(
                "you have uncommitted changes and are not on `{}`. Commit or stash them, then \
                 resume — switching branches over them would lose work that is not this run's \
                 to discard. upstroke compares the checkout with the objects the repository \
                 records, never with what `git replace` substitutes for them, so \
                 `git --no-replace-objects -c core.useReplaceRefs=false status` lists what \
                 it found; plain `git status` can report the checkout clean when a \
                 replacement changes what HEAD holds (`git replace -l` lists them).",
                started.branch
            )));
        }
        workspace.switch_branch(&started.branch)?;
    }

    let recorded_head =
        last_committed_sha(&replayed.events).unwrap_or_else(|| started.base_sha.clone());
    let mut head = workspace.head_sha_full()?;

    let mut adopted = None;
    if let Some((task, message, prepared)) = unrecorded_commit(&replayed, &analysis.plan) {
        let Some(prepared) = prepared else {
            if head != recorded_head {
                return Err(refuse(format!(
                    "`{}` is at {head}, but the successful legacy settlement for `{task}` did \
                     not record an exact prepared commit. Refusing to adopt a commit by subject \
                     alone; move the branch back to {recorded_head}, or start a new run.",
                    started.branch
                )));
            }
            return Err(refuse(format!(
                "the successful legacy settlement for `{task}` has no exact prepared commit. \
                 It cannot be replayed safely; preserve this log for recovery and start a new run."
            )));
        };
        if prepared.parent_sha != recorded_head
            || prepared.message != message
            || !workspace.prepared_commit_matches(&prepared)?
        {
            return Err(refuse(format!(
                "the recorded prepared commit for `{task}` does not match its task, parent, or \
                 Git object. Refusing to publish or adopt it; preserve the log for recovery."
            )));
        }
        let observed_branch_ref = workspace.current_branch_ref()?;
        if observed_branch_ref != prepared.branch_ref {
            return Err(refuse(format!(
                "HEAD is on `{observed_branch_ref}`, not the prepared commit's recorded branch \
                 `{}`; refusing prepared recovery.",
                prepared.branch_ref
            )));
        }

        if head == prepared.parent_sha {
            if workspace.prepared_pin_target(&prepared.pin_ref)?.as_deref()
                != Some(prepared.commit_sha.as_str())
            {
                return Err(refuse(format!(
                    "the recorded prepared commit for `{task}` is not pinned by `{}`. Refusing \
                     to publish an unprotected or substituted object; preserve the log for recovery.",
                    prepared.pin_ref
                )));
            }
            workspace.advance_prepared_commit(&prepared.branch_ref, &prepared)?;
            head = prepared.commit_sha;
            warnings.push(format!(
                "published prepared commit {head} for `{task}` after the run stopped between \
                 settlement and the branch update"
            ));
            adopted = Some((task, message));
        } else if head == prepared.commit_sha {
            match workspace.prepared_pin_target(&prepared.pin_ref)? {
                Some(target) if target == prepared.commit_sha => {
                    workspace.remove_prepared_pin(&prepared)?;
                }
                Some(target) => {
                    return Err(refuse(format!(
                        "prepared ref `{}` points at {target}, not the recorded commit {}; \
                         refusing to delete or adopt a substituted object.",
                        prepared.pin_ref, prepared.commit_sha
                    )));
                }
                None => {}
            }
            warnings.push(format!(
                "adopted commit {head} as `{task}` from its exact prepared identity after the \
                 run stopped before recording it"
            ));
            adopted = Some((task, message));
        }
    }

    if adopted.is_none() && head != recorded_head {
        return Err(refuse(format!(
            "`{}` is at {head}, but this run's record ends at {recorded_head}. Something \
             committed, reset, or rebased the branch after the run stopped, so replaying the \
             log would describe work that is no longer what is on the branch. Move the branch \
             back to {recorded_head} — `git update-ref refs/heads/{} {recorded_head}` moves it \
             and leaves the checkout, which may hold an interrupted attempt's output, as it \
             is — or start a new run.",
            started.branch, started.branch
        )));
    }

    for interrupted in replayed.state.interrupted_attempts() {
        #[expect(
            clippy::expect_used,
            reason = "interrupted_attempts() yields tasks of this same replayed state"
        )]
        let task_index = replayed
            .state
            .index_of(&interrupted.task)
            .expect("an interrupted task belongs to the replayed plan");
        let pin_ref = prepared_pin_ref(&run_id, task_index, interrupted.flight.attempt);
        if workspace.prepared_pin_target(&pin_ref)?.is_some() {
            workspace.remove_orphan_prepared_pin(&pin_ref)?;
            warnings.push(format!(
                "removed orphan prepared commit pin `{pin_ref}` for interrupted attempt {}",
                interrupted.flight.attempt
            ));
        }
    }

    let in_flight = replayed.state.interrupted_attempts();
    let discarded = workspace.uncommitted_summary().map_err(|error| {
        let [attempt] = in_flight.as_slice() else {
            return error;
        };
        let Some(task_index) = replayed.state.index_of(&attempt.task) else {
            return error;
        };
        let number = attempt.flight.attempt;
        refuse(format!(
            "attempt {number} of `{}` is in flight, and listing this checkout's uncommitted \
             paths stopped: {error}. Nothing was discarded: whatever the attempt left stays in \
             the checkout, and `git clean` or `git reset --hard` would lose any of it that no \
             kept pin holds. Fix that first (for a clean or smudge filter, remove the attribute \
             that sets it, after copying out anything to keep), and then resume: the resume \
             discards none of it before `{}{KEPT_PIN_SUFFIX}` and a copy of that pin it writes \
             in {} hold it.",
            attempt.task,
            prepared_pin_ref(&run_id, task_index, number),
            paths.public.display()
        ))
    })?;
    let mut guarded = None;
    if !discarded.is_empty() {
        match in_flight.as_slice() {
            [] => {}
            [attempt] => {
                let Some(task_index) = replayed.state.index_of(&attempt.task) else {
                    return Err(refuse(format!(
                        "the attempt in flight names task `{}`, which this run's plan does not \
                         have; nothing was discarded",
                        attempt.task
                    )));
                };
                let number = attempt.flight.attempt;
                let pin_ref = format!(
                    "{}{KEPT_PIN_SUFFIX}",
                    prepared_pin_ref(&run_id, task_index, number)
                );
                let branch_ref = format!("refs/heads/{}", started.branch);
                let message = format!("[upstroke] kept: {} attempt {number}", attempt.task);
                let stem = format!("kept-{task_index}-{number}");
                let copies = KeptCopies {
                    directory: &paths.public,
                    stem: &stem,
                };
                let pin = KeptPin {
                    branch_ref: &branch_ref,
                    message: &message,
                    pin_ref: &pin_ref,
                };
                let held = workspace
                    .discard_into_kept_pin(&pin, &head, &copies)
                    .map_err(|error| {
                        refuse(format!(
                            "attempt {number} of `{}` left {} uncommitted path(s) in this \
                             checkout, and keeping them before the discard stopped: {error}. \
                             Nothing that `{pin_ref}` and its copy in {} do not hold was \
                             discarded. Resume once that is fixed, and the resume completes \
                             the discard.",
                            attempt.task,
                            discarded.len(),
                            paths.public.display()
                        ))
                    })?;
                guarded = Some((attempt.task.clone(), number, pin_ref, held));
            }
            more => {
                return Err(refuse(format!(
                    "the log records {} attempts in flight, and the legacy coordinator runs one \
                     at a time; nothing was discarded",
                    more.len()
                )));
            }
        }
    }

    let mut kept = Vec::new();
    for (task_index, progress) in replayed.state.progress.iter().enumerate() {
        for attempt in 1..=progress.attempts {
            let kept_pin = format!(
                "{}{KEPT_PIN_SUFFIX}",
                prepared_pin_ref(&run_id, task_index, attempt)
            );
            if workspace.prepared_pin_target(&kept_pin)?.is_some() {
                kept.push(format!("`{kept_pin}`"));
            }
        }
    }

    if guarded.is_none()
        && replayed.state.budget_stop.is_some()
        && !discarded.is_empty()
        && has_unsettled_interruption(&replayed.events)
    {
        return Err(refuse(format!(
            "the prior resume stopped at a budget ceiling after an interrupted attempt with {} \
             uncommitted path(s) in this checkout; nothing was discarded so preserved operator \
             files are neither deleted nor committed as task output (if a rejected retry also ran \
             before the budget stop, its edits are listed here too): {}. Move, revert, or remove \
             them (do not commit them on the run branch, because resume requires HEAD to match \
             the recorded commit; to raise a config ceiling without editing tracked files, pass \
             an external file via `--config`), then resume again.",
            discarded.len(),
            discarded.join(", ")
        )));
    }
    let discarded: Vec<String> = match &guarded {
        Some((.., held)) => discarded
            .into_iter()
            .filter(|path| !held.left_in_place.contains(path))
            .collect(),
        None => discarded,
    };
    if !discarded.is_empty() {
        warnings.push(format!(
            "discarded {} uncommitted path(s) left by the interrupted run: {}",
            discarded.len(),
            discarded.join(", ")
        ));
        if guarded.is_none() {
            workspace.discard_uncommitted()?;
        }
    }
    if !kept.is_empty() {
        warnings.push(format!(
            "the worker output of the attempt(s) a worktree-registry refusal, an error or an \
             interruption stopped before settlement is kept, and no resume removes it: {}. Each \
             pin is a commit on the HEAD its output was captured \
             on. To take the output back as the repository records it — its index exactly, its \
             working files through the checkout's own end-of-line and filter conversions, so \
             compare their bytes before relying on them — deletions included, and not as \
             `git replace` substitutes for it: while HEAD is still the pin's parent, \
             `git --no-replace-objects -c core.useReplaceRefs=false restore --source=<pin> \
             --staged --worktree -- .` from the checkout's root; on a later HEAD, \
             `git --no-replace-objects -c core.useReplaceRefs=false cherry-pick --no-commit \
             <pin>`, and before removing the pin check what it staged (`git diff --cached`), \
             because a configured merge driver can make it succeed having applied none of the \
             kept change. A pin whose parent is neither HEAD nor one of its ancestors was captured \
             while another Git client had moved the branch: the restore still takes back exactly \
             the tree it holds. `git update-ref -d <pin>` removes the pin, and every later resume \
             then stops naming it",
            kept.join(", ")
        ));
    }
    if let Some((task, number, pin_ref, held)) = &guarded {
        if let (Some(_), Some(copy)) = (&held.kept, &held.copy) {
            let shown = copy
                .strip_prefix(workspace.root())
                .unwrap_or(copy.as_path());
            if let Some(from) = &held.restored_from {
                warnings.push(format!(
                    "`{pin_ref}` was missing when the resume found what attempt {number} of \
                     `{task}` left, and it was put back from its copy {} before anything was \
                     discarded",
                    from.display()
                ));
            }
            warnings.push(format!(
                "what attempt {number} of `{task}` left is kept at `{pin_ref}`, and copied outside \
                 every ref to {}: should that pin ever be removed, \
                 `git fetch {} {pin_ref}:{pin_ref}` from the checkout's root puts it back",
                copy.display(),
                shown.display()
            ));
        }
        if !held.left_in_place.is_empty() {
            warnings.push(format!(
                "after the discard, {} uncommitted path(s) remain in this checkout that \
                 `{pin_ref}` does not hold: files no capture could take, files an ignore rule \
                 covered when the leftovers were captured, files written after that capture, or \
                 new files the pin never held. Nothing removed them, and `{task}` runs again with \
                 them in the checkout: {}",
                held.left_in_place.len(),
                held.left_in_place.join(", ")
            ));
        }
    }

    let sleeper = harness.sleeper.unwrap_or(&RealSleeper);
    let default_answers = interaction::answers_for(
        mode,
        paths.answers(),
        wait_on_block.unwrap_or(analysis.config.wait_on_block),
        sleeper,
    );
    let prior_signals = capacity::observe(&replayed.events).exhausted;
    let log = EventLog::open(EventSite::LegacyOpenLog, &paths.events(), &mut warnings)?;
    // The run judges by this plan, and the event below records it.
    let established_reviews = complete_reviews_missing.then(|| review_plan.clone());
    let mut run = Run {
        state: replayed.state,
        analysis: &analysis,
        workspace: &workspace,
        paths,
        log,
        log_hooks: Box::new(crate::events::log::NoEventHooks),
        gate_cmds,
        adapters: harness.adapters,
        runner,
        answers: harness.answers.unwrap_or(default_answers.as_ref()),
        notifiers,
        sleeper,
        caps,
        review_plan,
        effort_policy,
        attempt_timeout: opts.attempt_timeout,
        review_pass_timeout,
        defer_backoff: opts.defer_backoff,
        max_defers: opts.max_defers,
        on_task_failure: analysis.config.on_task_failure,
        budgets,
        ask_before: analysis.config.ask_before,
        run_id,
        branch: replayed.started.branch,
        warnings,
        unanswerable: Vec::new(),
        exhausted_pools: prior_signals,
        preserved_leftovers: guarded
            .as_ref()
            .is_some_and(|(.., held)| !held.left_in_place.is_empty()),
        #[cfg(test)]
        after_candidate_capture: None,
    };
    if let Some((task, message)) = adopted {
        run.emit(EventBody::TaskCommitted {
            task,
            data: events::TaskCommitted {
                sha: head.clone(),
                message,
            },
        })?;
    }
    if effective_schema < events::SCHEMA_VERSION {
        run.emit(EventBody::RunSchemaUpgraded {
            data: events::RunSchemaUpgraded {
                from: effective_schema,
                to: events::SCHEMA_VERSION,
            },
        })?;
    }
    for (question, context, answer) in missing_answer_defects {
        run.emit(EventBody::DesignDefect {
            data: events::DesignDefect {
                question,
                context,
                answer,
                attribution: None,
                citation: None,
            },
        })?;
    }
    for (question, affected, halts_run) in declined_questions {
        for task_id in affected {
            let Some(index) = run.state.index_of(task_id.as_str()) else {
                continue;
            };
            if !matches!(
                run.state.states.get(index),
                Some(TaskState::AwaitingInput(open)) if open == &question
            ) {
                continue;
            }
            let Some(progress) = run.state.progress.get(index) else {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "declined answer {question} names task `{task_id}` at position {index}, \
                         which this run's state does not hold (it holds {})",
                        run.state.progress.len()
                    ),
                });
            };
            let reason = format!("declined at the human rung: {}", last_reason(progress));
            run.fail_task_with_policy(index, FailureKind::Declined, reason, halts_run)?;
        }
    }
    for record in &run.state.questions {
        interaction::write_question(&run.paths.questions(), record)?;
    }

    let interrupted = run.state.interrupted_attempts();
    for attempt in &interrupted {
        run.emit(attempt.event())?;
    }

    run.emit(EventBody::RunResumed {
        data: events::RunResumed {
            head_sha: head,
            interrupted_attempts: u32::try_from(interrupted.len()).unwrap_or(u32::MAX),
            discarded,
            gates: gates_missing.then_some(gates),
            effort_policy: recorded_effort_policy.is_none().then_some(effort_policy),
            reviews: established_reviews,
            chains: chains_missing.then(|| chain_summaries(&analysis)),
            normalized_plan_digest: established_normalized_plan_digest,
        },
    })?;
    // The run holds this list, and the call needs the whole run, so the list is taken out for
    // this one call and given back.
    let prior_signals = std::mem::take(&mut run.exhausted_pools);
    run.emit_capacity_snapshot(&prior_signals)?;
    run.exhausted_pools = prior_signals;
    let report = run.drain_and_report()?;
    Ok((report, run.state))
}

fn render_names(names: &[String]) -> String {
    names.join(", ")
}

fn render_effort_policy(policy: ResolvedEffortPolicy) -> String {
    format!(
        "implementation small={}, mid={}, frontier={}; review={}",
        policy.small, policy.mid, policy.frontier, policy.review
    )
}

fn has_unsettled_interruption(events: &[events::Event]) -> bool {
    for event in events.iter().rev() {
        match &event.body {
            EventBody::TaskCommitted { .. }
            | EventBody::LadderEscalated { .. }
            | EventBody::TaskDeferred { .. }
            | EventBody::TaskFailed { .. }
            | EventBody::TaskParked { .. } => return false,
            EventBody::LadderRetry { data, .. } if !data.resume => return false,
            EventBody::AttemptFinished {
                transition: Some(transition),
                ..
            } if !matches!(
                transition.as_ref(),
                events::AttemptTransition::Retry(retry) if retry.resume
            ) =>
            {
                return false;
            }
            EventBody::AttemptInterrupted { .. } => return true,
            _ => {}
        }
    }
    false
}

fn last_committed_sha(events: &[events::Event]) -> Option<String> {
    events.iter().rev().find_map(|event| match &event.body {
        EventBody::TaskCommitted { data, .. } => Some(data.sha.clone()),
        _ => None,
    })
}

fn unrecorded_commit(
    replayed: &events::Replay,
    plan: &Plan,
) -> Option<(String, String, Option<events::PreparedCommit>)> {
    let EventBody::AttemptFinished {
        task,
        data,
        prepared_commit,
        ..
    } = &replayed.events.last()?.body
    else {
        return None;
    };
    if data.failure.is_some() {
        return None;
    }
    let index = replayed.state.index_of(task)?;
    if replayed.state.states[index] != TaskState::Pending {
        return None;
    }
    let task = plan.tasks.get(index)?;
    Some((
        task.id.to_string(),
        format!("[upstroke] {}: {}", task.id, task.title),
        prepared_commit.as_deref().cloned(),
    ))
}
