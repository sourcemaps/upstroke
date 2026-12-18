#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_halted_report_lists_candidate_refs() {
    let planted = plant_finished_run("finalize-halted-refs", RunOutcome::Halted);
    let fixture = &planted.fixture;
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(fixture, &runtime, &certifies);
    let (result, _) = resume(fixture, &harness(), &given);
    result.expect_err("finalize then refuse");

    let report = report_of(fixture);
    assert_eq!(report.outcome, Some(RunOutcome::Halted));
    let mut listed: Vec<(String, String)> = report
        .retained_candidates
        .iter()
        .map(|retained| (retained.candidates_ref.clone(), retained.commit_sha.clone()))
        .collect();
    listed.sort();
    let held = candidates_refs_of(fixture);
    assert_eq!(
        listed, held,
        "the report's retained list is exactly the candidates refs Git holds after \
         finalization"
    );
    assert_eq!(
        held,
        vec![(
            planted.candidate.candidate_ref.as_str().to_owned(),
            planted.candidate.commit_sha.as_str().to_owned()
        )]
    );
    assert!(
        fixture
            .manager()
            .object_exists(planted.candidate.commit_sha.as_str())
            .expect("cat-file"),
        "and the object behind the retained ref is reachable, not R27"
    );
    let rendered = report.render();
    assert!(
        rendered.contains("retained candidates refs: 1")
            && rendered.contains(planted.candidates_ref_display()),
        "the renderer lists it too:\n{rendered}"
    );
}

pub(super) fn run_answer_files_untouched_by_finalization() {
    let planted = plant_finished_run_with(
        "finalize-answer-files",
        RunOutcome::Halted,
        AlphaEnd::Parked,
        FinishedResidue::default(),
    );
    let fixture = &planted.fixture;
    let published = planted.answer_files.published.clone();
    let partial = planted.answer_files.partial.clone();
    let published_bytes = planted.answer_files.published_bytes.clone();
    let partial_bytes = planted.answer_files.partial_bytes.clone();
    let before = fixture.log_bytes();

    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(fixture, &runtime, &certifies);
    for round in 1..=2 {
        let (result, _) = resume(fixture, &harness(), &given);
        result.expect_err("finalize then refuse");
        assert_eq!(
            std::fs::read(&published).expect("still published"),
            published_bytes,
            "round {round}: the published answer is byte-identical"
        );
        assert_eq!(
            std::fs::read(&partial).expect("still staged"),
            partial_bytes,
            "round {round}: the writer-owned residue is byte-identical"
        );
        assert_eq!(
            fixture.log_bytes(),
            before,
            "round {round}: nothing ingested the answer — no `question_answered`"
        );
    }
    assert_eq!(report_of(fixture).outcome, Some(RunOutcome::Halted));
    assert_eq!(
        report_of(fixture).open_questions.len(),
        1,
        "the question is still open in the fold: void with the run, not answered"
    );
}

pub(super) fn run_late_answer_after_finalization_is_inert_and_reported_not_live() {
    let planted = plant_finished_run_with(
        "finalize-late-answer",
        RunOutcome::Halted,
        AlphaEnd::Parked,
        FinishedResidue::default(),
    );
    let fixture = &planted.fixture;
    let questions = fixture.public().join("questions");
    mkdir(&questions);
    crate::rundir::write_question_payload(
        &questions,
        &crate::util::filename_component(PARKED_QUESTION),
        &crate::interaction::QuestionRecord::open(crate::ir::Question {
            id: crate::ir::QuestionId(PARKED_QUESTION.to_owned()),
            kind: crate::ir::QuestionKind::Unblock,
            affected_tasks: vec![crate::ir::TaskId::from("alpha")],
            context: "the worker asked a person".to_owned(),
            options: crate::engine::coordinator::topology_question_options(
                crate::ir::QuestionKind::Unblock,
            ),
        }),
        &mut NoHooks,
    )
    .expect("the question payload the park published");

    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(fixture, &runtime, &certifies);
    let (result, _) = resume(fixture, &harness(), &given);
    result.expect_err("finalize then refuse");
    let before = fixture.log_bytes();
    let report_bytes = std::fs::read(fixture.public().join("report.json")).expect("report");

    let answers = fixture.public().join("answers");
    mkdir(&answers);
    let id = crate::ir::QuestionId(PARKED_QUESTION.to_owned());
    crate::workspace_manager::fixture::remove_file(&planted.answer_files.published);
    publish_answer_file(&answers, &id, "go ahead");
    assert!(
        !crate::rundir::is_running(&fixture.public()),
        "the command reports the run not live: nothing holds its lock"
    );
    let published = crate::interaction::answer_path(&answers, &id);
    let bytes = std::fs::read(&published).expect("the late answer file");

    for round in 1..=2 {
        let (result, _) = resume(fixture, &harness(), &given);
        let text = message(&result.expect_err("a finalized run refuses again"));
        assert!(text.contains("already finished"), "round {round}: {text}");
        assert_eq!(
            std::fs::read(&published).expect("inert"),
            bytes,
            "round {round}"
        );
        assert_eq!(fixture.log_bytes(), before, "round {round}: never ingested");
        assert_eq!(
            std::fs::read(fixture.public().join("report.json")).expect("report"),
            report_bytes,
            "round {round}: the report is current"
        );
    }
}

