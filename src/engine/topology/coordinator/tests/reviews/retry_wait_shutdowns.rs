#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

fn retained_attempt_finished_of_delta(body: &TopologyEventBody) -> bool {
    matches!(body, TopologyEventBody::AttemptFinished { data } if data.key == TaskKey(3))
}

/// `charged` is the tasks whose first attempts have a charge recorded after the shutdown, in order.
fn stopped_and_recorded(
    wide: &Wide,
    error: &UpstrokeError,
    at_shutdown: usize,
    sequence: SequenceId,
    retried: TaskKey,
    charged: &[u32],
) {
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    let key = started_key(&events, sequence);
    let replayed = crate::engine::topology::select::Spend::replay(&events);
    let live = wide.run.spend();
    let (run_live, run_replayed) = (live.run_usd(), replayed.run_usd());
    let (task_live, task_replayed) = (live.task_usd(key), replayed.task_usd(key));
    assert!(
        (run_live - run_replayed).abs() < 1e-9 && (task_live - task_replayed).abs() < 1e-9,
        "the passes charged before the stop are recorded, so replay counts what was charged \
         live: the run ${run_live:.2} live and ${run_replayed:.2} replayed, the verifying task \
         {} ${task_live:.2} live and ${task_replayed:.2} replayed, {} record(s), and after the \
         shutdown {:?}",
        key.index(),
        count(&events, "merge_verification_charged"),
        kinds_of(wide.run.events())
            .get(at_shutdown..)
            .unwrap_or_default()
    );
    records_both_passes(wide, sequence);
    let message = error.to_string();
    assert!(
        message.contains("shut down")
            && message.contains(
                "nothing was appended but the record of the review passes a verification \
                 had charged"
            ),
        "the command ends on the shutdown, which says what it appended: {message}"
    );
    let warnings = wide.run.warnings().join("\n");
    assert!(
        warnings.contains("a registry access's wait inside a transition met a shutdown"),
        "the retry's wait answered the shutdown and stopped the run: {warnings}"
    );
    assert!(
        !warnings.contains("the append recording the review passes a verification charged failed"),
        "the record's append did not fail: {warnings}"
    );
    let appended: Vec<(&str, Option<Identity>)> = wide
        .run
        .events()
        .get(at_shutdown..)
        .expect("the log holds what it held at the shutdown")
        .iter()
        .map(|event| {
            let attempt = match &event.body {
                TopologyEventBody::AttemptCharged { data } => Some(Identity::Attempt {
                    key: data.key,
                    generation: data.generation,
                    attempt: data.attempt,
                }),
                _ => None,
            };
            (event.body.kind(), attempt)
        })
        .collect();
    let expected: Vec<(&str, Option<Identity>)> =
        std::iter::once(("merge_verification_charged", None))
            .chain(
                charged
                    .iter()
                    .map(|key| ("attempt_charged", Some(attempt_identity(*key)))),
            )
            .collect();
    assert_eq!(
        appended, expected,
        "nothing but the record and these tasks' charges was appended after the wait answered \
         the shutdown"
    );
    assert_eq!(
        of_key(&events, "attempt_started", retried.0),
        1,
        "the stopped retry started no attempt: {kinds:?}"
    );
    assert!(
        terminals_of(&events, sequence).is_empty(),
        "the record is no terminal: {kinds:?}"
    );
    assert!(
        verifying(wide.run.fold(), sequence),
        "the fold still holds the verification open: {:?}",
        wide.run.fold().transaction()
    );
    replay_equals_live(wide);
    published_as_the_log_authorizes(wide);
    assert!(wide.run.invocations_balance(), "{warnings}");
    assert!(
        wide.run.stopped().is_none(),
        "the run reopens when its coordinator is gone"
    );
}

fn sequence_endings(
    wide: &Wide,
    sequence: SequenceId,
) -> Vec<(InvocationId, crate::engine::topology::scaffold::Ending)> {
    wide.env
        .runner
        .endings()
        .into_iter()
        .filter(|(invocation, _)| {
            matches!(invocation, InvocationId::Sequence { sequence: of, .. } if *of == sequence)
        })
        .collect()
}

