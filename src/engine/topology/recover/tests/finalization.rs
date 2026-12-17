use super::*;

#[test]
fn a_kill_at_every_cell_of_a_complete_finalization_converges_on_the_next_resume_before_the_effect()
{
    kill_at_every_finalization_cell(&RunOutcome::Complete, HookPhase::Before);
}

#[test]
fn a_kill_at_every_cell_of_a_complete_finalization_converges_on_the_next_resume_after_the_effect() {
    kill_at_every_finalization_cell(&RunOutcome::Complete, HookPhase::After);
}

#[test]
fn a_kill_at_every_cell_of_a_halted_finalization_converges_on_the_next_resume_before_the_effect() {
    kill_at_every_finalization_cell(&RunOutcome::Halted, HookPhase::Before);
}

#[test]
fn a_kill_at_every_cell_of_a_halted_finalization_converges_on_the_next_resume_after_the_effect() {
    kill_at_every_finalization_cell(&RunOutcome::Halted, HookPhase::After);
}

#[test]
fn halted_report_lists_candidate_refs() {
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

#[test]
fn answer_files_untouched_by_finalization() {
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

#[test]
fn late_answer_after_finalization_is_inert_and_reported_not_live() {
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

#[test]
fn late_answer_before_halting_settlement_is_inert_and_retained() {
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

#[test]
fn private_records_untouched_by_finalization() {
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

#[test]
fn finalized_report_names_runner_identity() {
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

struct LiveVsReplay {
    state_equal: bool,
    live_digest: String,
    replay_digest: String,
    replay_twice_equal: bool,
}

fn live_vs_replay(
    fixture: &Fixture,
    run: &crate::engine::topology::run::TopologyRun,
) -> LiveVsReplay {
    use crate::engine::topology::report::TopologyReport;
    let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("the log parses");
    let replayed = TopologyFold::replay(fixture.inputs(), &events).expect("the log replays");
    let again = TopologyFold::replay(fixture.inputs(), &events).expect("the log replays again");
    let live_report =
        TopologyReport::derive(RUN_ID, run.fold(), run.events()).expect("the live report derives");
    let replay_report =
        TopologyReport::derive(RUN_ID, &replayed, &events).expect("the replayed report derives");
    LiveVsReplay {
        state_equal: run.fold().state() == replayed.state(),
        live_digest: live_report.digest,
        replay_digest: replay_report.digest,
        replay_twice_equal: replayed.state() == again.state(),
    }
}

#[track_caller]
fn assert_live_equals_replay(
    fixture: &Fixture,
    run: &crate::engine::topology::run::TopologyRun,
    step: usize,
) {
    let compared = live_vs_replay(fixture, run);
    assert!(
        compared.state_equal,
        "after step {step}: the live fold and a replay of the bytes on disk disagree"
    );
    assert_eq!(
        compared.live_digest, compared.replay_digest,
        "after step {step}: the report derived live and the report derived from replay differ"
    );
    assert!(
        compared.replay_twice_equal,
        "after step {step}: replay twice equal"
    );
}

struct UserCheckout {
    head: String,
    tracked: BTreeMap<String, Vec<u8>>,
    status: String,
    untracked: BTreeMap<String, String>,
}

fn user_checkout(repo_root: &Path) -> UserCheckout {
    use crate::workspace_manager::fixture::git;
    use sha2::{Digest, Sha256};
    let head = git(repo_root, &["rev-parse", "HEAD"]);
    let tracked = git(repo_root, &["ls-files"])
        .lines()
        .map(|name| {
            (
                name.to_owned(),
                std::fs::read(repo_root.join(name)).expect("a tracked file"),
            )
        })
        .collect();
    let status = git(
        repo_root,
        &["status", "--porcelain", "--untracked-files=all"],
    )
    .lines()
    .filter(|line| !line.starts_with("?? .upstroke/"))
    .collect::<Vec<_>>()
    .join("\n");
    let listed = |args: &[&str]| -> Vec<String> {
        git(repo_root, args)
            .lines()
            .filter(|name| !name.starts_with(".upstroke/"))
            .map(str::to_owned)
            .collect()
    };
    let mut names = listed(&["ls-files", "--others", "--exclude-standard"]);
    names.extend(listed(&[
        "ls-files",
        "--others",
        "--ignored",
        "--exclude-standard",
    ]));
    let untracked = names
        .into_iter()
        .map(|name| {
            let digest = format!(
                "{:x}",
                Sha256::digest(std::fs::read(repo_root.join(&name)).expect("an untracked file"))
            );
            (name, digest)
        })
        .collect();
    UserCheckout {
        head,
        tracked,
        status,
        untracked,
    }
}

#[test]
fn max_parallel_one_completes_a_two_task_chain_with_one_linear_commit_per_task_and_the_checkout_unchanged()
 {
    use crate::engine::topology::select::Ceiling;
    use crate::workspace_manager::fixture::git;

    let fixture = Fixture::build(
        "acceptance-chain",
        Damage {
            two_tasks: true,
            beta_depends_on_alpha: true,
            ..Damage::default()
        },
    );
    git(
        &fixture.repo_root,
        &[
            "update-ref",
            fixture.started.integration_ref.as_str(),
            fixture.base_sha.as_str(),
        ],
    );
    crate::workspace_manager::fixture::write_file(
        &fixture.repo_root.join("untracked-user.txt"),
        b"an untracked note the user keeps beside the checkout\n",
    );
    crate::workspace_manager::fixture::write_file(
        &fixture.repo_root.join(".git").join("info").join("exclude"),
        b"ignored-user.txt\n",
    );
    crate::workspace_manager::fixture::write_file(
        &fixture.repo_root.join("ignored-user.txt"),
        b"an ignored note the user keeps beside the checkout\n",
    );
    let checkout_before = user_checkout(&fixture.repo_root);
    assert_eq!(
        checkout_before.status.trim(),
        "?? untracked-user.txt",
        "the fixture's checkout is clean before the run but for the user's untracked note; \
         the ignored one is not status's to list"
    );
    assert_eq!(
        checkout_before.untracked.keys().collect::<Vec<_>>(),
        vec!["ignored-user.txt", "untracked-user.txt"]
    );
    let harness = harness();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let manager = fixture.manager();

    let progress = with_live_run_hooked_runner(
        &fixture,
        &harness,
        Ceiling::unlimited(),
        &adapters,
        &RecordingRunner::editing_per_task(),
        |run, seams, hooks| {
            let mut progress = Vec::new();
            for step in 1..=6 {
                let outcome = run.step(seams, hooks);
                if outcome.is_ok() {
                    assert_live_equals_replay(&fixture, run, step);
                }
                progress.push(outcome);
            }
            progress
        },
    );
    let shapes: Vec<String> = progress
        .iter()
        .map(|step| match step {
            Ok(Progress::Settled { key, accepted, .. }) => {
                format!("settled(k{}, {accepted})", key.0)
            }
            Ok(Progress::Integrated { key, sequence, .. }) => {
                format!("integrated(k{}, s{})", key.0, sequence.0)
            }
            Ok(Progress::Finished {
                outcome,
                closed,
                report_written,
                execution_root_removed,
            }) => format!(
                "finished({outcome:?}, {closed}, {report_written}, {execution_root_removed})"
            ),
            Ok(other) => format!("{other:?}"),
            Err(error) if error.to_string().contains("already finished as `complete`") => {
                "refused(finished)".to_owned()
            }
            Err(error) => format!("error({error})"),
        })
        .collect();
    assert_eq!(
        shapes,
        vec![
            "settled(k0, true)",
            "integrated(k0, s0)",
            "settled(k1, true)",
            "integrated(k1, s1)",
            "finished(Complete, 0, true, true)",
            "refused(finished)",
        ],
        "alpha attempts and publishes, beta dispatches at alpha's head, attempts and publishes, \
         the run ends Complete, and a further step is refused"
    );

    let log = TopologyFold::parse_log(&fixture.log_bytes()).expect("parses");
    let merged: Vec<(u32, String, Vec<u32>)> = log
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::TaskMerged { data } => Some((
                data.sequence.0,
                data.merged_sha.0.clone(),
                data.satisfies.iter().map(|key| key.0).collect(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].2, vec![0]);
    assert_eq!(merged[1].2, vec![1]);
    let dispositions: Vec<String> = log
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::MergePrepared { data } => Some(format!("{:?}", data.disposition)),
            _ => None,
        })
        .collect();
    assert_eq!(
        dispositions,
        vec!["Fast", "Fast"],
        "each candidate's base was the head when it integrated, so each publishes the exact \
         commit its gates judged"
    );

    let head = ref_target(&fixture, fixture.started.integration_ref.as_str())
        .expect("the integration ref");
    assert_eq!(
        head, merged[1].1,
        "the integration ref is at beta's publication"
    );
    let lineage = git(
        &fixture.repo_root,
        &[
            "rev-list",
            "--parents",
            &format!("{}..{}", fixture.base_sha.as_str(), head),
        ],
    );
    let lineage: Vec<Vec<&str>> = lineage
        .lines()
        .map(|line| line.split_whitespace().collect())
        .collect();
    assert_eq!(
        lineage,
        vec![
            vec![merged[1].1.as_str(), merged[0].1.as_str()],
            vec![merged[0].1.as_str(), fixture.base_sha.as_str()],
        ],
        "one linear engine commit per plan task, beta's on alpha's on the base, no merge parents"
    );
    for (sequence, commit, _) in &merged {
        let tree_files = git(&fixture.repo_root, &["ls-tree", "--name-only", commit]);
        assert!(
            tree_files
                .lines()
                .any(|name| name == format!("worker-k{sequence}.txt")),
            "commit s{sequence} carries its task's edit: {tree_files}"
        );
    }

    let checkout_after = user_checkout(&fixture.repo_root);
    assert!(
        checkout_after.head == checkout_before.head
            && checkout_after.tracked == checkout_before.tracked
            && checkout_after.status == checkout_before.status
            && checkout_after.untracked == checkout_before.untracked,
        "the user's checkout — HEAD, every tracked file, the index, and every untracked file, \
         ignored or not, with its bytes — is byte-for-byte unchanged: status {:?} -> {:?}, \
         untracked {:?} -> {:?}",
        checkout_before.status,
        checkout_after.status,
        checkout_before.untracked,
        checkout_after.untracked
    );

    let report = report_of(&fixture);
    assert_eq!(report.outcome, Some(RunOutcome::Complete));
    assert_eq!(
        report
            .tasks
            .iter()
            .map(|task| task.state.as_str())
            .collect::<Vec<_>>(),
        vec!["merged", "merged"]
    );
    assert_eq!(
        report
            .integration_ledger
            .iter()
            .map(|row| (row.sequence, row.basis.as_str(), row.terminal.as_str()))
            .collect::<Vec<_>>(),
        vec![(0, "fast", "task_merged"), (1, "fast", "task_merged")],
        "the integration ledger section (INV-13)"
    );
    assert!(report.retained_candidates.is_empty());
    let ends = finished_events(&log);
    assert_eq!(ends.len(), 1);
    assert_eq!((ends[0].merged, ends[0].parked), (2, 0));
    assert!(
        candidates_refs_of(&fixture).is_empty(),
        "Complete pruned both candidates refs"
    );
    assert!(pins_of(&fixture).is_empty());
    assert!(manager.intents().expect("intents").is_empty());
    assert!(!manager.execution_root().exists());
    assert!(
        crate::workspace_manager::unreachable_objects(&fixture.repo_root)
            .expect("fsck")
            .iter()
            .all(|object| fixture.manager().object_exists(object).unwrap_or(false)),
        "every object the pruning released is still in Git's store (R27: left to Git, never \
         deleted)"
    );
}

#[test]
fn projections_are_equal_between_live_and_replay_at_every_prefix() {
    use crate::engine::topology::report::TopologyReport;
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::two_tasks("projection-equivalence");
    let durable_before = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the planted log parses")
        .len();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::rate_limiting();
    let mut hooks = HarnessTopologyHooks::new(harness());
    let steps = with_live_run_hooked(
        &fixture,
        &mut hooks,
        Ceiling {
            run_usd: Some(0.2),
            task_usd: None,
        },
        &adapters,
        |run, seams, hooks| {
            let mut steps = 0;
            loop {
                let outcome = run.step(seams, hooks);
                steps += 1;
                match outcome {
                    Ok(_) => assert_live_equals_replay(&fixture, run, steps),
                    Err(_) => break,
                }
                assert!(steps < 8, "the run did not end");
            }
            steps
        },
    );
    assert!(
        steps >= 4,
        "the run deferred, stopped, closed and refused: {steps} steps"
    );

    let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("parses");
    assert_eq!(finished_events(&events).len(), 1);
    let live = hooks.live_projections();
    let first_appended = durable_before + 1;
    assert_eq!(
        live.first().map(|projection| projection.prefix),
        Some(first_appended),
        "the first live snapshot is the resume's `run_resumed`, the first append after the \
         {durable_before} events the fixture planted; a snapshot sequence that starts later \
         skipped a prefix this process appended"
    );
    assert_eq!(
        live.iter()
            .map(|projection| projection.prefix)
            .collect::<Vec<_>>(),
        (first_appended..=events.len()).collect::<Vec<_>>(),
        "every durable prefix this process appended, from `run_resumed` to `run_finished`, had \
         exactly one live snapshot, in order"
    );
    assert!(
        live.len() >= 5,
        "{} live snapshots: the resume, a deferral, a wait, a budget stop and an end",
        live.len()
    );
    for projection in &live {
        let prefix = projection.prefix;
        let replayed =
            TopologyFold::replay(fixture.inputs(), &events[..prefix]).expect("the prefix replays");
        let from_replay =
            TopologyReport::derive(RUN_ID, &replayed, &events[..prefix]).expect("derives");
        assert_eq!(
            projection.digest.as_deref(),
            Some(from_replay.digest.as_str()),
            "prefix {prefix}: the report derived from the live fold right after this append is \
             not the report derived from a replay of these bytes"
        );
    }

    for prefix in 1..=events.len() {
        let once = TopologyFold::replay(fixture.inputs(), &events[..prefix]).expect("replays");
        let twice = TopologyFold::replay(fixture.inputs(), &events[..prefix]).expect("replays");
        let first = TopologyReport::derive(RUN_ID, &once, &events[..prefix]).expect("derives");
        let second = TopologyReport::derive(RUN_ID, &twice, &events[..prefix]).expect("derives");
        assert_eq!(
            first, second,
            "prefix {prefix}: the projection is a function of the prefix"
        );
        assert!(
            first.is_fresh_against(serde_json::to_vec(&first).expect("serializes").as_slice()),
            "prefix {prefix}: a report is fresh against its own bytes"
        );
    }
}

fn process_local_of(
    run: &crate::engine::topology::run::TopologyRun,
    public: &Path,
) -> ProcessLocal {
    ProcessLocal {
        invocations_balanced: run.invocations_balance(),
        entitlements_held: run.entitlements_held(),
        run_lock_held: rundir::is_running(public),
        cleanup_hold_observed: rundir::observe_cleanup_hold(public, &mut crate::rundir::NoHooks),
    }
}

fn process_local_after(public: &Path, last: (bool, u32)) -> ProcessLocal {
    let _ = wait_for_cleanup_hold_release(public);
    ProcessLocal {
        invocations_balanced: last.0,
        entitlements_held: last.1,
        run_lock_held: rundir::is_running(public),
        cleanup_hold_observed: rundir::observe_cleanup_hold(public, &mut crate::rundir::NoHooks),
    }
}

fn last_process_facts(run: &crate::engine::topology::run::TopologyRun) -> (bool, u32) {
    (run.invocations_balance(), run.entitlements_held())
}

fn observe_live(
    fixture: &Fixture,
    run: &crate::engine::topology::run::TopologyRun,
    released: &[String],
    store: &[String],
) -> Ledger {
    ledger::observe(
        run.fold(),
        run.events(),
        &ledger_inventory(fixture, run.fold(), released, store),
        &process_local_of(run, &fixture.public()),
    )
}

fn observe_after_drop(
    fixture: &Fixture,
    released: &[String],
    store_before: &[String],
    last: (bool, u32),
) -> Ledger {
    let (fold, events) = replayed_with_events(fixture);
    ledger::observe(
        &fold,
        &events,
        &ledger_inventory(fixture, &fold, released, store_before),
        &process_local_after(&fixture.public(), last),
    )
}

#[track_caller]
fn fact_of(observed: &Ledger, row: Row) -> Fact {
    observed
        .fact(row)
        .unwrap_or_else(|| panic!("{row} is observed"))
}

#[track_caller]
fn assert_ledger(before: &Ledger, after: &Ledger, outcome: LedgerOutcome, tag: &str) {
    let record = ledger::record(before, after, outcome);
    if let Ok(dir) = std::env::var("UPSTROKE_LEDGER_EXPORT") {
        crate::workspace_manager::fixture::write_file(
            &PathBuf::from(dir).join(format!("{tag}.md")),
            record.render().as_bytes(),
        );
    }
    let disagreements = ledger::check(before, after, outcome);
    assert!(
        disagreements.is_empty(),
        "{tag}: the {outcome:?} outcome equation does not hold:\n{disagreements:#?}\n\n{}",
        record.render()
    );
}

fn tree_of(root: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            out.push(
                path.strip_prefix(root)
                    .unwrap_or(&path)
                    .display()
                    .to_string(),
            );
            if path.is_dir() && !path.join(".git").exists() {
                walk(root, &path, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

#[test]
fn the_ledger_balances_at_complete() {
    use crate::engine::topology::select::Ceiling;
    use crate::workspace_manager::fixture::git;

    let fixture = Fixture::build(
        "ledger-complete",
        Damage {
            two_tasks: true,
            beta_depends_on_alpha: true,
            ..Damage::default()
        },
    );
    git(
        &fixture.repo_root,
        &[
            "update-ref",
            fixture.started.integration_ref.as_str(),
            fixture.base_sha.as_str(),
        ],
    );
    let answer_files = PlantedAnswerFiles::plant(&fixture);
    let harness = harness();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let (shapes, before, released, store, orphan, last) = with_live_run_hooked_runner(
        &fixture,
        &harness,
        Ceiling::unlimited(),
        &adapters,
        &RecordingRunner::editing_per_task(),
        |run, seams, hooks| {
            let mut shapes = Vec::new();
            for _ in 0..4 {
                shapes.push(progress_shape(&run.step(seams, hooks)));
            }
            let orphan = plant_unreachable_object(&fixture, "complete");
            let released = referenced_objects(&fixture);
            let store = store_objects(&fixture.repo_root);
            let before = observe_live(&fixture, run, &released, &store);
            shapes.push(progress_shape(&run.step(seams, hooks)));
            (
                shapes,
                before,
                released,
                store,
                orphan,
                last_process_facts(run),
            )
        },
    );
    assert_eq!(
        shapes,
        vec![
            "settled(k0, true)",
            "integrated(k0, s0)",
            "settled(k1, true)",
            "integrated(k1, s1)",
            "finished(Complete, 0, true, true)",
        ]
    );
    let after = observe_after_drop(&fixture, &released, &store, last);
    assert_ledger(&before, &after, LedgerOutcome::Complete, "ledger-complete");
    answer_files.assert_untouched("ledger-complete");
    for part in ["answer_files", "partial_files"] {
        assert_eq!(
            after
                .observation(Row::R21)
                .and_then(|observation| observation.part(part)),
            Some(Fact::Present(1)),
            "{part}: the planted answer files are observed, and retained, at Complete"
        );
    }
    assert!(
        fixture.manager().object_exists(&orphan).expect("cat-file"),
        "the already-unreachable object survived finalization untouched"
    );
    assert!(
        store.contains(&orphan) && store.len() >= 3,
        "the store listing the ledger compared against held the orphan: {}",
        store.len()
    );
    assert_eq!(
        fact_of(&before, Row::R11),
        Fact::Present(2),
        "both candidates refs stood until finalization"
    );
    assert_eq!(
        fact_of(&after, Row::R11),
        Fact::Absent,
        "and Complete pruned them"
    );
    assert!(
        released.len() >= 2,
        "the pruned refs released their commits to Git: {released:?}"
    );
    assert_eq!(
        fact_of(&after, Row::R27),
        Fact::Balanced,
        "and every one of them is still in the store"
    );
    assert_eq!(fact_of(&after, Row::R6), Fact::Zero);
    assert_eq!(fact_of(&after, Row::R15), Fact::Zero);
    assert_eq!(fact_of(&after, Row::R18), Fact::Absent);
}

#[test]
fn the_ledger_balances_at_parked() {
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::two_tasks("ledger-parked");
    let alpha = plant_queued_candidate(&fixture);
    let harness = harness();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::asking();
    let (shapes, before, released, store, last) = with_live_run(
        &fixture,
        &harness,
        Ceiling::unlimited(),
        &adapters,
        |run, seams, hooks| {
            let mut shapes = vec![
                progress_shape(&run.step(seams, hooks)),
                progress_shape(&run.step(seams, hooks)),
            ];
            plant_unreachable_object(&fixture, "parked");
            let released = referenced_objects(&fixture);
            let store = store_objects(&fixture.repo_root);
            let before = observe_live(&fixture, run, &released, &store);
            shapes.push(progress_shape(&run.step(seams, hooks)));
            (shapes, before, released, store, last_process_facts(run))
        },
    );
    assert_eq!(
        shapes,
        vec![
            "integrated(k0, s0)",
            "settled(k1, false)",
            "finished(Parked, 0, true, true)",
        ],
        "execution root: {:?}",
        tree_of(fixture.manager().execution_root())
    );
    let after = observe_after_drop(&fixture, &released, &store, last);
    assert_ledger(&before, &after, LedgerOutcome::Parked, "ledger-parked");
    assert_eq!(
        fact_of(&after, Row::R15),
        Fact::Held(1),
        "beta's question is open"
    );
    assert_eq!(
        fact_of(&after, Row::R11),
        Fact::Present(1),
        "alpha's candidates ref is retained"
    );
    assert_eq!(
        ref_target(&fixture, alpha.candidate.candidate_ref.as_str()),
        Some(alpha.commit.as_str().to_owned())
    );
    assert_eq!(
        fact_of(&after, Row::R6),
        Fact::Zero,
        "alpha's queue position was consumed by `task_merged`"
    );
    assert_eq!(fact_of(&after, Row::R9), Fact::Absent);
    assert_eq!(fact_of(&after, Row::R18), Fact::Absent);
}

#[test]
fn the_ledger_balances_at_halted() {
    let options =
        crate::engine::coordinator::topology_question_options(crate::ir::QuestionKind::Clarify);
    let fixture = Fixture::two_tasks("ledger-halted");
    let (candidate, _, pin) = plant_stale_verification(&fixture);
    append_events(
        &fixture,
        &[TopologyEventBody::MergeVerificationUnavailable {
            data: crate::topology::events::MergeVerificationUnavailable {
                sequence: crate::topology::events::SequenceId(1),
                cause: crate::topology::events::UnavailableCause::HumanRequired {
                    verdict: "a person must decide this integration".to_owned(),
                },
                outcome: crate::topology::events::UnavailableOutcome::Parked {
                    question: crate::topology::events::FrozenQuestion {
                        id: crate::ir::QuestionId("q-ledger-halted".to_owned()),
                        key: ALPHA,
                        kind: crate::ir::QuestionKind::Clarify,
                        context: "integration verification needs a person".to_owned(),
                        options,
                    },
                },
                reviews: Vec::new(),
            },
        }],
    );
    let mut before = None;
    let mut released = Vec::new();
    let mut store = Vec::new();
    let mut last = (false, 0);
    let driven = drive_observing(
        &fixture,
        &DriveSeams {
            answer: Some(crate::ir::Answer::Declined),
            answer_delivery: AnswerDelivery::Blocking,
            halts_run: true,
            ..DriveSeams::default()
        },
        2,
        &RecordingRunner::editing(),
        &mut |step, run| {
            if step == 1 {
                plant_unreachable_object(&fixture, "halted");
                released = referenced_objects(&fixture);
                store = store_objects(&fixture.repo_root);
                before = Some(observe_live(&fixture, run, &released, &store));
            }
            last = last_process_facts(run);
        },
    );
    let shapes: Vec<String> = driven.progress.iter().map(progress_shape).collect();
    assert_eq!(
        shapes,
        vec![
            "answered(k0, declined true)",
            "finished(Halted, 0, true, true)"
        ]
    );
    let before = before.expect("observed after the decline");
    let after = observe_after_drop(&fixture, &released, &store, last);
    assert_ledger(&before, &after, LedgerOutcome::Halted, "ledger-halted");
    assert_eq!(
        fact_of(&after, Row::R11),
        Fact::Present(2),
        "Halted retains the candidates refs for forensics: the parked candidate's and the \
         published beta's"
    );
    assert_eq!(
        ref_target(&fixture, candidate.candidate_ref.as_str()).as_deref(),
        Some(candidate.commit_sha.as_str())
    );
    assert_eq!(
        fact_of(&after, Row::R6),
        Fact::Zero,
        "the declined park consumed the queue position"
    );
    assert_eq!(fact_of(&after, Row::R15), Fact::Zero, "and the question");
    assert_eq!(
        fact_of(&before, Row::R12),
        Fact::Absent,
        "the planted terminal's proposal pin was pruned by the resume, at the recorded \
         proposal, before the loop ran (R12: pruned at the Parked terminal)"
    );
    assert_eq!(fact_of(&after, Row::R12), Fact::Absent);
    assert!(ref_target(&fixture, pin.as_str()).is_none());
    assert_eq!(
        fact_of(&before, Row::R10),
        Fact::Absent,
        "and so was its staging worktree"
    );
    assert_eq!(fact_of(&after, Row::R10), Fact::Absent);
}

#[test]
fn a_closed_settlement_scrubs_the_generations_worktree_and_intent() {
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::healthy("closed-settlement-scrub");
    let harness = harness();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::rate_limiting();
    let manager = fixture.manager();
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    let worktree = manager.slot_path(&slot);
    let mut ordered = OrderedHooks::new(&harness);
    let timeline = ordered.timeline();
    with_live_run_hooked(
        &fixture,
        &mut ordered,
        Ceiling::unlimited(),
        &adapters,
        |run, seams, hooks| {
            let from = timeline
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .len();
            let first = run.step(seams, hooks).expect("the outage defers alpha");
            let seen = timeline.lock().unwrap_or_else(PoisonError::into_inner);
            let step = &seen[from..];
            let appended = step
                .iter()
                .rposition(|(site, phase)| {
                    *site == EffectSiteId::Event(EventSite::Append) && *phase == HookPhase::After
                })
                .expect("the settlement was appended");
            let scrubbed = step
                .iter()
                .position(|(site, phase)| {
                    *site == EffectSiteId::Worktree(WorktreeSite::Remove)
                        && *phase == HookPhase::Before
                })
                .expect("the slot was scrubbed");
            assert!(
                appended < scrubbed,
                "the scrub follows the durable close: append after at {appended}, remove \
                 before at {scrubbed}: {step:?}"
            );
            drop(seen);
            assert!(
                matches!(
                    first,
                    Progress::Settled {
                        accepted: false,
                        ..
                    }
                ),
                "{first:?}"
            );
            assert_eq!(run.fold().task_state(ALPHA), Some(TaskState::Deferred));
            assert!(
                !worktree.exists(),
                "the closed generation's worktree is pruned with the settlement"
            );
            assert!(
                manager.intents().expect("intents").is_empty(),
                "and its intent: {:?}",
                manager.intents().expect("intents")
            );
            let kinds = durable_kinds(&fixture);
            assert_eq!(
                kinds.last().map(String::as_str),
                Some("attempt_finished"),
                "the scrub follows the durable close: {kinds:?}"
            );
        },
    );
}

#[test]
fn the_ledger_balances_at_budget_exceeded() {
    use crate::engine::topology::select::Ceiling;
    use crate::workspace_manager::fixture::git;

    let fixture = Fixture::build(
        "ledger-budget",
        Damage {
            two_tasks: true,
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished(
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Retry,
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            ],
            ..Damage::default()
        },
    );
    let beta = plant_queued_beta(&fixture);
    git(
        &fixture.repo_root,
        &[
            "update-ref",
            fixture.started.integration_ref.as_str(),
            fixture.base_sha.as_str(),
        ],
    );
    let harness = harness();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let (shapes, before, released, store, last) = with_live_run(
        &fixture,
        &harness,
        Ceiling {
            run_usd: Some(0.000_001),
            task_usd: None,
        },
        &adapters,
        |run, seams, hooks| {
            let mut shapes = vec![progress_shape(&run.step(seams, hooks))];
            plant_unreachable_object(&fixture, "budget");
            let released = referenced_objects(&fixture);
            let store = store_objects(&fixture.repo_root);
            let before = observe_live(&fixture, run, &released, &store);
            shapes.push(progress_shape(&run.step(seams, hooks)));
            (shapes, before, released, store, last_process_facts(run))
        },
    );
    assert_eq!(shapes[0], "BudgetExceeded", "{shapes:?}");
    assert!(
        shapes[1].starts_with("finished(BudgetExceeded, "),
        "{shapes:?}"
    );
    let after = observe_after_drop(&fixture, &released, &store, last);
    assert_ledger(
        &before,
        &after,
        LedgerOutcome::BudgetExceeded,
        "ledger-budget-exceeded",
    );
    assert_eq!(
        fact_of(&after, Row::R6),
        Fact::Held(1),
        "beta's queue position is resumably open"
    );
    assert_eq!(
        fact_of(&after, Row::R7),
        Fact::Held(1),
        "and its candidate lease"
    );
    assert_eq!(
        fact_of(&after, Row::R11),
        Fact::Present(1),
        "and its candidates ref"
    );
    assert_eq!(
        ref_target(&fixture, beta.candidate_ref.as_str()).as_deref(),
        Some(beta.commit_sha.as_str())
    );
    assert_eq!(
        fact_of(&after, Row::R23),
        Fact::Absent,
        "the candidate-prepared pin is pruned"
    );
    assert_eq!(fact_of(&after, Row::R5), Fact::Zero);
    assert_eq!(fact_of(&after, Row::R18), Fact::Absent);
}

struct ArmedAppendError {
    events: ArmedAppendEvents,
    rest: HarnessTopologyHooks,
}

struct ArmedAppendEvents {
    inner: crate::events::log::HarnessEventHooks,
    countdown: Arc<AtomicU32>,
    fired: Arc<AtomicU32>,
}

impl ArmedAppendError {
    fn new(
        harness: &Arc<Mutex<HookHarness>>,
        countdown: &Arc<AtomicU32>,
        fired: &Arc<AtomicU32>,
    ) -> Self {
        Self {
            events: ArmedAppendEvents {
                inner: crate::events::log::HarnessEventHooks::new(Arc::clone(harness)),
                countdown: Arc::clone(countdown),
                fired: Arc::clone(fired),
            },
            rest: HarnessTopologyHooks::new(Arc::clone(harness)),
        }
    }
}

impl crate::events::log::EventHooks for ArmedAppendEvents {
    fn phase(&mut self, site: EventSite, phase: HookPhase) {
        self.inner.phase(site, phase);
    }

    fn point(&mut self, site: EventSite, point: SubEffectPoint, mode: InjectionMode) -> Injection {
        if matches!(site, EventSite::Append)
            && matches!(point, SubEffectPoint::Written)
            && matches!(mode, InjectionMode::ErrorReturn)
        {
            let remaining = self.countdown.load(Ordering::SeqCst);
            if remaining > 0 {
                self.countdown.store(remaining - 1, Ordering::SeqCst);
                if remaining == 1 {
                    self.fired.fetch_add(1, Ordering::SeqCst);
                    return Injection::Error;
                }
            }
        }
        self.inner.point(site, point, mode)
    }

    fn written_kill_shape(&mut self, site: EventSite) -> crate::events::log::WrittenShape {
        self.inner.written_kill_shape(site)
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.inner.durability_ledger()
    }

    fn synced(&mut self, record: &crate::events::log::SyncRecord) {
        self.inner.synced(record);
    }
}

impl TopologyHooks for ArmedAppendError {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        self.rest.effects()
    }

    fn rundir(&mut self) -> &mut dyn crate::rundir::RunDirHooks {
        self.rest.rundir()
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        &mut self.events
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.rest.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        self.rest.spawn()
    }
}

#[test]
fn the_ledger_is_resumably_open_when_no_run_finished_and_balances_after_the_resume() {
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::two_tasks("ledger-no-run-finished");
    plant_queued_candidate(&fixture);
    let harness = harness();
    let countdown = Arc::new(AtomicU32::new(0));
    let fired = Arc::new(AtomicU32::new(0));
    let mut hooks = ArmedAppendError::new(&harness, &countdown, &fired);
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let (first, error, before, released, store, last) = with_live_run_hooked(
        &fixture,
        &mut hooks,
        Ceiling::unlimited(),
        &adapters,
        |run, seams, hooks| {
            let first = progress_shape(&run.step(seams, hooks));
            plant_unreachable_object(&fixture, "no-run-finished");
            countdown.store(3, Ordering::SeqCst);
            let error = run
                .step(seams, hooks)
                .expect_err("the append-error protocol ends the command");
            assert!(run.fold().is_poisoned(), "the fold is poisoned");
            let released = referenced_objects(&fixture);
            let store = store_objects(&fixture.repo_root);
            let before = observe_live(&fixture, run, &released, &store);
            (
                first,
                error.to_string(),
                before,
                released,
                store,
                last_process_facts(run),
            )
        },
    );
    assert_eq!(first, "integrated(k0, s0)");
    assert_eq!(
        fired.load(Ordering::SeqCst),
        1,
        "the armed append errored once"
    );
    assert!(error.contains("does not contain the line"), "{error}");
    let kinds = durable_kinds(&fixture);
    assert_eq!(
        kinds.last().map(String::as_str),
        Some("attempt_started"),
        "the surviving prefix ends inside beta's attempt: {kinds:?}"
    );
    let observed = observe_after_drop(&fixture, &released, &store, last);
    assert_eq!(
        fact_of(&before, Row::R17),
        Fact::Present(1),
        "the live observation saw the lock held"
    );
    assert_ne!(
        before, observed,
        "the two observations are independent: the lock and the process-local rows differ"
    );
    assert_ledger(
        &before,
        &observed,
        LedgerOutcome::NoRunFinished,
        "ledger-no-run-finished",
    );
    assert_eq!(
        fact_of(&observed, Row::R1),
        Fact::Held(1),
        "beta's in-flight generation holds the pipeline"
    );
    assert_eq!(
        fact_of(&observed, Row::R9),
        Fact::Present(1),
        "its worktree and intent stand"
    );
    assert_eq!(fact_of(&observed, Row::R18), Fact::Present(1));
    assert_eq!(fact_of(&observed, Row::R11), Fact::Present(1));
    assert_eq!(
        fact_of(&observed, Row::R17),
        Fact::Absent,
        "the lock went with the process"
    );
    assert_eq!(
        last,
        (true, 0),
        "the protocol settled every invocation and cancelled the reservation"
    );

    let mut before = observed.clone();
    let mut released = released;
    let mut store = store;
    let mut last = last;
    let driven = drive_observing(
        &fixture,
        &DriveSeams::default(),
        4,
        &RecordingRunner::editing_per_task(),
        &mut |_, run| {
            if run.fold().finished().is_none() {
                released = referenced_objects(&fixture);
                store = store_objects(&fixture.repo_root);
                before = observe_live(&fixture, run, &released, &store);
            }
            last = last_process_facts(run);
        },
    );
    let shapes: Vec<String> = driven.progress.iter().map(progress_shape).collect();
    assert_eq!(
        shapes,
        vec![
            "settled(k1, true)",
            "integrated(k1, s1)",
            "finished(Complete, 0, true, true)",
            "refused(finished)",
        ],
        "the resume settles the interrupted attempt and the run completes"
    );
    let after = observe_after_drop(&fixture, &released, &store, last);
    assert_ledger(
        &before,
        &after,
        LedgerOutcome::Complete,
        "ledger-no-run-finished-then-complete",
    );
    assert_eq!(fact_of(&after, Row::R1), Fact::Zero);
    assert_eq!(fact_of(&after, Row::R9), Fact::Absent);
    assert_eq!(fact_of(&after, Row::R11), Fact::Absent);
}

fn certified_resume(fixture: &Fixture) -> PreflightCertified {
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let incarnation = IncarnationId(RESUMER.to_owned());
    let censused =
        chain_to_census(fixture, &harness, &runtime, &incarnation).expect("the census completes");
    let rebuilt = RunnerRebuilt::rebuild(censused, &container_selection(), Some(&runtime))
        .expect("the recorded runner rebuilds by inspection");
    PreflightCertified::certify(rebuilt, &AlwaysCertifies).expect("the pre-flight certifies")
}

fn with_emit_context<T>(fixture: &Fixture, body: impl FnOnce(&mut EmitContext<'_>) -> T) -> T {
    let mut hooks = HarnessTopologyHooks::new(harness());
    let mut reservations = Reservations::new();
    let mut invocations = InvocationLedger::new();
    let mut warnings = Vec::new();
    let mut context = EmitContext {
        clock: &Frozen,
        hooks: &mut hooks,
        inputs: fixture.inputs(),
        reservations: &mut reservations,
        invocations: &mut invocations,
        warnings: &mut warnings,
    };
    body(&mut context)
}

pub(super) fn tear(
    manager: &crate::workspace_manager::WorkspaceManager,
    checkout: &Path,
) -> PathBuf {
    let admin = crate::workspace_manager::fixture::tear_registration(manager, checkout);
    let name = admin
        .file_name()
        .expect("an administrative directory has a name")
        .to_string_lossy()
        .into_owned();
    let refused = message(
        &manager
            .worktree_records()
            .expect_err("Git's enumeration dies on a zero-length commondir"),
    );
    assert!(
        refused.contains(&name) && refused.contains("commondir"),
        "the enumeration dies on {name}'s commondir: {refused}"
    );
    admin
}

fn plant_task_checkout(
    manager: &crate::workspace_manager::WorkspaceManager,
    head: &str,
) -> (crate::workspace_manager::Slot, PathBuf) {
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    manager
        .write_intent(&mut crate::workspace_manager::NoHooks, &slot)
        .expect("the task's intent");
    let path = manager
        .add_worktree(&mut crate::workspace_manager::NoHooks, &slot, head)
        .expect("the task's worktree");
    (slot, path)
}

fn snapshot_slot(sequence: u64) -> crate::workspace_manager::Slot {
    crate::workspace_manager::Slot::Snapshot {
        name: crate::workspace_manager::SnapshotName::integration(sequence),
    }
}

fn assert_unregistered(manager: &crate::workspace_manager::WorkspaceManager, paths: &[&Path]) {
    let records = manager.worktree_records().expect("Git enumerates again");
    for path in paths {
        assert!(
            records
                .iter()
                .all(|record| !crate::util::same_path(record.path(), path)),
            "{} is no longer registered: {records:?}",
            path.display()
        );
    }
}

#[test]
fn a_torn_snapshot_registration_does_not_wedge_the_snapshot_reclaim() {
    let fixture = Fixture::healthy("torn-snapshot-reclaim-same-kind");
    let first = plant_snapshot(&fixture, 1, fixture.base_sha.as_str());
    let second = plant_snapshot(&fixture, 2, fixture.base_sha.as_str());
    let manager = fixture.manager();
    let admin = tear(&manager, &second);
    assert_eq!(
        manager.intents().expect("intents"),
        vec![snapshot_slot(1), snapshot_slot(2)],
        "the torn snapshot sorts second, behind one the reclaim reaches first"
    );

    with_emit_context(&fixture, |context| {
        reclaim_snapshot_residue(&manager, context)
    })
    .expect("one torn snapshot registration does not wedge the reclaim of the other");
    assert!(manager.intents().expect("intents").is_empty());
    assert!(!first.exists() && !second.exists() && !admin.exists());
    assert_unregistered(&manager, &[&first, &second]);
}

#[test]
fn a_torn_task_registration_does_not_wedge_the_snapshot_reclaim() {
    let fixture = Fixture::healthy("torn-snapshot-reclaim-other-kind");
    let snapshot = plant_snapshot(&fixture, 1, fixture.base_sha.as_str());
    let manager = fixture.manager();
    let (task, task_path) = plant_task_checkout(&manager, fixture.base_sha.as_str());
    let admin = tear(&manager, &task_path);

    with_emit_context(&fixture, |context| {
        reclaim_snapshot_residue(&manager, context)
            .expect("a torn task registration does not wedge the snapshot reclaim");
        assert_eq!(
            manager.intents().expect("intents"),
            vec![task.clone()],
            "the snapshot is reclaimed and the task's intent is left for the task's own step"
        );
        assert!(!snapshot.exists());
        assert!(!task_path.exists() && !admin.exists());
        assert_unregistered(&manager, &[&snapshot, &task_path]);
        crate::engine::topology::dispatch::scrub(&manager, context.hooks, &task)
            .expect("the task's own step converges with nothing left to remove");
    });
    assert!(manager.intents().expect("intents").is_empty());
}

#[test]
fn a_torn_staging_registration_does_not_wedge_the_stale_staging_reclaim() {
    let fixture = Fixture::healthy("torn-staging-reclaim-same-kind");
    let first = plant_staging_worktree(&fixture, 1, fixture.base_sha.as_str());
    let second = plant_staging_worktree(&fixture, 2, fixture.base_sha.as_str());
    let certified = certified_resume(&fixture);
    let manager = fixture.manager();
    let admin = tear(&manager, &second);
    assert_eq!(
        manager.intents().expect("intents"),
        vec![staging(1), staging(2)],
        "the torn staging slot sorts second, behind one the reclaim reaches first"
    );

    let live_pin = with_emit_context(&fixture, |context| {
        reclaim_stale_residue(&certified, &manager, context)
    })
    .expect("one torn staging registration does not wedge the reclaim of the other");
    assert_eq!(live_pin, None);
    assert!(manager.intents().expect("intents").is_empty());
    assert!(!first.exists() && !second.exists() && !admin.exists());
    assert_unregistered(&manager, &[&first, &second]);
}

#[test]
fn a_torn_snapshot_registration_does_not_wedge_the_stale_staging_reclaim() {
    let fixture = Fixture::healthy("torn-staging-reclaim-other-kind");
    let stale = plant_staging_worktree(&fixture, 1, fixture.base_sha.as_str());
    let snapshot = plant_snapshot(&fixture, 1, fixture.base_sha.as_str());
    let certified = certified_resume(&fixture);
    let manager = fixture.manager();
    let admin = tear(&manager, &snapshot);

    with_emit_context(&fixture, |context| {
        reclaim_stale_residue(&certified, &manager, context)
            .expect("a torn snapshot registration does not wedge the stale staging reclaim");
        assert_eq!(
            manager.intents().expect("intents"),
            vec![snapshot_slot(1)],
            "the stale staging slot is reclaimed and the snapshot's intent is left for its loop"
        );
        assert!(!stale.exists());
        assert!(!snapshot.exists() && !admin.exists());
        reclaim_snapshot_residue(&manager, context)
            .expect("the snapshot reclaim converges with nothing left to remove");
    });
    assert!(manager.intents().expect("intents").is_empty());
    assert_unregistered(&manager, &[&stale, &snapshot]);
}

#[test]
fn a_torn_snapshot_registration_does_not_wedge_an_interrupted_verifications_staging_removal() {
    let fixture = Fixture::two_tasks("torn-verification-other-kind");
    let (_candidate, _head, pin) = plant_stale_verification(&fixture);
    let proposed = ref_target(&fixture, pin.as_str()).expect("the recorded proposal");
    let snapshot = plant_snapshot(&fixture, 1, &proposed);
    let live = fixture.manager().slot_path(&staging(1));
    let mut certified = certified_resume(&fixture);
    let manager = fixture.manager();
    let admin = tear(&manager, &snapshot);
    assert_eq!(
        manager.intents().expect("intents"),
        vec![staging(1), snapshot_slot(1)]
    );

    with_emit_context(&fixture, |context| {
        finish_integration(&mut certified, &manager, context)
    })
    .expect("a torn snapshot registration does not wedge the interrupted verification's removal");
    assert_eq!(interrupted_sequences(&fixture), vec![1]);
    assert_eq!(ref_target(&fixture, pin.as_str()), None);
    assert!(manager.intents().expect("intents").is_empty());
    assert!(!live.exists() && !snapshot.exists() && !admin.exists());
    assert_unregistered(&manager, &[&live, &snapshot]);
}

#[test]
fn a_torn_staging_registration_does_not_wedge_an_interrupted_verifications_staging_removal() {
    let fixture = Fixture::two_tasks("torn-verification-same-kind");
    let (_candidate, _head, pin) = plant_stale_verification(&fixture);
    let proposed = ref_target(&fixture, pin.as_str()).expect("the recorded proposal");
    let other = plant_staging_worktree(&fixture, 2, &proposed);
    let live = fixture.manager().slot_path(&staging(1));
    let mut certified = certified_resume(&fixture);
    let manager = fixture.manager();
    let admin = tear(&manager, &other);
    assert_eq!(
        manager.intents().expect("intents"),
        vec![staging(1), staging(2)]
    );

    with_emit_context(&fixture, |context| {
        finish_integration(&mut certified, &manager, context).expect(
            "a torn staging registration does not wedge the interrupted verification's removal",
        );
        assert_eq!(
            manager.intents().expect("intents"),
            vec![staging(2)],
            "the live staging slot is reclaimed and the other's intent is left for its loop"
        );
        assert!(!live.exists() && !other.exists() && !admin.exists());
        let live_pin = reclaim_stale_residue(&certified, &manager, context)
            .expect("the stale staging reclaim converges with nothing left to remove");
        assert_eq!(live_pin, None);
    });
    assert_eq!(interrupted_sequences(&fixture), vec![1]);
    assert!(manager.intents().expect("intents").is_empty());
    assert_unregistered(&manager, &[&live, &other]);
}

fn f_prune_entry_of(fixture: &Fixture, checkout: &Path) {
    use crate::workspace_manager::fixture::{git, remove_file, write_file};
    let pointer = checkout.join(".git");
    let bytes = std::fs::read(&pointer).expect("the checkout's .git");
    remove_file(&pointer);
    git(&fixture.repo_root, &["worktree", "prune", "--expire=now"]);
    write_file(&pointer, &bytes);
}

fn f_keep_the_store(fixture: &Fixture) {
    let keeper = fixture.root.join("store-keeper");
    crate::workspace_manager::fixture::git(
        &fixture.repo_root,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            keeper.to_str().expect("a fixture path is UTF-8"),
            fixture.base_sha.as_str(),
        ],
    );
}

fn f_files_under(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory).expect("list a kept directory") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let bytes = std::fs::read(&path).expect("a kept file");
                files.insert(
                    path.strip_prefix(root)
                        .expect("under the root")
                        .to_path_buf(),
                    bytes,
                );
            }
        }
    }
    files
}

fn f_remove_tree(root: &Path) {
    use crate::workspace_manager::fixture::{remove_dir, remove_file};
    let mut directories = vec![root.to_path_buf()];
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory).expect("list a directory to remove") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                directories.push(path.clone());
                pending.push(path);
            } else {
                remove_file(&path);
            }
        }
    }
    for directory in directories.iter().rev() {
        remove_dir(directory);
    }
}

