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
        assert_eq!(
            replayed.to_bits(),
            live.to_bits(),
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
    assert_eq!(
        roles_ran(wide),
        vec![
            AttemptRole::Worker,
            AttemptRole::Gate(0),
            AttemptRole::ReviewPass(0)
        ],
        "the first review ran, and the second did not"
    );
    charge_that_ends_the_log(wide)
}

/// The role of each process of an attempt this run's runner was given, in order.
fn roles_ran(wide: &Wide) -> Vec<AttemptRole> {
    wide.env
        .runner
        .ran()
        .iter()
        .filter_map(|ran| role_of(&ran.invocation))
        .collect()
}

/// The charge of a run's first attempt, which is the last event of the log.
fn charge_that_ends_the_log(wide: &Wide) -> crate::topology::events::AttemptCharged {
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

/// The lens, the price and the outcome of each pass.
fn passes_of(
    reviews: &[ReviewRecord],
) -> Vec<(&str, Option<f64>, crate::events::ReviewPassOutcome)> {
    reviews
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
        passes_of(&charged.reviews),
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

pub(super) fn a_sum_the_log_rounds_is_the_same_live_and_after_a_resume() {
    let key = TaskKey(0);
    let worker_usd: f64 = 0.07 + 0.04;
    let (mut wide, answering) =
        reviewed_twice("coordinator-rounded-sum", Some(worker_usd), Some(0.06));
    let charged = charged_when_the_second_reviews_snapshot_fails(&mut wide);
    assert_ne!(
        charged.cost_usd.map(f64::to_bits),
        Some(worker_usd.to_bits()),
        "the log gives the worker's price back unchanged, so this run tells nothing"
    );
    live_total_is_the_logs(&wide, key);
    let totals = |wide: &Wide| {
        let spend = wide.run.spend();
        [spend.run_usd(), spend.task_usd(key)].map(f64::to_bits)
    };
    let live = totals(&wide);

    let (_, wide) = wide
        .resume("inc-2", answering(), unlimited())
        .expect("the next process resumes");
    live_total_is_the_logs(&wide, key);
    assert_eq!(
        totals(&wide),
        live,
        "the next process starts from the totals its predecessor held"
    );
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
        passes_of(&charged.reviews),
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

pub(super) fn a_settled_attempts_unusable_worker_price_is_unknown() {
    const PRICE: f64 = 2.5;
    let key = TaskKey(0);
    let (mut wide, _) = alone_at_width_one("coordinator-unusable-settled-price");
    wide.env.adapters = Arc::new(
        crate::engine::topology::scaffold::ScaffoldAdapters::pricing(Some(-PRICE), Some(PRICE)),
    );
    let mut hooks = wide.env.hooks();
    let seams = wide.env.seams();
    let progress = wide
        .run
        .step(&seams, &mut hooks)
        .expect("a price does not keep the attempt from settling");
    assert!(
        matches!(progress, Progress::Settled { accepted: true, .. }),
        "the attempt is promoted: {progress:?}"
    );
    let events = wide.env.durable_events();
    let recorded: Vec<_> = events
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::CandidatePrepared { data } => {
                Some((data.attempt.cost_usd, passes_of(&data.attempt.reviews)))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        recorded,
        vec![(
            None,
            vec![(
                crate::review::Lens::Acceptance.name(),
                Some(PRICE),
                crate::events::ReviewPassOutcome::Passed
            )]
        )],
        "the candidate's record has the worker's price as unknown, beside the paid pass: {:?}",
        kinds_of(&events)
    );
    let spent = wide.run.spend().run_usd();
    assert!(
        (spent - PRICE).abs() < 1e-9,
        "the live total holds the pass alone: {spent}"
    );
    live_total_is_the_logs(&wide, key);
    replay_equals_live(&wide);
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

/// The price a reviewer reports for each reply under [`pricing_replies`].
const REPLY_PRICE: f64 = 0.25;

/// Adapters of a run whose workers report no price and whose reviewers report [`REPLY_PRICE`] for
/// each reply, with or without a verdict.
fn pricing_replies() -> Arc<crate::engine::topology::scaffold::ScaffoldAdapters> {
    Arc::new(
        crate::engine::topology::scaffold::ScaffoldAdapters::pricing_what_is_printed(
            None,
            Some(REPLY_PRICE),
        ),
    )
}

/// Answers as [`wide_responder`] does, but the first call of every review prints no verdict.
fn giving_no_verdict_at_first(tasks: &[WideTask]) -> RecordingRunner {
    use crate::engine::topology::scaffold::{AnsweringAdapter, exited};
    use crate::runner::invocation::SequenceRole;
    let respond = wide_responder(tasks, &[]);
    RecordingRunner::new().answering(Box::new(move |request| match &request.invocation {
        InvocationId::Attempt {
            role: AttemptRole::ReviewPass(_),
            ..
        }
        | InvocationId::Sequence {
            role: SequenceRole::ReviewPass(_),
            ..
        } => Ok(exited(0, AnsweringAdapter::NO_VERDICT.to_owned())),
        _ => respond(request),
    }))
}

/// A durable run of one task at width one whose worker reports no price and whose reviewer is
/// asked again.
fn reviewed_without_a_verdict_at_first(tag: &str) -> Wide {
    let tasks = [WideTask::independent("alpha")];
    let runner = giving_no_verdict_at_first(&tasks);
    let mut wide = Wide::durable(tag, &tasks, 1, WidePlans::default(), runner);
    wide.env.adapters = pricing_replies();
    wide
}

pub(super) fn a_first_call_whose_re_ask_ends_unresolved_is_charged_and_counts_against_the_ceiling()
{
    let key = TaskKey(0);
    let mut wide = reviewed_without_a_verdict_at_first("coordinator-unresolved-re-ask");
    wide.env.runner.ending_unresolved(
        AttemptIdentities::new(key, GenerationId(0), AttemptNumber(1)).review_reask(0, 0),
    );
    let mut hooks = wide.env.hooks();
    let seams = wide.env.seams();
    let error = wide
        .run
        .step(&seams, &mut hooks)
        .expect_err("the re-ask ends unresolved")
        .to_string();
    assert!(
        error.contains("could not establish"),
        "the re-ask's own error ends the step: {error}"
    );
    assert_eq!(
        roles_ran(&wide),
        vec![
            AttemptRole::Worker,
            AttemptRole::Gate(0),
            AttemptRole::ReviewPass(0),
            AttemptRole::ReviewReask(0)
        ],
        "the first call returned, and the reviewer was asked again"
    );
    let charged = charge_that_ends_the_log(&wide);
    assert_eq!(
        charged_attempts(&wide.env.durable_events()),
        vec![(key, GenerationId(0), AttemptNumber(1), None)],
        "the worker's price is unknown"
    );
    assert_eq!(
        passes_of(&charged.reviews),
        vec![(
            crate::review::Lens::Acceptance.name(),
            Some(REPLY_PRICE),
            crate::events::ReviewPassOutcome::Unavailable
        )],
        "the pass that was still running is charged what its first call cost"
    );
    live_total_is_the_logs(&wide, key);
    let spent = wide.run.spend().run_usd();
    assert!(
        (spent - REPLY_PRICE).abs() < 1e-9,
        "the run total is the first call's price: {spent}"
    );

    let ceiling = crate::engine::topology::select::Ceiling {
        run_usd: Some(REPLY_PRICE),
        task_usd: None,
    };
    let answering = giving_no_verdict_at_first(&[WideTask::independent("alpha")]);
    let (_, mut wide) = wide
        .resume("inc-2", answering, ceiling)
        .expect("the next process resumes");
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

pub(super) fn a_re_ask_that_answers_is_charged_once() {
    let key = TaskKey(0);
    let mut wide = reviewed_without_a_verdict_at_first("coordinator-answered-re-ask");
    let mut hooks = wide.env.hooks();
    let seams = wide.env.seams();
    let progress = wide
        .run
        .step(&seams, &mut hooks)
        .expect("the re-ask's verdict settles the attempt");
    assert!(
        matches!(progress, Progress::Settled { accepted: true, .. }),
        "the attempt is promoted: {progress:?}"
    );
    assert_eq!(
        roles_ran(&wide).last(),
        Some(&AttemptRole::ReviewReask(0)),
        "the reviewer was asked again"
    );
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    assert_eq!(count(&events, "attempt_charged"), 0, "{kinds:?}");
    let recorded: Vec<_> = events
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::CandidatePrepared { data } => {
                Some((data.attempt.cost_usd, passes_of(&data.attempt.reviews)))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        recorded,
        vec![(
            None,
            vec![(
                crate::review::Lens::Acceptance.name(),
                Some(2.0 * REPLY_PRICE),
                crate::events::ReviewPassOutcome::Passed
            )]
        )],
        "the candidate's record holds one pass, at the price of both calls: {kinds:?}"
    );
    live_total_is_the_logs(&wide, key);
    let spent = wide.run.spend().run_usd();
    assert!(
        (spent - 2.0 * REPLY_PRICE).abs() < 1e-9,
        "the run total holds each call once: {spent}"
    );
}

pub(super) fn a_verifications_first_call_whose_re_ask_ends_unresolved_is_charged_once() {
    let sequence = SequenceId(2);
    let mut wide = stale_at_width_one("coordinator-verification-re-ask", 1, unlimited());
    let runner = giving_no_verdict_at_first(&two());
    runner.ending_unresolved(SequenceIdentities::new(sequence).review_reask(0, 0));
    wide.env.runner = Arc::new(runner);
    wide.env.adapters = pricing_replies();
    let before = wide.run.spend().run_usd();
    let mut hooks = wide.env.hooks();
    let seams = wide.env.seams();
    let error = wide
        .run
        .step(&seams, &mut hooks)
        .expect_err("the re-ask ends unresolved")
        .to_string();
    assert!(
        error.contains("could not establish"),
        "the re-ask's own error ends the step: {error}"
    );
    let events = wide.env.durable_events();
    let records = charged_records(&events);
    let recorded: Vec<_> = records
        .iter()
        .map(|(sequence, reviews)| (*sequence, passes_of(reviews)))
        .collect();
    assert_eq!(
        recorded,
        vec![(
            sequence,
            vec![(
                crate::review::Lens::Acceptance.name(),
                Some(REPLY_PRICE),
                crate::events::ReviewPassOutcome::Unavailable
            )]
        )],
        "the record holds the pass that was still running: {:?}",
        kinds_of(&events)
    );
    live_total_is_the_logs(&wide, started_key(&events, sequence));
    let added = wide.run.spend().run_usd() - before;
    assert!(
        (added - REPLY_PRICE).abs() < 1e-9,
        "the live total holds the first call once: {added}"
    );
}

/// The run of [`stale_at_width_one`], whose next step verifies beta's candidate as sequence 2, with
/// one reviewer that is asked again.
fn verified_without_a_verdict_at_first(tag: &str) -> Wide {
    let mut wide = stale_at_width_one(tag, 1, unlimited());
    wide.env.runner = Arc::new(giving_no_verdict_at_first(&two()));
    wide.env.adapters = pricing_replies();
    wide
}

/// Asserts that the verification `sequence`, which ended in its re-ask, left one record at the end
/// of the log with what its first call cost, and that the live total rose from `before` by that.
fn its_first_call_is_recorded_last(wide: &Wide, sequence: SequenceId, before: f64) {
    assert_eq!(
        wide.env.runner.ran().last().map(|ran| &ran.invocation),
        Some(&SequenceIdentities::new(sequence).review_reask(0, 0)),
        "the first call returned, and the reviewer was asked again"
    );
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    assert_eq!(
        kinds.last(),
        Some(&"merge_verification_charged"),
        "the record is the last append: {kinds:?}"
    );
    let records = charged_records(&events);
    let recorded: Vec<_> = records
        .iter()
        .map(|(sequence, reviews)| (*sequence, passes_of(reviews)))
        .collect();
    assert_eq!(
        recorded,
        vec![(
            sequence,
            vec![(
                crate::review::Lens::Acceptance.name(),
                Some(REPLY_PRICE),
                crate::events::ReviewPassOutcome::Unavailable
            )]
        )],
        "the one record holds the pass that was still running: {kinds:?}"
    );
    no_second_offer(wide);
    live_total_is_the_logs(wide, started_key(&events, sequence));
    let added = wide.run.spend().run_usd() - before;
    assert!(
        (added - REPLY_PRICE).abs() < 1e-9,
        "the live total holds the first call once: {added}"
    );
    assert!(
        verifying(wide.run.fold(), sequence),
        "the fold still holds the sequence open: {:?}",
        wide.run.fold().transaction()
    );
    replay_equals_live(wide);
}

pub(super) fn a_verifications_first_call_is_recorded_when_its_re_ask_ends_unresolved() {
    let sequence = SequenceId(2);
    let mut wide = verified_without_a_verdict_at_first("coordinator-verification-unresolved");
    wide.env
        .runner
        .ending_unresolved(SequenceIdentities::new(sequence).review_reask(0, 0));
    let before = wide.run.spend().run_usd();
    let mut hooks = wide.env.hooks();
    let seams = wide.env.seams();
    let error = wide
        .run
        .step(&seams, &mut hooks)
        .expect_err("the re-ask ends unresolved")
        .to_string();
    assert!(
        error.contains("could not establish"),
        "the re-ask's own error ends the step: {error}"
    );
    its_first_call_is_recorded_last(&wide, sequence, before);
}

pub(super) fn a_verifications_first_call_is_recorded_when_its_re_ask_panics() {
    let sequence = SequenceId(2);
    let mut wide = verified_without_a_verdict_at_first("coordinator-verification-panic");
    let runner = Arc::clone(&wide.env.runner);
    runner.hold();
    runner.panic_when_released(SequenceIdentities::new(sequence).review_reask(0, 0));
    let before = wide.run.spend().run_usd();
    let mut scheduler = Scheduler::first(&runner);
    let error = drive(&mut wide, Some(&mut scheduler))
        .expect_err("the panic ends the command")
        .to_string();
    drop(scheduler);
    assert!(
        error.contains("a pipeline panicked") && error.contains("fell over"),
        "the verification's own completion ends the command: {error}"
    );
    its_first_call_is_recorded_last(&wide, sequence, before);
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

pub(super) fn a_panic_in_a_re_ask_keeps_the_price_of_the_first_call() {
    let tasks = three();
    let beta = TaskKey(1);
    let runner = giving_no_verdict_at_first(&tasks);
    runner.hold();
    runner.panic_when_released(
        AttemptIdentities::new(beta, GenerationId(0), AttemptNumber(1)).review_reask(0, 0),
    );
    let mut wide = Wide::started_with(
        "coordinator-panic-in-re-ask",
        &tasks,
        3,
        WidePlans::default(),
        runner,
    );
    wide.env.adapters = Arc::new(
        crate::engine::topology::scaffold::ScaffoldAdapters::pricing_what_is_printed(
            Some(WORKER_PRICE),
            Some(REPLY_PRICE),
        ),
    );
    let runner = Arc::clone(&wide.env.runner);
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(move |view: &Quiescent<'_>| {
            released(view, |invocation| attempt_key(invocation) == Some(beta.0))
        }),
    );
    let error = drive(&mut wide, Some(&mut scheduler))
        .expect_err("the panic ends the command")
        .to_string();
    drop(scheduler);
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
        "it is beta's, whose worker had returned"
    );
    let Some(TopologyEventBody::AttemptCharged { data: charged }) =
        events.last().map(|event| &event.body)
    else {
        panic!("the last event is not the charge: {kinds:?}");
    };
    assert_eq!(
        passes_of(&charged.reviews),
        vec![(
            crate::review::Lens::Acceptance.name(),
            Some(REPLY_PRICE),
            crate::events::ReviewPassOutcome::Unavailable
        )],
        "the pass that was still running is charged what its first call cost"
    );
    live_total_is_the_logs(&wide, beta);
    let spent = wide.run.spend().run_usd();
    assert!(
        (spent - (WORKER_PRICE + REPLY_PRICE)).abs() < 1e-9,
        "the run total is the worker's price and the first call's: {spent}"
    );
    replay_equals_live(&wide);
}

/// The lens and the price of each review pass the log holds for an attempt, in the event that
/// settles the attempt or in its `attempt_charged`.
fn passes_of_attempts(events: &[TopologyEvent]) -> Vec<(&str, Option<f64>)> {
    events
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::AttemptCharged { data } => Some(&data.reviews),
            TopologyEventBody::AttemptFinished { data } => Some(&data.record.reviews),
            TopologyEventBody::CandidatePrepared { data } => Some(&data.attempt.reviews),
            _ => None,
        })
        .flatten()
        .map(|review| (review.pass.as_str(), review.cost_usd))
        .collect()
}

pub(super) fn an_adapter_that_fails_to_name_itself_after_a_reply_keeps_the_replys_price() {
    use crate::agent::AdapterSource;

    let tasks = [WideTask::independent("alpha")];
    // A reply with a verdict ends the pass. After one without, the reviewer is asked again.
    for (tag, runner) in [
        (
            "coordinator-unnamed-after-verdict",
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
        ),
        (
            "coordinator-unnamed-at-re-ask",
            giving_no_verdict_at_first(&tasks),
        ),
    ] {
        let mut wide = Wide::started_with(tag, &tasks, 3, WidePlans::default(), runner);
        wide.env.adapters = Arc::new(
            crate::engine::topology::scaffold::ScaffoldAdapters::unnamed_after_a_review(
                Some(WORKER_PRICE),
                Some(REPLY_PRICE),
            ),
        );
        let ended = drive(&mut wide, None);
        let reviewer = wide
            .env
            .adapters
            .get(crate::engine::topology::scaffold::AGENT)
            .expect("the reviewer's adapter");
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| reviewer.id()))
            .expect_err("the adapter has parsed a review, so it cannot name itself");
        let events = wide.env.durable_events();
        let kinds = kinds_of(&events);
        assert_eq!(count(&events, "attempt_started"), 1, "{tag}: {kinds:?}");
        assert_eq!(
            passes_of_attempts(&events),
            vec![(crate::review::Lens::Acceptance.name(), Some(REPLY_PRICE))],
            "{tag}: the log holds the pass once, at its reply's price: {kinds:?}, {ended:?}"
        );
        live_total_is_the_logs(&wide, TaskKey(0));
        let spent = wide.run.spend().run_usd();
        assert!(
            (spent - (WORKER_PRICE + REPLY_PRICE)).abs() < 1e-9,
            "{tag}: the run total is the worker's price and the reply's: {spent}"
        );
        replay_equals_live(&wide);
    }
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