pub(super) fn a_shutdown_answered_inside_a_retrys_wait_records_the_passes_its_cancelled_verification_charged()
 {
    let tasks = [
        WideTask::independent("beta"),
        WideTask::independent("alpha"),
        WideTask::independent("gamma"),
    ];
    let mut wide = Wide::durable(
        "coordinator-o14b2-cancelled",
        &tasks,
        3,
        reviewing(3),
        holding(&tasks, &[(0, 1)]),
    );
    let (error, at_shutdown) = stopped_inside_a_retrys_wait(
        &mut wide,
        TearAt::Fold(retained_attempt_finished_of_beta),
        Box::new(|view: &Quiescent<'_>| {
            if count(view.run.events(), "task_merged") == 0 {
                return released(view, |invocation| attempt_key(invocation) == Some(1));
            }
            if view
                .invoking
                .iter()
                .any(|invocation| review_pass(invocation, 2))
            {
                return released(view, |invocation| attempt_key(invocation) == Some(0))
                    .or(Some(Release::Nothing));
            }
            released(view, |invocation| attempt_key(invocation) == Some(2)).or_else(|| {
                released(view, |invocation| {
                    sequence_invocation(invocation) && !review_pass(invocation, 2)
                })
            })
        }),
    );
    let sequence = SequenceId(1);
    let endings = sequence_endings(&wide, sequence);
    assert!(
        endings
            .iter()
            .any(|(invocation, ending)| review_pass(invocation, 2)
                && *ending == crate::engine::topology::scaffold::Ending::Cancelled),
        "the third reviewer was still running, and the shutdown cancelled it: {endings:?}"
    );
    stopped_and_recorded(&wide, &error, at_shutdown, sequence, TaskKey(0), &[]);
    let key = started_key(&wide.env.durable_events(), sequence);
    resumed_to_completion(wide, &tasks, key, sequence);
}

pub(super) fn a_shutdown_answered_inside_a_retrys_wait_after_the_result_arrived_records_both() {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
        WideTask::independent("gamma"),
        WideTask::independent("delta"),
    ];
    let mut wide = Wide::durable(
        "coordinator-o14b2-arrived",
        &tasks,
        4,
        reviewing(2),
        holding(&tasks, &[(3, 1)]),
    );
    let (error, at_shutdown) = stopped_inside_a_retrys_wait(
        &mut wide,
        TearAt::Fold(retained_attempt_finished_of_delta),
        Box::new(|view: &Quiescent<'_>| {
            if count(view.run.events(), "task_merged") == 0 {
                return released(view, |invocation| attempt_key(invocation) == Some(0));
            }
            if view.run.fold().transaction().is_none() {
                return released(view, |invocation| attempt_key(invocation) == Some(1));
            }
            if verification_live(view) {
                return released(view, |invocation| {
                    matches!(worker(invocation), Some(TaskKey(2) | TaskKey(3)))
                })
                .or_else(|| released(view, sequence_invocation));
            }
            released(view, |invocation| {
                attempt_key(invocation) == Some(3)
                    && matches!(role_of(invocation), Some(AttemptRole::Gate(_)))
            })
            .or_else(|| released(view, |_| true))
        }),
    );
    let sequence = SequenceId(1);
    let endings = sequence_endings(&wide, sequence);
    assert!(
        endings.len() == 3
            && endings.iter().all(|(_, ending)| {
                *ending == crate::engine::topology::scaffold::Ending::Completed
            }),
        "the verification's gate and both reviewers ended before the shutdown, so its \
         result had arrived: {endings:?}"
    );
    assert!(
        sequence_endings(&wide, sequence)
            .iter()
            .all(|(invocation, _)| !review_pass(invocation, 2)),
        "two reviewers verify"
    );
    // Gamma's worker had returned.
    stopped_and_recorded(&wide, &error, at_shutdown, sequence, TaskKey(3), &[2]);
    // A stop by a signal appends each record as its completion arrives, so gamma's charge may
    // stand first. The next process then reads the same state and the same spend.
    let log = wide.env.durable_events();
    let mut swapped = log.clone();
    let charge = swapped.pop().expect("gamma's charge ends the log");
    let record = swapped
        .pop()
        .expect("the verification's record is before it");
    swapped.extend([charge, record]);
    let kinds = kinds_of(&swapped);
    assert!(
        kinds.ends_with(&["attempt_charged", "merge_verification_charged"]),
        "{kinds:?}"
    );
    let replayed = TopologyFold::replay(wide.env.inputs.clone(), &swapped)
        .expect("the fold takes the two records in either order");
    assert_eq!(replayed.state(), wide.run.fold().state());
    let totals = |events: &[TopologyEvent]| {
        let spend = crate::engine::topology::select::Spend::replay(events);
        let mut usd = vec![spend.run_usd()];
        usd.extend((0..4).map(|key| spend.task_usd(TaskKey(key))));
        usd
    };
    for (either, recorded) in totals(&swapped).into_iter().zip(totals(&log)) {
        assert!((either - recorded).abs() < 1e-9, "{either} and {recorded}");
    }
    let key = started_key(&wide.env.durable_events(), sequence);
    resumed_to_completion(wide, &tasks, key, sequence);
}