fn f_kept_refusal(
    result: Result<(Recovered, RunHandle), UpstrokeError>,
    checkout: &Path,
    found: &str,
) -> String {
    match result {
        Err(UpstrokeError::RegistryRefused { message }) => {
            assert!(
                message.contains("kept for the operator")
                    && message.contains("recovery's reclaim")
                    && message.contains(&checkout.display().to_string())
                    && message.contains(found),
                "{message}"
            );
            message
        }
        Err(other) => panic!("the guard's registry refusal, not {other:?}"),
        Ok(_) => panic!("the resume refuses rather than reclaiming the kept slot"),
    }
}

fn f_has_intent(fixture: &Fixture, slot: &crate::workspace_manager::Slot) -> bool {
    fixture.manager().intents().expect("intents").contains(slot)
}

fn f_resume(fixture: &Fixture) -> Result<(Recovered, RunHandle), UpstrokeError> {
    resume_as(
        fixture,
        RESUMER,
        &runtime_holding_the_record(),
        &mut HarnessTopologyHooks::new(harness()),
    )
}

#[test]
fn t_pres_1_an_in_flight_attempts_pruned_populated_slot_is_kept_and_the_resume_refuses() {
    let fixture = Fixture::build(
        "pres-1-in-flight",
        Damage {
            open_generation: true,
            extra: vec![attempt_started(1)],
            ..Damage::default()
        },
    );
    let worktree = plant_task_worktree(&fixture, ALPHA, fixture.base_sha.as_str());
    crate::workspace_manager::fixture::write_file(
        &worktree.join("worker.txt"),
        b"the attempt's unpinned output\n",
    );
    f_keep_the_store(&fixture);
    f_prune_entry_of(&fixture, &worktree);
    assert!(fixture.git_dir.join("worktrees").is_dir());
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    let before = f_files_under(&worktree);
    let planted = durable_kinds(&fixture).len();
    f_kept_refusal(f_resume(&fixture), &worktree, "gitdir");
    assert_eq!(f_files_under(&worktree), before);
    assert!(f_has_intent(&fixture, &slot));
    assert_eq!(kinds_after(&fixture, planted), vec!["attempt_interrupted"]);

    f_remove_tree(&worktree);
    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed));
    let (_, handle) = resume_as(&fixture, RESUMER, &runtime_holding_the_record(), &mut hooks)
        .expect("once the operator removed the directory the next resume reclaims the slot");
    assert!(!f_has_intent(&fixture, &slot));
    let runner = RecordingRunner::editing();
    let driven = drive_handle(
        &fixture,
        handle,
        &DriveSeams::default(),
        1,
        &runner,
        &mut hooks,
    );
    drop(hooks);
    assert_eq!(
        repair_dispatches(&driven.log, ALPHA)
            .iter()
            .map(|dispatched| dispatched.generation)
            .collect::<Vec<_>>(),
        vec![GEN, GenerationId(1)]
    );
}

