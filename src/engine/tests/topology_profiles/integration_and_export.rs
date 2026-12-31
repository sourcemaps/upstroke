#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_a_fresh_run_on_an_unborn_branch_is_refused_before_it_creates_anything_and_a_born_one_runs()
 {
    let tree = temp_engine_scratch("topology-unborn");
    let repo = tree.path().join("repo");
    fs_create_dir(&repo).expect("the repository, a child of the guarded tree");
    git_in(&repo, &["init", "-q", "-b", "main"]);
    git_in(&repo, &["config", "user.email", "test@upstroke.local"]);
    git_in(&repo, &["config", "user.name", "upstroke tests"]);
    git_in(&repo, &["config", "maintenance.auto", "false"]);
    assert!(
        !repo
            .join(".git")
            .join("refs")
            .join("heads")
            .join("main")
            .exists()
            && !repo.join(".git").join("packed-refs").exists(),
        "the premise: the branch is unborn"
    );
    let plan = "## Implement the widget\n<!-- upstroke: id=t1 depends= -->\nMake it.\n";
    let outside = tree.path().join("plan.md");
    fs_write(&outside, plan).expect("the plan, outside the worktree, which stays clean");
    let mut opts = topology_options(&repo);
    opts.plan_path = outside;
    let home = private_root_for(&repo);

    let foreign_id = crate::ulid::ulid();
    let foreign = crate::workspace_manager::WorkspaceManager::derive(
        &repo,
        &home,
        &foreign_id,
        &crate::ulid::ulid(),
    )
    .expect("another run's manager");
    foreign
        .create_execution_root(&mut crate::workspace_manager::NoHooks)
        .expect("another run's root, in the same namespace");
    fs_write(
        foreign.execution_root().join("theirs.txt"),
        b"another run's bytes",
    )
    .expect("another run's content");
    let foreign_before = private_snapshot(foreign.execution_root());

    let stub = ObservedStub::new(0);
    let refused = run_with(&opts, &BorrowedObserved(&stub))
        .expect_err("an unborn branch has no base commit to record");
    let said = refused.to_string();
    assert!(
        said.contains("rev-parse") && said.contains("HEAD"),
        "the refusal is the base commit's: {said}"
    );
    assert_eq!(
        execution_roots_under(&home),
        vec![foreign_id.clone()],
        "the refused run left an execution root behind: {said}"
    );
    assert!(
        rundir::run_dir_names(&repo).is_empty(),
        "no run directory was published"
    );
    assert!(!home.join("runs").exists(), "no private half was made");
    assert!(stub.built().is_empty(), "nothing was built");
    assert_eq!(
        private_snapshot(foreign.execution_root()),
        foreign_before,
        "another run's root changed"
    );
    drop(WorktreeLock::acquire(&repo).expect("the lease is free after the refusal"));

    fs_write(repo.join("README.md"), "seed\n").expect("seed");
    fs_write(repo.join("plan.md"), plan).expect("the plan, now in the repository");
    git_in(&repo, &["add", "-A"]);
    git_in(&repo, &["commit", "-q", "-m", "seed"]);
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let report =
        run_with(&topology_options(&repo), &source).expect("a fresh run on the born branch");
    until_released(&repo, &report.run_id);
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    assert_eq!(
        recorded_execution_root(&repo, &report.run_id)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
        Some(report.run_id.clone()),
        "the run created and recorded its own root"
    );
    assert_eq!(
        private_snapshot(foreign.execution_root()),
        foreign_before,
        "another run's root changed"
    );
}

/// Where `no_committer_identity_helper` records that it ran.
#[cfg(unix)]
const NO_IDENTITY_MARKER: &str = "UPSTROKE_FINDINGS2_NO_IDENTITY_MARKER";

/// FINDINGS2_3, the committer-identity parity check (root's checkpoint-3
/// disposition). At `b9d15bdb` the legacy engine asked the operator for no
/// identity: every commit it put on a run's branch was `commit-tree` with
/// `upstroke`'s (`Workspace::commit_tree_with_upstroke_identity`). The schema-4
/// integration's proposal cherry-pick took the committer from the operator's
/// configuration, so a repository without one stopped there (the CLI
/// scenario's case C at `ad513bdf`). That was an activation regression, and the
/// cherry-pick now carries the engine's committer identity.
///
/// The child runs with every ambient Git control taken away. In it, the
/// repository's own identity is removed and `user.useConfigOnly` is set, so Git
/// can find no committer identity at all, which is checked first. Two
/// independent tasks at width 2 make the second merge a stale candidate's
/// cherry-pick, which is checked too.
#[cfg(unix)]
pub(super) fn run_a_schema_4_run_integrates_where_git_has_no_committer_identity() {
    let tree = temp_engine_scratch("no-committer-identity");
    let marker = tree.path().join("ran");
    let status = crate::workspace_manager::fixture::run_challenged_replacement_witness_child(
        "engine::tests::topology_profiles::no_committer_identity_helper",
        &[(NO_IDENTITY_MARKER, marker.clone().into_os_string())],
    );
    assert!(
        status.success(),
        "a schema-4 run in a repository and environment without a committer identity, \
         ended {status:?}"
    );
    assert!(
        marker.exists(),
        "the child never reached the helper, so it measured nothing"
    );
}