pub(super) fn the_record_past_a_stop_leaves_the_run_stopped_for_what_follows() {
    let tasks = two_independent();
    let mut wide = Wide::started_with(
        "stopped-record-then-dispatch",
        &tasks,
        2,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let mut hooks = wide.env.hooks();
    let seams = wide.env.seams();
    let pipelines = wide.env.pipelines();
    let before = wide.run.events().len();
    let (stopped, recorded, still, dispatched) = {
        let mut coordinator = coordinator_of(
            &mut wide.run,
            &seams,
            &mut hooks,
            &pipelines,
            BTreeMap::new(),
        );
        coordinator
            .outbox
            .send(ToCoordinator::Shutdown)
            .expect("shutdown reaches inbox");
        let stopped = crate::workspace_manager::EffectHooks::registry_pause(
            &mut coordinator,
            Duration::from_millis(5),
        );
        let recorded = coordinator.run.record_charged_past_the_stop(
            crate::engine::topology::run::Charged {
                sequence: SequenceId(1),
                reviews: Vec::new(),
            },
            coordinator.seams,
            coordinator.hooks,
        );
        let still = coordinator.run.stopped().map(str::to_owned);
        let dispatched = crate::engine::topology::run::begin_dispatch(
            &mut coordinator,
            seams.manager,
            TaskKey(0),
            GenerationId(0),
            false,
        );
        (stopped, recorded, still, dispatched)
    };
    let stopped = stopped.expect_err("a wait that answered a shutdown ends in an error");
    assert!(stopped.to_string().contains("met a shutdown"), "{stopped}");
    recorded.expect("a record of no pass offers nothing and fails nothing");
    assert!(
        still
            .as_deref()
            .is_some_and(|why| why.contains("met a shutdown")),
        "the stop is lifted for the record's offer alone and holds after it: {still:?}"
    );
    let refused = dispatched.expect_err("the run is still stopped for what follows the record");
    assert!(
        refused
            .to_string()
            .contains("nothing further is appended in this process"),
        "the run's emitter refused the dispatch's first append: {refused}"
    );
    assert!(
        refused.to_string().contains(
            "but the record of the review passes a verification had charged: a registry \
             access's wait inside a transition met a shutdown"
        ),
        "the refusal names the one append made past the stop, then the stop: {refused}"
    );
    assert!(
        wide.run.events()[before..].is_empty(),
        "{:?}",
        kinds_of(&wide.run.events()[before..])
    );
    assert!(wide.run.stopped().is_some());
    wide.run.reopen();
}

/// Beta's charge is kept and gamma's pipeline has not returned when the command finishes.
#[cfg(unix)]
pub(super) fn a_finish_with_a_kept_charge() {
    use crate::agent::proc::stop::alone;

    if alone::case().is_none() {
        return;
    }
    let tasks = three();
    let (beta, gamma) = (TaskKey(1), TaskKey(2));
    let mut wide = Wide::durable(
        "coordinator-finish-kept-charge",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let runner = Arc::clone(&wide.env.runner);
    let mut starting = shutdown_at_first_point(&runner);
    drive(&mut wide, Some(&mut starting)).expect_err("the shutdown ends the command");
    drop(starting);

    let mut hooks = wide.env.hooks();
    let seams = wide.env.seams();
    let pipelines = wide.env.pipelines();
    let of = |key: TaskKey| PipelineId(u64::from(key.0) + 1);
    let live = BTreeMap::from([beta, gamma].map(|key| {
        let pipeline = Live {
            identity: attempt_identity(key.0),
            cancel: Cancellation::new(),
            cancelled: false,
            busy: Busy::Awaiting,
            running: None,
            job: None,
        };
        (of(key), pipeline)
    }));
    let completed = |key: TaskKey| {
        let mut charged = crate::engine::topology::attempt::AttemptSpend::default();
        charged.worker_reported(Some(0.25));
        ToCoordinator::Judged {
            pipeline: of(key),
            identity: attempt_identity(key.0),
            outcome: Ok(forged()),
            charged,
        }
    };
    let charges = || count(&wide.env.durable_events(), "attempt_charged");
    let (outbox, inbox) = mpsc::unbounded_channel();
    let mut last = Some(completed(gamma));
    let mut when_it_waited = None;
    // Called on the coordinator's own thread when it has no message left, so gamma returns only
    // after the log was read.
    let mut waiting = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            let last = last.take()?;
            when_it_waited = Some(charges());
            assert!(outbox.send(last).is_ok() && view.injector.inject(ToCoordinator::Shutdown));
            Some(Release::Injected)
        }),
    );
    {
        let mut coordinator = coordinator_of(&mut wide.run, &seams, &mut hooks, &pipelines, live);
        coordinator.inbox = inbox;
        coordinator.observer = Some(&mut waiting);
        coordinator.shut_down();
        coordinator
            .handle(Origin::Pipeline, completed(beta))
            .expect("a discarded completion is no error");
        alone::signal();
        let error = coordinator
            .finish()
            .expect_err("the shutdown ends the command")
            .to_string();
        assert!(error.contains("shut down"), "{error}");
    }
    drop(waiting);
    assert_eq!(
        when_it_waited,
        Some(1),
        "beta's charge is in the log before the command waits for gamma"
    );
    assert_eq!(charges(), 2, "each charge is recorded once");
}