#[test]
fn t_pres_2_a_retained_generations_pruned_populated_slot_is_closed_kept_and_the_resume_refuses() {
    let fixture = Fixture::build(
        "pres-2-retained",
        Damage {
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished(
                    1,
                    AttemptSettlement::Retained {
                        retained_session: SessionId("session-of-the-dead-incarnation".to_owned()),
                        retained_incarnation: Epoch(0),
                    },
                ),
            ],
            ..Damage::default()
        },
    );
    let worktree = plant_task_worktree(&fixture, ALPHA, fixture.base_sha.as_str());
    crate::workspace_manager::fixture::write_file(
        &worktree.join("worker.txt"),
        b"the retained session's unpinned output\n",
    );
    f_keep_the_store(&fixture);
    f_prune_entry_of(&fixture, &worktree);
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    let before = f_files_under(&worktree);
    let planted = durable_kinds(&fixture).len();
    f_kept_refusal(f_resume(&fixture), &worktree, "gitdir");
    assert_eq!(f_files_under(&worktree), before);
    assert!(f_has_intent(&fixture, &slot));
    assert_eq!(kinds_after(&fixture, planted), vec!["generation_closed"]);
    assert!(matches!(
        replayed(&fixture)
            .task(ALPHA)
            .and_then(|task| task.generations.first())
            .map(|generation| generation.class.clone()),
        Some(crate::topology::fold::GenerationClass::Closed)
    ));
}