/// Whether a gate of this task's attempt is inside the runner, so its worker has returned.
fn gating(view: &Quiescent<'_>, key: u32) -> bool {
    view.invoking.iter().any(|invocation| {
        attempt_key(invocation) == Some(key)
            && matches!(role_of(invocation), Some(AttemptRole::Gate(_)))
    })
}

/// The kind of each event, with the task of an attempt's charge or interruption.
fn kinds_and_attempts(events: &[TopologyEvent]) -> Vec<(&'static str, Option<TaskKey>)> {
    events
        .iter()
        .map(|event| {
            let key = match &event.body {
                TopologyEventBody::AttemptCharged { data } => Some(data.key),
                TopologyEventBody::AttemptInterrupted { data } => Some(data.key),
                _ => None,
            };
            (event.body.kind(), key)
        })
        .collect()
}

/// The detail of each `attempt_interrupted` of this task.
fn interruption_details(events: &[TopologyEvent], key: TaskKey) -> Vec<&str> {
    events
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::AttemptInterrupted { data } if data.key == key => {
                Some(data.detail.as_str())
            }
            _ => None,
        })
        .collect()
}

pub(super) fn a_halt_records_what_a_cancelled_attempt_had_reported_before_its_interruption() {
    let (alpha, beta) = (TaskKey(0), TaskKey(1));
    let mut wide = halting_on_gamma("coordinator-halt-charges");
    let runner = Arc::clone(&wide.env.runner);
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            let next = if gating(view, 0) { 2 } else { 0 };
            released(view, |invocation| worker(invocation) == Some(TaskKey(next)))
        }),
    );
    let progress = drive(&mut wide, Some(&mut scheduler)).expect("the halted run closes and ends");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Halted);
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    let halted = position(&kinds, "question_answered", 0);
    assert_eq!(
        kinds_and_attempts(events.get(halted + 1..).unwrap_or_default()),
        vec![
            ("attempt_charged", Some(alpha)),
            ("attempt_interrupted", Some(alpha)),
            ("attempt_interrupted", Some(beta)),
            ("run_finished", None),
        ],
        "alpha's worker had returned at the halt and beta's had not: {kinds:?}"
    );
    assert_eq!(
        interruption_details(&events, alpha),
        vec![
            "the run halted while this attempt was in flight: the coordinator cancelled its \
             pipeline and the Runner terminated its processes before this was appended; what it \
             spent beyond any `attempt_charged` before this is unknown"
        ],
        "the interruption leaves unknown only what the charge before it does not hold"
    );
    assert_eq!(charged_attempts(&events), vec![first_attempt_of(alpha, 0)]);
    live_total_is_the_logs(&wide, alpha);
    live_total_is_the_logs(&wide, beta);
    replay_equals_live(&wide);
}