/// Each charge of the log: its task (none for a verification), and how many reviews it has.
fn charges_of(wide: &Wide) -> Vec<(Option<TaskKey>, usize)> {
    let events = wide.env.durable_events();
    let charge = |event: &TopologyEvent| match &event.body {
        TopologyEventBody::AttemptCharged { data } => Some((Some(data.key), data.reviews.len())),
        TopologyEventBody::MergeVerificationCharged { data } => Some((None, data.reviews.len())),
        _ => None,
    };
    events.iter().filter_map(charge).collect()
}

/// The last task's worker holds the one slot of its agent, and a first review waits for it: that
/// of the first attempt, or, with a third task, that of the second candidate's verification.
pub(super) fn a_shutdown_while_first_reviews_wait_for_a_slot_records_no_review() {
    let charged = [(2, 1), (3, 2)].map(|(count, last)| {
        let last = Some(TaskKey(last));
        let names = ["alpha", "beta", "gamma"].into_iter().take(count);
        let tasks: Vec<_> = names.map(WideTask::independent).collect();
        let (tag, runner) = ("coordinator-queued-first-review", holding(&tasks, &[]));
        let mut wide = Wide::started_with(tag, &tasks, 2, WidePlans::default(), runner);
        let runner = Arc::clone(&wide.env.runner);
        let review = |of: &InvocationId| matches!(role_of(of), Some(AttemptRole::ReviewPass(_)));
        let mut held = None;
        let mut scheduler = Scheduler::scripted(
            &runner,
            Box::new(|view: &Quiescent<'_>| {
                if held.is_some() {
                    return None;
                }
                // Reviews go last: the second attempt's is in line before the third worker.
                let next = released(view, |of| worker(of) != last && !review(of))
                    .or_else(|| released(view, |of| worker(of) != last));
                next.or_else(|| {
                    let workers: Vec<_> = view.invoking.iter().map(worker).collect();
                    held = Some((workers, view.live.len(), verification_live(view)));
                    assert!(view.injector.inject(ToCoordinator::Shutdown));
                    Some(Release::Injected)
                })
            }),
        );
        let mut hooks = wide.env.hooks();
        let one = crate::engine::topology::scaffold::SlotLimitsOf::Exactly(1, 1);
        let (seams, pipelines) = (wide.env.seams(), wide.env.pipelines_limited(one));
        wide.run
            .run_concurrently(&seams, &pipelines, &mut hooks, Some(&mut scheduler))
            .expect_err("the shutdown ends the command");
        drop(scheduler);
        let expected = Some((vec![last], 2, count == 3));
        assert_eq!(held, expected, "the last worker runs, one review waits");
        charges_of(&wide)
    });
    assert_eq!(
        charged,
        [vec![(Some(TaskKey(0)), 0)], Vec::new()],
        "a review that never had a slot is no review of its attempt or its verification"
    );
}

