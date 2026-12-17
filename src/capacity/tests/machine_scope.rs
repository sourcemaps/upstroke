#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

const REFUSING_RUN: &str = "01CAPACITYREFUSING00000001";
const SERVING_RUN: &str = "01CAPACITYSERVING000000001";
const TORN_RUN: &str = "01CAPACITYTORN000000000001";

fn on_the_machine(
    repo: &std::path::Path,
    machine_dir: &std::path::Path,
) -> (Gathered, Vec<String>) {
    let mut warnings = Vec::new();
    let gathered = machine::gather(
        &machine::GatherOptions {
            scope: Scope::Machine,
            repo_root: repo,
            machine_dir: Some(machine_dir),
            pools: &[],
            now_unix: FIXTURE_NOW,
        },
        &mut warnings,
    );
    (gathered, warnings)
}

fn owner_record(machine_dir: &std::path::Path, private_half: &str, bytes: &[u8]) {
    let record = machine_dir
        .join("runs")
        .join(private_half)
        .join(crate::rundir::OWNER_RECORD);
    crate::workspace_manager::fixture::write_file(&record, bytes);
}

fn owner_record_of(machine_dir: &std::path::Path, repo: &std::path::Path, run_id: &str) {
    let located = serde_json::json!({
        "run_id": run_id,
        "public_dir": crate::rundir::public_dir(repo, run_id),
    });
    owner_record(machine_dir, run_id, located.to_string().as_bytes());
}

#[test]
fn review409_machine_signal_does_not_depend_on_launch_repository() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-machine-tie");
    let machine_dir = tree.path().join("machine");
    let refusing = tree.path().join("refusing");
    let serving = tree.path().join("serving");
    let _refused = schema_4_run_signalling(&refusing, REFUSING_RUN, "shared", FIVE_THIRTY);
    let _served = schema_4_run_limited_then_drawing(
        &serving,
        SERVING_RUN,
        ("claude-max", FIVE_THIRTY),
        ("shared", 1.0),
    );
    owner_record_of(&machine_dir, &refusing, REFUSING_RUN);
    owner_record_of(&machine_dir, &serving, SERVING_RUN);

    let (from_refusing, warnings) = on_the_machine(&refusing, &machine_dir);
    assert_eq!(warnings, Vec::<String>::new());
    assert_eq!(
        (
            from_refusing.runs,
            from_refusing.repositories,
            from_refusing.unread
        ),
        (2, 2, 0)
    );
    let (from_serving, warnings) = on_the_machine(&serving, &machine_dir);
    assert_eq!(warnings, Vec::<String>::new());
    assert_eq!(
        from_refusing.observations.exhausted, from_serving.observations.exhausted,
        "one machine, one answer, whichever repository it is asked from"
    );
    assert_eq!(
        from_refusing.observations.exhausted,
        exhausted(&[
            ("claude-max", Some(FIVE_THIRTY)),
            ("shared", Some(FIVE_THIRTY)),
        ]),
        "the success on `shared` was written in the second of the other run's refusal, so it \
         proves nothing about the pool after it"
    );
}

const ERRING_RUN: &str = "01CAPACITYERRING0000000001";
const SIXTEEN: &str = "2026-11-23T16:00:00Z";