#[cfg(unix)]
pub(super) fn run_no_committer_identity_helper() {
    if crate::util::test_ambient::env_var_os(crate::workspace_manager::fixture::REPLACEMENT_WITNESS)
        .is_none()
    {
        return;
    }
    let marker = PathBuf::from(
        crate::util::test_ambient::env_var_os(NO_IDENTITY_MARKER).expect("the marker"),
    );
    fs_write(&marker, b"ran\n").expect("the marker");
    let (_tree, repo) = temp_engine_repo("no-identity");
    seed(
        &repo,
        TWO_INDEPENDENT_TASKS,
        Some("[engine]\nmax_parallel = 2\n\n[routing]\nreview = { enabled = false }\n"),
    );
    git_in(&repo, &["config", "--unset", "user.name"]);
    git_in(&repo, &["config", "--unset", "user.email"]);
    git_in(&repo, &["config", "user.useConfigOnly", "true"]);
    let ident = TestCommand::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["var", "GIT_COMMITTER_IDENT"])
        .output()
        .expect("run git var");
    assert!(
        !ident.status.success(),
        "the premise: Git finds no committer identity in this repository and environment"
    );

    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        "printf 'edited by the topology stub\\n' > \"out.$$.txt\"",
        0,
    )));
    let report = run_with(&topology_options(&repo), &source)
        .expect("the run integrates without an operator identity");
    until_released(&repo, &report.run_id);
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    assert!(
        committed(&report, "t1") && committed(&report, "t2"),
        "{report:#?}"
    );
    let projected = crate::engine::topology::observe::observe(&repo, &report.run_id)
        .expect("observes")
        .expect("a schema-4 log")
        .report()
        .expect("projects");
    let picked = projected
        .integration_ledger
        .iter()
        .find(|row| row.basis == "stale_clean")
        .and_then(|row| row.proposed_sha.clone())
        .unwrap_or_else(|| {
            panic!(
                "the premise: one merge was a stale candidate's cherry-pick: {:#?}",
                projected.integration_ledger
            )
        });
    assert_eq!(
        git_in(&repo, &["log", "-1", "--format=%cn <%ce>", &picked]).trim(),
        "upstroke <upstroke@upstroke.local>",
        "the cherry-picked proposal carries the engine's committer identity"
    );
}

/// Three tasks in flight from one base. The two in slots `k0` and `k1` both
/// create `shared.txt` with different contents, and the one in `k2` writes a file
/// of its own: whichever merges first, a later candidate is stale and clean (a
/// merge verification) and another conflicts (a merge rejection, which spawns a
/// merge-repair task).
#[cfg(unix)]
const THREE_INDEPENDENT_TASKS: &str = "## Implement the widget\n\
                                       <!-- upstroke: id=t1 depends= paths=widget/** -->\n\
                                       Make it.\n\n## Implement the gadget\n\
                                       <!-- upstroke: id=t2 depends= paths=gadget/** -->\n\
                                       Make that.\n\n## Implement the gizmo\n\
                                       <!-- upstroke: id=t3 depends= paths=gizmo/** -->\n\
                                       Make the third.\n";

#[cfg(unix)]
const CONFLICTING_WORKER: &str = "case \"$(basename \"$PWD\")\" in k2-*) f=own.txt ;; *) f=shared.txt ;; \
                                  esac; sleep 1; printf 'written by %s\\n' \"$$\" > \"$f\"";

