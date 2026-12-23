#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

struct CutAfterAttemptStarted {
    inner: crate::engine::topology::seams::HarnessTopologyHooks,
    harness: Arc<std::sync::Mutex<crate::topology::effects::HookHarness>>,
}

impl CutAfterAttemptStarted {
    fn over(wide: &Wide) -> Self {
        Self {
            inner: wide.env.hooks(),
            harness: Arc::clone(&wide.env.harness),
        }
    }
}

impl TopologyHooks for CutAfterAttemptStarted {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        self.inner.effects()
    }

    fn rundir(&mut self) -> &mut dyn crate::rundir::RunDirHooks {
        self.inner.rundir()
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        self.inner.events()
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.inner.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        self.inner.spawn()
    }

    fn folded(&mut self, fold: &TopologyFold, events: &[TopologyEvent]) {
        self.inner.folded(fold, events);
        if matches!(
            events.last().map(|event| &event.body),
            Some(TopologyEventBody::AttemptStarted { .. })
        ) {
            self.harness
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .arm(
                    crate::topology::effects::EffectSiteId::Event(
                        crate::topology::effects::EventSite::Append,
                    ),
                    crate::topology::effects::SubEffectPoint::Written,
                    crate::topology::effects::InjectionMode::ErrorReturn,
                )
                .expect("the Event append supports an error return while it writes");
        }
    }
}

fn live_total_is_the_logs(wide: &Wide, key: TaskKey) {
    let events = wide.env.durable_events();
    let replayed = crate::engine::topology::select::Spend::replay(&events);
    let live = wide.run.spend();
    for (what, replayed, live) in [
        ("run", replayed.run_usd(), live.run_usd()),
        ("task", replayed.task_usd(key), live.task_usd(key)),
    ] {
        assert!(
            (replayed - live).abs() < 1e-9,
            "the {what}'s live total {live} is what the log replays, {replayed}: {:?}",
            kinds_of(&events)
        );
    }
}

/// Settles a first attempt that fails its gate, so both totals hold a charge, then cuts off the
/// append of `torn`, which settles the second. `lost` is what the second reported, as the warning
/// states it.
fn the_second_attempts_torn_settlement_is_not_charged(
    tag: &str,
    failing_gates: &[(u32, u32)],
    torn: &str,
    lost: &str,
) {
    let key = TaskKey(0);
    let tasks = [WideTask::independent("alpha")];
    let mut wide = Wide::started_with(
        tag,
        &tasks,
        1,
        WidePlans::default(),
        RecordingRunner::new().answering(wide_responder(&tasks, failing_gates)),
    );
    let seams = wide.env.seams();
    let mut hooks = wide.env.hooks();
    let settled = wide
        .run
        .step(&seams, &mut hooks)
        .expect("the first attempt settles");
    assert!(
        matches!(
            settled,
            Progress::Settled {
                accepted: false,
                ..
            }
        ),
        "the first attempt fails its gate: {settled:?}"
    );
    assert!(
        wide.run.spend().task_usd(key) > 0.0,
        "the first attempt is charged to its task"
    );
    live_total_is_the_logs(&wide, key);

    let mut hooks = CutAfterAttemptStarted::over(&wide);
    let error = wide
        .run
        .step(&seams, &mut hooks)
        .expect_err("the append that settles the second attempt is cut off")
        .to_string();
    assert!(
        error.contains(&format!("the `{torn}` append"))
            && error.contains("the proven prefix does not contain the line"),
        "the cut append is the second attempt's `{torn}`, and the log does not hold it: {error}"
    );
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    assert_eq!(count(&events, "attempt_started"), 2, "{kinds:?}");
    assert_eq!(
        kinds.last(),
        Some(&"attempt_started"),
        "the log ends before the second attempt's settlement: {kinds:?}"
    );
    live_total_is_the_logs(&wide, key);
    let warnings = wide.run.warnings();
    assert!(
        warnings.iter().any(|warning| {
            warning.contains(&format!(
                "no attempt_charged records the {lost} attempt 2 of task 0 generation 0 was charged"
            )) && warning.contains("the fold is poisoned")
        }),
        "a warning names the second attempt, the {lost}: {warnings:?}"
    );
}