#[test]
fn a_worker_error_does_not_clear_another_runs_limit() {
    use crate::agent::AgentAdapter;

    let output = crate::agent::ProcessOutput {
        code: Some(1),
        stdout: String::new(),
        stderr: "Could not connect to api.anthropic.com: Network is unreachable".to_owned(),
        duration: Duration::from_secs(1),
        timed_out: false,
        output_limited: false,
    };
    let outcome = crate::agent::claude::ClaudeCodeAdapter
        .parse(&output)
        .expect("the adapter reads the process's output");
    assert_eq!(outcome.status, crate::ir::OutcomeStatus::AgentError);
    assert_eq!(outcome.usage, None);
    assert_eq!(outcome.cost_usd, None);
    let erred = AttemptRecord {
        duration: outcome.duration,
        cost_usd: outcome.cost_usd,
        usage: outcome.usage,
        failure: Some(crate::events::FailureRecord {
            kind: FailureKind::AgentError,
            origin: FailureOrigin::Worker,
            reason: format!(
                "agent error (exit {:?}): {}",
                output.code,
                outcome.detail.expect("the adapter says what went wrong")
            ),
            detail: None,
        }),
        ..settled(Some("shared"), Vec::new())
    };

    let tree = crate::workspace_manager::fixture::scratch("capacity-worker-error");
    let machine_dir = tree.path().join("machine");
    let refusing = tree.path().join("refusing");
    let erring = tree.path().join("erring");
    let mut refused = Schema4Run::started(&refusing, REFUSING_RUN);
    refused.begin_attempt_at("2026-11-23T11:05:00Z", ALPHA, "shared");
    refused.push(stamped(
        "2026-11-23T11:05:00Z",
        signalled("shared", Some(SIXTEEN)),
    ));
    refused.push(stamped(
        "2026-11-23T11:05:00Z",
        finished(failed(
            settled(Some("shared"), Vec::new()),
            FailureKind::RateLimited,
            FailureOrigin::Worker,
        )),
    ));
    let mut errored = Schema4Run::started(&erring, ERRING_RUN);
    errored.begin_attempt_at("2026-11-23T11:06:00Z", ALPHA, "shared");
    errored.push(stamped("2026-11-23T11:06:02Z", finished(erred)));
    owner_record_of(&machine_dir, &refusing, REFUSING_RUN);
    owner_record_of(&machine_dir, &erring, ERRING_RUN);

    let held = exhausted(&[("shared", Some(SIXTEEN))]);
    let (repository, warnings) = folded(&refusing);
    assert_eq!(warnings, Vec::<String>::new());
    assert_eq!(repository.observations.exhausted, held);
    let mut answers = vec![repository];
    for repo in [&refusing, &erring] {
        let (machine, warnings) = on_the_machine(repo, &machine_dir);
        assert_eq!(warnings, Vec::<String>::new());
        assert_eq!(
            (machine.runs, machine.repositories, machine.unread),
            (2, 2, 0)
        );
        assert_eq!(
            machine.observations.exhausted, held,
            "the worker on `shared` failed at 11:06 with no answer from the provider, and a \
             failed record does not date its usage, so the other run's refusal at 11:05 \
             stands"
        );
        answers.push(machine);
    }
    for gathered in answers {
        let estimates = estimate(&[pool("shared")], &gathered.observations);
        assert_eq!(
            estimates[0].remaining,
            Remaining::Exhausted,
            "{:?}",
            gathered.basis
        );
        assert_eq!(estimates[0].reset_at.as_deref(), Some(SIXTEEN));
    }
}

#[test]
fn unreadable_owner_must_be_counted_in_the_scope_line() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-unread-owner");
    let machine_dir = tree.path().join("machine");
    owner_record(&machine_dir, TORN_RUN, b"{");

    let (gathered, warnings) = on_the_machine(&tree.path().join("repo"), &machine_dir);
    assert_eq!(
        (gathered.runs, gathered.repositories, gathered.unread),
        (0, 0, 1),
        "{warnings:?}"
    );
    let [warning] = warnings.as_slice() else {
        panic!("one warning names the record and the error: {warnings:?}");
    };
    assert!(
        warning.contains(TORN_RUN) && warning.contains("is not an owner record"),
        "{warning}"
    );
    assert_eq!(
        gathered.describe(),
        "the 1 run found on this machine could not be read, so no rate-limit signal and no \
         self-metered draw is shown; a warning names it"
    );
}

