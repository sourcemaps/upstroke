#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;
use std::path::PathBuf;

use super::aliasing_and_duplicates::aliases;
use super::tracing::{Killer, Trace, Tracing};
use super::*;
use crate::topology::effects::{EffectSiteId, HookPhase};

fn in_flight_at(events: &[TopologyEvent], at: usize) -> (usize, usize) {
    let mut attempts: BTreeSet<(u32, u32, u32)> = BTreeSet::new();
    let mut sequences: BTreeSet<u32> = BTreeSet::new();
    for event in events.iter().take(at) {
        match &event.body {
            TopologyEventBody::AttemptStarted { data } => {
                attempts.insert((data.key.0, data.generation.0, data.attempt.0));
            }
            TopologyEventBody::AttemptFinished { data } => {
                attempts.remove(&(data.key.0, data.generation.0, data.attempt.0));
            }
            TopologyEventBody::CandidatePrepared { data } => {
                attempts.remove(&(data.key.0, data.generation.0, data.attempt.attempt));
            }
            TopologyEventBody::AttemptInterrupted { data } => {
                attempts.remove(&(data.key.0, data.generation.0, data.attempt.0));
            }
            TopologyEventBody::MergeVerificationStarted { data } => {
                sequences.insert(data.sequence.0);
            }
            TopologyEventBody::MergePrepared { data } => {
                sequences.remove(&data.sequence.0);
            }
            TopologyEventBody::MergeRejected { data } => {
                sequences.remove(&data.sequence.0);
            }
            TopologyEventBody::MergeVerificationUnavailable { data } => {
                sequences.remove(&data.sequence.0);
            }
            TopologyEventBody::MergeVerificationInterrupted { data } => {
                sequences.remove(&data.sequence.0);
            }
            _ => {}
        }
    }
    (attempts.len(), sequences.len())
}

const ADMISSIONS: [&str; 3] = [
    "task_dispatched",
    "attempt_started",
    "merge_verification_started",
];

pub(super) fn run_a_halt_under_every_seed_interrupts_exactly_what_is_in_flight_and_ends_halted() {
    let mut seeds = Vec::new();
    let mut interrupted_total = 0_usize;
    for seed in scheduled_here(0..8, &[0]) {
        let mut wide = durable_halting_on_gamma(&format!("interleaving-st17-halt-{seed}"));
        let double = std::sync::Arc::clone(&wide.env.runner);
        let mut interleaver = Interleaver::new(&double, seed, Adverse::Seeded);
        let mut hooks = wide.env.hooks();
        let pipelines = wide.env.pipelines();
        let progress = wide
            .run
            .run_concurrently(
                &wide.env.seams(),
                &pipelines,
                &mut hooks,
                Some(&mut interleaver),
            )
            .unwrap_or_else(|error| panic!("seed {seed}: {error}"));
        drop(interleaver);
        assert_eq!(outcome_of(&progress), RunOutcome::Halted, "seed {seed}");
        let events = wide.env.durable_events();
        let kinds = kinds_of(&events);
        let halt = position(&kinds, "question_answered", 0);
        let (attempts, verifications) = in_flight_at(&events, halt + 1);
        let after: Vec<&str> = kinds.iter().skip(halt + 1).copied().collect();
        assert!(
            !after.iter().any(|kind| ADMISSIONS.contains(kind)),
            "seed {seed}: nothing admitted after the halting settlement: {after:?}"
        );
        assert_eq!(
            (
                after
                    .iter()
                    .filter(|kind| **kind == "attempt_interrupted")
                    .count(),
                after
                    .iter()
                    .filter(|kind| **kind == "merge_verification_interrupted")
                    .count(),
            ),
            (attempts, verifications),
            "seed {seed}: one interrupted terminal per attempt and verification in flight \
             at the halt: {kinds:?}"
        );
        assert_eq!(kinds.last(), Some(&"run_finished"), "seed {seed}");
        let (found, _) = aliases(&events, &wide.env.runner.ran());
        assert!(found.is_empty(), "seed {seed}: {found:#?}");
        assert!(
            wide.env.runner.endings().iter().all(|(_, ending)| matches!(
                ending,
                crate::engine::topology::scaffold::Ending::Completed
                    | crate::engine::topology::scaffold::Ending::Cancelled
            )),
            "seed {seed}: every process completed or was cancelled after it started"
        );
        let reservations = wide.run.broker_mut().reservations();
        assert!(
            reservations.balances() && reservations.is_empty(),
            "seed {seed}"
        );
        assert!(wide.run.invocations_balance(), "seed {seed}");
        replay_equals_live(&wide);
        interrupted_total += attempts + verifications;
        seeds.push(serde_json::json!({
            "seed": seed,
            "in_flight_at_the_halt": {"attempts": attempts, "verifications": verifications},
            "events": kinds.len(),
        }));
    }
    assert!(
        interrupted_total > 0,
        "some seed halted with work in flight"
    );
    export(
        "seam/ST-17",
        &serde_json::json!({
            "row": "ST-17 (halt)",
            "plan": "alpha, beta, gamma independent; gamma's worker asks and the answer \
                     declines, which halts the run",
            "width": 3,
            "seeds": seeds,
        }),
    );
}