pub(super) fn a_shutdown_records_what_a_running_attempt_had_reported() {
    let tasks = three();
    let alpha = TaskKey(0);
    let mut wide = Wide::durable(
        "coordinator-shutdown-charges",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let runner = Arc::clone(&wide.env.runner);
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            if gating(view, 0) {
                assert!(view.injector.inject(ToCoordinator::Shutdown));
                return Some(Release::Injected);
            }
            released(view, |invocation| worker(invocation) == Some(alpha))
        }),
    );
    let error = drive(&mut wide, Some(&mut scheduler)).expect_err("a shutdown ends the command");
    drop(scheduler);
    assert!(
        error.to_string().contains("shut down")
            && error.to_string().contains("the run is resumable"),
        "{error}"
    );
    assert!(
        error.to_string().contains(
            "nothing was appended but the record of the review passes a verification had charged \
             and of what each attempt had been charged"
        ),
        "the refusal names both records the end of a command may append: {error}"
    );
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    assert_eq!(count(&events, "attempt_started"), 3, "{kinds:?}");
    assert!(
        kinds.ends_with(&["attempt_started", "attempt_charged"]),
        "the charge is the one event after the shutdown: {kinds:?}"
    );
    assert_eq!(charged_attempts(&events), vec![first_attempt_of(alpha, 0)]);
    live_total_is_the_logs(&wide, alpha);
    let spent = wide.run.spend().run_usd();
    assert!(
        (spent - WORKER_PRICE).abs() < 1e-9,
        "the run total is the price of the one worker that had returned: {spent}"
    );
    replay_equals_live(&wide);

    let (recovered, mut resumed) = wide
        .resume("inc-2", holding(&tasks, &[]), unlimited())
        .expect("the next process resumes the shut-down run");
    assert_eq!(recovered.interrupted, 3, "every open attempt is settled");
    let events = resumed.env.durable_events();
    let kinds = kinds_of(&events);
    let charged = position(&kinds, "attempt_charged", 0);
    let interrupted: Vec<Option<TaskKey>> =
        kinds_and_attempts(events.get(charged + 1..).unwrap_or_default())
            .into_iter()
            .filter(|(kind, _)| *kind == "attempt_interrupted")
            .map(|(_, key)| key)
            .collect();
    assert_eq!(
        interrupted,
        vec![Some(alpha), Some(TaskKey(1)), Some(TaskKey(2))],
        "the resume settles the charged attempt as interrupted, like the others: {kinds:?}"
    );
    assert_eq!(
        interruption_details(&events, alpha),
        vec![
            "the coordinator that started this attempt did not survive it; recovery step (d) \
             settles every in-flight identity interrupted before any resume"
        ],
        "the resume's detail does not call the spend the log holds unknown"
    );
    let replayed = resumed.run.spend().run_usd();
    assert!(
        (replayed - spent).abs() < 1e-9,
        "the resume counts the attempt once: {spent} -> {replayed}"
    );
    live_total_is_the_logs(&resumed, alpha);

    let runner = Arc::clone(&resumed.env.runner);
    let mut scheduler = Scheduler::first(&runner);
    let progress = drive(&mut resumed, Some(&mut scheduler)).expect("the resumed run completes");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    assert_eq!(
        charged_attempts(&resumed.env.durable_events()),
        vec![first_attempt_of(alpha, 0)],
        "nothing charges the interrupted attempt again"
    );
    live_total_is_the_logs(&resumed, alpha);
    replay_equals_live(&resumed);
}

