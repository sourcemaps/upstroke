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
#[test]
fn the_topology_stubs_edit_appends_one_line_per_run_under_the_native_shell() {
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
#[test]
fn the_topology_stub_completes_only_a_worker_that_exited_cleanly() {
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

#[test]
fn a_schema_4_run_is_created_driven_and_merged_through_the_public_entry_point() {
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

#[test]
fn a_schema_4_run_on_an_unshareable_source_is_driven_by_the_step_loop() {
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

#[test]
fn a_schema_4_run_wider_than_one_refuses_an_unshareable_source_before_any_lock() {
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

/// A worker that notes, for about five seconds, whether another stub worker is
/// running beside it, then writes a file of its own and leaves. `overlap.*` in
/// `markers` is the evidence two workers ran at once. Each attempt writes a
/// different file, so two candidates never conflict at the merge.
///
/// Five seconds, not one: in V139's full suite, beside a guest VM, two
/// dispatches at `max_parallel = 2` started more than a second apart, and the
/// premise that two workers ran at once failed, while the test alone passed
/// (V140). A longer look makes the premise robust to load, and it gives the
/// bounded arms (`max_per_agent = 1`, a one-slot pool) longer in which a
/// forbidden overlap would be seen, so their zero-overlap assertions are only
/// stronger for it.
#[cfg(unix)]
fn overlap_observing_worker(markers: &Path) -> String {
    format!(
        "d='{}'; me=$$; : > \"$d/run.$me\"; i=0; while [ $i -lt 50 ]; do \
         n=$(ls \"$d\" | grep -c '^run\\.'); if [ \"$n\" -gt 1 ]; then : > \"$d/overlap.$me\"; fi; \
         i=$((i+1)); sleep 0.1; done; printf 'edited by the topology stub\\n' > \"out.$me.txt\"; \
         rm -f \"$d/run.$me\"",
        markers.display()
    )
}

#[cfg(unix)]
fn overlaps_in(markers: &Path) -> usize {
    fs::read_dir(markers)
        .expect("the marker directory")
        .filter(|entry| {
            entry
                .as_ref()
                .is_ok_and(|entry| entry.file_name().to_string_lossy().starts_with("overlap."))
        })
        .count()
}

/// A fresh run at `max_parallel = 2` over two independent tasks, under `[engine]`
/// `extra`: whether two workers overlapped.
#[cfg(unix)]
fn fresh_overlap(tag: &str, extra: &str, pools: Option<&str>) -> usize {
    let (tree, repo) = temp_engine_repo(tag);
    seed(
        &repo,
        TWO_INDEPENDENT_TASKS,
        Some(&format!("[engine]\nmax_parallel = 2\n{extra}")),
    );
    let markers = tree.path().join("markers");
    fs_create_dir(&markers).expect("the marker directory");
    let mut opts = topology_options(&repo);
    if let Some(pools) = pools {
        let path = tree.path().join("pools.toml");
        fs_write(&path, pools).expect("the pools file");
        opts.pools_path = Some(path);
    }
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        &overlap_observing_worker(&markers),
        0,
    )));
    let report = run_with(&opts, &source).expect("the run completes");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{tag}: {report:#?}");
    assert!(
        committed(&report, "t1") && committed(&report, "t2"),
        "{tag}: {report:#?}"
    );
    overlaps_in(&markers)
}

#[cfg(unix)]
#[test]
fn a_schema_4_run_runs_two_workers_at_once_and_the_configured_slot_limits_bound_them() {
    assert!(
        fresh_overlap("topology-overlap", "", None) > 0,
        "two independent tasks at `max_parallel = 2` never ran at once, so the bounds below \
         would prove nothing"
    );
    assert_eq!(
        fresh_overlap("topology-agent-bound", "max_per_agent = 1\n", None),
        0,
        "`max_per_agent = 1` let two invocations of one agent run at once"
    );
    assert_eq!(
        fresh_overlap(
            "topology-pool-bound",
            "max_per_pool = 1\n",
            Some("[pools.claude-max]\nkind = \"subscription-window\"\nagent = \"claude-code\"\n"),
        ),
        0,
        "`max_per_pool = 1` let two invocations in one pool run at once"
    );
}

/// A schema-4 run whose two tasks both park on a question, resumed with both
/// answers delivered under today's `[engine]` `extra`: whether the resumed
/// workers overlapped. The answers are written where the run's own answer
/// source polls for them before every selection, so both tasks are ready
/// together when the resumed loop starts.
#[cfg(unix)]
fn resumed_overlap(tag: &str, extra: &str) -> usize {
    let (tree, repo) = temp_engine_repo(tag);
    seed(
        &repo,
        TWO_INDEPENDENT_TASKS,
        Some("[engine]\nmax_parallel = 2\n"),
    );
    let markers = tree.path().join("markers");
    fs_create_dir(&markers).expect("the marker directory");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        &overlap_observing_worker(&markers),
        2,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{tag}: {parked:#?}");
    for entry in fs::read_dir(&markers).expect("the marker directory") {
        fs_remove_file(entry.expect("a marker").path()).expect("a clean marker directory");
    }

    assert_eq!(
        parked.questions.len(),
        2,
        "{tag}: both tasks asked: {parked:#?}"
    );
    let answers = rundir::public_dir(&repo, &parked.run_id).join("answers");
    fs_create_dir_all(&answers).expect("the run's answers directory");
    for asked in &parked.questions {
        write_answer_file(
            &answers,
            &asked.question.id,
            &interaction::AnswerRecord::unattributed(Answer::Answered {
                text: "the first".to_owned(),
            }),
        )
        .expect("the answer is delivered");
    }

    let today = tree.path().join("today.toml");
    fs_write(&today, format!("[engine]\nmax_parallel = 2\n{extra}")).expect("today's config");
    until_released(&repo, &parked.run_id);
    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;
    resume.config_path = Some(today);
    let report = resume_with(&resume, &source).expect("the resume completes the run");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{tag}: {report:#?}");
    assert!(
        committed(&report, "t1") && committed(&report, "t2"),
        "{tag}: {report:#?}"
    );
    overlaps_in(&markers)
}

#[cfg(unix)]
#[test]
fn a_resumed_schema_4_run_acts_on_todays_slot_limits() {
    assert!(
        resumed_overlap("topology-resume-overlap", "") > 0,
        "the resumed workers never ran at once at the recorded `max_parallel = 2`, so the bound \
         below would prove nothing"
    );
    assert_eq!(
        resumed_overlap("topology-resume-agent-bound", "max_per_agent = 1\n"),
        0,
        "the resume dropped today's `max_per_agent = 1`"
    );
}

// ---------------------------------------------------------------------------
// PR12: the remaining public-path witnesses (P12-W1, W2, W3, W5, W14, W16; the
// resume refusals and the recorded-limits warning)
// ---------------------------------------------------------------------------

/// P12-W1's rest and P12-W5. Through `engine::run_with`: the owner record was
/// published before the first probe (P3b before P4); its runner is the one
/// `run_started(4)` records, byte for byte; the commit record names the digest of
/// the committed first line; the log begins with `run_started` and ends with
/// `run_finished`; the integration ref holds the last merge; and `report.json` is
/// the projection of the committed log.
#[test]
fn a_schema_4_run_publishes_its_records_in_order_and_records_one_runner() {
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
#[test]
fn at_width_one_the_step_loop_and_the_concurrent_driver_project_alike() {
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

/// P12-W3, the dispatch matrix on the resume path: schemas 1 to 3 are legacy, 4 is
/// the topology's, 5 refuses as newer before any lock, and a log whose header did
/// not commit is no run at all.
#[test]
fn a_resume_selects_its_reader_by_the_logs_header_and_refuses_before_any_lock() {
    use crate::engine::topology::entry::route_resume;

    let (_tree, repo) = temp_engine_repo("topology-dispatch-matrix");
    let legacy = run_with(&options(&repo), &fake(Effect::EditFile)).expect("a legacy run");
    let legacy_log = rundir::public_dir(&repo, &legacy.run_id).join("events.jsonl");
    let original = fs::read_to_string(&legacy_log).expect("the legacy log");
    assert!(
        original
            .lines()
            .next()
            .is_some_and(|line| line.contains("\"schema\":3")),
        "the legacy writer wrote schema 3"
    );
    for schema in [1, 2, 3] {
        let (first, rest) = original.split_once('\n').expect("a first line");
        let mut header: serde_json::Value = serde_json::from_str(first).expect("the header");
        header["data"]["schema"] = serde_json::json!(schema);
        fs_write(
            &legacy_log,
            format!(
                "{}\n{rest}",
                serde_json::to_string(&header).expect("a header")
            ),
        )
        .expect("a schema-{schema} header");
        assert!(
            route_resume(&resume_options(&repo, &legacy.run_id))
                .expect("a legacy header routes")
                .is_none(),
            "schema {schema} resumes on the legacy lines"
        );
    }
    fs_write(&legacy_log, &original).expect("the legacy log restored");

    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let topology = run_with(&topology_options(&repo), &source).expect("a schema-4 run");
    until_released(&repo, &topology.run_id);
    let mut resume = resume_options(&repo, &topology.run_id);
    resume.private_root = None;
    assert!(
        route_resume(&resume)
            .expect("a schema-4 header routes")
            .is_some(),
        "schema 4 resumes on the topology's lines"
    );

    let log = rundir::public_dir(&repo, &topology.run_id).join("events.jsonl");
    let bytes = fs::read_to_string(&log).expect("the schema-4 log");
    let (first, rest) = bytes.split_once('\n').expect("a first line");
    let mut header: serde_json::Value = serde_json::from_str(first).expect("the header");
    header["data"]["schema"] = serde_json::json!(crate::topology::schema::MAX_READABLE_SCHEMA + 1);
    let newer = format!(
        "{}\n{rest}",
        serde_json::to_string(&header).expect("a header")
    );
    fs_write(&log, &newer).expect("a newer header");
    let held = WorktreeLock::acquire(&repo).expect("the held-lock control");
    let refused = resume_with(&resume, &source).expect_err("a newer schema refuses");
    drop(held);
    assert!(
        refused.to_string().contains("written by a newer upstroke")
            && !refused.to_string().contains("already driving worktree"),
        "with the worktree lock held, the newer-schema refusal came before any lock: {refused}"
    );
    assert_eq!(
        fs::read_to_string(&log).expect("the log"),
        newer,
        "the refused resume wrote nothing"
    );
    drop(WorktreeLock::acquire(&repo).expect("no-leak check: no worktree lock is left held"));
    fs_write(&log, &bytes).expect("the schema-4 log restored");

    let torn_id = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
    let torn = rundir::public_dir(&repo, torn_id);
    fs_create_dir_all(&torn).expect("a run directory");
    fs_write(
        torn.join("events.jsonl"),
        "{\"ts\":\"2026-11-02T00:00:00Z\",\"ev",
    )
    .expect("a header that never committed");
    let held = WorktreeLock::acquire(&repo).expect("the held-lock control");
    let refused = resume_with(&resume_options(&repo, torn_id), &source)
        .expect_err("a log whose header did not commit is no run");
    drop(held);
    assert!(
        refused
            .to_string()
            .contains("never recorded a committed run_started")
            && refused.to_string().contains(torn_id)
            && !refused.to_string().contains("already driving worktree"),
        "with the worktree lock held, the uncommitted-header refusal came before any lock: \
         {refused}"
    );
    assert_eq!(
        fs::read_to_string(torn.join("events.jsonl")).expect("the torn log"),
        "{\"ts\":\"2026-11-02T00:00:00Z\",\"ev",
        "the refused resume changed the torn log"
    );
    drop(WorktreeLock::acquire(&repo).expect("no-leak check: no worktree lock is left held"));
}

/// The resume refusals `prepare_resume` owns, and its recorded-limits warning,
/// through `engine::resume_with` on a parked schema-4 run: a private half that is
/// not a directory refuses and is never created; a frozen plan whose digest no
/// longer matches the record refuses; and today's `max_parallel` that differs
/// from the record warns while the run keeps its own.
#[test]
fn a_schema_4_resume_refuses_a_missing_private_half_or_a_changed_plan_and_warns_on_limits() {
    let (tree, repo) = temp_engine_repo("topology-resume-refusals");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);
    let public = rundir::public_dir(&repo, &parked.run_id);
    let log = public.join("events.jsonl");
    let before = fs::read(&log).expect("the log");
    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;

    let private = private_dir_of(&repo, &parked.run_id);
    let away = private.with_extension("away");
    fs_rename(&private, &away).expect("the private half moved away");
    let refused = resume_with(&resume, &source).expect_err("no private half");
    assert!(
        refused
            .to_string()
            .contains("which is not a directory here"),
        "{refused}"
    );
    assert!(
        !private.exists(),
        "the resume created the missing private half"
    );
    assert_eq!(
        fs::read(&log).expect("the log"),
        before,
        "the refused resume wrote"
    );
    fs_rename(&away, &private).expect("the private half restored");

    let plan = public.join("plan.normalized.json");
    let frozen = fs::read(&plan).expect("the frozen plan");
    let mut altered = frozen.clone();
    altered.extend_from_slice(b" ");
    fs_write(&plan, &altered).expect("an altered frozen plan");
    let refused = resume_with(&resume, &source).expect_err("an altered frozen plan");
    assert!(refused.to_string().contains("digests to"), "{refused}");
    assert_eq!(
        fs::read(&log).expect("the log"),
        before,
        "the refused resume wrote"
    );
    fs_write(&plan, &frozen).expect("the frozen plan restored");

    let today = tree.path().join("today.toml");
    fs_write(&today, "[engine]\nmax_parallel = 3\n").expect("today's config");
    resume.config_path = Some(today);
    let resumed = resume_with(&resume, &source).expect("the resume runs");
    assert!(
        resumed
            .warnings
            .iter()
            .any(|warning| warning
                .contains("`max_parallel = 3` differs from the `max_parallel = 1`")),
        "{:?}",
        resumed.warnings
    );
}

/// PR12-CI-01 (P1) and, the same defect, PR12-RESUME-INCLUDE-BEFORE-RECORD-VERIFICATION
/// (INV-15, O18): through `engine::resume_with`, a parked schema-4 run whose private half is
/// present refuses before any private write when its owner or commit record is missing,
/// malformed or another's, or when its public locator names another conforming root, with the
/// include absent or changed; a provable run's resume still writes the include again.
#[test]
fn a_schema_4_resume_proves_its_owner_and_commit_records_before_it_writes_its_include() {
    let (tree, repo) = temp_engine_repo("topology-resume-include-after-proof");
    let witness = OwnerWitness {
        stub: TopologyStub::new(TOPOLOGY_STUB_EDIT, 1),
        private_root: private_root_for(&repo),
        owner_at_probe: Mutex::new(Vec::new()),
    };
    let source = BorrowedOwnerWitness(&witness);
    let probes = || {
        witness
            .owner_at_probe
            .lock()
            .expect("the probe witness")
            .len()
    };
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);

    let home = private_root_for(&repo);
    let private = private_dir_of(&repo, &parked.run_id);
    let root = fs::canonicalize(&home).expect("the private root resolves");
    assert_eq!(
        private,
        root.join("runs").join(&parked.run_id),
        "the premise: the run's private half is present under the root its locator names"
    );
    let log = rundir::public_dir(&repo, &parked.run_id).join(rundir::EVENT_LOG);
    let committed = fs::read(&log).expect("the parked run's log");
    let owner_path = private.join(rundir::OWNER_RECORD);
    let commit_path = private.join(rundir::COMMIT_RECORD);
    let owner = fs::read(&owner_path).expect("owner.json");
    let commit = fs::read(&commit_path).expect("committed.json");
    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;

    let with_field = |record: &[u8], field: &str, value: &str| {
        let mut parsed: serde_json::Value = serde_json::from_slice(record).expect("a record");
        parsed[field] = serde_json::Value::from(value);
        serde_json::to_vec(&parsed).expect("the damaged record")
    };
    let mut other_runner: serde_json::Value = serde_json::from_slice(&owner).expect("a record");
    other_runner["runner"]["kind"] = serde_json::Value::from("container");
    let other_runner = serde_json::to_vec(&other_runner).expect("the damaged record");
    let damages: Vec<(&str, &Path, Option<Vec<u8>>, &str)> = vec![
        (
            "a missing owner record",
            &owner_path,
            None,
            "private half has no",
        ),
        (
            "an owner record that is not JSON",
            &owner_path,
            Some(b"{\"run_id\":".to_vec()),
            "is not the record this build understands",
        ),
        (
            "another run's owner record",
            &owner_path,
            Some(with_field(&owner, "run_id", "01FOREIGNRUN00000000000000")),
            "records run id",
        ),
        (
            "another repository's owner record",
            &owner_path,
            Some(with_field(&owner, "repo_key", "0000000000000000")),
            "records repo key",
        ),
        (
            "another run directory's owner record",
            &owner_path,
            Some(with_field(
                &owner,
                "public_dir",
                "/elsewhere/.upstroke/runs/01FOREIGN",
            )),
            "records public directory",
        ),
        (
            "another incarnation's owner record",
            &owner_path,
            Some(with_field(
                &owner,
                "incarnation",
                "01FOREIGNINC00000000000000",
            )),
            "records incarnation",
        ),
        (
            "an owner record of another runner",
            &owner_path,
            Some(other_runner),
            "records a different runner",
        ),
        (
            "a missing commit record",
            &commit_path,
            None,
            "private half has no",
        ),
        (
            "a commit record that is not JSON",
            &commit_path,
            Some(b"not json".to_vec()),
            "is not the record this build understands",
        ),
        (
            "a commit record of another first line",
            &commit_path,
            Some(with_field(
                &commit,
                "run_started_sha256",
                "sha256:0000000000000000000000000000000000000000000000000000000000000000",
            )),
            "says the committed first line digests",
        ),
    ];
    for state in [IncludeState::Absent, IncludeState::Changed] {
        for (what, path, damaged, says) in &damages {
            put_include(&home, state);
            match damaged {
                None => fs_remove_file(path).expect("the record, removed"),
                Some(bytes) => fs_write(path, bytes).expect("the record, damaged"),
            }
            let before = private_snapshot(&home);
            let refs = every_ref(&repo);
            let probed = probes();
            let refused = resume_with(&resume, &source)
                .expect_err("a run whose records do not prove it is refused");
            assert!(
                refused.to_string().contains(says),
                "{what}, include {state:?}: {refused}"
            );
            let moved = moved_entries(&before, &private_snapshot(&home));
            assert!(
                moved.is_empty(),
                "{what}, include {state:?}: the refused resume wrote under the private root: \
                 {moved:?}"
            );
            assert!(
                fs::read(&log).expect("the log") == committed,
                "{what}, include {state:?}: the refused resume wrote the log"
            );
            assert_eq!(
                every_ref(&repo),
                refs,
                "{what}, include {state:?}: the refs moved"
            );
            assert_eq!(probes(), probed, "{what}, include {state:?}: a probe ran");
            let original = if *path == owner_path.as_path() {
                &owner
            } else {
                &commit
            };
            fs_write(path, original).expect("the record, restored");
            until_released(&repo, &parked.run_id);
        }
    }

    let foreign = tree.path().join("another-home");
    let foreign_half = foreign.join("runs").join(&parked.run_id);
    let first_end = committed
        .iter()
        .position(|byte| *byte == b'\n')
        .expect("a committed first line");
    let first = std::str::from_utf8(committed.get(..first_end).expect("the first line"))
        .expect("a UTF-8 first line");
    let spelled = |path: &Path| {
        format!(
            "\"private_dir\":{}",
            serde_json::to_string(path.to_str().expect("a UTF-8 path")).expect("a JSON string")
        )
    };
    assert_eq!(
        first.matches(&spelled(&private)).count(),
        1,
        "the premise: the first line spells its locator once"
    );
    let mut retargeted = first
        .replacen(&spelled(&private), &spelled(&foreign_half), 1)
        .into_bytes();
    retargeted.extend_from_slice(committed.get(first_end..).expect("the rest of the log"));
    for (what, copies, says) in [
        (
            "a conforming root holding no records",
            false,
            "private half has no",
        ),
        (
            "a conforming root holding copies of this run's records",
            true,
            "says the committed first line digests",
        ),
    ] {
        for state in [IncludeState::Absent, IncludeState::Changed] {
            fs_create_dir_all(&foreign_half).expect("a conforming private half elsewhere");
            for (name, bytes) in [
                (rundir::OWNER_RECORD, &owner),
                (rundir::COMMIT_RECORD, &commit),
            ] {
                let copy = foreign_half.join(name);
                if copies {
                    fs_write(&copy, bytes).expect("a copied record");
                } else if copy.exists() {
                    fs_remove_file(&copy).expect("no record");
                }
            }
            put_include(&foreign, state);
            fs_write(&log, &retargeted).expect("the locator, retargeted");
            let mine = private_snapshot(&home);
            let theirs = private_snapshot(&foreign);
            let refs = every_ref(&repo);
            let probed = probes();
            let refused = resume_with(&resume, &source)
                .expect_err("a locator naming another root is not proof of it");
            assert!(
                refused.to_string().contains(says),
                "{what}, include {state:?}: {refused}"
            );
            for (root, snapshot) in [(&home, &mine), (&foreign, &theirs)] {
                let moved = moved_entries(snapshot, &private_snapshot(root));
                assert!(
                    moved.is_empty(),
                    "{what}, include {state:?}: the refused resume wrote under {}: {moved:?}",
                    root.display()
                );
            }
            assert!(
                fs::read(&log).expect("the log") == retargeted,
                "{what}, include {state:?}: the refused resume wrote the log"
            );
            assert_eq!(
                every_ref(&repo),
                refs,
                "{what}, include {state:?}: the refs moved"
            );
            assert_eq!(probes(), probed, "{what}, include {state:?}: a probe ran");
            fs_write(&log, &committed).expect("the locator, restored");
            until_released(&repo, &parked.run_id);
        }
    }

    for state in [IncludeState::Absent, IncludeState::Changed] {
        put_include(&home, state);
        let resumed_before = event_kinds(&repo, &parked.run_id)
            .iter()
            .filter(|kind| *kind == "run_resumed")
            .count();
        let probed = probes();
        resume_with(&resume, &source).expect("a run its records prove resumes");
        assert_eq!(
            fs::read(include_for(&repo)).expect("the include the resume wrote again"),
            crate::runner::host::RECORDED_OBJECTS_INCLUDE,
            "include {state:?}"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(home.join("git"))
                .expect("the include's directory")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o700, "include {state:?}: {mode:o}");
        }
        assert!(
            probes() > probed,
            "include {state:?}: the resume reached its probes after writing the include"
        );
        let resumed_after = event_kinds(&repo, &parked.run_id)
            .iter()
            .filter(|kind| *kind == "run_resumed")
            .count();
        assert_eq!(resumed_after, resumed_before + 1, "include {state:?}");
        until_released(&repo, &parked.run_id);
    }
}

/// Whether `program` is a file in one of the directories of this process's `PATH`.
#[cfg(unix)]
fn on_this_path(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|directory| directory.join(program).is_file())
    })
}

/// A `cmd` that exits 0, in a directory of its own, for a process whose `PATH` it leads.
#[cfg(unix)]
fn a_fake_cmd(tree: &ScratchTree) -> PathBuf {
    let directory = tree.path().join("fake-shells");
    fs_create_dir(&directory).expect("the fake shells' directory");
    crate::runner::container::write_program_in_its_own_process(
        &directory.join("cmd"),
        "#!/bin/sh\nexit 0\n",
    );
    directory
}

#[cfg(unix)]
#[test]
#[ignore = "spawned by the recorded-shell guards, in a process whose PATH holds a fake shell"]
fn recorded_shell_helper() {
    let Some(repo) = std::env::var_os("UPSTROKE_RECORDED_SHELL_REPO") else {
        return;
    };
    let repo = PathBuf::from(repo);
    let config = PathBuf::from(
        std::env::var_os("UPSTROKE_RECORDED_SHELL_CONFIG").expect("the helper's config"),
    );
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    match std::env::var("UPSTROKE_RECORDED_SHELL_MODE").as_deref() {
        Ok("create") => {
            let mut opts = topology_options(&repo);
            opts.config_path = Some(config);
            let parked = run_with(&opts, &source).expect("the run is created and parks");
            assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
        }
        Ok("resume") => {
            let run_id = rundir::latest_run(&repo).expect("the parked run");
            let resumed =
                |kinds: Vec<String>| kinds.iter().filter(|kind| *kind == "run_resumed").count();
            let before = resumed(event_kinds(&repo, &run_id));
            let mut resume = resume_options(&repo, &run_id);
            resume.config_path = Some(config);
            resume_with(&resume, &source)
                .expect("the recorded shell runs again, so the run resumes");
            assert_eq!(resumed(event_kinds(&repo, &run_id)), before + 1);
        }
        other => panic!("the recorded-shell helper has no mode {other:?}"),
    }
}

/// PR12-CI-03 (INV-23), today's config moved to a shell this host cannot run: a zero-gate
/// schema-4 run created under `sh` resumes, through `engine::resume_with`, probing `sh`, and
/// warns that today's `[engine] shell = "cmd"` is not the run's.
#[cfg(unix)]
#[test]
fn a_zero_gate_schema_4_resume_probes_its_recorded_shell_when_todays_config_names_an_unavailable_one()
 {
    assert!(!on_this_path("cmd"), "the premise: this host has no `cmd`");
    let (tree, repo) = temp_engine_repo("topology-resume-recorded-shell-kept");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);
    let first = first_line_of_the_log(&repo, &parked.run_id);
    assert_eq!(
        first["data"]["gate_cmds"],
        serde_json::json!([]),
        "the premise: no gates"
    );
    assert_eq!(
        first["data"]["shell"], "sh",
        "the run records the shell it probed"
    );

    let today = tree.path().join("today.toml");
    fs_write(&today, "[engine]\nshell = \"cmd\"\n").expect("today's config");
    let mut resume = resume_options(&repo, &parked.run_id);
    resume.config_path = Some(today);
    let resumed = resume_with(&resume, &source)
        .expect("the resume probes the recorded `sh`, not today's `cmd`");
    assert!(
        resumed.warnings.iter().any(|warning| warning
            .contains("`shell = cmd` differs from the `shell = sh` run")
            && warning.ends_with("pre-flight probes `sh`")),
        "{:?}",
        resumed.warnings
    );
    assert_eq!(
        event_kinds(&repo, &parked.run_id)
            .iter()
            .filter(|kind| *kind == "run_resumed")
            .count(),
        1,
        "the resume passed its pre-flight and recovered"
    );
}