/// The price the scaffold's worker reports for every attempt.
const WORKER_PRICE: f64 = 0.25;

/// Each `attempt_charged` of the log: the attempt it belongs to and its worker's price.
type ChargedAttempt = (TaskKey, GenerationId, AttemptNumber, Option<f64>);

fn charged_attempts(events: &[TopologyEvent]) -> Vec<ChargedAttempt> {
    events
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::AttemptCharged { data } => {
                Some((data.key, data.generation, data.attempt, data.cost_usd))
            }
            _ => None,
        })
        .collect()
}

fn first_attempt_of(key: TaskKey, generation: u32) -> ChargedAttempt {
    (
        key,
        GenerationId(generation),
        AttemptNumber(1),
        Some(WORKER_PRICE),
    )
}

fn workers_started(wide: &Wide) -> usize {
    wide.env
        .runner
        .ran()
        .iter()
        .filter(|ran| worker(&ran.invocation).is_some())
        .count()
}

/// A durable run of one task at width one, which a later process can resume.
fn alone_at_width_one(tag: &str) -> (Wide, impl Fn() -> RecordingRunner) {
    alone_under(tag, WidePlans::default())
}

fn alone_under(tag: &str, plans: WidePlans) -> (Wide, impl Fn() -> RecordingRunner) {
    let tasks = [WideTask::independent("alpha")];
    let answering = {
        let tasks = tasks.clone();
        move || RecordingRunner::new().answering(wide_responder(&tasks, &[]))
    };
    let wide = Wide::durable(tag, &tasks, 1, plans, answering());
    (wide, answering)
}

/// [`alone_at_width_one`] with two reviews of each attempt, whose worker and first review report
/// these prices.
fn reviewed_twice(
    tag: &str,
    worker_usd: Option<f64>,
    review_usd: Option<f64>,
) -> (Wide, impl Fn() -> RecordingRunner) {
    let (mut wide, answering) = alone_under(
        tag,
        WidePlans {
            reviewers: 2,
            ..WidePlans::default()
        },
    );
    wide.env.adapters = Arc::new(
        crate::engine::topology::scaffold::ScaffoldAdapters::pricing(worker_usd, review_usd),
    );
    (wide, answering)
}

/// Steps a [`reviewed_twice`] run whose first review returns and whose second one's snapshot
/// fails. Gives the attempt's charge, which is the last event of the log.
fn charged_when_the_second_reviews_snapshot_fails(
    wide: &mut Wide,
) -> crate::topology::events::AttemptCharged {
    let mut hooks = CasFailing::over(wide);
    // The snapshots of the gates and of the first review come before it.
    hooks.effects.fail_at = Some((snapshot_add(), 2));
    let seams = wide.env.seams();
    let error = wide
        .run
        .step(&seams, &mut hooks)
        .expect_err("the snapshot of the second review fails")
        .to_string();
    assert!(
        error.contains("was made to fail"),
        "the attempt's own error ends the step: {error}"
    );
    let ran: Vec<AttemptRole> = wide
        .env
        .runner
        .ran()
        .iter()
        .filter_map(|ran| role_of(&ran.invocation))
        .collect();
    assert_eq!(
        ran,
        vec![
            AttemptRole::Worker,
            AttemptRole::Gate(0),
            AttemptRole::ReviewPass(0)
        ],
        "the first review ran, and the second did not"
    );
    let mut events = wide.env.durable_events();
    assert_eq!(
        kinds_of(&events),
        vec![
            "run_started",
            "task_dispatched",
            "attempt_started",
            "attempt_charged"
        ],
        "the charge is the attempt's only record of its spend"
    );
    match events.pop().map(|event| event.body) {
        Some(TopologyEventBody::AttemptCharged { data }) => data,
        last => panic!("the last event is not the charge: {last:?}"),
    }
}

