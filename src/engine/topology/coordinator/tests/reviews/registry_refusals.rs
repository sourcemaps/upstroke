#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

struct PlantingAtTheSnapshot {
    effects: crate::workspace_manager::HarnessEffects,
    planter: Arc<dyn ReviewInputPolicy + Send + Sync>,
    passing: Option<u32>,
}

impl crate::workspace_manager::EffectHooks for PlantingAtTheSnapshot {
    fn phase(
        &mut self,
        site: crate::topology::effects::EffectSiteId,
        phase: crate::topology::effects::HookPhase,
    ) -> crate::topology::effects::Injection {
        if site == snapshot_add() && phase == crate::topology::effects::HookPhase::Before {
            match self.passing {
                Some(0) => {
                    self.passing = None;
                    self.planter
                        .problem(&PathBuf::from("merge").join("third-review"), "")
                        .expect("the fault is planted before the third reviewer's snapshot");
                }
                Some(left) => self.passing = Some(left - 1),
                None => {}
            }
        }
        self.effects.phase(site, phase)
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.effects.durability_ledger()
    }

    fn refusal_cause(&self) -> Option<String> {
        self.effects.refusal_cause()
    }
}

struct PlantingHooks {
    inner: crate::engine::topology::seams::HarnessTopologyHooks,
    effects: PlantingAtTheSnapshot,
}

impl PlantingHooks {
    fn new(
        harness: &Arc<std::sync::Mutex<crate::topology::effects::HookHarness>>,
        planter: &Arc<dyn ReviewInputPolicy + Send + Sync>,
        passing: u32,
    ) -> Self {
        Self {
            inner: crate::engine::topology::seams::HarnessTopologyHooks::new(Arc::clone(harness)),
            effects: PlantingAtTheSnapshot {
                effects: crate::workspace_manager::HarnessEffects::new(Arc::clone(harness)),
                planter: Arc::clone(planter),
                passing: Some(passing),
            },
        }
    }
}

impl TopologyHooks for PlantingHooks {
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

    fn folded(&mut self, fold: &TopologyFold, events: &[TopologyEvent]) {
        self.inner.folded(fold, events);
    }
}

fn refused_by_the_tear(error: &UpstrokeError) {
    assert!(
        matches!(error, UpstrokeError::RegistryRefused { message } if message.contains("commondir")),
        "the third reviewer's registry access refuses on the torn registration: {error:?}"
    );
}

fn refused_at_the_third_review(
    wide: &mut Wide,
    planter: &Arc<dyn ReviewInputPolicy + Send + Sync>,
) -> UpstrokeError {
    let mut pipelines = wide.env.pipelines();
    let (harness, planter) = (Arc::clone(&wide.env.harness), Arc::clone(planter));
    pipelines.hooks = Arc::new(move || {
        Box::new(PlantingHooks::new(&harness, &planter, 3)) as Box<dyn TopologyHooks + Send>
    });
    let runner = Arc::clone(&wide.env.runner);
    let mut scheduler = alpha_then_beta(&runner);
    let mut hooks = wide.env.hooks();
    wide.run
        .run_concurrently(
            &wide.env.seams(),
            &pipelines,
            &mut hooks,
            Some(&mut scheduler),
        )
        .expect_err("the third reviewer's snapshot refuses")
}

fn recorded_and_still_open(wide: &Wide, sequence: SequenceId) {
    let events = wide.env.durable_events();
    assert_eq!(
        kinds_of(&events).last(),
        Some(&"merge_verification_charged"),
        "the record is the command's last append: {:?}",
        kinds_of(&events)
    );
    assert!(
        terminals_of(&events, sequence).is_empty(),
        "the record is no terminal: {:?}",
        kinds_of(&events)
    );
    assert!(
        verifying(wide.run.fold(), sequence),
        "the fold still holds the refused verification open: {:?}",
        wide.run.fold().transaction()
    );
    records_both_passes(wide, sequence);
    replay_equals_live(wide);
}

fn untear(admin: &std::path::Path) {
    for file in ["HEAD", "gitdir", "commondir"] {
        crate::workspace_manager::fixture::remove_file(&admin.join(file));
    }
    crate::workspace_manager::fixture::remove_dir(admin);
}

