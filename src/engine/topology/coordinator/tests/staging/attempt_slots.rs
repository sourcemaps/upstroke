#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;
use super::{f_bounded_case, f_report, f_unstaging};

fn f_attempt_run(
    tag: &str,
    width: u32,
    policy: FPolicy,
    configure: impl FnOnce(&mut Wide) -> Option<(FSite, FPhase, FSharedAct)>,
    responder: Option<crate::engine::topology::scaffold::Responder>,
) -> (Wide, Result<Progress, UpstrokeError>) {
    let tasks = f_one_task();
    let runner =
        RecordingRunner::new().answering(responder.unwrap_or_else(|| wide_responder(&tasks, &[])));
    let mut wide = Wide::started_with(tag, &tasks, width, WidePlans::default(), runner);
    let hooks_at = configure(&mut wide);
    let result = if width == 1 {
        let mut hooks = FHooks::over(&wide);
        if let Some((site, phase, act)) = hooks_at {
            hooks
                .effects
                .at_phase
                .push((site, phase, Box::new(move || act())));
        }
        let seams = crate::engine::topology::run::RunSeams {
            input_policy: &policy,
            ..wide.env.seams()
        };
        let result = f_step_to_error(&mut wide.run, &seams, &mut hooks);
        drop(hooks);
        result
    } else {
        let mut hooks = wide.env.hooks();
        let mut pipelines = wide.env.pipelines();
        pipelines.input_policy = Arc::new(policy);
        if let Some((site, phase, act)) = hooks_at {
            pipelines.hooks = f_pipeline_hooks(&wide, site, phase, act);
        }
        wide.run
            .run_concurrently(&wide.env.seams(), &pipelines, &mut hooks, None)
    };
    (wide, result)
}

struct FPipelineEffects {
    effects: crate::workspace_manager::HarnessEffects,
    at: (FSite, FPhase),
    act: FSharedAct,
}

impl crate::workspace_manager::EffectHooks for FPipelineEffects {
    fn phase(&mut self, site: FSite, phase: FPhase) -> crate::topology::effects::Injection {
        let answer = self.effects.phase(site, phase);
        if (site, phase) == self.at {
            (self.act)();
        }
        answer
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.effects.durability_ledger()
    }

    fn refusal_cause(&self) -> Option<String> {
        self.effects.refusal_cause()
    }

    fn registry_pause(&mut self, pause: Duration) -> Result<(), UpstrokeError> {
        self.effects.registry_pause(pause)
    }
}

struct FPipelineHooks {
    inner: crate::engine::topology::seams::HarnessTopologyHooks,
    effects: FPipelineEffects,
}

impl TopologyHooks for FPipelineHooks {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        &mut self.effects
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
}

fn f_pipeline_hooks(
    wide: &Wide,
    site: FSite,
    phase: FPhase,
    act: FSharedAct,
) -> super::super::HooksFactory {
    let harness = Arc::clone(&wide.env.harness);
    Arc::new(move || {
        Box::new(FPipelineHooks {
            inner: crate::engine::topology::seams::HarnessTopologyHooks::new(Arc::clone(&harness)),
            effects: FPipelineEffects {
                effects: crate::workspace_manager::HarnessEffects::new(Arc::clone(&harness)),
                at: (site, phase),
                act: Arc::clone(&act),
            },
        }) as Box<dyn TopologyHooks + Send>
    })
}

fn f_once_in_the_task_slot(root: PathBuf, name: &'static str) -> FSharedAct {
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    Arc::new(move || {
        if !done.swap(true, std::sync::atomic::Ordering::SeqCst) {
            let checkout = f_only_checkout_under(&root.join("tasks"));
            crate::workspace_manager::fixture::remove_file(&f_entry_of(&checkout).join(name));
        }
    })
}

pub(super) fn an_attempts_review_input_problem_read_through_a_deleted_index_is_refused_not_hidden()
{
    let mut cases = Vec::new();
    for width in [1_u32, 3] {
        let case = format!("width {width}");
        cases.push(f_bounded_case(format!("f-c1-ap {case}"), move || {
            let policy = FPolicy::acting("tasks", f_unstaging(true));
            let (wide, result) =
                f_attempt_run(&format!("f-c1-ap-w{width}"), width, policy, |_| None, None);
            let outcome = match result {
                Err(UpstrokeError::RegistryRefused { message })
                    if message.contains("the attempt's review-input read")
                        && message.contains("index") =>
                {
                    Ok(())
                }
                other => Err(format!(
                    "{other:?}: {:?}",
                    kinds_of(&wide.env.durable_events())
                )),
            };
            (case, outcome)
        }));
    }
    f_report(&cases);
}

pub(super) fn an_attempts_review_input_problem_in_a_whole_registration_fails_the_attempt() {
    for width in [1_u32, 3] {
        bounded(&format!("f-c1-ap-control width {width}"), move || {
            let policy = FPolicy::acting("tasks", f_unstaging(false));
            let (wide, result) = f_attempt_run(
                &format!("f-c1-ap-control-w{width}"),
                width,
                policy,
                |_| None,
                None,
            );
            let progress = result.unwrap_or_else(|error| panic!("width {width}: {error}"));
            assert!(
                matches!(progress, Progress::Finished { .. }),
                "width {width}"
            );
            let events = wide.env.durable_events();
            assert!(
                count(&events, "attempt_finished") == 1
                    && count(&events, "candidate_prepared") == 0,
                "width {width}: the attempt is judged on its review input and settled without a \
                 candidate: {:?}",
                kinds_of(&events)
            );
        });
    }
}

