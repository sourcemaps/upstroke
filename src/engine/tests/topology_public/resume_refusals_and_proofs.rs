#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

/// P12-W3, the dispatch matrix on the resume path: schemas 1 to 3 are legacy, 4 is
/// the topology's, 5 refuses as newer before any lock, and a log whose header did
/// not commit is no run at all.
pub(super) fn run_a_resume_selects_its_reader_by_the_logs_header_and_refuses_before_any_lock() {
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
pub(super) fn run_a_schema_4_resume_refuses_a_missing_private_half_or_a_changed_plan_and_warns_on_limits()
 {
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

/// A private half that cannot be looked at is not one that is missing: links that
/// form a loop stand before it here, then a link whose target is away, and the
/// resume ends in the error that says so.
#[cfg(unix)]
pub(super) fn run_a_schema_4_resume_whose_private_half_cannot_be_looked_at_is_an_io_error() {
    let (_tree, repo) = temp_engine_repo("topology-resume-loop");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);
    let log = rundir::public_dir(&repo, &parked.run_id).join("events.jsonl");
    let before = fs::read(&log).expect("the log");

    let private = private_dir_of(&repo, &parked.run_id);
    let runs = private.parent().expect("the folder of the private halves");
    fs_rename(runs, runs.with_extension("away")).expect("the folder moved away");

    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;
    let nowhere = runs.with_extension("nowhere");
    for (what, target, named) in [
        ("links that form a loop", runs, private.as_path()),
        ("a link that leads nowhere", nowhere.as_path(), runs),
    ] {
        crate::workspace_manager::fixture::link_directory(target, runs);
        let ended = resume_with(&resume, &source).expect_err(what);
        assert!(
            matches!(&ended, UpstrokeError::Io { path, .. } if *path == named),
            "{what}: the resume does not say what failed: {ended}"
        );
        assert_eq!(
            fs::read(&log).expect("the log"),
            before,
            "{what}: the refused resume wrote"
        );
        crate::workspace_manager::fixture::unlink_directory(runs);
    }
}

/// A link stands in the place of the private half, and the folder it leads to holds the run's
/// records, with the digest of the line as it is edited here. The resume follows the link at no
/// spelling of that line's path.
#[cfg(unix)]
pub(super) fn run_a_link_in_place_of_the_private_half_is_refused_however_the_recorded_path_ends() {
    let (tree, repo) = temp_engine_repo("topology-resume-linked-half");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);
    let log = rundir::public_dir(&repo, &parked.run_id).join(rundir::EVENT_LOG);
    let committed = fs::read(&log).expect("the parked run's log");

    let private = private_dir_of(&repo, &parked.run_id);
    let moved = tree.path().join("moved");
    fs_rename(&private, &moved).expect("the private folder moved away");
    crate::workspace_manager::fixture::link_directory(&moved, &private);
    let commit_path = moved.join(rundir::COMMIT_RECORD);
    let mut commit: serde_json::Value =
        serde_json::from_slice(&fs::read(&commit_path).expect("committed.json"))
            .expect("the commit record");
    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;

    for ending in ["", "/", "//", "/.", "/./"] {
        let spelled = PathBuf::from(format!("{}{ending}", private.display()));
        let edited = retargeted_log(&committed, &private, &spelled);
        fs_write(&log, &edited).expect("the edited log");
        commit["run_started_sha256"] = serde_json::Value::from(rundir::run_started_sha256(
            first_line_and_rest(&edited).0.as_bytes(),
        ));
        fs_write(
            &commit_path,
            serde_json::to_vec(&commit).expect("the record"),
        )
        .expect("the commit record of the edited line");
        let before = private_snapshot(&moved);

        let refused = match resume_with(&resume, &source) {
            Ok(report) => panic!("ending `{ending}`: the resume went on: {report:#?}"),
            Err(refused) => refused.to_string(),
        };
        assert!(
            refused.contains(&format!(
                "records its private half at {}, which is not a directory here",
                private.display()
            )),
            "ending `{ending}`: {refused}"
        );
        assert!(
            fs::read(&log).expect("the log") == edited,
            "ending `{ending}`: the refused resume wrote the log"
        );
        let wrote = moved_entries(&before, &private_snapshot(&moved));
        assert!(
            wrote.is_empty(),
            "ending `{ending}`: the refused resume wrote behind the link: {wrote:?}"
        );
    }
}

/// What [`FailingAnswers`] says whenever it is asked.
const ANSWER_SOURCE_FAILED: &str = "the answer source of this test cannot be read";