/// Asks the coordinator's thread for a review's re-ask. The first call it lets through.
struct ReAsking {
    first: InvocationId,
    asked: std::sync::mpsc::Sender<(InvocationId, Reply)>,
}

impl crate::engine::topology::preflight::Registrar for ReAsking {
    fn admit(
        &self,
        invocation: &InvocationId,
        _: Option<(SlotPair, Standing)>,
    ) -> Result<(), UpstrokeError> {
        if *invocation == self.first {
            return Ok(());
        }
        let (reply, answer) = oneshot::channel();
        drop(self.asked.send((invocation.clone(), reply)));
        answer.blocking_recv().expect("the reply")
    }

    fn ended(&self, _: &InvocationId, _: InvocationEnd) -> Result<(), UpstrokeError> {
        Ok(())
    }
}

/// Runs a review whose first reply is priced and holds no verdict, and asks the coordinator for
/// its re-ask: at once, or, with `granted`, as the waiter that the holder's slot goes to. Says
/// what is wrong unless the refusal ends the review as a cancelled one, with its first price told.
fn a_re_ask_refused(
    coordinator: &mut Coordinator<'_>,
    (pipeline, key): (u64, u32),
    granted: Option<&Waiting>,
) -> Option<String> {
    use crate::agent::AdapterSource;
    use crate::engine::topology::attempt::ReviewPasses;
    use crate::engine::topology::preflight::{Carried, Registering, Slots};
    use crate::engine::topology::scaffold::{AGENT, AnsweringAdapter, ScaffoldAdapters, exited};

    let pipeline = PipelineId(pipeline);
    let of = AttemptIdentities::new(TaskKey(key), GenerationId(0), AttemptNumber(1));
    let (pass, reask) = (of.review_pass(0, 0), of.review_reask(0, 0));
    let standing = Standing::of(coordinator.run.fold(), &pass);
    let cancel = coordinator.live[&pipeline].cancel.clone();
    let (asked, asks) = std::sync::mpsc::channel();
    let first = pass.clone();
    let asking = ReAsking { first, asked };
    let review = move || {
        let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "re-ask")
            .expect("a scratch tree");
        let reply = |_: &_| Ok(exited(0, AnsweringAdapter::NO_VERDICT.to_owned()));
        let runner = RecordingRunner::new().answering(Box::new(reply));
        let carried = Carried::new(cancel, Vec::new());
        let pool = None;
        let slots = Slots::Pipeline { standing, pool };
        let adapters = ScaffoldAdapters::pricing_what_is_printed(None, Some(PASS_COST));
        let told = std::cell::RefCell::new(Vec::new());
        let effort = crate::ir::Effort::High;
        let ended = crate::engine::attempt::LegacyReviewPasses.run(
            &crate::review::ReviewCx {
                adapter: adapters.get(AGENT).expect("the reviewer's adapter"),
                profile: crate::review::profile_for(AGENT, "opus", "review", effort),
                lens: crate::review::Lens::Acceptance,
                task: crate::review::ReviewSubject {
                    title: "alpha",
                    body: "",
                    acceptance: &[],
                },
                diff: "",
                artifacts: &[],
                decisions: &[],
                workspace: tree.path(),
                settings_dir: tree.path(),
                reviews_dir: tree.path(),
                stem: "re-ask".to_owned(),
                timeout: BOUND,
                spent: Some(&|price| told.borrow_mut().push(price)),
            },
            &Registering::new(&runner, &asking, slots).carrying(&carried),
            &crate::review::ReviewInvocations { pass, reask },
        );
        let (ended, told) = (format!("{ended:?}"), told.into_inner());
        let right = told == [Some(PASS_COST)]
            && ended.starts_with("Err(")
            && ended.contains("cancelled before any process of it started");
        (!right).then(|| format!("{told:?}, {ended}"))
    };
    std::thread::scope(|scope| {
        let review = scope.spawn(review);
        let (invocation, reply) = asks.recv_timeout(BOUND).expect("the re-ask registers");
        let message = if let Some(ids) = granted {
            let waiting = (pipeline, reply);
            coordinator.replies.insert(ids.waiter.clone(), waiting);
            ToCoordinator::Ended {
                pipeline: PipelineId(3),
                invocation: ids.holder.clone(),
                end: InvocationEnd::Completed,
            }
        } else {
            ToCoordinator::Admit {
                pipeline,
                invocation,
                pair: None,
                reply,
            }
        };
        let handled = coordinator.handle(Origin::Pipeline, message);
        handled.expect("the message is handled");
        review.join().expect("the review returns")
    })
}