#[test]
fn t_pres_3_one_name_removed_from_a_populated_slots_entry_keeps_the_slot() {
    for name in ["HEAD", "commondir", "gitdir"] {
        let fixture = Fixture::build(
            &format!("pres-3-{name}"),
            Damage {
                open_generation: true,
                extra: vec![attempt_started(1)],
                ..Damage::default()
            },
        );
        let worktree = plant_task_worktree(&fixture, ALPHA, fixture.base_sha.as_str());
        crate::workspace_manager::fixture::write_file(
            &worktree.join("worker.txt"),
            b"the attempt's unpinned output\n",
        );
        let entry =
            crate::workspace_manager::fixture::registration_of(&fixture.manager(), &worktree);
        crate::workspace_manager::fixture::remove_file(&entry.join(name));
        let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
        let before = f_files_under(&worktree);
        f_kept_refusal(f_resume(&fixture), &worktree, name);
        assert_eq!(f_files_under(&worktree), before, "{name}");
        assert!(f_has_intent(&fixture, &slot), "{name}");
    }
}

#[test]
fn t_pres_4_a_whole_populated_slot_is_reclaimed_as_before() {
    let fixture = Fixture::build(
        "pres-4-whole",
        Damage {
            open_generation: true,
            extra: vec![attempt_started(1)],
            ..Damage::default()
        },
    );
    let worktree = plant_task_worktree(&fixture, ALPHA, fixture.base_sha.as_str());
    crate::workspace_manager::fixture::write_file(
        &worktree.join("worker.txt"),
        b"the attempt's unpinned output\n",
    );
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    let (recovered, handle) = f_resume(&fixture).expect("a whole registration is reclaimed");
    drop(handle);
    assert_eq!(recovered.interrupted, 1);
    assert!(!worktree.exists() && !f_has_intent(&fixture, &slot));
}