/// An answer source that fails whether it is polled or resolved.
struct FailingAnswers;

impl FailingAnswers {
    fn failed() -> Result<Answer, UpstrokeError> {
        Err(UpstrokeError::Refused {
            message: ANSWER_SOURCE_FAILED.to_owned(),
        })
    }
}

impl AnswerSource for FailingAnswers {
    fn id(&self) -> &'static str {
        "failing"
    }

    fn poll(&self, _question: &Question) -> Result<Answer, UpstrokeError> {
        Self::failed()
    }

    fn resolve(&self, _question: &Question) -> Result<Answer, UpstrokeError> {
        Self::failed()
    }
}

/// A resume whose loop ends in an error has no report, so its error shows the
/// warnings: the answer source's own text, and the entry's warning that today's
/// `max_parallel` differs from the record.
pub(super) fn run_a_schema_4_command_that_ends_in_an_error_still_shows_its_warnings() {
    let (tree, repo) = temp_engine_repo("topology-error-keeps-warnings");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);

    let today = tree.path().join("today.toml");
    fs_write(&today, "[engine]\nmax_parallel = 3\n").expect("today's config");
    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;
    resume.config_path = Some(today);
    let ended = resume_harness(
        &resume,
        &Harness {
            adapters: &source,
            answers: Some(&FailingAnswers),
            sleeper: None,
        },
    )
    .expect_err("an answer source that fails ends the command");
    let shown = ended.to_string();
    assert!(
        shown.contains(ANSWER_SOURCE_FAILED),
        "the error keeps the answer source's own text: {shown}"
    );
    assert!(
        shown.contains("`max_parallel = 3` differs from the `max_parallel = 1`"),
        "the error shows the entry's warning: {shown}"
    );
}

/// A frozen plan that still parses and still reports its source's hash, but
/// whose first task has another title, is refused by its digest before the
/// resume takes any lock, writes anything or probes; restored, it resumes.
pub(super) fn run_a_schema_4_resume_refuses_a_retitled_frozen_plan_by_its_digest_before_any_lock_or_write()
 {
    let (_tree, repo) = temp_engine_repo("topology-resume-retitled-plan");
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

    let paths = paths_of(&repo, &parked.run_id);
    let public = rundir::public_dir(&repo, &parked.run_id);
    let plan_path = paths.plan_json();
    let frozen = fs::read(&plan_path).expect("the frozen plan");
    let recorded = first_line_of_the_log(&repo, &parked.run_id)["data"]["normalized_plan_digest"]
        .as_str()
        .expect("run_started records the frozen plan's digest")
        .to_owned();
    assert_eq!(
        crate::events::normalized_plan_digest(&frozen),
        recorded,
        "the control: the frozen plan digests to what the log records"
    );

    let original: crate::ir::Plan = serde_json::from_slice(&frozen).expect("the frozen plan");
    let mut edited: serde_json::Value = serde_json::from_slice(&frozen).expect("a JSON plan");
    let new_title = "A retitled task the run was never created with";
    *edited
        .pointer_mut("/tasks/0/title")
        .expect("the first task's title") = serde_json::Value::from(new_title);
    let retitled = serde_json::to_vec(&edited).expect("the retitled plan");
    fs_write(&plan_path, &retitled).expect("a retitled frozen plan");
    let reparsed: crate::ir::Plan =
        serde_json::from_slice(&retitled).expect("the retitled plan still parses");
    assert_eq!(
        reparsed.source.hash, original.source.hash,
        "the retitled plan reports the same source hash"
    );
    let first = reparsed.tasks.first().expect("a first task");
    assert_eq!(
        first.title, new_title,
        "the first task carries the new title"
    );
    let changed = crate::events::normalized_plan_digest(&retitled);
    assert_ne!(changed, recorded, "the retitled plan digests apart");

    let log = paths.events();
    let log_before = fs::read(&log).expect("the parked run's log");
    let private = private_dir_of(&repo, &parked.run_id);
    let private_before = private_snapshot(&private);
    let public_before = private_snapshot(&public);
    let refs = every_ref(&repo);
    let probed = probes();

    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;
    let held = WorktreeLock::acquire(&repo).expect("the held-lock control");
    let refused = resume_with(&resume, &source).expect_err("a retitled frozen plan is refused");
    drop(held);
    assert!(
        matches!(refused, UpstrokeError::Refused { .. }),
        "a refusal: {refused:?}"
    );
    let message = refused.to_string();
    for (what, expected) in [
        ("the frozen plan's path", plan_path.display().to_string()),
        ("the run id", parked.run_id.clone()),
        ("the plan's digest", format!("digests to `{changed}`")),
        ("the recorded digest", format!("recorded `{recorded}`")),
    ] {
        assert!(message.contains(&expected), "{what}: {message}");
    }
    assert!(
        !message.contains("already driving worktree"),
        "with the worktree lock held, the refusal came before any lock: {message}"
    );

    assert!(
        fs::read(&log).expect("the log") == log_before,
        "the refused resume wrote the log"
    );
    let moved = moved_entries(&private_before, &private_snapshot(&private));
    assert!(
        moved.is_empty(),
        "the refused resume wrote under the private half: {moved:?}"
    );
    let moved = moved_entries(&public_before, &private_snapshot(&public));
    assert!(
        moved.is_empty(),
        "the refused resume wrote under the public run directory: {moved:?}"
    );
    assert_eq!(every_ref(&repo), refs, "the refs moved");
    assert_eq!(probes(), probed, "a probe ran");
    drop(WorktreeLock::acquire(&repo).expect("no-leak check: no worktree lock is left held"));
    assert!(!rundir::is_running(&public), "nothing holds the run");

    fs_write(&plan_path, &frozen).expect("the frozen plan restored");
    let resumed = resume_with(&resume, &source).expect("the restored plan resumes");
    until_released(&repo, &parked.run_id);
    assert_eq!(resumed.outcome(), RunOutcome::Parked, "{resumed:#?}");
    assert!(
        fs::read(&log)
            .expect("the log")
            .starts_with(log_before.as_slice()),
        "the resume appended after the log it found"
    );
}

