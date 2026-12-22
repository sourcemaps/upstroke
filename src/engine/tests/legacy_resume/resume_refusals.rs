#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_resume_refuses_schema_two_failed_attempt_without_recorded_decision() {
    let (_tree, repo, run_id) = parked_run("legacyfailedprefix");
    let paths = paths_of(&repo, &run_id);
    rewrite_run_started_as_schema_two(&paths);
    strip_event_field(&paths, "attempt_finished", "parking");
    truncate_log_after(&paths, "attempt_finished");
    let before = fs::read(paths.events()).expect("legacy prefix");

    let error = resume_err(&repo, &run_id);
    assert!(error.contains("failed attempt 1"), "{error}");
    assert!(
        error.contains("without its durable ladder or parking decision"),
        "{error}"
    );
    assert_eq!(
        fs::read(paths.events()).expect("refused log"),
        before,
        "refusal must not upgrade or otherwise mutate the ambiguous prefix"
    );
}

pub(super) fn run_resume_refuses_when_the_branch_moved_under_it() {
    let (_tree, repo, run_id) = parked_run("headmoved");
    fs_write(repo.join("someone-else.txt"), "a hand-made commit\n").expect("file");
    git_in(&repo, &["add", "-A"]);
    git_in(&repo, &["commit", "-q", "-m", "not the engine's work"]);

    let err = resume_err(&repo, &run_id);
    assert!(err.contains("record ends at"), "got: {err}");
    assert!(
        err.contains("Move the branch back"),
        "and says what to do: {err}"
    );
}

pub(super) fn run_resume_refuses_when_the_frozen_plan_changed() {
    let (_tree, repo, run_id) = parked_run("planmoved");
    fs_write(
        repo.join("plan.md"),
        "## Doomed\n<!-- upstroke: id=t1 kind=implement depends= -->\nNow with a body.\n",
    )
    .expect("edit the plan");

    let err = resume_err(&repo, &run_id);
    assert!(
        err.contains("has changed since this run froze it"),
        "got: {err}"
    );
    assert!(
        err.contains("attribute work to the wrong tasks"),
        "and why it matters: {err}"
    );
}

pub(super) fn run_status_export_and_resume_refuse_mutated_normalized_plan_bytes() {
    let (_tree, repo, run_id) = parked_run("normalized-plan-tamper");
    let plan_path = paths_of(&repo, &run_id).plan_json();
    let mut plan: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&plan_path).expect("frozen plan"))
            .expect("valid frozen plan");
    plan["tasks"][0]["title"] =
        serde_json::Value::String("tampered but self-hash unchanged".to_owned());
    fs_write(
        &plan_path,
        format!(
            "{}\n",
            serde_json::to_string_pretty(&plan).expect("serialize plan")
        ),
    )
    .expect("replace frozen plan");

    let status_error = match crate::status::load(&repo, Some(&run_id)) {
        Ok(_) => panic!("status must authenticate the exact normalized bytes"),
        Err(error) => error.to_string(),
    };
    assert!(
        status_error.contains("normalized plan digest"),
        "{status_error}"
    );

    let export_error = match crate::export::load(&repo, &run_id) {
        Ok(_) => panic!("export must authenticate the exact normalized bytes"),
        Err(error) => error.to_string(),
    };
    assert!(
        export_error.contains("normalized plan digest"),
        "{export_error}"
    );

    let resume_error = resume_err(&repo, &run_id);
    assert!(
        resume_error.contains("exact bytes") && resume_error.contains("normalized-plan digest"),
        "{resume_error}"
    );
}