#[test]
fn t_pres_5_an_empty_slot_whose_registration_is_gone_is_reclaimed() {
    let fixture = Fixture::build(
        "pres-5-empty",
        Damage {
            open_generation: true,
            extra: vec![attempt_started(1)],
            ..Damage::default()
        },
    );
    let worktree = plant_task_worktree(&fixture, ALPHA, fixture.base_sha.as_str());
    f_prune_entry_of(&fixture, &worktree);
    let held: Vec<PathBuf> = std::fs::read_dir(&worktree)
        .expect("the slot")
        .map(|entry| entry.expect("an entry").path())
        .collect();
    for path in held {
        assert!(!path.is_dir(), "the base checkout holds only files");
        crate::workspace_manager::fixture::remove_file(&path);
    }
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    let (_, handle) = f_resume(&fixture).expect("an empty slot is reclaimed");
    drop(handle);
    assert!(!worktree.exists() && !f_has_intent(&fixture, &slot));
}

fn f_earlier_manager(fixture: &Fixture) -> crate::workspace_manager::WorkspaceManager {
    crate::workspace_manager::WorkspaceManager::derive(
        &fixture.repo_root,
        &fixture.private_root,
        &fixture.started.run_id,
        "01KZT0EARLIER0INCARNATION0",
    )
    .expect("a manager of an earlier incarnation")
}