/// A log's first line, without the newline that commits it, and the rest from that newline on.
fn first_line_and_rest(log: &[u8]) -> (&str, &[u8]) {
    let first_end = log
        .iter()
        .position(|byte| *byte == b'\n')
        .expect("a committed first line");
    let first = std::str::from_utf8(log.get(..first_end).expect("the first line"))
        .expect("a UTF-8 first line");
    (first, log.get(first_end..).expect("the rest of the log"))
}

/// `log` with the locator `from` in its first line exchanged for `to`, and not
/// another byte changed.
fn retargeted_log(log: &[u8], from: &Path, to: &Path) -> Vec<u8> {
    let (first, rest) = first_line_and_rest(log);
    let spelled = |path: &Path| {
        format!(
            "\"private_dir\":{}",
            serde_json::to_string(path.to_str().expect("a UTF-8 path")).expect("a JSON string")
        )
    };
    assert_eq!(
        first.matches(&spelled(from)).count(),
        1,
        "the premise: the first line spells its locator once"
    );
    let mut retargeted = first.replacen(&spelled(from), &spelled(to), 1).into_bytes();
    retargeted.extend_from_slice(rest);
    retargeted
}

/// PR12-CI-01 (P1) and, the same defect, PR12-RESUME-INCLUDE-BEFORE-RECORD-VERIFICATION
/// (INV-15, O18): through `engine::resume_with`, a parked schema-4 run whose private half is
/// present refuses before any private write when its owner or commit record is missing,
/// malformed or another's, or when its public locator names another conforming root, with the
/// include absent or changed; a provable run's resume still writes the include again.
pub(super) fn run_a_schema_4_resume_proves_its_owner_and_commit_records_before_it_writes_its_include()
 {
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
    let retargeted = retargeted_log(&committed, &private, &foreign_half);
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

/// The log lies in the checkout, so it can be exchanged after the reading a
/// resume compared. The steps here are those of `engine::resume::resume_from`,
/// with the exchange between the reading and the first of them. Left out are
/// its checks for links, for a private folder in the checkout and of the ignore
/// file that stands there: none of them opens the log. The recovery opens the
/// log only with the first line that the commit record names, so it refuses the
/// other one as it stands: it appends nothing and cuts no torn tail.
pub(super) fn run_a_schema_4_resume_refuses_a_log_exchanged_after_its_first_reading() {
    use crate::engine::topology::entry::{prepare_resume, route_resume};

    let (tree, repo) = temp_engine_repo("topology-resume-exchanged-log");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);

    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;
    let root = route_resume(&resume)
        .expect("the parked run's log routes")
        .expect("a schema-4 run");

    let foreign = tree.path().join("another-home");
    let foreign_half = foreign.join("runs").join(&parked.run_id);
    fs_create_dir_all(&foreign_half).expect("a conforming private half elsewhere");
    fs_write(foreign_half.join("note"), "of the other folder\n").expect("a file in it");
    let theirs = private_snapshot(&foreign);
    let log = rundir::public_dir(&repo, &parked.run_id).join(rundir::EVENT_LOG);
    let committed = fs::read(&log).expect("the parked run's log");
    let mut exchanged = retargeted_log(
        &committed,
        &private_dir_of(&repo, &parked.run_id),
        &foreign_half,
    );
    exchanged.extend_from_slice(b"one line without its newline");
    fs_write(&log, &exchanged).expect("the log, exchanged");

    let harness = Harness::new(&source);
    let _contained = crate::runner::host::contain_write_command(&mut crate::agent::proc::NoHooks)
        .expect("the containment of a write command");
    let verified = prepare_resume(&resume, &harness, root)
        .expect("the reading that was compared is prepared")
        .verify(&resume)
        .expect("the run's records prove the reading that was compared");
    let workspace = Workspace::open(&repo).expect("the repository");
    workspace_ensure_run_exclusions(&workspace).expect("the run exclusions");
    let repository = workspace_recorded_objects_scope(&workspace, Some(verified.private_root()))
        .expect("the recorded objects");
    let refused = verified
        .run(&resume, &harness, repository)
        .expect_err("a log exchanged after its first reading is refused");

    let digest_of = |log: &[u8]| rundir::run_started_sha256(first_line_and_rest(log).0.as_bytes());
    let says = format!(
        "the committed first line digests {}, and the commit record says {}",
        digest_of(&exchanged),
        digest_of(&committed)
    );
    assert!(
        refused.to_string().contains(&says),
        "the committed first line is not the one the commit record names: {refused}"
    );
    let moved = moved_entries(&theirs, &private_snapshot(&foreign));
    assert!(
        moved.is_empty(),
        "the refused resume wrote in the folder the exchanged log names: {moved:?}"
    );
    assert!(
        fs::read(&log).expect("the log") == exchanged,
        "the refused resume wrote the log"
    );
}

