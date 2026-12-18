#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

/// The stub's edit is a real append under the shell `shell_spec` picks on this
/// platform, run by the production `HostRunner`: each run adds one line, so a
/// task whose base already holds an earlier task's output still leaves a diff
/// of its own. A second task's empty diff on the Windows guest (CI run
/// 41529099549) is what an edit that left the file as it was looks like. Only
/// a Windows host runs the edit under `cmd`, so only there does this
/// discriminate between the spellings.
pub(super) fn run_the_topology_stubs_edit_appends_one_line_per_run_under_the_native_shell() {
    let tree = temp_engine_scratch("topology-stub-edit");
    let workspace = tree.path().to_path_buf();
    let runner = crate::runner::host::HostRunner::new();
    for runs in 1..=2 {
        let request = crate::runner::gate_request(
            shell_spec(TOPOLOGY_STUB_EDIT),
            workspace.clone(),
            Duration::from_secs(60),
            crate::runner::InvocationId::attempt(
                crate::topology::registry::TaskKey(0),
                crate::topology::events::GenerationId(0),
                crate::topology::events::AttemptNumber(1),
                crate::runner::invocation::AttemptRole::Gate(0),
                0,
            ),
        );
        let output = crate::runner::Runner::run_blocking(&runner, &request)
            .expect("the native shell runs the stub's edit");
        assert_eq!(output.code, Some(0), "run {runs}: {output:?}");
        let text = fs::read_to_string(workspace.join("agent-output.txt")).expect("the edit's file");
        assert_eq!(
            text.lines().collect::<Vec<_>>(),
            vec!["edited by the topology stub"; runs],
            "run {runs} appends exactly one line: {text:?}"
        );
    }
}

/// The stub reads a worker's end as a real adapter does: only a clean exit
/// completes, a timeout is a timeout, and any other end is an agent error, so
/// a failed edit is reported with its own exit and stderr, not as an empty
/// diff. This holds and discriminates on every platform.
pub(super) fn run_the_topology_stub_completes_only_a_worker_that_exited_cleanly() {
    let stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 0);
    let status = |code: Option<i32>, timed_out: bool| {
        stub.parse(&ProcessOutput {
            code,
            stdout: String::new(),
            stderr: "the edit did not run".to_owned(),
            duration: Duration::from_millis(1),
            timed_out,
            output_limited: false,
        })
        .expect("the stub reads every end")
        .status
    };
    assert_eq!(status(Some(0), false), OutcomeStatus::Completed);
    assert_eq!(status(Some(1), false), OutcomeStatus::AgentError);
    assert_eq!(status(None, false), OutcomeStatus::AgentError);
    assert_eq!(status(None, true), OutcomeStatus::Timeout);
}

pub(super) fn run_a_schema_4_run_is_created_driven_and_merged_through_the_public_entry_point() {
    let (_tree, repo) = temp_engine_repo("topology-fresh");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let report = run_with(&topology_options(&repo), &source).expect("the schema-4 run completes");

    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    assert!(
        committed(&report, "t1") && committed(&report, "t2"),
        "{report:#?}"
    );
    let first = first_line_of_the_log(&repo, &report.run_id);
    assert_eq!(first["event"], "run_started");
    assert_eq!(first["data"]["schema"], 4, "`upstroke run` wrote schema 4");
    assert_eq!(first["data"]["runner"]["kind"], "host");
    assert_eq!(report.branch, format!("upstroke/run-{}", report.run_id));
    assert_merged_on_the_integration_branch(&repo, &report);

    until_released(&repo, &report.run_id);
    let mut resume = resume_options(&repo, &report.run_id);
    resume.private_root = None;
    let refused =
        resume_with(&resume, &source).expect_err("a finished run has nothing to continue");
    assert!(
        refused.to_string().contains("already finished"),
        "the topology recovery order refused continuation: {refused}"
    );
}

pub(super) fn run_a_schema_4_run_on_an_unshareable_source_is_driven_by_the_step_loop() {
    let (_tree, repo) = temp_engine_repo("topology-step");
    let stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 0);
    let report = run_with(&topology_options(&repo), &BorrowedTopologyStub(&stub))
        .expect("the schema-4 run completes at width 1");

    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    assert!(
        committed(&report, "t1") && committed(&report, "t2"),
        "{report:#?}"
    );
    assert_eq!(
        first_line_of_the_log(&repo, &report.run_id)["data"]["schema"],
        4
    );
    assert_merged_on_the_integration_branch(&repo, &report);
}

pub(super) fn run_a_schema_4_run_wider_than_one_refuses_an_unshareable_source_before_any_lock() {
    let (_tree, repo) = temp_engine_repo("topology-unshareable");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 depends= -->\nMake it.\n",
        Some("[engine]\nmax_parallel = 2\n"),
    );
    let stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 0);
    let refused = run_with(&topology_options(&repo), &BorrowedTopologyStub(&stub))
        .expect_err("width 2 needs a shareable adapter source");
    assert!(
        refused.to_string().contains("cannot be shared"),
        "{refused}"
    );
    assert!(
        !rundir::runs_root(&repo).exists()
            || fs::read_dir(rundir::runs_root(&repo))
                .expect("the runs root")
                .next()
                .is_none(),
        "the refused run created a run directory"
    );
}