/// The passes of a charge: the lens, the price and the outcome of each.
fn passes_of(
    charged: &crate::topology::events::AttemptCharged,
) -> Vec<(&str, Option<f64>, crate::events::ReviewPassOutcome)> {
    charged
        .reviews
        .iter()
        .map(|review| (review.pass.as_str(), review.cost_usd, review.outcome))
        .collect()
}

pub(super) fn four_paid_workers_whose_snapshots_fail_use_up_the_ceiling_and_no_fifth_starts() {
    let key = TaskKey(0);
    let ceiling = crate::engine::topology::select::Ceiling {
        run_usd: Some(4.0 * WORKER_PRICE),
        task_usd: None,
    };
    let (mut wide, answering) = alone_at_width_one("coordinator-four-paid-workers");
    for process in 1..=4_u32 {
        if process > 1 {
            wide = wide
                .resume(&format!("inc-{process}"), answering(), ceiling)
                .unwrap_or_else(|error| panic!("process {process} resumes: {error}"))
                .1;
        }
        let mut hooks = CasFailing::over(&wide);
        hooks.effects.fail_at = Some((snapshot_add(), 0));
        let seams = wide.env.seams();
        let error = wide
            .run
            .step(&seams, &mut hooks)
            .expect_err("the first snapshot of the judgement fails")
            .to_string();
        assert!(
            error.contains("was made to fail"),
            "process {process}: the attempt's own error ends the step: {error}"
        );
        assert_eq!(
            workers_started(&wide),
            1,
            "process {process} paid one worker"
        );
        let events = wide.env.durable_events();
        assert_eq!(
            kinds_of(&events).last(),
            Some(&"attempt_charged"),
            "process {process}: the charge is the step's last append: {:?}",
            kinds_of(&events)
        );
        assert_eq!(
            charged_attempts(&events),
            (0..process)
                .map(|generation| first_attempt_of(key, generation))
                .collect::<Vec<_>>(),
            "process {process}: one charge per paid worker, for the attempt that paid it"
        );
        live_total_is_the_logs(&wide, key);
        let spent = wide.run.spend().run_usd();
        assert!(
            (spent - f64::from(process) * WORKER_PRICE).abs() < 1e-9,
            "process {process}: the run total is {spent}"
        );
    }

    let (_, mut wide) = wide
        .resume("inc-5", answering(), ceiling)
        .expect("the fifth process resumes");
    let spent = wide.run.spend().run_usd();
    assert!(
        (spent - 1.0).abs() < 1e-9,
        "the fifth process replays the four workers' $1.00: {spent}"
    );
    let mut hooks = wide.env.hooks();
    let seams = wide.env.seams();
    let progress = wide
        .run
        .step(&seams, &mut hooks)
        .expect("the ceiling is reported, not refused");
    assert!(
        matches!(progress, Progress::BudgetExceeded),
        "the ceiling stops the run: {progress:?}"
    );
    assert_eq!(workers_started(&wide), 0, "no fifth worker starts");
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    assert_eq!(count(&events, "attempt_started"), 4, "{kinds:?}");
    assert_eq!(count(&events, "attempt_charged"), 4, "{kinds:?}");
}