#[test]
fn a_private_half_with_no_owner_record_is_not_counted() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-no-owner");
    let machine_dir = tree.path().join("machine");
    crate::workspace_manager::fixture::create_dir(&machine_dir.join("runs").join(LEGACY_RUN));

    let (gathered, warnings) = on_the_machine(&tree.path().join("repo"), &machine_dir);
    assert_eq!(warnings, Vec::<String>::new());
    assert_eq!((gathered.runs, gathered.unread), (0, 0));
    assert!(
        gathered
            .describe()
            .starts_with("no run on this machine yet"),
        "{}",
        gathered.describe()
    );
}

#[test]
fn an_owner_record_that_leads_nowhere_is_not_counted_for_a_run_read_from_its_repository() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-listed-owner");
    let machine_dir = tree.path().join("machine");
    let repo = tree.path().join("repo");
    let _run = schema_4_run_signalling(&repo, SCHEMA_4_RUN, "claude-max", FIVE_THIRTY);
    owner_record(&machine_dir, SCHEMA_4_RUN, b"{");

    let (gathered, warnings) = on_the_machine(&repo, &machine_dir);
    assert_eq!(warnings, Vec::<String>::new());
    assert_eq!((gathered.runs, gathered.unread), (1, 0));
    assert_eq!(
        gathered.observations.exhausted,
        exhausted(&[("claude-max", Some(FIVE_THIRTY))])
    );

    let (elsewhere, warnings) = on_the_machine(&tree.path().join("elsewhere"), &machine_dir);
    assert_eq!(
        (elsewhere.runs, elsewhere.unread),
        (0, 1),
        "from another repository the same record is the only way to the run: {warnings:?}"
    );
}

fn copy_run(from: &std::path::Path, to: &std::path::Path, run_id: &str) {
    let public = crate::rundir::public_dir(from, run_id);
    for entry in std::fs::read_dir(&public).expect("list the run's artifacts") {
        let entry = entry.expect("one of the run's artifacts");
        if entry.path().is_file() {
            let bytes = std::fs::read(entry.path()).expect("read the artifact");
            crate::workspace_manager::fixture::write_file(
                &crate::rundir::public_dir(to, run_id).join(entry.file_name()),
                &bytes,
            );
        }
    }
}

fn canonical_log(repo: &std::path::Path, run_id: &str) -> std::path::PathBuf {
    let log = crate::rundir::public_dir(repo, run_id).join(crate::rundir::EVENT_LOG);
    std::fs::canonicalize(log).expect("the run's log")
}

#[test]
fn a_copied_run_is_not_counted_as_a_second_machine_draw() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-copied-run");
    let original = tree.path().join("original");
    let copied = tree.path().join("copied");
    let machine = tree.path().join("machine");
    let run = schema_4_run_limited_then_drawing(
        &original,
        SCHEMA_4_RUN,
        ("limited", FIVE_THIRTY),
        ("api", 20.0),
    );
    drop(run);
    copy_run(&original, &copied, SCHEMA_4_RUN);
    owner_record_of(&machine, &original, SCHEMA_4_RUN);
    let pools = machine.join("pools.toml");
    crate::workspace_manager::fixture::write_file(
        &pools,
        b"[pools.api]\nkind = \"api-key\"\nagent = \"claude-code\"\nmonthly_allowance = 100\n\
          safety_margin = 0.0\nreserve = 0.0\n",
    );
    let draw = |repo: &std::path::Path| {
        let report = report(
            &CapacityOptions {
                pools_path: Some(pools.clone()),
                repo_root: repo.to_path_buf(),
                now_unix: Some(FIXTURE_NOW),
                ..CapacityOptions::default()
            },
            &NoAdapters,
        )
        .expect("report loads");
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        let estimate = report
            .estimates
            .iter()
            .find(|estimate| estimate.pool == "api")
            .expect("api pool");
        estimate.self_spend.clone().expect("the pool drew")
    };
    let from_original = draw(&original);
    assert_eq!(from_original.usd, Some(20.0));
    assert_eq!(from_original.attempts, 1);
    assert_eq!(
        draw(&copied),
        from_original,
        "copying an existing run's artifacts must not double the machine's consumption"
    );
}