pub(super) fn run_a_budget_stop_under_every_seed_drains_without_cancelling_and_ends_budget_exceeded()
 {
    let tasks = four();
    let mut seeds = Vec::new();
    let mut drained_total = 0_usize;
    for seed in scheduled_here(0..6, &[0]) {
        let mut wide = Wide::started_under(
            &format!("interleaving-st17-budget-{seed}"),
            &tasks,
            3,
            WidePlans::default(),
            holding(&tasks, &[]),
            TIGHT,
        );
        let double = std::sync::Arc::clone(&wide.env.runner);
        let mut interleaver = Interleaver::new(&double, seed, Adverse::Seeded);
        let mut hooks = wide.env.hooks();
        let pipelines = wide.env.pipelines();
        let progress = wide
            .run
            .run_concurrently(
                &wide.env.seams(),
                &pipelines,
                &mut hooks,
                Some(&mut interleaver),
            )
            .unwrap_or_else(|error| panic!("seed {seed}: {error}"));
        drop(interleaver);
        assert_eq!(
            outcome_of(&progress),
            RunOutcome::BudgetExceeded,
            "seed {seed}"
        );
        let events = wide.env.durable_events();
        let kinds = kinds_of(&events);
        let stop = position(&kinds, "budget_exceeded", 0);
        assert_eq!(kinds.last(), Some(&"run_finished"), "seed {seed}");
        let after: Vec<&str> = kinds.iter().skip(stop + 1).copied().collect();
        assert!(
            !after.iter().any(|kind| ADMISSIONS.contains(kind)),
            "seed {seed}: nothing admitted after budget_exceeded: {after:?}"
        );
        assert!(
            !after.iter().any(|kind| {
                *kind == "attempt_interrupted" || *kind == "merge_verification_interrupted"
            }),
            "seed {seed}: a budget stop cancels nothing: {after:?}"
        );
        let (attempts, verifications) = in_flight_at(&events, stop + 1);
        let (left, left_verifying) = in_flight_at(&events, events.len());
        assert_eq!(
            (left, left_verifying),
            (0, 0),
            "seed {seed}: the drain settled the {attempts} attempt(s) and {verifications} \
             verification(s) in flight at the stop, naturally"
        );
        assert!(
            wide.env
                .runner
                .endings()
                .iter()
                .all(|(_, ending)| *ending == crate::engine::topology::scaffold::Ending::Completed),
            "seed {seed}: no process was cancelled"
        );
        let reservations = wide.run.broker_mut().reservations();
        assert!(
            reservations.balances() && reservations.is_empty(),
            "seed {seed}"
        );
        assert!(wide.run.invocations_balance(), "seed {seed}");
        replay_equals_live(&wide);
        drained_total += attempts + verifications;
        seeds.push(serde_json::json!({
            "seed": seed,
            "budget_exceeded_at": stop,
            "run_finished_at": kinds.len() - 1,
            "drained": {"attempts": attempts, "verifications": verifications},
        }));
    }
    assert!(
        drained_total > 0,
        "some seed drained work in flight at the stop"
    );
    export(
        "seam/ST-17",
        &serde_json::json!({
            "row": "ST-17 (budget stop)",
            "plan": "alpha, beta, gamma, delta independent under a run ceiling of $0.40",
            "width": 3,
            "seeds": seeds,
        }),
    );
}

const FINALIZE_CHILD: &str =
    "engine::topology::coordinator::tests::interleaving::finalization_kill_child_at_width_three";