/// PR12-CI-03 (INV-23), the recorded shell gone: a zero-gate schema-4 run created under `cmd`
/// (a fake one on its creator's `PATH`) refuses its resume at the pre-flight, naming `cmd`,
/// although today's `[engine] shell = "sh"` would run, and appends nothing; once `cmd` is back,
/// the same resume continues.
#[cfg(unix)]
#[test]
fn a_zero_gate_schema_4_resume_refuses_its_unavailable_recorded_shell_whatever_todays_config_names()
{
    assert!(!on_this_path("cmd"), "the premise: this host has no `cmd`");
    let (tree, repo) = temp_engine_repo("topology-resume-recorded-shell-gone");
    let shells = a_fake_cmd(&tree);
    fs_write(repo.join("upstroke.toml"), "[engine]\nshell = \"cmd\"\n").expect("the config");
    git_in(&repo, &["add", "upstroke.toml"]);
    git_in(&repo, &["commit", "-q", "-m", "a run under cmd"]);
    let created = with_shells_on_path(&shells, &repo, &repo.join("upstroke.toml"), "create");
    assert!(
        created.status.is_some_and(|status| status.success())
            && created.stdout.contains("1 passed"),
        "the run is created where `cmd` runs: {created}"
    );
    let run_id = rundir::latest_run(&repo).expect("the created run");
    until_released(&repo, &run_id);
    let first = first_line_of_the_log(&repo, &run_id);
    assert_eq!(
        first["data"]["gate_cmds"],
        serde_json::json!([]),
        "the premise: no gates"
    );
    assert_eq!(
        first["data"]["shell"], "cmd",
        "the run records the shell it probed"
    );

    let today = tree.path().join("today.toml");
    fs_write(&today, "[engine]\nshell = \"sh\"\n").expect("today's config");
    let mut resume = resume_options(&repo, &run_id);
    resume.config_path = Some(today.clone());
    let log = rundir::public_dir(&repo, &run_id).join(rundir::EVENT_LOG);
    let before = fs::read(&log).expect("the log");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let refused = resume_with(&resume, &source)
        .expect_err("the recorded `cmd` cannot run here, whatever today's config names");
    assert!(
        refused.to_string().contains("the recorded shell `cmd`"),
        "{refused}"
    );
    assert!(
        fs::read(&log).expect("the log") == before,
        "the refused resume appended a recovery event"
    );
    until_released(&repo, &run_id);

    let continued = with_shells_on_path(&shells, &repo, &today, "resume");
    assert!(
        continued.status.is_some_and(|status| status.success())
            && continued.stdout.contains("1 passed"),
        "the run stayed resumable: {continued}"
    );
}