pub(super) fn run_late_answer_before_halting_settlement_is_inert_and_retained() {
    let fixture = Fixture::two_tasks("finalize-answer-before-halt");
    append_events(
        &fixture,
        &[
            dispatched_at(&fixture.base_sha),
            attempt_started_in(&fixture, 1),
            parked_settlement(1, PARKED_QUESTION),
        ],
    );
    let answers = fixture.public().join("answers");
    mkdir(&answers);
    let id = crate::ir::QuestionId(PARKED_QUESTION.to_owned());
    publish_answer_file(&answers, &id, "go ahead");
    let published = crate::interaction::answer_path(&answers, &id);
    let bytes = std::fs::read(&published).expect("published");
    append_events(
        &fixture,
        &[
            for_task(BETA, "beta", dispatched_at(&fixture.base_sha)),
            for_task(BETA, "beta", attempt_started_in(&fixture, 1)),
            for_task(
                BETA,
                "beta",
                attempt_finished(
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Failed {
                            halts_run: true,
                            reason: "the ladder ran out".to_owned(),
                        },
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            ),
        ],
    );
    assert!(replayed(&fixture).halted_at() == Some(BETA));

    let driven = drive(
        &fixture,
        &DriveSeams {
            answers_from_run_dir: true,
            ..DriveSeams::default()
        },
        2,
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Finished {
                outcome: RunOutcome::Halted,
                ..
            }))
        ),
        "the halted run closes without reading the answer: {:?}",
        driven.progress
    );
    assert!(
        answers_of(&driven.log, ALPHA).is_empty(),
        "no `question_answered` was appended in the halting epoch"
    );
    assert_eq!(std::fs::read(&published).expect("retained"), bytes);
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (result, _) = resume(&fixture, &harness(), &given);
    result.expect_err("a halted run finalizes then refuses");
    assert_eq!(
        std::fs::read(&published).expect("retained across finalization"),
        bytes
    );
}