pub(super) fn a_promotion_that_fails_before_its_append_charges_the_attempt_once() {
    let key = TaskKey(0);
    let (mut wide, answering) = alone_at_width_one("coordinator-unpinned-promotion");
    let mut hooks = CasFailing::over(&wide);
    hooks.fail_the_next(crate::topology::effects::RefSite::PinCandidatePrepared);
    let seams = wide.env.seams();
    let error = wide
        .run
        .step(&seams, &mut hooks)
        .expect_err("the pin of the judged tree's commit fails")
        .to_string();
    assert!(
        error.contains("was made to fail"),
        "the promotion's own error ends the step: {error}"
    );
    assert!(
        wide.env
            .runner
            .ran()
            .iter()
            .any(|ran| matches!(role_of(&ran.invocation), Some(AttemptRole::ReviewPass(_)))),
        "the judgement ran to its review before the promotion failed"
    );
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    assert_eq!(
        kinds,
        vec![
            "run_started",
            "task_dispatched",
            "attempt_started",
            "attempt_charged"
        ],
        "the charge is the attempt's only record of its spend"
    );
    assert_eq!(charged_attempts(&events), vec![first_attempt_of(key, 0)]);
    assert!(
        wide.run.spend().run_usd() >= WORKER_PRICE,
        "the worker's price is in the live total"
    );
    live_total_is_the_logs(&wide, key);
    drop(hooks);

    let (_, mut wide) = wide
        .resume("inc-2", answering(), unlimited())
        .expect("the next process resumes");
    let mut hooks = wide.env.hooks();
    let seams = wide.env.seams();
    let progress = wide
        .run
        .step(&seams, &mut hooks)
        .expect("the next generation's attempt settles");
    assert!(
        matches!(progress, Progress::Settled { accepted: true, .. }),
        "the attempt is promoted: {progress:?}"
    );
    let events = wide.env.durable_events();
    assert_eq!(
        charged_attempts(&events),
        vec![first_attempt_of(key, 0)],
        "an attempt that settled records no charge: {:?}",
        kinds_of(&events)
    );
    assert_eq!(count(&events, "candidate_prepared"), 1);
    live_total_is_the_logs(&wide, key);
}

pub(super) fn a_promotion_that_fails_after_its_append_records_no_charge() {
    let key = TaskKey(0);
    let (mut wide, _) = alone_at_width_one("coordinator-unreferenced-promotion");
    let mut hooks = CasFailing::over(&wide);
    hooks.fail_the_next(crate::topology::effects::RefSite::CreateCandidates);
    let seams = wide.env.seams();
    let error = wide
        .run
        .step(&seams, &mut hooks)
        .expect_err("the candidate's ref is not created")
        .to_string();
    assert!(
        error.contains("was made to fail"),
        "the promotion's own error ends the step: {error}"
    );
    let events = wide.env.durable_events();
    assert_eq!(
        kinds_of(&events),
        vec![
            "run_started",
            "task_dispatched",
            "attempt_started",
            "candidate_prepared"
        ],
        "`candidate_prepared` carries the attempt's spend, so nothing else records it"
    );
    let warnings = wide.run.warnings();
    assert!(
        !warnings
            .iter()
            .any(|warning| warning.contains("attempt_charged")),
        "spend the log holds is not warned of: {warnings:?}"
    );
    live_total_is_the_logs(&wide, key);
}

pub(super) fn a_paid_review_before_a_later_snapshot_failure_is_charged_with_its_worker() {
    const REVIEW_PRICE: f64 = 2.5;
    let key = TaskKey(0);
    let (mut wide, answering) = reviewed_twice(
        "coordinator-paid-review",
        Some(WORKER_PRICE),
        Some(REVIEW_PRICE),
    );
    let charged = charged_when_the_second_reviews_snapshot_fails(&mut wide);
    assert_eq!(
        charged_attempts(&wide.env.durable_events()),
        vec![first_attempt_of(key, 0)],
        "the charge holds the worker's price, for the attempt that paid it"
    );
    assert_eq!(
        passes_of(&charged),
        vec![(
            crate::review::Lens::Acceptance.name(),
            Some(REVIEW_PRICE),
            crate::events::ReviewPassOutcome::Passed
        )],
        "and the one pass that returned"
    );
    live_total_is_the_logs(&wide, key);
    let spent = wide.run.spend().run_usd();
    assert!(
        (spent - (WORKER_PRICE + REVIEW_PRICE)).abs() < 1e-9,
        "the run total is the worker's price and the pass's: {spent}"
    );

    let mut hooks = wide.env.hooks();
    let seams = wide.env.seams();
    wide.run
        .record_attempt_charged(charged, &seams, &mut hooks)
        .expect("a refused second charge is a warning, not an error");
    let warnings = wide.run.warnings();
    assert!(
        warnings.iter().any(|warning| {
            warning.contains(
                "the known price of $2.7500 and the 1 review pass(es) attempt 1 of task 0 \
                 generation 0 was charged",
            )
        }),
        "the warning counts the pass and adds its price: {warnings:?}"
    );

    // Either price alone is below this ceiling.
    let ceiling = crate::engine::topology::select::Ceiling {
        run_usd: Some(WORKER_PRICE + REVIEW_PRICE - 0.1),
        task_usd: None,
    };
    let (_, mut wide) = wide
        .resume("inc-2", answering(), ceiling)
        .expect("the next process resumes");
    let replayed = wide.run.spend().run_usd();
    assert!(
        (replayed - spent).abs() < 1e-9,
        "the next process replays what the attempt was charged: {spent} -> {replayed}"
    );
    let mut hooks = wide.env.hooks();
    let seams = wide.env.seams();
    let progress = wide
        .run
        .step(&seams, &mut hooks)
        .expect("the ceiling is reported, not refused");
    assert!(
        matches!(progress, Progress::BudgetExceeded),
        "the ceiling stops the run: {progress:?}"
    );
    assert_eq!(workers_started(&wide), 0, "no second worker starts");
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    assert_eq!(count(&events, "attempt_started"), 1, "{kinds:?}");
    assert_eq!(count(&events, "attempt_charged"), 1, "{kinds:?}");
}