/// P12-W18. `export-decisions` over a schema-4 run with a merge-repair task:
/// one row per attempt, in today's columns, the repair task's attempts joined to
/// the frozen registry by its display id, and no verification or merge event as
/// a row. Each row is settled as the log settles its attempt: one that
/// succeeded, by `candidate_prepared`, is `passed`, with its finish and cost.
#[cfg(unix)]
pub(super) fn run_a_schema_4_export_keeps_todays_rows_and_joins_a_repair_task_to_the_registry() {
    let (_tree, repo) = temp_engine_repo("topology-export");
    seed(
        &repo,
        THREE_INDEPENDENT_TASKS,
        Some("[engine]\nmax_parallel = 3\nmax_merge_repairs = 2\n"),
    );
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        CONFLICTING_WORKER,
        0,
    )));
    let report = run_with(&topology_options(&repo), &source).expect("the run ends");
    until_released(&repo, &report.run_id);
    let log = fs::read_to_string(rundir::public_dir(&repo, &report.run_id).join("events.jsonl"))
        .expect("the log");
    let kinds: Vec<String> = log
        .lines()
        .map(|line| {
            serde_json::from_str::<serde_json::Value>(line).expect("an event")["event"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        })
        .collect();
    assert!(
        kinds.iter().any(|kind| kind == "merge_rejected"),
        "the fixture's premise: a candidate's merge was rejected ({kinds:?})"
    );
    assert!(
        kinds
            .iter()
            .any(|kind| kind == "merge_verification_started"),
        "and verifications ran ({kinds:?})"
    );
    let starts = kinds
        .iter()
        .filter(|kind| *kind == "attempt_started")
        .count();

    let loaded = crate::export::load(&repo, &report.run_id).expect("the schema-4 export loads");
    assert_eq!(
        loaded.rows.len(),
        starts,
        "one row per attempt, and nothing else becomes a row"
    );
    let mut jsonl = Vec::new();
    crate::export::write(&loaded.rows, crate::export::Format::Jsonl, &mut jsonl).expect("jsonl");
    let rows: Vec<serde_json::Value> = String::from_utf8(jsonl)
        .expect("utf8")
        .lines()
        .map(|line| serde_json::from_str(line).expect("a row"))
        .collect();
    let task_ids: Vec<&str> = rows
        .iter()
        .map(|row| row["task_id"].as_str().unwrap_or_default())
        .collect();
    assert!(
        task_ids
            .iter()
            .any(|id| *id != "t1" && *id != "t2" && *id != "t3"),
        "a repair task's attempts are rows, joined by its display id: {task_ids:?}"
    );
    let passed = kinds
        .iter()
        .filter(|kind| *kind == "candidate_prepared")
        .count();
    let settled_as = |outcome: &str| {
        rows.iter()
            .filter(|row| row["outcome"] == outcome)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        settled_as("passed").len(),
        passed,
        "every attempt the log settles by `candidate_prepared` is exported as passed: {rows:#?}"
    );
    assert!(
        settled_as("interrupted").is_empty(),
        "the log interrupts no attempt, and a finished run leaves none dangling: {rows:#?}"
    );
    for row in settled_as("passed") {
        assert!(
            row["attempt_finished_at"].is_string() && row["cost_usd"].is_number(),
            "a passed row carries its settlement's finish and cost: {row}"
        );
    }
    let keys: Vec<String> = rows[0]
        .as_object()
        .expect("a row is an object")
        .keys()
        .cloned()
        .collect();
    for row in &rows {
        let these: Vec<String> = row
            .as_object()
            .expect("a row is an object")
            .keys()
            .cloned()
            .collect();
        assert_eq!(these, keys, "every row has today's columns");
    }
    let mut csv = Vec::new();
    crate::export::write(&loaded.rows, crate::export::Format::Csv, &mut csv).expect("csv");
    let csv = String::from_utf8(csv).expect("utf8");
    assert!(
        csv.starts_with("schema_version,run_id,upstroke_version,run_started_at,"),
        "{csv}"
    );
    assert_eq!(
        csv.lines().count(),
        starts + 1,
        "a header and one line per attempt"
    );
}

/// J3, `PR12-REPORT-OMITS-INTEGRATION-REVIEW-SPEND` (both reviews). Three tasks in flight from
/// one base: a later candidate is stale and clean, so its integration verification runs a
/// review the run's spend ledger charges. At the reviewed head the CLI report collected
/// attempt records only and its total missed that charge ($0.10 against $0.11 recorded; the
/// second witness, $0.0400 against $0.0500). The report now carries those passes on the
/// candidate's task, once, and its total, and the tasks' own totals, are the ledger's, with no
/// mismatch warning.
#[cfg(unix)]
pub(super) fn run_a_schema_4_report_counts_every_integration_review_once() {
    let (_tree, repo) = temp_engine_repo("topology-integration-spend");
    seed(
        &repo,
        THREE_INDEPENDENT_TASKS,
        Some("[engine]\nmax_parallel = 3\nmax_merge_repairs = 2\n"),
    );
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        CONFLICTING_WORKER,
        0,
    )));
    let report = run_with(&topology_options(&repo), &source).expect("the run ends");
    until_released(&repo, &report.run_id);
    let log = fs::read(rundir::public_dir(&repo, &report.run_id).join("events.jsonl"))
        .expect("the run's log");
    let events = crate::topology::fold::TopologyFold::parse_log(&log).expect("the log parses");
    let ledger = crate::engine::topology::select::Spend::replay(&events).run_total();
    let integration = crate::engine::topology::select::IntegrationReviews::replay(&events);
    let integration_cost: f64 = integration.all().filter_map(|review| review.cost_usd).sum();
    assert!(
        integration_cost > 0.0,
        "the premise: an integration verification charged a review"
    );
    assert!(
        (report.total_cost_usd - ledger).abs() < 1e-9,
        "the report's total {} is the ledger's {ledger}",
        report.total_cost_usd
    );
    let tasks: f64 = report
        .tasks
        .iter()
        .filter_map(TaskReport::total_cost_usd)
        .sum();
    assert!(
        (tasks - ledger).abs() < 1e-9,
        "the tasks' own totals {tasks} add up to the ledger's {ledger}"
    );
    assert!(
        !report
            .warnings
            .iter()
            .any(|warning| warning.contains("differs from")),
        "no cost mismatch is reported: {:?}",
        report.warnings
    );
}