pub(super) fn run_private_records_untouched_by_finalization() {
    for outcome in [RunOutcome::Halted, RunOutcome::Complete] {
        let planted = plant_finished_run(
            &format!("finalize-private-{}", outcome_short(&outcome)),
            outcome.clone(),
        );
        let fixture = &planted.fixture;
        let private = fixture.private();
        let owner = private.join(rundir::OWNER_RECORD);
        let commit = private.join(rundir::COMMIT_RECORD);
        let staging_record = PathBuf::from(rundir::REPORT_STAGING_RECORD);
        let but_the_record = |tree: std::collections::BTreeMap<PathBuf, Vec<u8>>| {
            tree.into_iter()
                .filter(|(path, _)| *path != staging_record)
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let planted_tree = tree_bytes(&private);
        assert!(
            planted_tree.contains_key(&staging_record),
            "{outcome:?}: the planting left the dead writer's staging record in the private half"
        );
        let before = (
            std::fs::read(&owner).expect("owner record"),
            std::fs::read(&commit).expect("commit record"),
            but_the_record(planted_tree),
        );
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let given = Given::healthy(fixture, &runtime, &certifies);
        let (result, _) = resume(fixture, &harness(), &given);
        result.expect_err("finalize then refuse");
        let finalized_tree = tree_bytes(&private);
        assert!(
            !finalized_tree.contains_key(&staging_record),
            "{outcome:?}: finalization reclaimed the dead writer's staging record, the one file \
             of the private half the report write owns"
        );
        assert_eq!(
            (
                std::fs::read(&owner).expect("owner record"),
                std::fs::read(&commit).expect("commit record"),
                but_the_record(finalized_tree),
            ),
            before,
            "{outcome:?}: the private half is byte-identical after finalization but for that record"
        );
        assert_finalized(&planted, &outcome, &format!("{outcome:?}"));
    }
}

pub(super) fn run_finalized_report_names_runner_identity() {
    let planted = plant_finished_run("finalize-runner-identity", RunOutcome::Halted);
    let fixture = &planted.fixture;
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(fixture, &runtime, &certifies);
    let (result, _) = resume(fixture, &harness(), &given);
    result.expect_err("finalize then refuse");

    let report = report_of(fixture);
    let runner = &fixture.started.runner;
    assert_eq!(&report.runner, runner);
    let image = runner
        .image
        .as_ref()
        .expect("the fixture records a container image");
    assert_eq!(runner.kind, RunnerKind::Container);
    assert_eq!(runner.policy, RunnerContract::ContainerV1);
    let rendered = report.render();
    for named in [
        "runner: container (container-v1)",
        image.reference.as_str(),
        image.id.as_str(),
        image
            .digest
            .as_deref()
            .expect("the fixture records a digest"),
        "halted at task 1",
    ] {
        assert!(
            rendered.contains(named),
            "the rendering names `{named}`:\n{rendered}"
        );
    }

    let mut warnings = Vec::new();
    let prefix = crate::events::log::establish_stable_prefix(
        &fixture.log(),
        fixture.inputs(),
        Some(&rundir::run_started_sha256(&fixture.first_line)),
        &mut warnings,
        &mut crate::events::log::NoEventHooks,
    )
    .expect("the finalized log's prefix is stable");
    let status = crate::engine::topology::report::topology_status(RUN_ID, &prefix)
        .expect("status derives from the proven prefix");
    assert_eq!(
        status.digest, report.digest,
        "status and report.json are one projection of the fold"
    );
    assert_eq!(status.runner, report.runner);
    assert_eq!(status.outcome, Some(RunOutcome::Halted));
    assert!(warnings.is_empty(), "{warnings:?}");

    assert_eq!(report.tasks.len(), 2);
    for task in &report.tasks {
        assert_eq!(task.origin, "original", "task {}", task.key);
        assert!(task.lineage.is_none(), "task {}", task.key);
        assert!(task.lineage_root.is_none(), "task {}", task.key);
    }

    let report_path = fixture.public().join("report.json");
    let tampered = |mutate: &dyn Fn(&mut crate::engine::topology::report::TopologyReport)| {
        let mut stored = report_of(fixture);
        mutate(&mut stored);
        assert_eq!(stored.digest, report.digest, "the tamper keeps the digest");
        crate::workspace_manager::fixture::write_file(
            &report_path,
            &serde_json::to_vec_pretty(&stored).expect("serializes"),
        );
        assert!(
            !report.is_fresh_against(&std::fs::read(&report_path).expect("reads")),
            "the tampered file reads as fresh"
        );
        let (result, _) = resume(fixture, &harness(), &given);
        let text = message(&result.expect_err("a finalized run refuses"));
        assert!(text.contains("regenerated"), "{text}");
        assert_eq!(
            report_of(fixture),
            report,
            "the regenerated report is the derived one"
        );
    };
    tampered(&|stored| {
        stored
            .runner
            .image
            .as_mut()
            .expect("the fixture records an image")
            .reference = "ghcr.io/example/another-runner:9".to_owned();
    });
    tampered(&|stored| {
        stored.outcome = Some(RunOutcome::Complete);
    });
    assert!(report.is_fresh_against(&std::fs::read(&report_path).expect("reads")));
    let (result, _) = resume(fixture, &harness(), &given);
    let text = message(&result.expect_err("a finalized run refuses"));
    assert!(text.contains("already current"), "{text}");
}