/// The recorded execution root is a path in the checkout's log until the run's
/// records prove that line. Here the line names a folder that looks as if its
/// file system folded case, and the record says it does not, so a resume that
/// looked into the folder first would refuse for the case of paths.
#[cfg(unix)]
pub(super) fn run_a_schema_4_resume_does_not_look_into_an_execution_root_it_has_not_verified() {
    use std::os::unix::fs::MetadataExt as _;

    let (tree, repo) = temp_engine_repo("topology-resume-unverified-execution-root");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);

    let other = tree.path().join("another-execution-root");
    fs_create_dir(&other).expect("another folder of the scratch tree");
    let (spelled, folded) = (other.join("tasks"), other.join("TASKS"));
    fs_write(&spelled, "one file\n").expect("the file the names lead to");
    if fs::symlink_metadata(&folded).is_err() {
        fs_hard_link(&spelled, &folded).expect("the file's second name");
    }
    let entry_of = |path: &Path| {
        let found = fs::symlink_metadata(path).expect("the file");
        (found.dev(), found.ino())
    };
    assert_eq!(
        entry_of(&spelled),
        entry_of(&folded),
        "the premise: `tasks` and `TASKS` are two names of one file"
    );

    let log = rundir::public_dir(&repo, &parked.run_id).join(rundir::EVENT_LOG);
    let committed = fs::read(&log).expect("the parked run's log");
    let (first, rest) = first_line_and_rest(&committed);
    let mut started: serde_json::Value = serde_json::from_str(first).expect("the first line");
    for (field, value) in [
        (
            "/data/execution_root",
            serde_json::json!(other.to_str().expect("a UTF-8 path")),
        ),
        ("/data/path_policy/case_fold", serde_json::json!(false)),
    ] {
        *started
            .pointer_mut(field)
            .unwrap_or_else(|| panic!("the first line records {field}")) = value;
    }
    let mut exchanged = serde_json::to_vec(&started).expect("the exchanged first line");
    exchanged.extend_from_slice(rest);
    fs_write(&log, &exchanged).expect("the log, exchanged");

    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;
    let refused = resume_with(&resume, &source)
        .expect_err("a first line the commit record does not name is refused");
    let message = refused.to_string();
    assert!(
        message.contains("says the committed first line digests"),
        "the refusal is the commit record's: {message}"
    );
    assert!(
        !message.contains("folds case"),
        "the refusal is not about the case of paths: {message}"
    );
}
