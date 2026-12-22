#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

pub(super) fn a_verification_beside_another_processs_registration_write_in_flight_spends_no_deferral()
 {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
    ];
    let mut wide = Wide::started_with(
        "registry-verification-transient",
        &tasks,
        2,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let _deadline = crate::workspace_manager::RegistryDeadline::hold(
        wide.env.fixture.manager.common_git_dir(),
        WITNESS_REGISTRY_DEADLINE,
    );
    let common = wide.env.fixture.manager.common_git_dir().to_path_buf();
    let before = crate::workspace_manager::contended_attempts(&common);
    let (policy, _admin) = tearing(&wide, "foreign-in-flight", true);
    let progress = registry_drive(&mut wide, Arc::<TearsAForeignRegistration>::clone(&policy))
        .expect("a registration another process finishes writing ends nothing");
    policy
        .finish()
        .expect("an access failed on the tear, and only then did its writer finish it");
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    let events = wide.run.events();
    assert_eq!(
        count(events, "merge_verification_unavailable"),
        0,
        "{:?}",
        kinds_of(events)
    );
    assert_eq!(count(events, "task_merged"), 2);
    assert!(
        crate::workspace_manager::contended_attempts(&common) > before,
        "the verification's registry access failed on the write in flight first"
    );
    assert!(wide.run.invocations_balance());
    replay_equals_live(&wide);
}

pub(super) fn a_verification_beside_a_registration_that_stays_torn_ends_resumably_and_its_resume_reverifies()
 {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
    ];
    let mut wide = Wide::durable(
        "registry-verification-static",
        &tasks,
        2,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let (policy, admin) = tearing(&wide, "foreign-torn", false);
    let error = registry_drive(&mut wide, policy)
        .expect_err("a registration that stays torn ends the command");
    assert!(
        matches!(&error, UpstrokeError::RegistryRefused { message } if message.contains("commondir")),
        "{error:?}"
    );
    let kinds = kinds_of_log(&wide);
    for absent in [
        "merge_verification_unavailable",
        "question_asked",
        "run_finished",
    ] {
        assert!(!kinds.contains(&absent), "{absent} in {kinds:?}");
    }
    assert_eq!(
        kinds.last(),
        Some(&"merge_verification_started"),
        "nothing durable after the verification began: {kinds:?}"
    );
    for file in ["HEAD", "gitdir", "commondir"] {
        crate::workspace_manager::fixture::remove_file(&admin.join(file));
    }
    crate::workspace_manager::fixture::remove_dir(&admin);
    let (_, mut resumed) = wide
        .resume(
            "inc-2",
            holding(&tasks, &[]),
            crate::engine::topology::select::Ceiling::unlimited(),
        )
        .expect("the next process resumes once the operator removed the registration");
    let runner = Arc::clone(&resumed.env.runner);
    let mut scheduler = Scheduler::first(&runner);
    let progress = drive(&mut resumed, Some(&mut scheduler)).expect("the resumed run completes");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    let kinds = kinds_of_log(&resumed);
    assert_eq!(
        count(
            &resumed.env.durable_events(),
            "merge_verification_interrupted"
        ),
        1,
        "{kinds:?}"
    );
    assert_eq!(
        count(
            &resumed.env.durable_events(),
            "merge_verification_unavailable"
        ),
        0,
        "{kinds:?}"
    );
    assert_eq!(count(&resumed.env.durable_events(), "task_merged"), 2);
    let sequences: std::collections::BTreeSet<u32> = resumed
        .env
        .durable_events()
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::MergeVerificationStarted { data } => Some(data.sequence.0),
            _ => None,
        })
        .collect();
    assert!(
        sequences.len() >= 2,
        "the interrupted verification verified again under a new sequence: {kinds:?}"
    );
    replay_equals_live(&resumed);
}

fn planted_alone(
    tag: &str,
    watchdog: Duration,
) -> (
    crate::rundir::scratch_tree::ScratchTree,
    TearsAForeignRegistration,
    PathBuf,
    PathBuf,
) {
    let tree = crate::workspace_manager::fixture::scratch(tag);
    let common = tree.path().join("common");
    let admin = common.join("worktrees").join("foreign");
    let policy = TearsAForeignRegistration::new(
        admin.clone(),
        "a".repeat(40),
        common.clone(),
        true,
        watchdog,
    );
    policy
        .problem(&tree.path().join("merge").join("s1"), "")
        .expect("the verification plants the tear");
    (tree, policy, admin, common)
}

pub(super) fn a_foreign_writer_whose_handshake_never_arrives_writes_nothing_and_says_so() {
    let (_tree, policy, admin, _common) =
        planted_alone("foreign-writer-unmet", Duration::from_millis(20));
    let ended = policy.settle(false);
    assert!(
        matches!(&ended, Err(why) if why.contains("within 20ms") && why.contains("wrote nothing")),
        "the writer reports its watchdog: {ended:?}"
    );
    assert_eq!(
        std::fs::read(admin.join("commondir")).expect("the planted commondir"),
        b"",
        "a writer whose handshake never came leaves the tear as planted"
    );
}