fn f_plant_earlier_instance(
    fixture: &Fixture,
) -> (crate::workspace_manager::WorkspaceManager, PathBuf) {
    let earlier = f_earlier_manager(fixture);
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    earlier
        .write_intent(&mut crate::workspace_manager::NoHooks, &slot)
        .expect("the earlier incarnation's intent");
    let worktree = earlier
        .add_worktree(
            &mut crate::workspace_manager::NoHooks,
            &slot,
            fixture.base_sha.as_str(),
        )
        .expect("the earlier incarnation's instance");
    assert_ne!(worktree, fixture.manager().slot_path(&slot));
    crate::workspace_manager::fixture::write_file(
        &worktree.join("worker.txt"),
        b"the earlier incarnation's unpinned output\n",
    );
    (earlier, worktree)
}

#[test]
fn t_pres_6_an_earlier_incarnations_pruned_populated_instance_is_kept() {
    let fixture = Fixture::build(
        "pres-6-earlier-pruned",
        Damage {
            open_generation: true,
            extra: vec![attempt_started(1)],
            ..Damage::default()
        },
    );
    let (_, worktree) = f_plant_earlier_instance(&fixture);
    f_keep_the_store(&fixture);
    f_prune_entry_of(&fixture, &worktree);
    let before = f_files_under(&worktree);
    f_kept_refusal(f_resume(&fixture), &worktree, "gitdir");
    assert_eq!(f_files_under(&worktree), before);
}