const FINALIZE_SEED: u64 = 13;

fn finishing(halted: bool, tag: &str) -> Wide {
    if halted {
        durable_halting_on_gamma(tag)
    } else {
        let tasks = three();
        Wide::durable(tag, &tasks, 3, WidePlans::default(), holding(&tasks, &[]))
    }
}

fn finish_traced(wide: &mut Wide, killer: Killer) -> (Result<Progress, UpstrokeError>, Vec<Trace>) {
    let double = std::sync::Arc::clone(&wide.env.runner);
    let mut interleaver = Interleaver::new(&double, FINALIZE_SEED, Adverse::Seeded);
    let mut hooks = Tracing::over(&wide.env, killer);
    let traced = hooks.traced.clone();
    let pipelines = wide.env.pipelines();
    let outcome = wide.run.run_concurrently(
        &wide.env.seams(),
        &pipelines,
        &mut hooks,
        Some(&mut interleaver),
    );
    drop(interleaver);
    (outcome, traced.entries())
}

fn after_the_end(trace: &[Trace]) -> Vec<(EffectSiteId, HookPhase)> {
    trace
        .iter()
        .skip_while(|entry| {
            !matches!(
                entry,
                Trace::Appended {
                    kind: "run_finished",
                    ..
                }
            )
        })
        .filter_map(|entry| match entry {
            Trace::Effect(site, phase) => Some((*site, *phase)),
            Trace::Appended { .. } => None,
        })
        .collect()
}

const FIRED: &str = "fired-at";

pub(super) fn run_finalization_kill_child_at_width_three() {
    let dir = PathBuf::from(
        crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_DIR")
            .expect("the parent names the handoff"),
    );
    let halted = match crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_OUTCOME").as_deref() {
        Ok("halted") => true,
        Ok("complete") => false,
        other => panic!("the parent names the outcome: {other:?}"),
    };
    let cell: usize = crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_CELL")
        .expect("the parent names the cell")
        .parse()
        .expect("a cell index");
    let mut wide = finishing(halted, "finalize-kill");
    crate::workspace_manager::fixture::write_file(
        &dir.join(KILL_HANDOFF),
        wide.env.fixture.root.to_string_lossy().as_bytes(),
    );
    let _ = finish_traced(&mut wide, Killer::at(cell).reporting(dir.join(FIRED)));
    panic!("the kill at finalization cell {cell} must have taken this process");
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Settled {
    outcome: serde_json::Value,
    retained_candidates: usize,
    open_questions: usize,
    refs: Vec<String>,
    worktrees: usize,
    execution_root: bool,
}

fn settled_state(env: &crate::engine::topology::scaffold::WideEnv) -> Settled {
    let report: serde_json::Value = serde_json::from_slice(
        &std::fs::read(env.paths.public.join("report.json")).expect("the report exists"),
    )
    .expect("the report parses");
    let namespace = crate::engine::topology::candidate::run_namespace(
        crate::workspace_manager::fixture::RUN_ID,
    );
    let refs = crate::workspace_manager::fixture::git(
        &env.fixture.base,
        &["for-each-ref", "--format=%(refname)", &namespace],
    );
    let listed = crate::workspace_manager::fixture::git(
        &env.fixture.base,
        &["worktree", "list", "--porcelain"],
    );
    Settled {
        outcome: report["outcome"].clone(),
        retained_candidates: report["retained_candidates"].as_array().map_or(0, Vec::len),
        open_questions: report["open_questions"].as_array().map_or(0, Vec::len),
        refs: refs.lines().map(str::to_owned).collect(),
        worktrees: listed
            .lines()
            .filter(|line| line.starts_with("worktree "))
            .count(),
        execution_root: std::fs::symlink_metadata(env.fixture.manager.execution_root()).is_ok(),
    }
}

fn refused_resume(
    env: crate::engine::topology::scaffold::WideEnv,
    tag: &str,
) -> (String, crate::engine::topology::scaffold::WideEnv) {
    let runtime = crate::runner::container::FakeRuntime::new(
        crate::runner::container::runtime::ContainerTrace::default(),
    );
    let liveness = crate::runner::container::FakeOwnerLiveness::new();
    let mut hooks = env.hooks();
    match env.try_resume_over(
        "inc-2",
        RecordingRunner::new(),
        crate::engine::topology::select::Ceiling::unlimited(),
        &crate::engine::topology::scaffold::ResumingOver {
            runtime: &runtime,
            liveness: &liveness,
            preflight: &crate::engine::topology::scaffold::Certifying,
            awaits_release: true,
        },
        &mut hooks,
    ) {
        Ok(_) => panic!("{tag}: a finished run was resumed instead of finalized"),
        Err(failed) => {
            let (error, env) = *failed;
            (error.to_string(), env)
        }
    }
}