pub(super) fn a_foreign_writer_is_cancelled_and_joined_before_its_fixture_is_reclaimed() {
    let (tree, policy, admin, common) = planted_alone("foreign-writer-joined", BOUND);
    let root = tree.path().to_path_buf();
    let ended = policy.finish();
    assert!(
        matches!(&ended, Err(why) if why.contains("cancelled") && why.contains("wrote nothing")),
        "the writer was cancelled and joined, and says so: {ended:?}"
    );
    assert_eq!(
        std::fs::read(admin.join("commondir")).expect("the planted commondir"),
        b"",
        "the cancelled writer wrote nothing"
    );
    drop(policy);
    drop(tree);
    assert!(!root.exists(), "the fixture's guard reclaimed its root");
    {
        let mut table = crate::workspace_manager::CONTENDED_ATTEMPTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let count = table.entry(common).or_default();
        *count = count.saturating_add(1);
    }
    assert!(
        !root.exists(),
        "nothing recreated the reclaimed fixture at {}",
        root.display()
    );
}

fn lone_plant(tag: &str) -> (crate::rundir::scratch_tree::ScratchTree, Plant) {
    let tree = crate::workspace_manager::fixture::scratch(tag);
    let common = tree.path().join("common");
    let plant = Plant {
        admin: common.join("worktrees").join("foreign"),
        head: "a".repeat(40),
        runner: Arc::new(RecordingRunner::new()),
        wakes: Wakes::Contended,
        common,
        torn: Torn::CommondirEmpty,
    };
    (tree, plant)
}

fn cancelled_and_joined(prober: Prober) -> Result<(), String> {
    let _ = prober.cancel.send(());
    prober
        .handle
        .join()
        .unwrap_or_else(|_| Err("the prober panicked".to_owned()))
}

pub(super) fn a_prober_cancelled_after_the_attempt_it_waits_for_reports_it_and_finishes_the_tear() {
    let (_tree, plant) = lone_plant("prober-cancelled-after");
    let prober = plant.tear_sampling_every(BOUND);
    {
        let mut table = crate::workspace_manager::CONTENDED_ATTEMPTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let count = table.entry(plant.common.clone()).or_default();
        *count = count.saturating_add(1);
    }
    assert_eq!(
        cancelled_and_joined(prober),
        Ok(()),
        "an attempt counted before the cancel was sent is what the prober waited for, however \
         long the wait the cancel ended"
    );
    assert_eq!(
        std::fs::read(plant.admin.join("commondir")).expect("the finished commondir"),
        b"../..\n",
        "the prober finished the tear"
    );
}

pub(super) fn a_prober_cancelled_before_anything_it_waits_for_leaves_the_tear_and_says_so() {
    let (_tree, plant) = lone_plant("prober-cancelled-before");
    let prober = plant.tear_sampling_every(BOUND);
    let ended = cancelled_and_joined(prober);
    assert!(
        matches!(&ended, Err(why) if why.contains("no registry access failed on the tear")
            && why.contains("stayed torn")),
        "the prober says what it did not see: {ended:?}"
    );
    assert_eq!(
        std::fs::read(plant.admin.join("commondir")).expect("the planted commondir"),
        b"",
        "the tear stands as planted"
    );
}

fn served_through(tag: &str, tasks: &[WideTask], at: TearAt) {
    let (what, tag, tasks) = (tag.to_owned(), tag.to_owned(), tasks.to_vec());
    bounded(&what, move || {
        let mut wide = Wide::started_with(
            &tag,
            &tasks,
            2,
            WidePlans::default(),
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
        );
        let common = wide.env.fixture.manager.common_git_dir().to_path_buf();
        let before = crate::workspace_manager::contended_attempts(&common);
        let mut hooks = TearHeld::new(&wide, "foreign-held", at);
        let pipelines = wide.env.pipelines();
        let slept = crate::workspace_manager::fixture::slept_pauses();
        let progress = wide
            .run
            .run_concurrently(&wide.env.seams(), &pipelines, &mut hooks, None)
            .expect("the access is passed once the coordinator granted a pipeline meanwhile");
        assert_eq!(
            crate::workspace_manager::fixture::slept_pauses(),
            slept,
            "no wait of a registry access the coordinator made slept on its thread"
        );
        hooks
            .finish()
            .expect("an invocation reached the runner while the access waited on the tear");
        assert_eq!(outcome_of(&progress), RunOutcome::Complete);
        assert!(
            crate::workspace_manager::contended_attempts(&common) > before,
            "the access failed on the tear first"
        );
        assert!(wide.run.invocations_balance());
    });
}

pub(super) fn a_pipeline_is_granted_while_a_dispatchs_head_check_waits_on_a_torn_registration() {
    served_through(
        "registry-served-head",
        &two_independent(),
        TearAt::Fold(attempt_started_of(0)),
    );
}

pub(super) fn a_pipeline_is_granted_while_a_dispatchs_revalidation_waits_on_a_torn_registration() {
    served_through(
        "registry-served-revalidate",
        &two_independent(),
        TearAt::Access(attempt_started_of(0), 2),
    );
}

pub(super) fn a_pipeline_is_granted_while_a_dispatchs_intent_waits_on_a_torn_registration() {
    served_through(
        "registry-served-intent",
        &two_independent(),
        TearAt::Fold(task_dispatched_of(1)),
    );
}

pub(super) fn a_pipeline_is_granted_while_a_dispatchs_add_gate_waits_on_a_torn_registration() {
    served_through(
        "registry-served-add-gate",
        &two_independent(),
        TearAt::Access(task_dispatched_of(1), 2),
    );
}

pub(super) fn a_pipeline_is_granted_while_a_dispatchs_add_waits_on_a_torn_registration() {
    served_through(
        "registry-served-add",
        &two_independent(),
        TearAt::Access(task_dispatched_of(1), 3),
    );
}