#[test]
fn t_pres_6_an_earlier_incarnations_whole_populated_instance_is_removed() {
    let fixture = Fixture::build(
        "pres-6-earlier-whole",
        Damage {
            open_generation: true,
            extra: vec![attempt_started(1)],
            ..Damage::default()
        },
    );
    let (_, worktree) = f_plant_earlier_instance(&fixture);
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    let (_, handle) = f_resume(&fixture).expect("a whole earlier instance is reclaimed");
    drop(handle);
    assert!(!worktree.exists() && !f_has_intent(&fixture, &slot));
}

#[test]
fn t_pres_7_an_earlier_instance_reached_only_through_its_directory_is_kept() {
    let fixture = Fixture::build(
        "pres-7-directory-only",
        Damage {
            open_generation: true,
            extra: vec![attempt_started(1)],
            ..Damage::default()
        },
    );
    let (earlier, worktree) = f_plant_earlier_instance(&fixture);
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    crate::workspace_manager::fixture::remove_file(&earlier.intent_path(&slot));
    assert!(
        fixture
            .manager()
            .intents()
            .expect("intents")
            .contains(&slot)
    );
    f_keep_the_store(&fixture);
    f_prune_entry_of(&fixture, &worktree);
    let before = f_files_under(&worktree);
    f_kept_refusal(f_resume(&fixture), &worktree, "gitdir");
    assert_eq!(f_files_under(&worktree), before);
}

#[test]
fn t_pres_8_a_promoted_candidates_pruned_populated_slot_is_kept_and_the_resume_refuses() {
    let fixture = Fixture::build("pres-8-promoted", Damage::default());
    plant_queued_candidate(&fixture);
    let worktree = plant_task_worktree(&fixture, ALPHA, fixture.base_sha.as_str());
    f_keep_the_store(&fixture);
    f_prune_entry_of(&fixture, &worktree);
    assert!(matches!(
        replayed(&fixture)
            .task(ALPHA)
            .and_then(|task| task.generations.first())
            .map(|generation| generation.class.clone()),
        Some(crate::topology::fold::GenerationClass::Closed)
    ));
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    let before = f_files_under(&worktree);
    f_kept_refusal(f_resume(&fixture), &worktree, "gitdir");
    assert_eq!(f_files_under(&worktree), before);
    assert!(f_has_intent(&fixture, &slot));
}