pub(super) fn run_resume_refuses_schema_two_spend_question_without_task_parked() {
    let (_tree, repo, run_id) = parked_run("legacyspendprefix");
    let paths = paths_of(&repo, &run_id);
    rewrite_run_started_as_schema_two(&paths);
    strip_event_field(&paths, "attempt_finished", "parking");
    truncate_log_after(&paths, "attempt_finished");
    let mut warnings = Vec::new();
    let mut log = EventLog::open(EventSite::LegacyOpenLog, &paths.events(), &mut warnings)
        .expect("legacy log");
    log.append(
        EventSite::LegacyAppend,
        EventBody::LadderEscalated {
            task: "t1".to_owned(),
            attempt: 1,
            rung: 0,
            data: events::LadderEscalated {
                to_rung: 1,
                tier: "small".to_owned(),
                summary: "escalate".to_owned(),
                detail: None,
            },
        },
    )
    .expect("legacy escalation");
    log.append(
        EventSite::LegacyAppend,
        EventBody::QuestionRaised {
            task: "t1".to_owned(),
            data: Box::new(events::QuestionRaised {
                question: Question {
                    id: QuestionId::from("q-spend-prefix"),
                    kind: QuestionKind::ApproveSpend,
                    affected_tasks: vec![TaskId::from("t1")],
                    context: "approve spend".to_owned(),
                    options: Vec::new(),
                },
            }),
        },
    )
    .expect("legacy question");
    drop(log);
    let before = fs::read(paths.events()).expect("ambiguous prefix");

    let error = resume_err(&repo, &run_id);
    assert!(error.contains("ApproveSpend"), "{error}");
    assert!(error.contains("before durably parking the task"), "{error}");
    assert_eq!(
        fs::read(paths.events()).expect("refused log"),
        before,
        "refusal never upgrades the spend-approval gap"
    );
}

pub(super) fn run_legacy_status_still_refuses_a_mismatched_self_reported_plan_hash() {
    let (_tree, repo, run_id) = parked_run("legacy-status-plan-hash");
    let paths = paths_of(&repo, &run_id);
    rewrite_run_started_as_schema_two(&paths);
    let plan_path = paths.plan_json();
    let mut plan: serde_json::Value =
        serde_json::from_slice(&fs::read(&plan_path).expect("frozen plan"))
            .expect("valid frozen plan");
    plan["source"]["hash"] = serde_json::Value::String("different-plan".to_owned());
    fs_write(
        &plan_path,
        format!(
            "{}\n",
            serde_json::to_string_pretty(&plan).expect("serialize plan")
        ),
    )
    .expect("replace frozen plan");

    let error = match crate::status::load(&repo, Some(&run_id)) {
        Ok(_) => panic!("legacy status retains its source-hash boundary"),
        Err(error) => error.to_string(),
    };
    assert!(error.contains("frozen plan hash"), "{error}");
    assert!(error.contains("different-plan"), "{error}");
}

/// The source hash the hand-written run freezes and records at its start.
const LEGACY_SOURCE_HASH: &str = "legacy-source-hash";

/// The frozen plan the hand-written run writes: one task, under the source
/// hash [`LEGACY_SOURCE_HASH`].
const LEGACY_PLAN: &str = "{\"source\":{\"adapter\":\"markdown\",\"hash\":\"legacy-source-hash\"},\
     \"tasks\":[{\"id\":\"t1\",\"kind\":\"implement\",\"title\":\"Read the old run\",\
     \"body\":\"Read it as it was written.\",\"depends_on\":[],\"acceptance\":[],\
     \"path_hints\":[],\"suggested_tier\":null,\"min_tier\":null,\"artifacts_in\":[],\
     \"artifacts_out\":[]}],\"artifacts\":[]}\n";

/// The digest of [`LEGACY_PLAN`]'s bytes, written out so that a change of the
/// digest function cannot pass unseen.
const LEGACY_PLAN_DIGEST: &str =
    "sha256:959121c262b5847ca45ae0a509b8d624089e9ddc264377307f712d490b7b8a54";

/// The digest of [`LEGACY_PLAN`] with its title `Read the old run` replaced by
/// `a title never frozen`.
const RETITLED_PLAN_DIGEST: &str =
    "sha256:601148f9dbd7519621da5287487b508d497fe4b2ff65495dea3da69187dc632b";