pub(super) fn another_pipelines_error_records_what_every_other_attempt_had_reported() {
    let tasks = three();
    let (alpha, beta, gamma) = (TaskKey(0), TaskKey(1), TaskKey(2));
    // Alpha's first attempt fails its gate, so its second runs in the newest pipeline and its
    // completion arrives after beta's.
    let mut wide = Wide::started_with(
        "coordinator-error-charges",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[(0, 1)]),
    );
    let runner = Arc::clone(&wide.env.runner);
    runner.panic_when_released(
        AttemptIdentities::new(gamma, GenerationId(0), AttemptNumber(1)).worker(),
    );
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            if count(view.run.events(), "attempt_finished") == 0 {
                return released(view, |invocation| attempt_key(invocation) == Some(0));
            }
            released(view, |invocation| worker(invocation) == Some(alpha))
                .or_else(|| released(view, |invocation| worker(invocation) == Some(beta)))
                .or_else(|| released(view, |invocation| worker(invocation) == Some(gamma)))
        }),
    );
    let error = drive(&mut wide, Some(&mut scheduler))
        .expect_err("gamma's panic ends the command")
        .to_string();
    drop(scheduler);
    assert!(
        error.contains("a pipeline panicked") && error.contains("fell over"),
        "gamma's own completion ends the command: {error}"
    );
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    assert!(
        kinds.ends_with(&["attempt_started", "attempt_charged", "attempt_charged"]),
        "the two charges are the only events after the error: {kinds:?}"
    );
    assert_eq!(
        charged_attempts(&events),
        vec![
            first_attempt_of(beta, 0),
            (alpha, GenerationId(0), AttemptNumber(2), Some(WORKER_PRICE)),
        ],
        "one charge for each worker that had returned, in the order their completions arrived"
    );
    for key in [alpha, beta, gamma] {
        live_total_is_the_logs(&wide, key);
    }
    let spent = wide.run.spend().run_usd();
    assert!(
        (spent - 3.0 * WORKER_PRICE).abs() < 1e-9,
        "the run total is alpha's settled attempt and the two charges: {spent}"
    );
    replay_equals_live(&wide);
}