pub(super) fn a_worker_price_that_is_unusable_is_recorded_as_unknown() {
    const REVIEW_PRICE: f64 = 2.5;
    let key = TaskKey(0);
    let (mut wide, _) = reviewed_twice(
        "coordinator-unusable-price",
        Some(-WORKER_PRICE),
        Some(REVIEW_PRICE),
    );
    let charged = charged_when_the_second_reviews_snapshot_fails(&mut wide);
    let events = wide.env.durable_events();
    assert_eq!(
        charged_attempts(&events),
        vec![(key, GenerationId(0), AttemptNumber(1), None)],
        "the worker's price is unknown"
    );
    let line = events
        .last()
        .map(|event| serde_json::to_value(event).expect("an event serializes"))
        .expect("the log has events");
    assert_eq!(
        line.get("data").and_then(|data| data.get("cost_usd")),
        Some(&serde_json::Value::Null),
        "the record states the unknown price as `null`: {line}"
    );
    assert_eq!(
        passes_of(&charged),
        vec![(
            crate::review::Lens::Acceptance.name(),
            Some(REVIEW_PRICE),
            crate::events::ReviewPassOutcome::Passed
        )],
        "the paid pass is recorded beside it"
    );
    let warnings = wide.run.warnings();
    assert!(
        !warnings
            .iter()
            .any(|warning| warning.contains("attempt_charged")),
        "the fold took the append: {warnings:?}"
    );
    replay_equals_live(&wide);
    live_total_is_the_logs(&wide, key);
    let spent = wide.run.spend().run_usd();
    assert!(
        (spent - REVIEW_PRICE).abs() < 1e-9,
        "the total holds the pass alone: {spent}"
    );
}