/// PR12-CI-03, the record's compatibility: `run_started(4).shell` is required, so a schema-4 log
/// whose first line predates it is refused at its committed first line, through
/// `engine::resume_with`, before any lock or private write, and is never resumed under a shell
/// it does not record.
#[test]
fn a_schema_4_log_without_a_recorded_shell_is_refused_and_never_resumed_under_another() {
    let (_tree, repo) = temp_engine_repo("topology-resume-no-recorded-shell");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);
    let log = rundir::public_dir(&repo, &parked.run_id).join(rundir::EVENT_LOG);
    let text = fs::read_to_string(&log).expect("the log");
    let (first, rest) = text.split_once('\n').expect("a committed first line");
    let mut line: serde_json::Value = serde_json::from_str(first).expect("the first line");
    assert!(
        line["data"]
            .as_object_mut()
            .expect("run_started's data")
            .remove("shell")
            .is_some(),
        "the premise: the run recorded its shell"
    );
    let predates = format!(
        "{}\n{rest}",
        serde_json::to_string(&line).expect("the older first line")
    );
    fs_write(&log, &predates).expect("a log written before the field");
    let home = private_root_for(&repo);
    let before = private_snapshot(&home);

    let refused = resume_with(&resume_options(&repo, &parked.run_id), &source)
        .expect_err("a schema-4 run_started without its shell is refused");
    let refused = refused.to_string();
    assert!(
        refused.contains("is not a topology event") && refused.contains("shell"),
        "{refused}"
    );
    assert!(
        fs::read_to_string(&log).expect("the log") == predates,
        "the refused resume wrote the log"
    );
    let moved = moved_entries(&before, &private_snapshot(&home));
    assert!(moved.is_empty(), "the refused resume wrote: {moved:?}");
}