/// The three places at which a coordinator that has not cancelled the pipeline yet refuses it.
pub(super) fn a_re_ask_refused_before_its_pipeline_is_cancelled_is_a_cancelled_one() {
    let wrong = [
        ("re-ask-halted", Decline::Halting, (4, 3)),
        ("re-ask-closed", Decline::UnderABudgetStop, (1, 0)),
        ("re-ask-granted", Decline::Halting, (2, 2)),
    ]
    .map(|(tag, decline, of)| {
        let refused = |coordinator: &mut Coordinator<'_>, ids: &Waiting| {
            a_re_ask_refused(coordinator, of, (tag == "re-ask-granted").then_some(ids))
        };
        with_a_waiter_behind_a_decline(tag, decline, refused).found
    });
    assert_eq!(wrong, [None, None, None], "halted, closed, granted a slot");
}

/// Answers as the run's runner does, but a signal comes once a review is granted, and `refusing`,
/// a runner of the product, is asked to start `program` for it. The coordinator is held until
/// `go_on`: until `refusing` has returned or, with `cancelled_first`, only until the signal is
/// stored, and then `refusing` is asked once the review's pipeline is cancelled.
#[cfg(unix)]
struct ASignalAtTheReview {
    inner: Arc<RecordingRunner>,
    refusing: Box<dyn Runner>,
    program: &'static str,
    cancelled_first: bool,
    go_on: std::sync::mpsc::Sender<()>,
}

#[cfg(unix)]
impl Runner for ASignalAtTheReview {
    fn run<'a>(
        &'a self,
        request: &'a crate::runner::RunnerRequest,
        call: crate::runner::RunnerCall<'a>,
    ) -> crate::runner::RunFuture<'a> {
        if request.role != crate::runner::ExecutionRole::Review {
            return self.inner.run(request, call);
        }
        crate::agent::proc::stop::alone::signal();
        let cancellation = call.into_parts().cancellation;
        Box::pin(async move {
            use std::task::Poll;

            if self.cancelled_first {
                let _ = self.go_on.send(());
                // Bounded by the process of this case.
                std::future::poll_fn(|context| {
                    if cancellation.register(context.waker()) {
                        Poll::Ready(())
                    } else {
                        Poll::Pending
                    }
                })
                .await;
            }
            let mut request = request.clone();
            request.command = crate::runner::CommandSpec::new(self.program);
            let call = crate::runner::RunnerCall::new(cancellation);
            let ended = self.refusing.run(&request, call).await;
            let _ = self.go_on.send(());
            ended
        })
    }
}

/// Holds the coordinator between a review's grant and its next look at the signal.
#[cfg(unix)]
struct HeldAtTheReview(std::sync::mpsc::Receiver<()>);