pub(super) fn a_registry_refusal_after_two_paid_passes_is_recorded_with_both_at_width_three() {
    let tasks = two();
    let mut wide = Wide::durable(
        "coordinator-o14-registry-refusal",
        &tasks,
        3,
        reviewing(3),
        holding(&tasks, &[]),
    );
    let common = wide.env.fixture.manager.common_git_dir().to_path_buf();
    let _deadline =
        crate::workspace_manager::RegistryDeadline::hold(&common, WITNESS_REGISTRY_DEADLINE);
    let (tear, admin) = tearing(&wide, "foreign-at-the-third-review", false);
    let tear: Arc<dyn ReviewInputPolicy + Send + Sync> = tear;
    let error = refused_at_the_third_review(&mut wide, &tear);
    refused_by_the_tear(&error);
    let sequence = SequenceId(1);
    recorded_and_still_open(&wide, sequence);
    let key = started_key(&wide.env.durable_events(), sequence);
    untear(&admin);
    resumed_to_completion(wide, &tasks, key, sequence);
}

#[cfg(unix)]
pub(super) fn a_registry_refusal_after_the_takeover_at_the_third_review_is_recorded_with_both_passes()
 {
    let tasks = two();
    let mut wide = Wide::durable(
        "coordinator-o14-takeover-refusal",
        &tasks,
        3,
        reviewing(3),
        holding(&tasks, &[]),
    );
    let common = wide.env.fixture.manager.common_git_dir().to_path_buf();
    let _deadline =
        crate::workspace_manager::RegistryDeadline::hold(&common, WITNESS_REGISTRY_DEADLINE);
    let base = wide.env.fixture.base.clone();
    let info = common.join("info");
    let filter: Arc<dyn ReviewInputPolicy + Send + Sync> = Arc::new(RequiresAFailingFilter {
        base: base.clone(),
        info: info.clone(),
        remaining: std::sync::atomic::AtomicUsize::new(1),
    });
    let error = refused_at_the_third_review(&mut wide, &filter);
    assert!(
        matches!(&error, UpstrokeError::RegistryRefused { message } if message.contains("b329fails") || message.contains("is gone")),
        "the third reviewer's checkout fails after the takeover and refuses at once: {error:?}"
    );
    let sequence = SequenceId(1);
    recorded_and_still_open(&wide, sequence);
    let key = started_key(&wide.env.durable_events(), sequence);
    crate::workspace_manager::fixture::remove_file(&info.join("attributes"));
    crate::workspace_manager::fixture::git(
        &base,
        &["config", "--remove-section", "filter.b329fails"],
    );
    resumed_to_completion(wide, &tasks, key, sequence);
}

pub(super) fn a_registry_refusal_after_two_paid_passes_is_recorded_with_both_at_width_one() {
    let mut wide = stale_at_width_one("coordinator-o14-registry-refusal-w1", 3, unlimited());
    let common = wide.env.fixture.manager.common_git_dir().to_path_buf();
    let _deadline =
        crate::workspace_manager::RegistryDeadline::hold(&common, WITNESS_REGISTRY_DEADLINE);
    let (tear, admin) = tearing(&wide, "foreign-at-the-third-review", false);
    let tear: Arc<dyn ReviewInputPolicy + Send + Sync> = tear;
    let mut hooks = PlantingHooks::new(&wide.env.harness, &tear, 3);
    let seams = wide.env.seams();
    let error = wide
        .run
        .step(&seams, &mut hooks)
        .expect_err("the third reviewer's snapshot refuses");
    drop(hooks);
    refused_by_the_tear(&error);
    let sequence = SequenceId(2);
    let events = wide.env.durable_events();
    assert_eq!(
        kinds_of(&events).last(),
        Some(&"merge_verification_charged"),
        "the record is the step's last append: {:?}",
        kinds_of(&events)
    );
    assert!(
        verifying(wide.run.fold(), sequence),
        "the fold still holds the refused verification open: {:?}",
        wide.run.fold().transaction()
    );
    records_both_passes(&wide, sequence);
    let key = started_key(&events, sequence);
    let live = wide.run.spend().clone();
    untear(&admin);
    let (_, mut resumed) = wide
        .resume("inc-3", answering_two(), unlimited())
        .expect("the next process resumes once the tear is removed");
    resumed_spend_is_the_live_one(&resumed, key, &live, sequence);
    let mut hooks = resumed.env.hooks();
    let seams = resumed.env.seams();
    let progress = resumed
        .run
        .step(&seams, &mut hooks)
        .expect("the candidate verifies again");
    drop(hooks);
    assert!(
        matches!(progress, Progress::Integrated { sequence: again, .. } if again == SequenceId(3)),
        "the candidate verifies again under the next sequence: {progress:?}"
    );
    records_both_passes(&resumed, sequence);
}