/// P12-W2 and P12-W16 (D6): a schema-4 run whose process dies by SIGKILL,
/// SIGTERM or SIGINT inside an attempt leaves a log that ends mid-attempt; the
/// resume settles that attempt as interrupted, appends `run_resumed`, and
/// continues to the end. No graceful drain is claimed: the signal ends the
/// command.
#[cfg(unix)]
#[test]
fn a_schema_4_run_ended_by_a_signal_mid_attempt_resumes_and_settles_the_attempt() {
    for signal in ["KILL", "TERM", "INT"] {
        let (_tree, repo) = temp_engine_repo(&format!("topology-signal-{signal}"));
        let helper = std::sync::atomic::AtomicU32::new(0);
        signal_mid_attempt(&repo, signal, SignalFault::None, &helper);
    }
}

#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SignalFault {
    None,
    Readiness,
    Signal,
    DeliveryNeverExits,
}

/// The file the signal helper's workers write their pids to, beside the repository.
#[cfg(unix)]
fn signalled_workers(repo: &Path) -> PathBuf {
    repo.with_file_name("worker-pids")
}

/// The pids the signal helper's workers wrote, one a line. Each leads a process group of its
/// own: the process funnel puts every agent it starts in one.
#[cfg(unix)]
fn worker_pids(repo: &Path) -> Vec<u32> {
    fs::read_to_string(signalled_workers(repo))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.trim().parse().ok())
        .collect()
}