pub(super) fn a_promotion_that_fails_after_candidate_prepared_adds_no_charge() {
    let key = TaskKey(0);
    let (mut wide, answering) = alone_at_width_one("coordinator-undeleted-pin");
    let mut hooks = CasFailing::over(&wide);
    hooks.fail_the_next(crate::topology::effects::RefSite::DeleteCandidatePin);
    let seams = wide.env.seams();
    let error = wide
        .run
        .step(&seams, &mut hooks)
        .expect_err("the candidate's pin is not deleted")
        .to_string();
    assert!(
        error.contains("was made to fail"),
        "the promotion's own error ends the step: {error}"
    );
    drop(hooks);
    let events = wide.env.durable_events();
    assert_eq!(
        kinds_of(&events),
        vec![
            "run_started",
            "task_dispatched",
            "attempt_started",
            "candidate_prepared",
            "task_candidate_created"
        ],
        "`candidate_prepared` holds the attempt, and no `attempt_charged` holds it again"
    );
    let recorded: Vec<_> = events
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::CandidatePrepared { data } => Some((
                data.key,
                data.generation,
                data.attempt.attempt,
                data.attempt.cost_usd,
                data.attempt.reviews.len(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        recorded,
        vec![(key, GenerationId(0), 1, Some(WORKER_PRICE), 1)],
        "the attempt's own record has its worker's price and its pass"
    );
    let warnings = wide.run.warnings();
    assert!(
        !warnings
            .iter()
            .any(|warning| warning.contains("attempt_charged")),
        "spend the log holds is not warned of: {warnings:?}"
    );
    live_total_is_the_logs(&wide, key);
    let spent = wide.run.spend().run_usd();

    let (_, wide) = wide
        .resume("inc-2", answering(), unlimited())
        .expect("the next process resumes and deletes the pin");
    let events = wide.env.durable_events();
    assert_eq!(
        count(&events, "attempt_charged"),
        0,
        "{:?}",
        kinds_of(&events)
    );
    let replayed = wide.run.spend().run_usd();
    assert!(
        (replayed - spent).abs() < 1e-9,
        "the next process counts the attempt once: {spent} -> {replayed}"
    );
}

pub(super) fn a_second_charge_of_an_attempt_is_refused_before_its_line_and_warned() {
    let key = TaskKey(0);
    let (mut wide, _) = alone_at_width_one("coordinator-second-charge");
    let mut hooks = CasFailing::over(&wide);
    hooks.effects.fail_at = Some((snapshot_add(), 0));
    let seams = wide.env.seams();
    wide.run
        .step(&seams, &mut hooks)
        .expect_err("the first snapshot of the judgement fails");
    let charged = wide
        .env
        .durable_events()
        .into_iter()
        .find_map(|event| match event.body {
            TopologyEventBody::AttemptCharged { data } => Some(data),
            _ => None,
        })
        .expect("the attempt's charge is durable");
    wide.run
        .record_attempt_charged(charged, &seams, &mut hooks)
        .expect("a refused second charge is a warning, not an error");
    assert_eq!(
        charged_attempts(&wide.env.durable_events()),
        vec![first_attempt_of(key, 0)],
        "nothing was appended for the second charge"
    );
    live_total_is_the_logs(&wide, key);
    let warnings = wide.run.warnings();
    assert!(
        warnings.iter().any(|warning| {
            warning.contains("attempt 1 of task 0 generation 0")
                && warning.contains("known price of $0.2500")
                && warning.contains("which the fold refused")
                && warning.contains("an `attempt_charged` already records")
        }),
        "a warning names the attempt, its price and the fold's reason: {warnings:?}"
    );
}

pub(super) fn a_failed_charge_append_is_the_commands_error_and_keeps_the_attempts_own_as_a_warning()
{
    use crate::topology::effects::{InjectionMode, SubEffectPoint};
    let key = TaskKey(0);
    let (mut wide, _) = alone_at_width_one("coordinator-torn-charge");
    let mut hooks = ArmingOnTheFault::over(
        &wide,
        0,
        Some((SubEffectPoint::Written, InjectionMode::ErrorReturn)),
    );
    let seams = wide.env.seams();
    let error = wide
        .run
        .step(&seams, &mut hooks)
        .expect_err("the first snapshot fails, and so does the append of the charge")
        .to_string();
    assert!(
        error.contains("the `attempt_charged` append")
            && error.contains("the proven prefix does not contain the line"),
        "the failed append is the command's error: {error}"
    );
    let warnings = wide.run.warnings();
    assert!(
        warnings.iter().any(|warning| {
            warning.contains("in place of what had ended the attempt")
                && warning.contains("was made to fail")
        }),
        "a warning keeps the attempt's own error: {warnings:?}"
    );
    let events = wide.env.durable_events();
    assert_eq!(
        kinds_of(&events),
        vec!["run_started", "task_dispatched", "attempt_started"],
        "the log holds no charge"
    );
    let live = wide.run.spend().run_usd();
    assert!(
        live.abs() < 1e-9,
        "a charge whose append failed is not in the live total: {live}"
    );
    live_total_is_the_logs(&wide, key);
}

/// Drives a run at width three until the first gate of `of`, whose worker has returned, panics
/// inside its pipeline. No other worker is released. Gives the command's error.
fn ended_by_the_panic_of_a_gate(
    wide: &mut Wide,
    of: TaskKey,
    hooks: &mut dyn TopologyHooks,
) -> String {
    let runner = Arc::clone(&wide.env.runner);
    runner.panic_when_released(
        AttemptIdentities::new(of, GenerationId(0), AttemptNumber(1)).gate(0, 0),
    );
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(move |view: &Quiescent<'_>| {
            released(view, |invocation| attempt_key(invocation) == Some(of.0))
        }),
    );
    let pipelines = wide.env.pipelines();
    let seams = wide.env.seams();
    let error = wide
        .run
        .run_concurrently(&seams, &pipelines, hooks, Some(&mut scheduler))
        .expect_err("the panic ends the command");
    error.to_string()
}