/// P12-W1's rest and P12-W5. Through `engine::run_with`: the owner record was
/// published before the first probe (P3b before P4); its runner is the one
/// `run_started(4)` records, byte for byte; the commit record names the digest of
/// the committed first line; the log begins with `run_started` and ends with
/// `run_finished`; the integration ref holds the last merge; and `report.json` is
/// the projection of the committed log.
pub(super) fn run_a_schema_4_run_publishes_its_records_in_order_and_records_one_runner() {
    let (_tree, repo) = temp_engine_repo("topology-records");
    let witness = OwnerWitness {
        stub: TopologyStub::new(TOPOLOGY_STUB_EDIT, 0),
        private_root: private_root_for(&repo),
        owner_at_probe: Mutex::new(Vec::new()),
    };
    let report = run_with(&topology_options(&repo), &BorrowedOwnerWitness(&witness))
        .expect("the run completes");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    let seen = witness
        .owner_at_probe
        .lock()
        .expect("owner witness")
        .clone();
    assert!(
        !seen.is_empty() && seen.iter().all(|published| *published),
        "every probe, the first included, ran after owner.json was published: {seen:?}"
    );

    let private = private_dir_of(&repo, &report.run_id);
    let owner: serde_json::Value =
        serde_json::from_slice(&fs::read(private.join("owner.json")).expect("owner.json"))
            .expect("owner.json parses");
    let first = first_line_of_the_log(&repo, &report.run_id);
    assert_eq!(
        serde_json::to_vec(&owner["runner"]).expect("the owner's runner"),
        serde_json::to_vec(&first["data"]["runner"]).expect("run_started's runner"),
        "owner.json records the runner run_started(4) records"
    );
    assert_eq!(owner["run_id"], first["data"]["run_id"]);

    let public = rundir::public_dir(&repo, &report.run_id);
    let log = fs::read(public.join("events.jsonl")).expect("the log");
    let first_line = &log[..log
        .iter()
        .position(|byte| *byte == b'\n')
        .expect("a first line")];
    let digest = format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(first_line));
    let committed: serde_json::Value =
        serde_json::from_slice(&fs::read(private.join("committed.json")).expect("committed.json"))
            .expect("committed.json parses");
    let recorded = committed["run_started_sha256"]
        .as_str()
        .expect("committed.json names the first line's digest");
    assert!(
        recorded == digest || recorded == format!("sha256:{digest}"),
        "committed.json names {recorded}, and the first line digests {digest}"
    );

    let kinds = event_kinds(&repo, &report.run_id);
    assert_eq!(kinds.first().map(String::as_str), Some("run_started"));
    assert_eq!(kinds.last().map(String::as_str), Some("run_finished"));
    let last_merge = fs::read_to_string(public.join("events.jsonl"))
        .expect("the log")
        .lines()
        .filter_map(|line| {
            let event: serde_json::Value = serde_json::from_str(line).expect("an event");
            (event["event"] == "task_merged").then(|| {
                event["data"]["merged_sha"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned()
            })
        })
        .next_back()
        .expect("a task merged");
    assert_eq!(
        git_in(
            &repo,
            &[
                "rev-parse",
                &format!("refs/heads/upstroke/run-{}", report.run_id)
            ]
        )
        .trim(),
        last_merge,
        "the integration ref holds the last merge the log records"
    );
    let projected = crate::engine::topology::observe::observe(&repo, &report.run_id)
        .expect("observes")
        .expect("a schema-4 log")
        .report()
        .expect("projects");
    assert!(
        projected.is_fresh_against(&fs::read(public.join("report.json")).expect("report.json")),
        "report.json is the projection of the committed log"
    );
}

/// P12-W14 (D4). At width 1 the production composition through the step loop
/// (an adapter source that cannot be shared) and through `run_concurrently` (one
/// that can) give the same canonical projection of the same plan.
pub(super) fn run_at_width_one_the_step_loop_and_the_concurrent_driver_project_alike() {
    let projection = |repo: &Path, run_id: &str| {
        let report = crate::engine::topology::observe::observe(repo, run_id)
            .expect("observes")
            .expect("a schema-4 log")
            .report()
            .expect("projects");
        let tasks: Vec<(String, String, u32, u32, u32, usize)> = report
            .tasks
            .iter()
            .map(|task| {
                (
                    task.display_id.clone(),
                    task.state.clone(),
                    task.rung,
                    task.attempts_on_rung,
                    task.defers,
                    task.generations.len(),
                )
            })
            .collect();
        let ledger: Vec<(String, String)> = report
            .integration_ledger
            .iter()
            .map(|row| (row.basis.clone(), row.terminal.clone()))
            .collect();
        let mut kinds = event_kinds(repo, run_id);
        kinds.sort();
        (report.outcome, tasks, ledger, kinds)
    };

    let (_step_tree, step_repo) = temp_engine_repo("topology-width-one-step");
    let stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 0);
    let stepped = run_with(&topology_options(&step_repo), &BorrowedTopologyStub(&stub))
        .expect("the step loop completes");

    let (_shared_tree, shared_repo) = temp_engine_repo("topology-width-one-shared");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let concurrent = run_with(&topology_options(&shared_repo), &source)
        .expect("the concurrent driver completes");

    assert_eq!(stepped.outcome(), RunOutcome::Complete, "{stepped:#?}");
    assert_eq!(
        projection(&step_repo, &stepped.run_id),
        projection(&shared_repo, &concurrent.run_id),
        "the two drivers' canonical projections differ"
    );
}