#[cfg(unix)]
fn stalled_delivery_pid(repo: &Path) -> PathBuf {
    repo.with_file_name("stalled-delivery.pid")
}

#[cfg(unix)]
fn delivery_program(repo: &Path, fault: SignalFault) -> PathBuf {
    if fault != SignalFault::DeliveryNeverExits {
        return PathBuf::from("kill");
    }
    let stalled = repo.with_file_name("kill-that-never-exits");
    crate::runner::container::write_program_in_its_own_process(
        &stalled,
        &format!(
            "#!/bin/sh\necho $$ > '{0}.tmp' && mv '{0}.tmp' '{0}'\nexec sleep 600\n",
            stalled_delivery_pid(repo).display()
        ),
    );
    stalled
}

#[cfg(unix)]
fn deliver_within_its_bound(program: &Path, signal: &str, pid: &str, repo: &Path) -> bool {
    use crate::workspace_manager::fixture::{COLLECT_BOUND, LinkedChild};
    use std::ffi::OsStr;

    let (delivery, _said) = LinkedChild::spawn_program(
        program.as_os_str(),
        &[OsStr::new("-s"), OsStr::new(signal), OsStr::new(pid)],
        &repo.with_file_name("signal-delivery.stderr"),
    );
    delivery
        .wait_within(COLLECT_BOUND)
        .unwrap_or_else(|| {
            panic!(
                "`{} -s {signal} {pid}` had not exited {COLLECT_BOUND:?} after it was started",
                program.display()
            )
        })
        .success()
}