#[test]
fn copies_of_a_run_that_differ_fold_the_one_its_owner_record_names_and_warn() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-copies-differ");
    let original = tree.path().join("original");
    let copied = tree.path().join("copied");
    let machine_dir = tree.path().join("machine");
    drop(schema_4_run_signalling(
        &original,
        SCHEMA_4_RUN,
        "limited",
        FIVE_THIRTY,
    ));
    drop(schema_4_run_limited_then_drawing(
        &copied,
        SCHEMA_4_RUN,
        ("limited", FIVE_THIRTY),
        ("api", 20.0),
    ));
    owner_record_of(&machine_dir, &original, SCHEMA_4_RUN);

    let (from_original, warnings) = on_the_machine(&original, &machine_dir);
    assert_eq!(warnings, Vec::<String>::new());
    let (from_copy, warnings) = on_the_machine(&copied, &machine_dir);
    assert_eq!(
        from_copy, from_original,
        "one machine, one answer, from either copy"
    );
    assert_eq!(
        (from_copy.runs, from_copy.repositories, from_copy.unread),
        (1, 1, 0)
    );
    assert_eq!(
        from_copy.observations.exhausted,
        exhausted(&[("limited", Some(FIVE_THIRTY))])
    );
    assert!(
        !from_copy.observations.self_spend.contains_key("api"),
        "the draw on `api` is in the log the owner record does not name, so it is not folded, \
         although that log holds more events"
    );
    assert_eq!(
        warnings,
        vec![format!(
            "run {SCHEMA_4_RUN} is folded once, from {}, the log the run's owner record \
             names; {} logs it too, with other events, and nothing from that log is shown",
            canonical_log(&original, SCHEMA_4_RUN).display(),
            canonical_log(&copied, SCHEMA_4_RUN).display()
        )]
    );
    assert_eq!(
        from_copy.describe(),
        "signals and self-metered draw are folded from 1 run across 1 repository on this \
         machine; the draw counts this calendar month (UTC)"
    );
}

#[test]
fn a_copy_that_cannot_be_read_beside_one_that_is_folded_is_named_and_not_counted() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-copies-unread");
    let original = tree.path().join("original");
    let copied = tree.path().join("copied");
    let machine_dir = tree.path().join("machine");
    drop(schema_4_run_signalling(
        &original,
        SCHEMA_4_RUN,
        "limited",
        FIVE_THIRTY,
    ));
    schema_4_run_signalling(&copied, SCHEMA_4_RUN, "limited", FIVE_THIRTY)
        .rewritten_with(NOT_AN_EVENT);
    owner_record_of(&machine_dir, &original, SCHEMA_4_RUN);

    let (gathered, warnings) = on_the_machine(&copied, &machine_dir);
    assert_eq!(
        (gathered.runs, gathered.repositories, gathered.unread),
        (1, 1, 0),
        "{warnings:?}"
    );
    assert_eq!(
        gathered.observations.exhausted,
        exhausted(&[("limited", Some(FIVE_THIRTY))])
    );
    let [warning] = warnings.as_slice() else {
        panic!("one warning names the run and both logs: {warnings:?}");
    };
    let named = format!(
        "run {SCHEMA_4_RUN} is folded once, from {}; it is also listed at {}, which could \
         not be read (",
        canonical_log(&original, SCHEMA_4_RUN).display(),
        canonical_log(&copied, SCHEMA_4_RUN).display()
    );
    assert!(
        warning.starts_with(&named) && warning.contains("line 6"),
        "{warning}"
    );
    assert_eq!(
        gathered.describe(),
        "signals and self-metered draw are folded from 1 run across 1 repository on this \
         machine; the draw counts this calendar month (UTC)"
    );
}