struct Planted {
    published: PathBuf,
    partial: PathBuf,
    published_bytes: Vec<u8>,
    partial_bytes: Vec<u8>,
}

impl Planted {
    fn beside(env: &crate::engine::topology::scaffold::WideEnv) -> Self {
        let answers = env.paths.public.join("answers");
        let question = env
            .durable_events()
            .iter()
            .find_map(|event| match &event.body {
                TopologyEventBody::QuestionRaised { data } => Some(data.question.id.clone()),
                _ => None,
            })
            .unwrap_or_else(|| crate::ir::QuestionId("q-after-the-end".to_owned()));
        let published = crate::interaction::answer_path(&answers, &question);
        let partial = answers.join(format!(
            "q-another.json.{}-{}.partial",
            std::process::id(),
            crate::ulid::ulid()
        ));
        crate::workspace_manager::fixture::write_file(
            &published,
            b"{\"answer\":\"answered\",\"text\":\"go ahead\"}",
        );
        crate::workspace_manager::fixture::write_file(
            &partial,
            b"{\"answer\":\"answered\",\"text\":\"half",
        );
        Self {
            published_bytes: std::fs::read(&published).expect("published"),
            partial_bytes: std::fs::read(&partial).expect("staged"),
            published,
            partial,
        }
    }