/// Writes a legacy run of `schema` by hand: the public run directory, a frozen
/// plan with one task, and a log whose only event is `run_started`. The bytes
/// are spelled out so the readers are held to the format on disk rather than
/// to the old writer. Schema 3 binds the exact plan bytes and records the
/// review identity it demands; schema 2 records neither.
fn hand_written_legacy_run(repo: &Path, run_id: &str, schema: u32) -> RunPaths {
    let paths = paths_of(repo, run_id);
    fs_create_dir_all(&paths.public).expect("the legacy run's public directory");
    fs_write(paths.plan_json(), LEGACY_PLAN).expect("the legacy run's frozen plan");
    let identity = if schema >= 3 {
        format!(
            ",\"normalized_plan_digest\":\"{LEGACY_PLAN_DIGEST}\",\"reviews\":{{\"enabled\":false,\
             \"alternative_available\":false,\"pass_timeout_secs\":600,\"second_opinion\":[]}}"
        )
    } else {
        String::new()
    };
    // Export pairs every frozen task with one chain, so `t1` has one.
    fs_write(
        paths.events(),
        format!(
            "{{\"ts\":\"2026-08-20T00:00:00Z\",\"event\":\"run_started\",\
             \"data\":{{\"schema\":{schema},\"upstroke_version\":\"0.0-old\",\
             \"run_id\":\"{run_id}\",\"branch\":\"upstroke/run-legacy\",\"base_sha\":\"abc\",\
             \"plan_path\":\"plan.md\",\"config_path\":null,\"plan_hash\":\"{LEGACY_SOURCE_HASH}\",\
             \"private_dir\":\"/not/read\",\"gates\":[],\"gates_from_config\":false,\
             \"interaction_mode\":\"never\",\
             \"chains\":[{{\"task\":\"t1\",\"tiers\":[\"small\"],\"attempts_per\":1}}]{identity}}}}}\n"
        ),
    )
    .expect("the legacy run's committed first line");
    paths
}

fn legacy_readers_accept(repo: &Path, run_id: &str, schema: u32) {
    let status = crate::status::load(repo, Some(run_id)).expect("status reads the legacy run");
    let run = legacy_status(&status);
    assert_eq!(
        run.started.schema, schema,
        "status reads the schema as written"
    );
    let tasks: Vec<&TaskId> = run.plan.tasks.iter().map(|task| &task.id).collect();
    assert_eq!(
        tasks,
        [&TaskId::from("t1")],
        "status names the run's one task"
    );
    if let Err(error) = crate::export::load(repo, run_id) {
        panic!("export reads the legacy run: {error}");
    }
}

fn legacy_readers_refuse(repo: &Path, run_id: &str) -> [String; 2] {
    let status = match crate::status::load(repo, Some(run_id)) {
        Ok(_) => panic!("status must refuse a frozen plan the run did not record"),
        Err(error) => error.to_string(),
    };
    let export = match crate::export::load(repo, run_id) {
        Ok(_) => panic!("export must refuse a frozen plan the run did not record"),
        Err(error) => error.to_string(),
    };
    [status, export]
}

pub(super) fn run_legacy_readers_accept_an_authentic_schema_3_plan_and_refuse_a_retitled_one() {
    let (_tree, repo) = temp_engine_repo("readers-s3");
    let run_id = "01LEGACYREADERS";
    let paths = hand_written_legacy_run(&repo, run_id, 3);
    let log = fs::read(paths.events()).expect("the legacy log");
    let original = fs::read(paths.plan_json()).expect("the frozen plan");
    legacy_readers_accept(&repo, run_id, 3);

    let retitled = LEGACY_PLAN.replace("Read the old run", "a title never frozen");
    fs_write(paths.plan_json(), &retitled).expect("retitle the frozen plan");
    for error in legacy_readers_refuse(&repo, run_id) {
        assert!(error.contains("normalized plan digest"), "{error}");
        assert!(error.contains(RETITLED_PLAN_DIGEST), "{error}");
        assert!(error.contains(LEGACY_PLAN_DIGEST), "{error}");
    }

    fs_write(paths.plan_json(), &original).expect("restore the frozen plan");
    legacy_readers_accept(&repo, run_id, 3);
    assert_eq!(
        fs::read(paths.events()).expect("the legacy log"),
        log,
        "the readers never write the log"
    );
}