#[cfg(unix)]
impl Quiescence for HeldAtTheReview {
    fn granted(&mut self, invocation: &InvocationId) {
        use crate::runner::invocation::SequenceRole;

        let review = match invocation {
            InvocationId::Attempt { role, .. } => matches!(role, AttemptRole::ReviewPass(_)),
            InvocationId::Sequence { role, .. } => matches!(role, SequenceRole::ReviewPass(_)),
            _ => false,
        };
        if review {
            // Shorter than the bound of this case's process, so that the case says what failed.
            let told = self.0.recv_timeout(BOUND / 2);
            told.expect("the runner lets the coordinator go on");
        }
    }

    fn quiescent(&mut self, view: &Quiescent<'_>) -> Release {
        released(view, |_| true).unwrap_or(Release::Nothing)
    }
}

/// The first review of an attempt or a verification had its slot when a signal came. The signal
/// refuses its start, or the start fails for a reason of its own. Such a failure is a review
/// without a verdict, unless the pipeline was cancelled before the runner was asked.
#[cfg(unix)]
pub(super) fn a_review_beside_a_signal() {
    use crate::engine::topology::entry::container_runtime;
    use crate::engine::topology::scaffold::{container_host, container_runner};
    use crate::runner::container::container_name_for;
    use crate::runner::container::runtime::{ContainerRuntime, RuntimeOp};

    let Some(case) = crate::agent::proc::stop::alone::case() else {
        return;
    };
    let its_own = case.contains("a failure of its own");
    let cancelled_first = case.ends_with("once cancelled");
    let tasks = [WideTask::independent("alpha")];
    let (mut wide, recorded) = if case.contains("verification") {
        let wide = stale_at_width_one("signal-at-a-verification", 1, unlimited());
        (wide, Vec::new())
    } else {
        let runner = RecordingRunner::new().answering(wide_responder(&tasks, &[]));
        let plans = WidePlans::default();
        let wide = Wide::durable("signal-at-an-attempt", &tasks, 1, plans, runner);
        let reviews = usize::from(its_own && !cancelled_first);
        (wide, vec![(Some(TaskKey(0)), reviews)])
    };
    let refusing: Box<dyn Runner> = if case.starts_with("container") {
        let identity = wide.env.identity(INC_1);
        let docker: Box<dyn ContainerRuntime> = if its_own {
            // The container is created and reports another image than the recorded one, so it is
            // refused before its start. The signal refuses the cleanup alone.
            let review = AttemptIdentities::new(TaskKey(0), GenerationId(0), AttemptNumber(1));
            let (key, run) = (&identity.repo_key, &identity.run_id);
            let name = container_name_for(key, run, INC_1, &review.review_pass(0, 0));
            let docker = container_host();
            docker.substitute_reported_image_id(&name, "sha256:another");
            let refusal = "`docker rm` could not be started: agent error: process launch \
                           interrupted by a termination signal";
            docker.set_docker_stderr(RuntimeOp::Remove, refusal);
            Box::new(docker)
        } else {
            container_runtime::for_runner(&identity)
        };
        let poll = Duration::from_millis(2);
        let base = &wide.env.fixture.base;
        Box::new(container_runner(identity, base, docker, poll))
    } else {
        Box::new(crate::runner::host::HostRunner::new())
    };
    let (go_on, held) = std::sync::mpsc::channel();
    let mut held = HeldAtTheReview(held);
    let runner = ASignalAtTheReview {
        inner: Arc::clone(&wide.env.runner),
        refusing,
        program: if its_own { "no-such-program" } else { "true" },
        cancelled_first,
        go_on,
    };
    let mut hooks = wide.env.hooks();
    let ended = if case.starts_with("sequential") {
        let seams = wide.env.seams_over(&runner);
        format!("{:?}", wide.run.step(&seams, &mut hooks))
    } else {
        let (seams, none) = (wide.env.seams(), BTreeMap::new());
        let pipelines = wide.env.pipelines_over(Arc::new(runner));
        let mut coordinator = coordinator_of(&mut wide.run, &seams, &mut hooks, &pipelines, none);
        coordinator.observer = Some(&mut held);
        let ended = coordinator.drive(&crate::agent::proc::stop::listen(|| {}));
        coordinator.join();
        format!("{ended:?}")
    };
    assert_eq!(charges_of(&wide), recorded, "{case}: {ended}");
    assert!(its_own || ended.starts_with("Err("), "{ended}");
}