fn f_no_change_responder() -> crate::engine::topology::scaffold::Responder {
    let tasks = f_one_task();
    let base = wide_responder(&tasks, &[]);
    Box::new(move |request: &crate::runner::RunnerRequest| {
        if matches!(
            &request.invocation,
            InvocationId::Attempt {
                role: AttemptRole::Worker,
                ..
            }
        ) {
            return Ok(crate::engine::topology::scaffold::exited(
                0,
                "alpha worked\n".to_owned(),
            ));
        }
        base(request)
    })
}

pub(super) fn an_attempts_failure_assessed_in_a_slot_whose_registration_is_not_whole_is_refused_not_spent()
 {
    let mut cases = Vec::new();
    for width in [1_u32, 3] {
        for (label, name, erroring) in [
            ("(a) a failed worker, gitdir removed", "gitdir", true),
            ("(b) a failed worker, index removed", "index", true),
            ("(b) a worker with no change, index removed", "index", false),
        ] {
            let case = format!("width {width}: {label}");
            cases.push(f_bounded_case(format!("f-c1-p3 {case}"), move || {
                let tag = format!("f-c1-p3-w{width}-{name}-{erroring}");
                let policy = FPolicy::acting("tasks", Box::new(|_| {}));
                let calls = Arc::clone(&policy.calls);
                let configure = move |wide: &mut Wide| {
                    let root = wide.env.fixture.manager.execution_root().to_path_buf();
                    if erroring {
                        wide.env.adapters = Arc::new(
                            crate::engine::topology::scaffold::ScaffoldAdapters::erroring(),
                        );
                    }
                    Some((
                        F_WRITE_TREE,
                        FPhase::After,
                        f_once_in_the_task_slot(root, name),
                    ))
                };
                let responder = (!erroring).then(f_no_change_responder);
                let (wide, result) = f_attempt_run(&tag, width, policy, configure, responder);
                let outcome = match result {
                    Err(UpstrokeError::RegistryRefused { message })
                        if message.contains("the attempt's assessed failure")
                            && message.contains(name)
                            && calls.load(std::sync::atomic::Ordering::SeqCst) == 0 =>
                    {
                        Ok(())
                    }
                    other => Err(format!(
                        "{other:?}, the policy called {} time(s): {:?}",
                        calls.load(std::sync::atomic::Ordering::SeqCst),
                        kinds_of(&wide.env.durable_events())
                    )),
                };
                (case, outcome)
            }));
        }
    }
    f_report(&cases);
}

pub(super) fn an_attempts_failure_assessed_in_a_whole_registration_is_spent() {
    for width in [1_u32, 3] {
        bounded(&format!("f-c1-p3-control width {width}"), move || {
            let (wide, result) = f_attempt_run(
                &format!("f-c1-p3-control-w{width}"),
                width,
                FPolicy::acting("tasks", Box::new(|_| {})),
                |wide| {
                    wide.env.adapters =
                        Arc::new(crate::engine::topology::scaffold::ScaffoldAdapters::erroring());
                    None
                },
                None,
            );
            let progress = result.unwrap_or_else(|error| panic!("width {width}: {error}"));
            assert!(
                matches!(progress, Progress::Finished { .. }),
                "width {width}"
            );
            let events = wide.env.durable_events();
            assert!(
                events.iter().any(|event| matches!(
                    &event.body,
                    TopologyEventBody::AttemptFinished { data } if data.key == TaskKey(0)
                )),
                "width {width}: the failure is judged and the attempt settled: {:?}",
                kinds_of(&events)
            );
        });
    }
}

struct FReview {
    at_call: u32,
    act: FSharedAct,
    calls: std::sync::atomic::AtomicU32,
}

impl crate::engine::topology::attempt::ReviewPasses for FReview {
    fn run(
        &self,
        cx: &crate::review::ReviewCx<'_>,
        runner: &dyn crate::runner::Runner,
        invocations: &crate::review::ReviewInvocations,
    ) -> Result<crate::review::ReviewOutcome, UpstrokeError> {
        if self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == self.at_call {
            (self.act)();
        }
        <crate::engine::attempt::LegacyReviewPasses as crate::engine::topology::attempt::ReviewPasses>::run(
            &crate::engine::attempt::LegacyReviewPasses,
            cx,
            runner,
            invocations,
        )
    }
}

pub(super) fn a_promotions_path_read_through_a_deleted_index_ends_the_step_without_a_candidate() {
    bounded("f-ans-promo", || {
        let tasks = f_one_task();
        let mut wide = Wide::started_with(
            "f-ans-promo",
            &tasks,
            1,
            WidePlans::default(),
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
        );
        let root = wide.env.fixture.manager.execution_root().to_path_buf();
        let review = FReview {
            at_call: 0,
            act: f_once_in_the_task_slot(root, "index"),
            calls: std::sync::atomic::AtomicU32::new(0),
        };
        let mut hooks = wide.env.hooks();
        let seams = crate::engine::topology::run::RunSeams {
            reviews: &review,
            ..wide.env.seams()
        };
        let result = f_step_to_error(&mut wide.run, &seams, &mut hooks);
        drop(hooks);
        f_registry_refused(result, &["changed paths", "index"], &wide);
        let events = wide.env.durable_events();
        assert_eq!(
            count(&events, "candidate_prepared"),
            0,
            "no candidate is prepared from a deleted index: {:?}",
            kinds_of(&events)
        );
    });
}