#[test]
fn t_pres_9_a_registration_repaired_by_the_operator_is_reclaimed_with_what_it_holds() {
    let fixture = Fixture::build(
        "pres-9-repaired",
        Damage {
            open_generation: true,
            extra: vec![attempt_started(1)],
            ..Damage::default()
        },
    );
    let worktree = plant_task_worktree(&fixture, ALPHA, fixture.base_sha.as_str());
    crate::workspace_manager::fixture::write_file(
        &worktree.join("worker.txt"),
        b"the attempt's unpinned output\n",
    );
    let entry = crate::workspace_manager::fixture::registration_of(&fixture.manager(), &worktree);
    crate::workspace_manager::fixture::remove_file(&entry.join("gitdir"));
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    f_kept_refusal(f_resume(&fixture), &worktree, "gitdir");
    assert!(worktree.join("worker.txt").exists() && f_has_intent(&fixture, &slot));

    let repaired = crate::workspace_manager::fixture::git_out(
        &fixture.repo_root,
        &[
            "worktree",
            "repair",
            worktree.to_str().expect("a fixture path is UTF-8"),
        ],
    );
    assert!(repaired.status.success(), "{repaired:?}");
    assert!(
        entry.join("gitdir").is_file(),
        "the repair wrote gitdir again"
    );
    let (_, handle) = f_resume(&fixture).expect("a whole registration is reclaimed");
    drop(handle);
    assert!(!worktree.exists() && !f_has_intent(&fixture, &slot));
}

/// A mount source recorded as a fresh run records one: resolved and identified by the
/// production `resolve_mounts`, in a world of its own outside the fixture's repository and
/// private root.
struct MountSource {
    _tree: crate::rundir::scratch_tree::ScratchTree,
    root: PathBuf,
    source: PathBuf,
    recorded: Vec<crate::topology::events::RecordedMount>,
}

fn mount_source(tag: &str) -> MountSource {
    use crate::runner::container::resolve::{MountContext, resolve_mounts};

    let tree = fixture_tree(tag);
    let root = std::fs::canonicalize(tree.path()).expect("the mount world canonicalizes");
    let repo = root.join("repo");
    mkdir(&repo);
    mkdir(&repo.join(".git"));
    let private = root.join("private");
    mkdir(&private);
    let source = root.join("shared");
    mkdir(&source);
    let context = MountContext::bind_with(
        &repo,
        crate::runner::container::resolve::fixtures::plain_checkout(&repo.join(".git")),
        &private,
        &[],
    )
    .expect("the mount world binds a mount context");
    let recorded = resolve_mounts(
        &[crate::config::RunnerMount {
            source: source.clone(),
            target: "/data".to_owned(),
            read_only: true,
        }],
        &context,
    )
    .expect("the source is recorded as a fresh run records it");
    MountSource {
        _tree: tree,
        root,
        source,
        recorded,
    }
}

/// J5, `PR12-MOVED-MOUNT-REFUSED-AFTER-RECOVERY-EFFECTS`. DESIGN §26 refuses a missing or
/// rebound recorded mount source before any recovery. At the reviewed head the refusal came
/// from the runner's rebuild, after the stable-prefix barrier had truncated the log's torn
/// tail and the census had reclaimed the stale marker (1924 -> 1910 bytes, `RemoveMarker`).
/// Each case leaves a torn tail and the reclaimable marker in place, and the refusal leaves
/// both exactly as they were.
fn a_moved_recorded_mount_refuses_before_recovery(
    tag: &str,
    moved: fn(&MountSource),
    expected: &str,
) {
    let mounted = mount_source(&format!("{tag}-source"));
    let fixture = Fixture::build(
        tag,
        Damage {
            recorded_mounts: mounted.recorded.clone(),
            ..Damage::default()
        },
    );
    moved(&mounted);
    let mut torn = fixture.log_bytes();
    torn.extend_from_slice(b"{\"event\":\"torn");
    crate::workspace_manager::fixture::write_file(&fixture.log(), &torn);
    let marker = fixture.public().join(rundir::MARKER);
    let marker_before = std::fs::read(&marker).expect("the reclaimable marker is in place");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let (outcome, _) = resume(&fixture, &harness, &given);

    let refused = message(&outcome.expect_err("a moved recorded mount refuses the resume"));
    assert!(
        refused.contains("cannot be re-established") && refused.contains(expected),
        "the refusal names the moved source: {refused}"
    );
    assert_eq!(
        fixture.log_bytes(),
        torn,
        "the log, its torn tail included, is as it was"
    );
    assert_eq!(
        std::fs::read(&marker).ok(),
        Some(marker_before),
        "the reclaimable marker is still there"
    );
    assert!(
        first_observation(&harness, EffectSiteId::Event(EventSite::OpenLog)).is_none(),
        "the stable-prefix barrier never opened the log"
    );
    assert!(
        first_observation(&harness, EffectSiteId::RunDir(RunDirSite::RemoveMarker)).is_none(),
        "the census never reclaimed the marker"
    );
}

#[test]
fn a_missing_recorded_mount_source_refuses_before_any_recovery() {
    a_moved_recorded_mount_refuses_before_recovery(
        "mount-gone-before-recovery",
        |mounted| crate::workspace_manager::fixture::remove_dir(&mounted.source),
        "its source is gone",
    );
}

#[test]
fn a_rebound_recorded_mount_source_refuses_before_any_recovery() {
    a_moved_recorded_mount_refuses_before_recovery(
        "mount-rebound-before-recovery",
        |mounted| {
            let elsewhere = mounted.root.join("elsewhere");
            mkdir(&elsewhere);
            crate::workspace_manager::fixture::remove_dir(&mounted.source);
            crate::workspace_manager::fixture::link_directory(&elsewhere, &mounted.source);
        },
        "rebound it",
    );
}

#[test]
fn a_recorded_target_a_fresh_run_refuses_refuses_the_resume_before_any_recovery_or_runtime_question()
 {
    use crate::runner::container::resolve::fixtures::{
        REFUSED_RECORDED_TARGETS, with_recorded_targets,
    };

    for (index, (targets, needle)) in REFUSED_RECORDED_TARGETS.iter().enumerate() {
        let tag = format!("recorded-target-before-recovery-{index}");
        let mounted = mount_source(&format!("{tag}-source"));
        let planted = with_recorded_targets(
            &RunnerPolicy {
                mounts: mounted.recorded.clone(),
                ..container_runner()
            },
            targets,
        );
        assert_eq!(
            planted.completeness(),
            Ok(()),
            "{targets:?}: the record is self-consistent, so only the target rule can refuse it"
        );
        let fixture = Fixture::build(
            &tag,
            Damage {
                recorded_mounts: planted.mounts,
                ..Damage::default()
            },
        );
        let mut torn = fixture.log_bytes();
        torn.extend_from_slice(b"{\"event\":\"torn");
        crate::workspace_manager::fixture::write_file(&fixture.log(), &torn);
        let marker = fixture.public().join(rundir::MARKER);
        let marker_before = std::fs::read(&marker).expect("the reclaimable marker is in place");
        let harness = harness();
        let trace = ContainerTrace::recording();
        let runtime = FakeRuntime::new(trace.clone());
        runtime.add_image(IMAGE_ID, Some("sha256:2222"));
        runtime.tag(IMAGE_REF, IMAGE_ID);
        runtime.add_volume(VOLUME);
        let certifies = AlwaysCertifies;
        let given = Given::healthy(&fixture, &runtime, &certifies);

        let (outcome, _) = resume(&fixture, &harness, &given);

        let refused = message(
            &outcome.expect_err("a recorded target a fresh run refuses refuses the resume"),
        );
        assert!(
            refused.contains("is refused")
                && refused.contains(needle)
                && refused.contains("A fresh run refuses that target"),
            "{targets:?}: the refusal names the target rule: {refused}"
        );
        assert_eq!(
            fixture.log_bytes(),
            torn,
            "{targets:?}: the log, its torn tail included, is as it was"
        );
        assert_eq!(
            std::fs::read(&marker).ok(),
            Some(marker_before),
            "{targets:?}: the reclaimable marker is still there"
        );
        assert!(
            first_observation(&harness, EffectSiteId::Event(EventSite::OpenLog)).is_none(),
            "{targets:?}: the stable-prefix barrier never opened the log"
        );
        assert!(
            first_observation(&harness, EffectSiteId::RunDir(RunDirSite::RemoveMarker)).is_none(),
            "{targets:?}: the census never reclaimed the marker"
        );
        assert!(
            trace.ops().is_empty(),
            "{targets:?}: the runtime was asked before the record was refused: {:?}",
            trace.rendered()
        );
    }
}