pub(super) fn run_legacy_readers_accept_an_authentic_schema_2_plan_and_refuse_another_source_hash()
{
    let (_tree, repo) = temp_engine_repo("readers-s2");
    let run_id = "01LEGACYREADERS";
    let paths = hand_written_legacy_run(&repo, run_id, 2);
    let log = fs::read(paths.events()).expect("the legacy log");
    let original = fs::read(paths.plan_json()).expect("the frozen plan");
    legacy_readers_accept(&repo, run_id, 2);

    let mut plan: serde_json::Value =
        serde_json::from_slice(&original).expect("the frozen plan is JSON");
    plan["source"]["hash"] = serde_json::Value::String("different-plan".to_owned());
    fs_write(
        paths.plan_json(),
        format!(
            "{}\n",
            serde_json::to_string_pretty(&plan).expect("serialize plan")
        ),
    )
    .expect("replace the source hash");
    for error in legacy_readers_refuse(&repo, run_id) {
        assert!(error.contains("frozen plan hash"), "{error}");
        assert!(error.contains("different-plan"), "{error}");
        assert!(error.contains(LEGACY_SOURCE_HASH), "{error}");
    }

    fs_write(paths.plan_json(), &original).expect("restore the frozen plan");
    legacy_readers_accept(&repo, run_id, 2);
    assert_eq!(
        fs::read(paths.events()).expect("the legacy log"),
        log,
        "the readers never write the log"
    );
}

pub(super) fn run_legacy_upgrade_never_blesses_a_modified_normalized_snapshot() {
    let (_tree, repo, run_id) = parked_run("legacy-plan-upgrade-tamper");
    let paths = paths_of(&repo, &run_id);
    rewrite_run_started_as_schema_two(&paths);
    let plan_path = paths.plan_json();
    let mut plan: serde_json::Value =
        serde_json::from_slice(&fs::read(&plan_path).expect("frozen plan"))
            .expect("valid frozen plan");
    plan["tasks"][0]["title"] = serde_json::Value::String("modified snapshot".to_owned());
    fs_write(
        &plan_path,
        format!(
            "{}\n",
            serde_json::to_string_pretty(&plan).expect("serialize plan")
        ),
    )
    .expect("tamper legacy snapshot");
    let before = fs::read(paths.events()).expect("legacy log");

    let error = resume_err(&repo, &run_id);
    assert!(error.contains("Refusing to bless"), "{error}");
    assert_eq!(
        fs::read(paths.events()).expect("refused log"),
        before,
        "refusal happens before the schema upgrade append"
    );
}

pub(super) fn run_resume_compares_canonical_source_semantics_to_the_recorded_plan_digest() {
    let (_tree, repo, run_id) = parked_run("source-semantics-digest");
    fs_write(
        repo.join("plan.md"),
        "## Changed semantics\n<!-- upstroke: id=t1 kind=implement depends= -->\nDifferent body.\n",
    )
    .expect("change source plan");
    let new_hash = crate::ir::content_hash(&fs::read(repo.join("plan.md")).expect("plan"));
    let paths = paths_of(&repo, &run_id);
    let text = fs::read_to_string(paths.events()).expect("log");
    let rewritten = text
        .lines()
        .map(|line| {
            let mut value: serde_json::Value = serde_json::from_str(line).expect("event");
            if value["event"] == "run_started" {
                value["data"]["plan_hash"] = serde_json::Value::String(new_hash.clone());
            }
            value.to_string()
        })
        .collect::<Vec<_>>()
        .join("\n");
    fs_write(paths.events(), format!("{rewritten}\n")).expect("force legacy hash guard equal");

    let error = resume_err(&repo, &run_id);
    assert!(
        error.contains("validated source plan now normalizes to digest"),
        "{error}"
    );
}