/// The attempts whose charge the coordinator keeps for its end, with their price.
fn kept_charges(coordinator: &Coordinator<'_>) -> Vec<ChargedAttempt> {
    coordinator
        .charged
        .iter()
        .flat_map(|unrecorded| &unrecorded.attempts)
        .map(|charged| {
            (
                charged.key,
                charged.generation,
                charged.attempt,
                charged.cost_usd,
            )
        })
        .collect()
}

pub(super) fn a_late_or_duplicate_completion_of_an_attempt_charges_nothing() {
    let tasks = three();
    let (alpha, beta, gamma) = (TaskKey(0), TaskKey(1), TaskKey(2));
    let mut wide = Wide::started_with(
        "coordinator-late-completions",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[(0, 1)]),
    );
    // Alpha's first attempt settles, and its second, beta's and gamma's are open at the end.
    let runner = Arc::clone(&wide.env.runner);
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            if count(view.run.events(), "attempt_finished") == 0 {
                return released(view, |invocation| attempt_key(invocation) == Some(0));
            }
            assert!(view.injector.inject(ToCoordinator::Shutdown));
            Some(Release::Injected)
        }),
    );
    drive(&mut wide, Some(&mut scheduler)).expect_err("the shutdown ends the command");
    drop(scheduler);
    let before = wide.env.durable_events();
    assert_eq!(count(&before, "attempt_started"), 4);
    assert_eq!(charged_attempts(&before), Vec::new());

    // The same attempts in a coordinator that takes each message as the test gives it.
    let seams = wide.env.seams();
    let mut hooks = wide.env.hooks();
    let pipelines = wide.env.pipelines();
    let of = |key: TaskKey| PipelineId(u64::from(key.0) + 1);
    let live = [alpha, beta, gamma]
        .into_iter()
        .map(|key| {
            (
                of(key),
                Live {
                    identity: attempt_identity(key.0),
                    cancel: Cancellation::new(),
                    cancelled: false,
                    busy: Busy::Running,
                    running: None,
                    job: None,
                },
            )
        })
        .collect();
    let completed = |pipeline: PipelineId, identity: Identity, charged| ToCoordinator::Judged {
        pipeline,
        identity,
        outcome: Ok(forged()),
        charged,
    };
    let priced = |usd: f64| {
        let mut charged = crate::engine::topology::attempt::AttemptSpend::default();
        charged.worker_reported(Some(usd));
        charged
    };
    // A price that would show in the log if a discarded completion's were recorded.
    let forged_usd = 1_000.0;
    {
        let mut coordinator = coordinator_of(&mut wide.run, &seams, &mut hooks, &pipelines, live);
        let mut deliver = |origin: Origin, message: ToCoordinator| {
            coordinator
                .handle(origin, message)
                .expect("a discarded completion is no error");
            kept_charges(&coordinator)
        };
        deliver(Origin::Pipeline, ToCoordinator::Shutdown);
        let own = || attempt_identity(beta.0);
        let another_attempt = Identity::Attempt {
            key: beta,
            generation: GenerationId(0),
            attempt: AttemptNumber(2),
        };
        for (what, origin, pipeline, identity) in [
            ("an injected completion", Origin::Injected, of(beta), own()),
            (
                "one that names another attempt of the task",
                Origin::Pipeline,
                of(beta),
                another_attempt,
            ),
            (
                "one that names another live pipeline's attempt",
                Origin::Pipeline,
                of(beta),
                attempt_identity(gamma.0),
            ),
            (
                "one from a pipeline that is not live",
                Origin::Pipeline,
                PipelineId(99),
                own(),
            ),
        ] {
            assert_eq!(
                deliver(origin, completed(pipeline, identity, priced(forged_usd))),
                Vec::new(),
                "{what} adds no charge"
            );
        }
        let once = vec![first_attempt_of(beta, 0)];
        assert_eq!(
            deliver(
                Origin::Pipeline,
                completed(of(beta), own(), priced(WORKER_PRICE))
            ),
            once,
            "the pipeline's own completion adds the attempt's charge"
        );
        assert_eq!(
            deliver(
                Origin::Pipeline,
                completed(of(beta), own(), priced(forged_usd))
            ),
            once,
            "a duplicate of it adds none"
        );
        deliver(
            Origin::Pipeline,
            completed(
                of(gamma),
                attempt_identity(gamma.0),
                crate::engine::topology::attempt::AttemptSpend::default(),
            ),
        );
        // The log has alpha's first attempt settled, with its spend.
        deliver(
            Origin::Pipeline,
            completed(of(alpha), attempt_identity(alpha.0), priced(forged_usd)),
        );
        let error = coordinator
            .finish()
            .expect_err("the shutdown ends the command")
            .to_string();
        assert!(error.contains("shut down"), "{error}");
    }
    let events = wide.env.durable_events();
    assert_eq!(
        kinds_of(events.get(before.len()..).unwrap_or_default()),
        vec!["attempt_charged"],
        "one event follows from the eight completions"
    );
    assert_eq!(charged_attempts(&events), vec![first_attempt_of(beta, 0)]);
    for key in [alpha, beta, gamma] {
        live_total_is_the_logs(&wide, key);
    }
    replay_equals_live(&wide);
}