    #[track_caller]
    fn untouched(&self, tag: &str) {
        assert_eq!(
            std::fs::read(&self.published).expect("still published"),
            self.published_bytes,
            "{tag}: the published answer is byte-identical"
        );
        assert_eq!(
            std::fs::read(&self.partial).expect("still staged"),
            self.partial_bytes,
            "{tag}: the writer-owned residue is byte-identical"
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Parity {
    Even,
    Odd,
}

impl Parity {
    const fn name(self) -> &'static str {
        match self {
            Self::Even => "even",
            Self::Odd => "odd",
        }
    }

    const fn first(self) -> usize {
        match self {
            Self::Even => 0,
            Self::Odd => 1,
        }
    }

    const fn share_of(self, cells: usize) -> usize {
        match self {
            Self::Even => cells.div_ceil(2),
            Self::Odd => cells / 2,
        }
    }
}

pub(super) fn finalization_kill_matrix(halted: bool, parity: Parity) {
    let label = if halted { "halted" } else { "complete" };
    let mut reference = finishing(halted, &format!("interleaving-finalize-{label}"));
    let (outcome, trace) = finish_traced(&mut reference, Killer::default());
    let progress = outcome.unwrap_or_else(|error| panic!("{label}: {error}"));
    assert_eq!(
        outcome_of(&progress),
        if halted {
            RunOutcome::Halted
        } else {
            RunOutcome::Complete
        },
        "{label}"
    );
    let cells = after_the_end(&trace);
    let settled = settled_state(&reference.env);
    assert_eq!(
        (settled.worktrees, settled.execution_root),
        (1, false),
        "{label}: the uninterrupted finalization left the user checkout alone"
    );
    assert_eq!(
        (settled.refs.len(), settled.retained_candidates),
        if halted { (2, 2) } else { (0, 0) },
        "{label}: Complete deletes the candidates refs, Halted retains and lists \
         them: {settled:?}"
    );
    assert!(
        cells.len() >= 6,
        "{label}: the report's four cells and the execution root's two at least: \
         {cells:?}"
    );
    let mut killed = Vec::new();
    for (cell, expected) in cells.iter().enumerate().skip(parity.first()).step_by(2) {
        let tag = format!("{label}, cell {cell} ({} {})", expected.0, expected.1);
        let handoff = crate::engine::topology::scaffold::kill_dir(&format!(
            "interleaving-finalize-{label}-{cell}"
        ));
        let index = cell.to_string();
        let temporary = crate::engine::topology::scaffold::kill_dir("tmp");
        let mut environment = vec![
            ("UPSTROKE_TEST_KILL_DIR", handoff.path().as_os_str()),
            ("UPSTROKE_TEST_KILL_OUTCOME", std::ffi::OsStr::new(label)),
            ("UPSTROKE_TEST_KILL_CELL", std::ffi::OsStr::new(&index)),
        ];
        environment.extend(crate::engine::topology::scaffold::child_temporary_of(
            temporary.path(),
        ));
        let status = crate::workspace_manager::fixture::run_kill_child_within(
            FINALIZE_CHILD,
            &environment,
            crate::engine::topology::scaffold::KILL_CHILD_BOUND,
        )
        .unwrap_or_else(|| panic!("{tag}: the kill child did not end in time"));
        assert!(
            crate::workspace_manager::fixture::died_by_abort(&status),
            "{tag}: the child died by the kill: {status:?}"
        );
        let fired: (EffectSiteId, HookPhase) = serde_json::from_str(
            &std::fs::read_to_string(handoff.path().join(FIRED))
                .unwrap_or_else(|error| panic!("{tag}: no kill was reported: {error}")),
        )
        .expect("the reported cell parses");
        assert_eq!(
            &fired, expected,
            "{tag}: the child died where the reference run consulted that cell"
        );
        let root = std::fs::read_to_string(handoff.path().join(KILL_HANDOFF))
            .unwrap_or_else(|error| panic!("{tag}: no handoff: {error}"));
        let mut env = crate::engine::topology::scaffold::WideEnv::adopted(
            PathBuf::from(root),
            &three(),
            3,
            WidePlans::default(),
        );
        if halted {
            halting(&mut env);
        }
        let log = std::fs::read(&env.log).expect("the killed run's log");
        let kinds = kinds_of(&env.durable_events());
        assert_eq!(
            kinds.last(),
            Some(&"run_finished"),
            "{tag}: the child ended the run before it died"
        );
        let planted = Planted::beside(&env);
        let (first, env) = refused_resume(env, &tag);
        let converged = settled_state(&env);
        assert_eq!(
            converged, settled,
            "{tag}: the resume finalized to what the uninterrupted finalization left"
        );
        let report = std::fs::read(env.paths.public.join("report.json")).expect("the report");
        let (second, env) = refused_resume(env, &tag);
        assert!(
            second.contains("the report was already current"),
            "{tag}: repeated finalization finds the report current: {second}"
        );
        for step in crate::engine::topology::finalize::CleanupStep::ORDER {
            let label = step.label();
            assert!(
                !second.contains(label) || second.contains(&format!(" 0 {label}")),
                "{tag}: repeated finalization removes no {label}: {second}"
            );
        }
        assert_eq!(
            settled_state(&env),
            converged,
            "{tag}: and removes nothing more"
        );
        assert_eq!(
            std::fs::read(env.paths.public.join("report.json")).expect("the report"),
            report,
            "{tag}: a fresh report is not rewritten"
        );
        assert_eq!(
            std::fs::read(&env.log).expect("the log"),
            log,
            "{tag}: neither resume appended anything, and no answer was ingested"
        );
        planted.untouched(&tag);
        killed.push(serde_json::json!({
            "cell": cell,
            "site": fired.0.to_string(),
            "phase": fired.1.to_string(),
            "first_resume": first,
            "second_resume": second,
            "converged": true,
            "idempotent": true,
            "answer_files_untouched": true,
        }));
    }
    assert_eq!(
        killed.len(),
        parity.share_of(cells.len()),
        "{label}: the {} cells of the {} after run_finished were killed, each once, and \
         the other part's share is the rest: {cells:?}",
        parity.name(),
        cells.len()
    );
    export(
        "seam/ST-18",
        &serde_json::json!({
            "row": "ST-18",
            "width": 3,
            "through": "the coordinator's closure, whose finalization is the frozen \
                        finalize.rs; each kill in a child process at one cell after \
                        run_finished, then two resumes through the frozen recovery order",
            "outcome": label,
            "seed": FINALIZE_SEED,
            "cells_after_run_finished": cells.len(),
            "part": format!("{} cells", parity.name()),
            "settled": {
                "outcome": settled.outcome,
                "retained_candidates": settled.retained_candidates,
                "open_questions": settled.open_questions,
                "refs_under_the_run_namespace": settled.refs,
                "worktrees_listed": settled.worktrees,
                "execution_root_present": settled.execution_root,
            },
            "kills": killed,
        }),
    );
}