pub(super) fn run_resume_refuses_when_routing_moved_under_a_recorded_rung() {
    let (_tree, repo, run_id) = parked_run("chainmoved");
    fs_write(
        repo.join("upstroke.toml"),
        "[interaction]\nmode = \"never\"\n\n\
             [routing]\nimplement = { chain = [\"mid\", \"frontier\"], attempts_per = 1 }\n",
    )
    .expect("edit config");

    let err = resume_err(&repo, &run_id);
    assert!(err.contains("routing has changed"), "got: {err}");
    assert!(err.contains("`t1` ran on [small]"), "names the task: {err}");
}

pub(super) fn run_resume_refuses_when_the_run_branch_is_gone() {
    let (_tree, repo, run_id) = parked_run("branchgone");
    let branch = git_in(&repo, &["rev-parse", "--abbrev-ref", "HEAD"])
        .trim()
        .to_owned();
    git_in(&repo, &["switch", "-q", "main"]);
    git_in(&repo, &["branch", "-q", "-D", &branch]);

    let err = resume_err(&repo, &run_id);
    assert!(err.contains("no longer exists"), "got: {err}");
}

pub(super) fn run_resume_refuses_to_switch_over_uncommitted_work() {
    let (_tree, repo, run_id) = parked_run("dirtyelsewhere");
    git_in(&repo, &["switch", "-q", "main"]);
    fs_write(
        repo.join("my-own-work.txt"),
        "not the engine's to discard\n",
    )
    .expect("file");

    let err = resume_err(&repo, &run_id);
    assert!(err.contains("Commit or stash"), "got: {err}");
    assert!(
        repo.join("my-own-work.txt").exists(),
        "a refusal must not destroy the work it refused over"
    );
}

pub(super) fn run_resume_refuses_a_run_that_already_finished_or_halted() {
    let (_tree, repo) = temp_engine_repo("finished");
    let complete = fake(Effect::EditFile);
    let report = run_with(&options(&repo), &complete).expect("run");
    assert_eq!(report.outcome(), RunOutcome::Complete);
    let err = resume_err(&repo, &report.run_id);
    assert!(err.contains("already completed"), "got: {err}");

    let (_tree, repo) = temp_engine_repo("halted");
    seed(
        &repo,
        "## Doomed\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = source(vec![Effect::NoEdit], vec![ReviewBehavior::Pass]);
    let answers = ScriptedAnswers::new(vec![Answer::Declined]);
    let report = run_harness(
        &opts,
        &Harness {
            adapters: &source,
            answers: Some(&answers),
            sleeper: None,
        },
    )
    .expect("run");
    assert_eq!(report.outcome(), RunOutcome::Halted);
    let err = resume_err(&repo, &report.run_id);
    assert!(err.contains("halted at `t1`"), "got: {err}");
}

pub(super) fn run_resume_refuses_while_another_process_holds_the_run() {
    let (_tree, repo, run_id) = parked_run("locked");
    let paths = paths_of(&repo, &run_id);
    let _held = RunLock::acquire(&paths.public).expect("hold it");

    let err = resume_err(&repo, &run_id);
    assert!(err.contains("already driving run"), "got: {err}");
}

pub(super) fn run_an_unknown_run_id_lists_what_is_there() {
    let (_tree, repo, _) = parked_run("unknownid");
    let err = resume_err(&repo, "01NOPE");
    assert!(err.contains("known runs"), "got: {err}");
}