pub(super) fn a_shutdown_after_a_halt_records_the_charges_and_leaves_the_closure_to_a_resume() {
    let tasks = three();
    let (beta, gamma) = (TaskKey(1), TaskKey(2));
    let mut wide = Wide::durable(
        "coordinator-halt-then-shutdown",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let runner = Arc::clone(&wide.env.runner);
    let mut scheduler = shutdown_at_first_point(&runner);
    drive(&mut wide, Some(&mut scheduler)).expect_err("the shutdown ends the command");
    drop(scheduler);

    // Alpha's attempt settles with a halt, and no process has begun the closure.
    let seams = wide.env.seams();
    let mut hooks = wide.env.hooks();
    wide.run
        .emit(
            planted_settlement(
                TaskKey(0),
                crate::topology::events::SettlementTransition::Failed {
                    halts_run: true,
                    reason: "a halting settlement".to_owned(),
                },
            ),
            &seams,
            &mut hooks,
        )
        .expect("the fold takes the halting settlement");
    let before = wide.env.durable_events();
    assert_eq!(count(&before, "attempt_started"), 3);
    assert_eq!(charged_attempts(&before), Vec::new());

    // The other two in a coordinator that takes each message as the test gives it.
    let pipelines = wide.env.pipelines();
    let of = |key: TaskKey| PipelineId(u64::from(key.0) + 1);
    let live = [beta, gamma]
        .into_iter()
        .map(|key| {
            (
                of(key),
                Live {
                    identity: attempt_identity(key.0),
                    cancel: Cancellation::new(),
                    cancelled: false,
                    busy: Busy::Running,
                    running: None,
                    job: None,
                },
            )
        })
        .collect();
    let mut reported = crate::engine::topology::attempt::AttemptSpend::default();
    reported.worker_reported(Some(WORKER_PRICE));
    {
        let mut coordinator = coordinator_of(&mut wide.run, &seams, &mut hooks, &pipelines, live);
        coordinator.halt();
        coordinator
            .handle(Origin::Injected, ToCoordinator::Shutdown)
            .expect("a shutdown is no error");
        for (key, charged) in [
            (beta, reported),
            (
                gamma,
                crate::engine::topology::attempt::AttemptSpend::default(),
            ),
        ] {
            coordinator
                .handle(
                    Origin::Pipeline,
                    ToCoordinator::Judged {
                        pipeline: of(key),
                        identity: attempt_identity(key.0),
                        outcome: Ok(forged()),
                        charged,
                    },
                )
                .expect("a discarded completion is no error");
        }
        let error = coordinator
            .finish()
            .expect_err("the shutdown ends the command")
            .to_string();
        assert!(
            error.contains("shut down") && error.contains("the run is resumable"),
            "the shutdown takes the place of the halt's closure: {error}"
        );
    }
    let events = wide.env.durable_events();
    assert_eq!(
        kinds_of(events.get(before.len()..).unwrap_or_default()),
        vec!["attempt_charged"],
        "the record is the one event: nothing is settled and nothing is closed"
    );
    assert_eq!(charged_attempts(&events), vec![first_attempt_of(beta, 0)]);
    replay_equals_live(&wide);

    let (recovered, resumed) = finish_resumed_halted(wide, "halt then shutdown");
    assert_eq!(
        recovered.interrupted, 2,
        "the next process settles beta's and gamma's attempts"
    );
    let events = resumed.env.durable_events();
    assert_eq!(count(&events, "run_finished"), 1);
    assert_eq!(
        charged_attempts(&events),
        vec![first_attempt_of(beta, 0)],
        "nothing charges beta's attempt again"
    );
    replay_equals_live(&resumed);
}

pub(super) fn a_failed_charge_append_ends_the_command_and_names_every_attempt_not_recorded() {
    let tasks = three();
    let mut wide = Wide::started_with(
        "coordinator-torn-charges",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let runner = Arc::clone(&wide.env.runner);
    let harness = Arc::clone(&wide.env.harness);
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(move |view: &Quiescent<'_>| {
            if (0..3).all(|key| gating(view, key)) {
                harness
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
                assert!(view.injector.inject(ToCoordinator::Shutdown));
                return Some(Release::Injected);
            }
            released(view, |invocation| worker(invocation).is_some())
        }),
    );
    let error = drive(&mut wide, Some(&mut scheduler))
        .expect_err("the append of the first charge is cut off")
        .to_string();
    drop(scheduler);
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
        warned(["in place of what had ended the attempt", "a shutdown"]),
        1,
        "a warning keeps the shutdown: {warnings:?}"
    );
    for (key, why) in [
        (0, "the append of that attempt_charged failed"),
        (1, "this one was not offered to the log"),
        (2, "this one was not offered to the log"),
    ] {
        let attempt = format!(
            "known price of $0.2500 and the 0 review pass(es) attempt 1 of task {key} \
             generation 0 was charged"
        );
        assert_eq!(
            (warned([&attempt, why]), warned([&attempt, ""])),
            (1, 1),
            "one warning names task {key}'s attempt and says why: {warnings:?}"
        );
    }
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    assert_eq!(count(&events, "attempt_started"), 3, "{kinds:?}");
    assert_eq!(
        kinds.last(),
        Some(&"attempt_started"),
        "the log holds no charge: {kinds:?}"
    );
    for key in [TaskKey(0), TaskKey(1), TaskKey(2)] {
        live_total_is_the_logs(&wide, key);
    }
    let spent = wide.run.spend().run_usd();
    assert!(
        spent.abs() < 1e-9,
        "no charge the log does not hold is in the live total: {spent}"
    );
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