pub(super) fn a_panic_after_the_worker_returned_keeps_its_price() {
    let tasks = three();
    let beta = TaskKey(1);
    let mut wide = Wide::started_with(
        "coordinator-panic-after-worker",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let mut hooks = wide.env.hooks();
    let error = ended_by_the_panic_of_a_gate(&mut wide, beta, &mut hooks);
    assert!(
        error.contains("a pipeline panicked") && error.contains("fell over"),
        "beta's own completion ends the command: {error}"
    );
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    assert_eq!(count(&events, "attempt_started"), 3, "{kinds:?}");
    assert!(
        kinds.ends_with(&["attempt_started", "attempt_charged"]),
        "the charge is the one event after the panic: {kinds:?}"
    );
    assert_eq!(
        charged_attempts(&events),
        vec![first_attempt_of(beta, 0)],
        "it holds the price of the one worker that had returned"
    );
    live_total_is_the_logs(&wide, beta);
    let spent = wide.run.spend().run_usd();
    assert!(
        (spent - WORKER_PRICE).abs() < 1e-9,
        "the run total is that worker's price: {spent}"
    );
    replay_equals_live(&wide);
}

pub(super) fn a_failed_charge_append_after_a_panic_is_the_commands_error_and_names_the_attempt() {
    let tasks = [WideTask::independent("alpha")];
    let key = TaskKey(0);
    let mut wide = Wide::started_with(
        "coordinator-torn-charge-at-three",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let mut hooks = CutAfterAttemptStarted::over(&wide);
    let error = ended_by_the_panic_of_a_gate(&mut wide, key, &mut hooks);
    assert!(
        error.contains("the `attempt_charged` append")
            && error.contains("the proven prefix does not contain the line"),
        "the failed append is the command's error: {error}"
    );
    let warnings = wide.run.warnings();
    let warned = |parts: [&str; 2]| {
        warnings
            .iter()
            .filter(|warning| parts.iter().all(|part| warning.contains(part)))
            .count()
    };
    assert_eq!(
        warned(["in place of what had ended the attempt", "fell over"]),
        1,
        "a warning keeps the panic: {warnings:?}"
    );
    assert_eq!(
        warned([
            "known price of $0.2500 and the 0 review pass(es)",
            "attempt 1 of task 0 generation 0 was charged"
        ]),
        1,
        "one warning names the attempt whose charge is not in the log: {warnings:?}"
    );
    assert_eq!(
        kinds_of(&wide.env.durable_events()),
        vec!["run_started", "task_dispatched", "attempt_started"],
        "the log holds no charge"
    );
    live_total_is_the_logs(&wide, key);
}

pub(super) fn a_torn_candidate_append_leaves_the_live_total_with_the_log() {
    the_second_attempts_torn_settlement_is_not_charged(
        "coordinator-torn-candidate-spend",
        &[(0, 1)],
        "candidate_prepared",
        "known price of $0.5000 and the 1 review pass(es)",
    );
}

pub(super) fn a_torn_settlement_append_leaves_the_live_total_with_the_log() {
    the_second_attempts_torn_settlement_is_not_charged(
        "coordinator-torn-settlement-spend",
        &[(0, 1), (0, 2)],
        "attempt_finished",
        "known price of $0.2500 and the 0 review pass(es)",
    );
}