#[cfg(unix)]
fn signal_mid_attempt(
    repo: &Path,
    signal: &str,
    fault: SignalFault,
    helper: &std::sync::atomic::AtomicU32,
) {
    use crate::workspace_manager::fixture::{COLLECT_BOUND, LinkedChild, await_group_end};
    use std::sync::atomic::Ordering;

    let (child, _lines) = LinkedChild::spawn_with(
        "engine::tests::topology_public::topology_signalled_child",
        &[("UPSTROKE_TOPOLOGY_SIGNAL_REPO", repo.as_os_str())],
        &repo.with_file_name("signalled-child.stderr"),
        |pid| {
            helper.store(pid, Ordering::SeqCst);
            std::thread::Builder::new()
        },
    );
    let mut run_id = None;
    for _ in 0..600 {
        if let Some(id) = rundir::latest_run(repo) {
            let log = rundir::public_dir(repo, &id).join("events.jsonl");
            let started =
                fs::read_to_string(&log).is_ok_and(|text| text.contains("\"attempt_started\""));
            let working = worker_pids(repo)
                .into_iter()
                .any(crate::workspace_manager::fixture::process_exists);
            if started && working {
                run_id = Some(id);
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let run_id = run_id
        .filter(|_| fault != SignalFault::Readiness)
        .expect("the child reached an attempt within a minute");
    let pid = helper.load(Ordering::SeqCst).to_string();
    let delivered = fault != SignalFault::Signal
        && deliver_within_its_bound(&delivery_program(repo, fault), signal, &pid, repo);
    assert!(delivered, "kill -s {signal}");
    let ended = child
        .wait_within(COLLECT_BOUND)
        .unwrap_or_else(|| panic!("the child outlived SIG{signal} by {COLLECT_BOUND:?}"));
    assert!(!ended.success(), "SIG{signal} ended the child: {ended:?}");

    let log = rundir::public_dir(repo, &run_id).join("events.jsonl");
    let killed = fs::read_to_string(&log).expect("the log");
    assert!(
        !killed.contains("\"run_finished\"") && !killed.contains("\"attempt_finished\""),
        "SIG{signal}: the log ends inside the attempt:\n{killed}"
    );
    until_released(repo, &run_id);
    for worker in worker_pids(repo) {
        let group = i32::try_from(worker).expect("a pid");
        await_group_end(group).unwrap_or_else(|outlived| panic!("SIG{signal}: {outlived}"));
    }
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let mut resume = resume_options(repo, &run_id);
    resume.private_root = None;
    let report = resume_with(&resume, &source).expect("the resume continues the run");
    assert_eq!(
        report.outcome(),
        RunOutcome::Complete,
        "SIG{signal}: {report:#?}"
    );
    let resumed = fs::read_to_string(&log).expect("the log");
    assert!(
        resumed.starts_with(&killed),
        "SIG{signal}: the resume rewrote the log it adopted"
    );
    let appended: Vec<String> = resumed[killed.len()..]
        .lines()
        .map(|line| {
            serde_json::from_str::<serde_json::Value>(line).expect("an event")["event"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        })
        .collect();
    let at = |kind: &str| appended.iter().position(|seen| seen == kind);
    let (Some(resumed_at), Some(interrupted_at), Some(finished_at)) = (
        at("run_resumed"),
        at("attempt_interrupted"),
        at("run_finished"),
    ) else {
        panic!("SIG{signal}: the resume appended {appended:?}");
    };
    assert!(
        interrupted_at < resumed_at && resumed_at < finished_at,
        "SIG{signal}: the interrupted attempt settled (recovery's step C), then \
         run_resumed (its step G), then the end: {appended:?}"
    );
    assert!(
        report.total_is_floor(),
        "SIG{signal}: the interrupted attempt's unknown spend makes the total a floor: \
         {report:#?}"
    );
    let interrupted: Vec<&events::AttemptRecord> = report
        .tasks
        .iter()
        .flat_map(|task| task.attempts.iter())
        .filter(|record| {
            record
                .failure
                .as_ref()
                .is_some_and(|failure| failure.kind == FailureKind::Interrupted)
        })
        .collect();
    let [kept] = interrupted.as_slice() else {
        panic!("SIG{signal}: the report keeps the one interrupted attempt: {report:#?}");
    };
    let logged: Vec<serde_json::Value> = resumed
        .lines()
        .map(|line| serde_json::from_str(line).expect("an event"))
        .collect();
    let identity = |event: &serde_json::Value| {
        ["key", "generation", "attempt"].map(|field| event["data"][field].as_u64())
    };
    let settled = logged
        .iter()
        .find(|event| event["event"] == "attempt_interrupted")
        .expect("the interrupted settlement");
    let started = logged
        .iter()
        .find(|event| event["event"] == "attempt_started" && identity(event) == identity(settled))
        .expect("the start of the attempt the resume settled interrupted");
    assert_eq!(
        (kept.cost_usd, kept.model.as_str()),
        (
            None,
            started["data"]["binding"]["model"]
                .as_str()
                .unwrap_or_default()
        ),
        "SIG{signal}: its spend is unknown and its model is the one its start recorded: \
         {kept:#?}"
    );
}

/// J8, PR12 regression review #5: the signal test owns its helper from the spawn, so neither a
/// readiness that fails nor a signal that cannot be delivered leaves the helper, or the worker
/// it started, running. The reviewer's witness was a `kill` that exited 1: the parent failed
/// at its assertion, and seven of the helper's processes outlived it. Each fault is injected
/// into the driver once the helper's worker runs. The driver fails as the test would, and
/// then the helper has been reaped, the worker's group is gone, and nothing holds the run,
/// each within its bound.
#[cfg(unix)]
#[test]
fn the_signal_tests_helper_is_settled_when_its_readiness_or_its_signal_fails() {
    use crate::workspace_manager::fixture::{await_group_end, process_exists};

    for (fault, says) in [
        (
            SignalFault::Readiness,
            "the child reached an attempt within a minute",
        ),
        (SignalFault::Signal, "kill -s TERM"),
    ] {
        let (_tree, repo) = temp_engine_repo(&format!("topology-signal-{fault:?}"));
        let helper = std::sync::atomic::AtomicU32::new(0);
        let payload = std::panic::catch_unwind(|| {
            signal_mid_attempt(&repo, "TERM", fault, &helper);
        })
        .expect_err("the injected fault fails the driver");
        let Some(message) = payload.downcast_ref::<String>() else {
            panic!("{fault:?}: the driver's message is not a String");
        };
        assert!(message.contains(says), "{fault:?}: {message}");

        let child = helper.load(std::sync::atomic::Ordering::SeqCst);
        assert_ne!(child, 0, "{fault:?}: the driver spawned its helper");
        assert!(
            !process_exists(child),
            "{fault:?}: the helper {child} was reaped"
        );
        let workers = worker_pids(&repo);
        assert!(!workers.is_empty(), "{fault:?}: the premise, a worker ran");
        for worker in workers {
            let group = i32::try_from(worker).expect("a pid");
            await_group_end(group).unwrap_or_else(|outlived| panic!("{fault:?}: {outlived}"));
        }
        let run_id = rundir::latest_run(&repo).expect("the helper's run");
        until_released(&repo, &run_id);
    }
}

#[cfg(unix)]
#[test]
fn the_signal_tests_helper_is_settled_when_the_command_delivering_its_signal_never_exits() {
    use crate::workspace_manager::fixture::{await_group_end, process_exists};

    let (_tree, repo) = temp_engine_repo("topology-signal-stalled-delivery");
    let helper = std::sync::atomic::AtomicU32::new(0);
    let payload = std::panic::catch_unwind(|| {
        signal_mid_attempt(&repo, "TERM", SignalFault::DeliveryNeverExits, &helper);
    })
    .expect_err("a delivery that never exits fails the driver");
    let Some(message) = payload.downcast_ref::<String>() else {
        panic!("the driver's message is not a String");
    };
    assert!(message.contains("had not exited"), "{message}");

    let stalled: u32 = fs::read_to_string(stalled_delivery_pid(&repo))
        .expect("the stalled delivery recorded its pid")
        .trim()
        .parse()
        .expect("a pid");
    assert!(
        !process_exists(stalled),
        "the stalled delivery {stalled} was killed and reaped"
    );
    let child = helper.load(std::sync::atomic::Ordering::SeqCst);
    assert_ne!(child, 0, "the driver spawned its helper");
    assert!(!process_exists(child), "the helper {child} was reaped");
    let workers = worker_pids(&repo);
    assert!(!workers.is_empty(), "the premise, a worker ran");
    for worker in workers {
        let group = i32::try_from(worker).expect("a pid");
        await_group_end(group).unwrap_or_else(|outlived| panic!("{outlived}"));
    }
    let run_id = rundir::latest_run(&repo).expect("the helper's run");
    until_released(&repo, &run_id);
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn topology_signalled_child() {
    let Some(repo) = std::env::var_os("UPSTROKE_TOPOLOGY_SIGNAL_REPO").map(PathBuf::from) else {
        return;
    };
    // Each worker writes its pid where the parent finds it, then sleeps as before.
    let workers = signalled_workers(&repo);
    let stub = TopologyStub::new(&format!("echo $$ >> '{}'; sleep 30", workers.display()), 0);
    let _ = run_with(&topology_options(&repo), &BorrowedTopologyStub(&stub));
}

#[cfg(unix)]
const ANNOUNCE_PLAN: &str = "## Lay the first stone\n\
                             <!-- upstroke: id=first depends= paths=first/** -->\n\
                             Lay it.\n\n## Ask about the widget\n\
                             <!-- upstroke: id=asks depends=first paths=asks/** -->\n\
                             Ask which of the two formats the spec means.\n\n\
                             ## Wait for the release\n\
                             <!-- upstroke: id=waits depends=first paths=waits/** -->\n\
                             Wait until the test releases this task.\n";

#[cfg(unix)]
fn announcing_worker(gate: &Path) -> String {
    let gate = gate.display();
    format!(
        "case \"$(basename \"$PWD\")\" in \
         k1-*) d=asks; echo {TOPOLOGY_STUB_ASKS} ;; \
         k2-*) d=waits; : > '{gate}/waits-started'; i=0; \
         while [ ! -e '{gate}/release' ] && [ \"$i\" -lt 4800 ]; do sleep 0.05; i=$((i+1)); done; \
         [ -e '{gate}/release' ] || exit 7 ;; \
         *) d=first ;; \
         esac; mkdir -p \"$d\" && echo edited by the topology stub>> \"$d/out.txt\""
    )
}

#[cfg(unix)]
#[test]
fn a_schema_4_question_is_announced_before_its_sibling_is_released() {
    use crate::workspace_manager::fixture::LinkedChild;
    use std::ffi::OsStr;

    for (resumed, step) in [(false, true), (false, false), (true, true), (true, false)] {
        let cell = format!(
            "{} run, {} driver",
            if resumed { "resumed" } else { "fresh" },
            if step { "step" } else { "concurrent" }
        );
        let (tree, repo) = temp_engine_repo(&format!(
            "topology-announce-{}{}",
            u8::from(resumed),
            u8::from(step)
        ));
        seed(
            &repo,
            ANNOUNCE_PLAN,
            Some(&format!(
                "[engine]\nmax_parallel = {}\n\n[interaction]\nmode = \"never\"\n\
                 notify = [\"cli\"]\n",
                if step { 1 } else { 2 }
            )),
        );
        let gate = tree.path().join("gate");
        fs_create_dir(&gate).expect("the gate");
        let run_id = if resumed {
            let stub = TopologyStub::new(&announcing_worker(&gate), 0);
            let mut opts = topology_options(&repo);
            opts.config_path = Some(repo.join("upstroke.toml"));
            opts.budget_usd = Some(0.015);
            let stopped = if step {
                run_with(&opts, &BorrowedTopologyStub(&stub))
            } else {
                run_with(&opts, &SharedTopologyStubs(std::sync::Arc::new(stub)))
            }
            .expect("the first run ends");
            assert_eq!(
                stopped.outcome(),
                RunOutcome::BudgetExceeded,
                "{cell}: {stopped:#?}"
            );
            assert!(
                !gate.join("waits-started").exists(),
                "{cell}: the premise, the budget stopped the run before the sibling ran"
            );
            until_released(&repo, &stopped.run_id);
            stopped.run_id
        } else {
            String::new()
        };
        let stderr = tree.path().join("announcing-child.stderr");
        let (child, _lines) = LinkedChild::spawn(
            "engine::tests::topology_public::topology_announcing_child",
            &[
                ("UPSTROKE_ANNOUNCE_REPO", repo.as_os_str()),
                ("UPSTROKE_ANNOUNCE_GATE", gate.as_os_str()),
                (
                    "UPSTROKE_ANNOUNCE_DRIVER",
                    OsStr::new(if step { "step" } else { "concurrent" }),
                ),
                ("UPSTROKE_ANNOUNCE_RUN", OsStr::new(&run_id)),
            ],
            &stderr,
        );
        let announced = |said: &str| {
            said.lines().any(|line| {
                line.starts_with("question ") && line.ends_with("— parking asks; the run continues")
            })
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(90);
        loop {
            let said = fs::read_to_string(&stderr).unwrap_or_default();
            if announced(&said) && gate.join("waits-started").exists() {
                break;
            }
            if let Some(ended) = child.wait_within(Duration::ZERO) {
                panic!(
                    "{cell}: the run ended ({ended:?}) before it announced the question while \
                     the sibling was held:\n{said}"
                );
            }
            assert!(
                std::time::Instant::now() < deadline,
                "{cell}: no announcement of the question while the sibling was held, within \
                 90 s:\n{said}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        fs_write(gate.join("release"), b"").expect("the sibling's release");
        let ended = child
            .wait_within(Duration::from_secs(300))
            .unwrap_or_else(|| panic!("{cell}: the run outlived its release by 300 s"));
        assert!(
            ended.success(),
            "{cell}: {ended:?}\n{}",
            fs::read_to_string(&stderr).unwrap_or_default()
        );
    }
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn topology_announcing_child() {
    let Some(repo) = std::env::var_os("UPSTROKE_ANNOUNCE_REPO").map(PathBuf::from) else {
        return;
    };
    let gate = std::env::var_os("UPSTROKE_ANNOUNCE_GATE")
        .map(PathBuf::from)
        .expect("the parent names the gate");
    let step = std::env::var("UPSTROKE_ANNOUNCE_DRIVER").is_ok_and(|driver| driver == "step");
    let run_id = std::env::var("UPSTROKE_ANNOUNCE_RUN").unwrap_or_default();
    let stub = TopologyStub::new(&announcing_worker(&gate), 0);
    let shared = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        &announcing_worker(&gate),
        0,
    )));
    let borrowed = BorrowedTopologyStub(&stub);
    let source: &dyn AdapterSource = if step { &borrowed } else { &shared };
    let report = if run_id.is_empty() {
        let mut opts = topology_options(&repo);
        opts.config_path = Some(repo.join("upstroke.toml"));
        opts.attempt_timeout = Duration::from_secs(600);
        run_with(&opts, source)
    } else {
        let mut resume = resume_options(&repo, &run_id);
        resume.private_root = None;
        resume.config_path = Some(repo.join("upstroke.toml"));
        resume.budget_usd = Some(10.0);
        resume.attempt_timeout = Duration::from_secs(600);
        resume_with(&resume, source)
    }
    .expect("the run ends");
    assert_eq!(report.outcome(), RunOutcome::Parked, "{report:#?}");
    assert_eq!(report.parked_tasks(), ["asks"], "{report:#?}");
    assert!(
        committed(&report, "first") && committed(&report, "waits"),
        "{report:#?}"
    );
}

/// A gate that builds a repository of its own in a temporary directory, installs
/// a blob replacement there, and passes only if Git honours it. Under a
/// process-wide replacement setting (`ObjectGraph::Recorded`, the old schema-4
/// host composition) it fails; under the managed repository's conditional
/// include (`ObjectGraph::RecordedIn`) it passes.
#[cfg(unix)]
const UNRELATED_REPOSITORY_GATE: &str = "\n[[gates]]\nname = \"unrelated-replacement\"\n\
     cmd = 'd=$(mktemp -d) && git -C \"$d\" init -q && printf \"one\\n\" > \"$d/f\" && \
     git -C \"$d\" add f && git -C \"$d\" -c user.name=gate -c user.email=gate@upstroke.local \
     commit -qm one && a=$(git -C \"$d\" rev-parse HEAD:f) && \
     b=$(printf \"replaced\\n\" | git -C \"$d\" hash-object -w --stdin) && \
     git -C \"$d\" replace \"$a\" \"$b\" && test \"$(git -C \"$d\" show HEAD:f)\" = replaced; \
     s=$?; rm -rf \"$d\"; exit $s'\n";

/// P12-W6 (with P12-W19's composition half): both public paths run their roles
/// on the managed repository's recorded graph and leave every other repository's
/// replacements alone. The managed repository pins `core.useReplaceRefs = true`
/// and replaces the committed probe blob; one gate reads the snapshot's bytes,
/// one reads through the object graph, and one builds an unrelated repository
/// whose replacement must hold, which a process-wide setting would defeat.
#[cfg(unix)]
#[test]
fn a_schema_4_run_and_resume_read_the_recorded_graph_and_leave_other_repositories_theirs() {
    let status = crate::workspace_manager::fixture::run_replacement_witness_child(
        "engine::tests::topology_public::topology_object_graph_helper",
    );
    assert!(
        status.success(),
        "the child drives a schema-4 `engine::run_with` and `engine::resume_with` over a \
         repository whose committed probe blob carries a replacement, and ended {status:?}"
    );
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn topology_object_graph_helper() {
    if std::env::var_os(crate::workspace_manager::fixture::REPLACEMENT_WITNESS).is_none() {
        return;
    }
    crate::workspace_manager::fixture::assert_replacement_controls_pinned("topology-object-graph");
    let config = format!(
        "[interaction]\nmode = \"never\"\n\n{V1_OBJECT_GRAPH_GATES}{UNRELATED_REPOSITORY_GATE}"
    );

    let (_tree, repo) = replaced_probe_repo("topographrun", WORKER_ONLY_PLAN, &config);
    let mut opts = topology_options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 0);
    let report = run_with(&opts, &BorrowedTopologyStub(&stub)).expect("the fresh run");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:?}");
    assert!(committed(&report, "t1"), "{report:?}");

    let (_tree, repo) = replaced_probe_repo("topographresume", WORKER_ONLY_PLAN, &config);
    let mut opts = topology_options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 1);
    let parked = run_with(&opts, &BorrowedTopologyStub(&stub)).expect("the first run");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:?}");
    until_released(&repo, &parked.run_id);
    let question = parked
        .questions
        .first()
        .expect("a question was raised")
        .question
        .id
        .to_string();
    submit_answer(
        &repo,
        &question,
        crate::answer::Reply::Text("the first".to_owned()),
    )
    .expect("the answer");
    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;
    resume.config_path = Some(repo.join("upstroke.toml"));
    let resumed = resume_with(&resume, &BorrowedTopologyStub(&stub)).expect("the resume");
    assert_eq!(resumed.outcome(), RunOutcome::Complete, "{resumed:?}");
    assert!(committed(&resumed, "t1"), "{resumed:?}");
}

/// P12-W7: a schema-4 run in a checkout whose environment carries a relative
/// `GIT_COMMON_DIR`, through a linked registry, completes, and its gate sees the
/// run's common directory as the absolute path it names.
#[cfg(unix)]
#[test]
fn a_schema_4_run_under_a_relative_common_dir_completes_and_its_roles_see_the_absolute_one() {
    let tree = temp_engine_scratch("topology-relative-common");
    let root = tree.path();
    let repo = root.join("source/a/b/c/d/repo");
    fs_create_dir_all(&repo).expect("the repository, six levels below the scratch root");
    git_in(&repo, &["init", "-q", "-b", "main"]);
    git_in(&repo, &["config", "user.email", "test@upstroke.local"]);
    git_in(&repo, &["config", "user.name", "upstroke tests"]);
    git_in(&repo, &["config", "maintenance.auto", "false"]);
    fs_write(repo.join("README.md"), "seed\n").expect("seed");
    git_in(&repo, &["add", "-A"]);
    git_in(&repo, &["commit", "-q", "-m", "seed"]);
    let common = root.join("common");
    let expected = fs::canonicalize(root)
        .expect("the scratch root canonicalizes")
        .join("common");
    seed(
        &repo,
        WORKER_ONLY_PLAN,
        Some(&format!(
            "[[gates]]\nname = \"common-dir\"\n\
             cmd = 'case \"$GIT_COMMON_DIR\" in /*) ;; *) exit 1 ;; esac; \
             test \"$(cd \"$GIT_COMMON_DIR\" && pwd -P)\" = \"{}\"'\n",
            expected.display()
        )),
    );
    copy_tree_for_a_layout(&repo.join(".git"), &common);
    let other = root.join("other");
    link_the_registry_into(&common.join("worktrees"), &repo, &other);
    let private = root.join("private");
    fs_create_dir(&private).expect("the private root, one level below the scratch root");
    let before = other_repository_bytes(&other);
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "engine::tests::topology_public::relative_common_dir_topology_helper",
        &[
            (
                "GIT_COMMON_DIR",
                std::ffi::OsStr::new("../../../../../../common"),
            ),
            (INHERITED_RUN_ROOT, repo.as_os_str()),
            (INHERITED_RUN_PRIVATE, private.as_os_str()),
        ],
        Duration::from_secs(300),
    );
    assert!(
        ended.status.is_some_and(|status| status.success()) && ended.stdout.contains("1 passed"),
        "the schema-4 run under a relative GIT_COMMON_DIR completed: {ended}"
    );
    assert!(
        other_repository_bytes(&other) == before,
        "the other repository's objects and refs are byte-identical"
    );
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn relative_common_dir_topology_helper() {
    let Some(repo) = std::env::var_os(INHERITED_RUN_ROOT).map(PathBuf::from) else {
        return;
    };
    let private = PathBuf::from(std::env::var_os(INHERITED_RUN_PRIVATE).expect("the private root"));
    let mut opts = options(&repo);
    opts.legacy_writer = false;
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts.private_root = Some(private);
    let stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 0);
    let report = run_with(&opts, &BorrowedTopologyStub(&stub)).expect("the run");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:?}");
    assert!(committed(&report, "t1"), "{report:?}");
    assert_eq!(
        first_line_of_the_log(&repo, &report.run_id)["data"]["schema"],
        4,
        "a schema-4 run"
    );
}

/// P12-W8: a relative `GIT_OBJECT_DIRECTORY` refuses a schema-4 run and the
/// resume of a schema-4 run before any lock. The parent holds the worktree lock
/// across the child, so a command that reached the lock would refuse as the
/// lock's, not as the relative name's.
#[cfg(unix)]
#[test]
fn a_relative_object_directory_refuses_a_schema_4_run_and_its_resume_before_any_lock() {
    let (_tree, repo) = temp_engine_repo("topology-relative-objects");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    until_released(&repo, &parked.run_id);
    let held = WorktreeLock::acquire(&repo).expect("the held-lock control");
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "engine::tests::topology_public::relative_object_directory_topology_helper",
        &[
            (
                "GIT_OBJECT_DIRECTORY",
                std::ffi::OsStr::new("relative/objects"),
            ),
            (INHERITED_RUN_ROOT, repo.as_os_str()),
            (INHERITED_RUN_ID, std::ffi::OsStr::new(&parked.run_id)),
        ],
        Duration::from_secs(300),
    );
    drop(held);
    assert!(
        ended.status.is_some_and(|status| status.success()) && ended.stdout.contains("1 passed"),
        "both public paths refused the relative GIT_OBJECT_DIRECTORY before the lock: {ended}"
    );
    drop(WorktreeLock::acquire(&repo).expect("no-leak check: no worktree lock is left held"));
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn relative_object_directory_topology_helper() {
    let Some(repo) = std::env::var_os(INHERITED_RUN_ROOT).map(PathBuf::from) else {
        return;
    };
    let run_id = std::env::var_os(INHERITED_RUN_ID)
        .and_then(|id| id.into_string().ok())
        .expect("the parked run's id");
    let names = |repo: &Path| {
        let mut names: Vec<String> = fs::read_dir(rundir::runs_root(repo))
            .expect("the runs root")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    let runs = names(&repo);
    let log = rundir::public_dir(&repo, &run_id).join("events.jsonl");
    let before = fs::read(&log).expect("the parked run's log");
    let stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 0);

    let refused = run_with(&topology_options(&repo), &BorrowedTopologyStub(&stub))
        .expect_err("a relative GIT_OBJECT_DIRECTORY refuses a fresh schema-4 run");
    let said = refused.to_string();
    assert!(
        said.contains("GIT_OBJECT_DIRECTORY") && !said.contains("already driving worktree"),
        "{said}"
    );
    assert_eq!(
        names(&repo),
        runs,
        "the refused run created a run directory"
    );

    let mut resume = resume_options(&repo, &run_id);
    resume.private_root = None;
    let refused = resume_with(&resume, &BorrowedTopologyStub(&stub))
        .expect_err("a relative GIT_OBJECT_DIRECTORY refuses the schema-4 resume");
    let said = refused.to_string();
    assert!(
        said.contains("GIT_OBJECT_DIRECTORY") && !said.contains("already driving worktree"),
        "{said}"
    );
    assert_eq!(
        fs::read(&log).expect("the log"),
        before,
        "the refused resume wrote"
    );
}
