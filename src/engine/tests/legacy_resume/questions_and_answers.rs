#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_resume_makes_a_stale_question_payload_agree_with_the_log() {
    let (_tree, repo) = temp_engine_repo("stalepayload");
    seed(
        &repo,
        "## Doomed\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some(
            "[interaction]\nmode = \"never\"\n\n\
                 [routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n",
        ),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let doomed = source(vec![Effect::NoEdit], vec![ReviewBehavior::Pass]);
    let report = run_with(&opts, &doomed).expect("run");
    let run_id = report.run_id.clone();
    let first = report.questions[0].question.id.to_string();

    submit_answer(
        &repo,
        &first,
        crate::answer::Reply::Text("try again".to_owned()),
    )
    .expect("answer");

    let retry = source(vec![Effect::NoEdit], vec![ReviewBehavior::Pass]);
    let resumed = resume_with(&resume_options(&repo, &run_id), &retry).expect("resume");
    assert_eq!(resumed.outcome(), RunOutcome::Parked, "{resumed:?}");

    let questions = rundir::public_dir(&repo, &run_id).join("questions");
    let path = questions.join(format!("{first}.json"));
    let mut record: QuestionRecord =
        serde_json::from_str(&fs::read_to_string(&path).expect("read")).expect("parse");
    record.answer = None;
    write_question_file(&questions, &record).expect("rewrite");
    let refused = submit_answer(&repo, &first, crate::answer::Reply::Decline).expect_err(
        "a stale payload makes a second answer look acceptable, and create-once \
             publication refuses it all the same",
    );
    assert!(
        refused.to_string().contains("already answered"),
        "got: {refused}"
    );

    let source = fake(Effect::EditFile);
    resume_with(&resume_options(&repo, &run_id), &source).expect("second resume");

    let record: QuestionRecord =
        serde_json::from_str(&fs::read_to_string(&path).expect("read")).expect("parse");
    assert!(
        !record.is_open(),
        "the payload agrees with the log again, so nobody answers it twice"
    );
}

struct BacklogAnswers {
    repo: PathBuf,
    used: Mutex<bool>,
}

impl AnswerSource for BacklogAnswers {
    fn id(&self) -> &'static str {
        "backlog"
    }

    fn resolve(&self, question: &Question) -> Result<Answer, UpstrokeError> {
        let Ok(mut used) = self.used.lock() else {
            return Ok(Answer::Unanswered);
        };
        if *used {
            return Ok(Answer::Unanswered);
        }
        *used = true;
        let run = rundir::latest_run(&self.repo).expect("a run");
        let dir = rundir::public_dir(&self.repo, &run).join("questions");
        let other = fs::read_dir(&dir)
            .expect("questions dir")
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                name.strip_suffix(".json").map(str::to_owned)
            })
            .find(|id| id.as_str() != question.id.as_str());
        if let Some(other) = other {
            let _ = submit_answer(
                &self.repo,
                &other,
                crate::answer::Reply::Text("write src/other.rs".to_owned()),
            );
        }
        Ok(Answer::Answered {
            text: "write src/widget.rs".to_owned(),
        })
    }
}

pub(super) fn run_a_typed_answer_survives_another_question_being_answered_at_the_same_time() {
    let (_tree, repo) = temp_engine_repo("backlog");
    seed(
        &repo,
        "## First\n<!-- upstroke: id=t1 kind=implement depends= -->\n\n\
             ## Second\n<!-- upstroke: id=t2 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));

    let source = source(
        vec![Effect::NoEdit, Effect::NoEdit, Effect::EditFile],
        vec![ReviewBehavior::Pass],
    );
    let answers = BacklogAnswers {
        repo: repo.clone(),
        used: Mutex::new(false),
    };
    let report = run_harness(
        &opts,
        &Harness {
            adapters: &source,
            answers: Some(&answers),
            sleeper: None,
        },
    )
    .expect("run");

    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:?}");
    for id in ["t1", "t2"] {
        assert!(committed(&report, id), "{id} was released: {report:?}");
    }
}

pub(super) fn run_an_answer_file_that_changes_nothing_does_not_spin_the_scheduler() {
    let (_tree, repo) = temp_engine_repo("nullanswer");
    seed(
        &repo,
        "## Doomed\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some(
            "[interaction]\nmode = \"never\"\n\n\
                 [routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n",
        ),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = source(vec![Effect::NoEdit], vec![ReviewBehavior::Pass]);
    let report = run_with(&opts, &source).expect("run");
    assert_eq!(report.outcome(), RunOutcome::Parked);
    let run_id = report.run_id.clone();
    let question = report.questions[0].question.id.clone();

    let answers = rundir::public_dir(&repo, &run_id).join("answers");
    fs_create_dir_all(&answers).expect("answers dir");
    write_answer_file(
        &answers,
        &question,
        &interaction::AnswerRecord::unattributed(Answer::Unanswered),
    )
    .expect("write");

    let source = fake(Effect::EditFile);
    let resumed = resume_with(&resume_options(&repo, &run_id), &source).expect("resume");
    assert_eq!(
        resumed.outcome(),
        RunOutcome::Parked,
        "still waiting on a real answer, and the run ended saying so: {resumed:?}"
    );
}

pub(super) fn run_a_legacy_answer_file_with_a_foreign_column_still_parks_rather_than_erroring() {
    let (_tree, repo) = temp_engine_repo("foreigncolumn");
    seed(
        &repo,
        "## Doomed\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some(
            "[interaction]\nmode = \"never\"\n\n\
                 [routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n",
        ),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = source(vec![Effect::NoEdit], vec![ReviewBehavior::Pass]);
    let report = run_with(&opts, &source).expect("run");
    assert_eq!(report.outcome(), RunOutcome::Parked);
    let run_id = report.run_id.clone();
    let question = report.questions[0].question.id.clone();

    let answers = rundir::public_dir(&repo, &run_id).join("answers");
    fs_create_dir_all(&answers).expect("answers dir");
    fs_write(
        interaction::answer_path(&answers, &question),
        r#"{"answer":"unanswered","citation":7}"#,
    )
    .expect("a file the base tolerated: a column the answer does not know, of a foreign type");

    let source = fake(Effect::EditFile);
    let resumed = resume_with(&resume_options(&repo, &run_id), &source)
        .expect("the legacy reader ignores the column, as the base did, and the resume runs");
    assert_eq!(
        resumed.outcome(),
        RunOutcome::Parked,
        "still waiting on a real answer, not erroring on the column: {resumed:?}"
    );
}

const PARKING_SETTLEMENT_KILL_CHILD: &str = "engine::tests::parking_settlement_kill_child";

const QUESTION_PAYLOAD_KILL_CHILD: &str = "engine::tests::question_payload_kill_child";

const SCHEMA_4_PARKING_SETTLEMENT_KILL_CHILD: &str =
    "engine::tests::legacy_resume::schema_4_parking_settlement_kill_child";

#[cfg(windows)]
const SCHEMA_4_POISONED_AMBIENT_RESUME_CHILD: &str =
    "engine::tests::legacy_resume::schema_4_poisoned_ambient_resume_child";

const KILL_CHILD_BOUND: Duration = Duration::from_secs(120);

const ASKING_PLAN: &str =
    "## Ask before building\n<!-- upstroke: id=t1 kind=implement depends= -->\n";

const PARKING_CONFIG: &str = "[interaction]\nmode = \"never\"\n\n\
     [routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n";

struct KillOnceTheParkingSettlementIsDurable {
    repo: PathBuf,
}

impl crate::events::log::EventHooks for KillOnceTheParkingSettlementIsDurable {
    fn phase(&mut self, site: EventSite, phase: crate::topology::effects::HookPhase) {
        if site != EventSite::LegacyAppend || phase != crate::topology::effects::HookPhase::After {
            return;
        }
        let Some(run_id) = rundir::latest_run(&self.repo) else {
            return;
        };
        // A failed probe cannot trigger the abort. The parent checks both
        // the cause of death and the final log entry independently.
        let log = fs::read_to_string(paths_of(&self.repo, &run_id).events()).unwrap_or_default();
        if log.lines().last().is_some_and(|line| {
            line.contains("\"attempt_finished\"") && line.contains("\"parking\":{")
        }) {
            std::process::abort();
        }
    }
}

fn kill_once_the_parking_settlement_is_durable() -> Box<dyn crate::events::log::EventHooks> {
    Box::new(KillOnceTheParkingSettlementIsDurable {
        repo: PathBuf::from(
            std::env::var("UPSTROKE_CRASH_REPO").expect("the parent names the repository"),
        ),
    })
}

pub(in super::super) fn run_parking_settlement_kill_child() {
    let Ok(repo) = std::env::var("UPSTROKE_CRASH_REPO") else {
        return;
    };
    let repo = PathBuf::from(repo);
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts.log_hooks = Some(kill_once_the_parking_settlement_is_durable);
    let source = source(vec![Effect::AskQuestion], vec![ReviewBehavior::Pass]);
    let outcome = run_with(&opts, &source).map(|report| report.outcome());
    panic!("the run went on past its durable parking settlement: {outcome:?}");
}

struct QuestionPayloadKilledAt {
    inner: rundir::HarnessHooks,
    at: crate::topology::effects::HookPhase,
}

impl rundir::RunDirHooks for QuestionPayloadKilledAt {
    fn hook(
        &mut self,
        site: crate::topology::effects::EffectSiteId,
        phase: crate::topology::effects::HookPhase,
    ) -> crate::topology::effects::Injection {
        let answered = self.inner.hook(site, phase);
        if site
            == crate::topology::effects::EffectSiteId::RunDir(
                crate::topology::effects::RunDirSite::WriteQuestionPayload,
            )
            && phase == self.at
        {
            crate::observations::Exported::new(std::sync::Arc::clone(self.inner.harness()))
                .carried(crate::topology::effects::Injection::Kill)
        } else {
            answered
        }
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.inner.durability_ledger()
    }
}

fn payload_phase_named(name: &str) -> crate::topology::effects::HookPhase {
    match name {
        "Before" => crate::topology::effects::HookPhase::Before,
        "After" => crate::topology::effects::HookPhase::After,
        other => panic!("`{other}` is not a phase of `RunDir.WriteQuestionPayload`"),
    }
}

pub(in super::super) fn run_question_payload_kill_child() {
    let Ok(repo) = std::env::var("UPSTROKE_CRASH_REPO") else {
        return;
    };
    let repo = PathBuf::from(repo);
    let at = payload_phase_named(
        &std::env::var("UPSTROKE_TEST_KILL_COORDINATE").expect("the parent names the phase"),
    );
    let run_id = rundir::latest_run(&repo).expect("the parent's run");
    let replayed = replay_of(&repo, &run_id);
    if let crate::status::Status::Topology(_) = replayed {
        let record = the_sole_open_question(&repo, &run_id);
        let mut hooks = QuestionPayloadKilledAt {
            inner: rundir::HarnessHooks::new(std::sync::Arc::new(Mutex::new(
                crate::topology::effects::HookHarness::new(),
            ))),
            at,
        };
        let written = rundir::write_question_payload(
            &paths_of(&repo, &run_id).questions(),
            &crate::util::filename_component(record.question.id.as_str()),
            &record,
            &mut hooks,
        );
        panic!(
            "the kill at `RunDir.WriteQuestionPayload` ({at}) did not take this process: {written:?}"
        );
    }
    let [record] = legacy_status(&replayed).state.questions.as_slice() else {
        panic!(
            "the parking settlement records one question: {:?}",
            legacy_status(&replayed).state.questions
        );
    };
    // The run-directory hook and the kill exporter share one harness. Its
    // mutex keeps the recorded phase and the snapshot exported before abort in sync.
    let mut hooks = QuestionPayloadKilledAt {
        inner: rundir::HarnessHooks::new(std::sync::Arc::new(Mutex::new(
            crate::topology::effects::HookHarness::new(),
        ))),
        at,
    };
    let written = rundir::write_question_payload(
        &paths_of(&repo, &run_id).questions(),
        &crate::util::filename_component(record.question.id.as_str()),
        record,
        &mut hooks,
    );
    panic!(
        "the kill at `RunDir.WriteQuestionPayload` ({at}) did not take this process: {written:?}"
    );
}

fn a_run_killed_once_its_parking_settlement_is_durable(
    tag: &str,
) -> (
    rundir::scratch_tree::ScratchTree,
    PathBuf,
    String,
    QuestionRecord,
) {
    // The repository and its sibling private root (`private_root_for`) are made
    // in one tree, handed back for the caller to hold: the guard reclaims both
    // when the witness returns and when it unwinds (#292's review round 6).
    let tree = rundir::scratch_tree::acquire(&std::env::temp_dir(), tag)
        .expect("a scratch tree for the repository and its private root");
    git_in(tree.path(), &["init", "-q", "-b", "main", "repo"]);
    let repo = tree.path().join("repo");
    git_in(&repo, &["config", "user.email", "test@upstroke.local"]);
    git_in(&repo, &["config", "user.name", "upstroke tests"]);
    seed(&repo, ASKING_PLAN, Some(PARKING_CONFIG));
    let temporary = tree.path().as_os_str();
    let Some(killed) = crate::workspace_manager::fixture::run_kill_child_within(
        PARKING_SETTLEMENT_KILL_CHILD,
        &[
            ("UPSTROKE_CRASH_REPO", repo.as_os_str()),
            ("TMPDIR", temporary),
            ("TMP", temporary),
            ("TEMP", temporary),
        ],
        KILL_CHILD_BOUND,
    ) else {
        panic!(
            "{tag}: the parking run did not end within {KILL_CHILD_BOUND:?}, and was killed and \
             reaped"
        );
    };
    assert!(
        crate::workspace_manager::fixture::died_by_abort(&killed),
        "{tag}: the run must die once its parking settlement is durable: {killed:?}"
    );
    let run_id = rundir::latest_run(&repo).expect("the child started a run");
    let paths = paths_of(&repo, &run_id);
    let log = fs::read_to_string(paths.events()).expect("the log");
    let last = log.lines().last().expect("events");
    assert!(
        last.contains("\"attempt_finished\"") && last.contains("\"parking\":{"),
        "{tag}: the log ends at the parking settlement: {last}"
    );
    let replayed = replay_of(&repo, &run_id);
    let [record] = legacy_status(&replayed).state.questions.as_slice() else {
        panic!(
            "{tag}: the settlement parks one question: {:?}",
            legacy_status(&replayed).state.questions
        );
    };
    assert!(record.is_open(), "{tag}: nothing answered it");
    assert_eq!(
        fs::read_dir(paths.questions()).map_or(0, Iterator::count),
        0,
        "{tag}: the process died before the question's payload was written"
    );
    assert!(
        !rundir::is_running(&paths.public),
        "{tag}: the OS released the run lock"
    );
    // The settlement snapshot must outlive this replay and survive the resume.
    (tree, repo, run_id, record.clone())
}

fn question_payload(repo: &Path, run_id: &str, record: &QuestionRecord) -> PathBuf {
    paths_of(repo, run_id).questions().join(format!(
        "{}.json",
        crate::util::filename_component(record.question.id.as_str())
    ))
}

fn resume_options_in(
    tree: &rundir::scratch_tree::ScratchTree,
    repo: &Path,
    run_id: &str,
) -> ResumeOptions {
    let pools = tree.path().join("pools.toml");
    fs_write(&pools, "# no pools\n").expect("the witness's own empty pools file");
    let mut opts = ResumeOptions::new(run_id.to_owned(), repo.to_path_buf());
    opts.pools_path = Some(pools);
    opts.attempt_timeout = Duration::from_secs(60);
    opts.defer_backoff = Duration::ZERO;
    opts.wait_on_block = Some(Duration::ZERO);
    opts.private_root = Some(private_root_for(repo));
    opts
}

fn resume_parked(
    tree: &rundir::scratch_tree::ScratchTree,
    repo: &Path,
    run_id: &str,
    record: &QuestionRecord,
    tag: &str,
) {
    let source = source(vec![Effect::AskQuestion], vec![ReviewBehavior::Pass]);
    let (resumed, state) = resume_harness_inner(
        &resume_options_in(tree, repo, run_id),
        &Harness {
            adapters: &source,
            answers: None,
            sleeper: None,
        },
    )
    .expect("the resume converges");
    assert_eq!(
        resumed.outcome(),
        RunOutcome::Parked,
        "{tag}: the question is still open, so the run parks again: {resumed:?}"
    );
    let payload = question_payload(repo, run_id, record);
    let written: QuestionRecord = serde_json::from_slice(
        &fs::read(&payload).expect("the resume leaves the question's payload"),
    )
    .expect("the payload is a question record");
    assert_eq!(
        &written, record,
        "{tag}: the payload holds the question the parking settlement records"
    );
    // Build the expected report from the settlement snapshot alone.
    assert_eq!(
        resumed.questions,
        vec![record.clone()],
        "{tag}: the report names the one open question"
    );
    assert_live_equals_replay(repo, &state, &resumed);
    assert_live_equals_replay(repo, &state, &resumed);
}

pub(in super::super) fn a_kill_at_the_question_payload_write_is_recovered_by_the_resume(
    phase: crate::topology::effects::HookPhase,
    tag: &str,
) {
    use crate::topology::effects::{
        EffectSiteId, EntryPhase, HookPhase, ResourceRow, ResumeAction, RunDirSite,
    };

    let site = EffectSiteId::RunDir(RunDirSite::WriteQuestionPayload);
    let semantics = site.semantics(match phase {
        HookPhase::Before => EntryPhase::Before,
        HookPhase::After => EntryPhase::After,
        HookPhase::Point { .. } => panic!("the payload's coordinates are its two phases"),
    });
    // Bound first, so it is reclaimed last: `tree` owns the repository and its
    // private root until this witness returns or unwinds.
    let (tree, repo, run_id, record) = a_run_killed_once_its_parking_settlement_is_durable(tag);
    let payload = question_payload(&repo, &run_id, &record);
    let coordinate = format!("{phase:?}");
    let temporary = tree.path().as_os_str();
    let Some(killed) = crate::workspace_manager::fixture::run_kill_child_within(
        QUESTION_PAYLOAD_KILL_CHILD,
        &[
            ("UPSTROKE_CRASH_REPO", repo.as_os_str()),
            (
                "UPSTROKE_TEST_KILL_COORDINATE",
                std::ffi::OsStr::new(&coordinate),
            ),
            ("TMPDIR", temporary),
            ("TMP", temporary),
            ("TEMP", temporary),
        ],
        KILL_CHILD_BOUND,
    ) else {
        panic!(
            "{tag}: the payload writer armed at the {phase} phase did not end within \
             {KILL_CHILD_BOUND:?}, and was killed and reaped"
        );
    };
    assert!(
        crate::workspace_manager::fixture::died_by_abort(&killed),
        "{tag}: the payload writer must die at the {phase} phase: {killed:?}"
    );
    assert_eq!(
        payload.is_file(),
        semantics.rows.contains(&ResourceRow::R21),
        "{tag}: the payload is left exactly where the authority's rows say R21 holds it ({:?})",
        semantics.rows
    );
    assert_eq!(
        semantics.action,
        match phase {
            HookPhase::Before => ResumeAction::ResumeUnperformed,
            _ => ResumeAction::AdoptPerformed,
        },
        "{tag}: the action the authority tables for `{site}` ({phase})"
    );
    // The pre-resume byte snapshot is best effort (Before leaves no file).
    // Both phases check the recovered record against the settlement.
    let left = fs::read(&payload).ok();
    let log = fs::read(paths_of(&repo, &run_id).events()).expect("the log");

    resume_parked(&tree, &repo, &run_id, &record, tag);
    if let Some(left) = left {
        assert_eq!(
            fs::read(&payload).expect("the payload"),
            left,
            "{tag}: the resume's rewrite adopted the payload the killed write left, byte for byte"
        );
    }
    assert!(
        fs::read(paths_of(&repo, &run_id).events())
            .expect("the log")
            .starts_with(&log),
        "{tag}: the resume appended after the durable prefix"
    );
}

#[cfg(windows)]
struct CreationsRecorded {
    inner: crate::runner::HarnessHooks,
    created: Vec<u32>,
}

#[cfg(windows)]
impl crate::agent::proc::SpawnHooks for CreationsRecorded {
    fn point(
        &mut self,
        point: crate::topology::effects::SubEffectPoint,
    ) -> crate::topology::effects::Injection {
        self.inner.point(point)
    }

    fn point_mode(
        &mut self,
        point: crate::topology::effects::SubEffectPoint,
        mode: crate::topology::effects::InjectionMode,
    ) -> crate::topology::effects::Injection {
        self.inner.point_mode(point, mode)
    }

    fn phase(
        &mut self,
        site: crate::topology::effects::ProcessSite,
        phase: crate::topology::effects::HookPhase,
    ) -> crate::topology::effects::Injection {
        self.inner.phase(site, phase)
    }

    fn child_created(&mut self, pid: u32) {
        self.created.push(pid);
        self.inner.child_created(pid);
    }
}

#[cfg(windows)]
pub(in super::super) fn run_ambient_job_join_error_resume() {
    use crate::topology::effects::{HookHarness, HookPhase, InjectionMode, SubEffectPoint};

    let tag = "ambient-join-error-resume";
    // `tree` owns the repository and its private root until this witness
    // returns or unwinds.
    let (tree, repo, run_id, record) = a_run_killed_once_its_parking_settlement_is_durable(tag);
    let paths = paths_of(&repo, &run_id);
    let payload = question_payload(&repo, &run_id, &record);
    let log = fs::read(paths.events()).expect("the log");
    let site = crate::runner::SPAWN_SITE;
    let point = SubEffectPoint::AmbientJobJoined;
    let mode = InjectionMode::ErrorReturn;
    // The spawn hook records into the same harness the test arms and inspects.
    // Each operation locks the harness separately so the hook can run during resume.
    let harness = std::sync::Arc::new(Mutex::new(HookHarness::new()));
    harness
        .lock()
        .expect("the harness")
        .arm(site, point, mode)
        .expect("the ambient join supports an error return");
    let mut hooks = CreationsRecorded {
        inner: crate::runner::HarnessHooks::new(std::sync::Arc::clone(&harness)),
        created: Vec::new(),
    };
    let source = source(vec![Effect::AskQuestion], vec![ReviewBehavior::Pass]);
    let runner = RecordingRunner::new();

    let refused = resume_contained(
        &resume_options_in(&tree, &repo, &run_id),
        &Harness::new(&source),
        &runner,
        || crate::runner::host::contain_write_command(&mut hooks),
    )
    .expect_err("a resume whose ambient job join errs refuses");
    let refused = refused.to_string();
    assert!(
        refused.contains("INV-18")
            && refused.contains("(simulated failure). No process was spawned"),
        "{tag}: the refusal is the containment step's, for the injected failure: {refused}"
    );
    assert!(
        harness
            .lock()
            .expect("the harness")
            .observed(site, HookPhase::Point { point, mode }),
        "{tag}: the armed point fired"
    );
    assert!(
        hooks.created.is_empty(),
        "{tag}: the funnel created a process: {:?}",
        hooks.created
    );
    assert!(
        runner.seen().is_empty(),
        "{tag}: the resume went on and ran a process: {:?}",
        runner.seen()
    );
    assert_eq!(
        fs::read(paths.events()).expect("the log"),
        log,
        "{tag}: the resume went on and appended: {refused}"
    );
    assert!(
        !payload.exists(),
        "{tag}: the resume went on and rewrote the question's payload: {refused}"
    );
    assert!(
        !rundir::is_running(&paths.public),
        "{tag}: nothing holds the run lock"
    );
    drop(hooks);

    resume_parked(&tree, &repo, &run_id, &record, tag);
}

/// A schema 4 run parked on one known question, with the log as it stood once
/// the run let go. Fields drop in declaration order, so the scratch tree that
/// holds the repository goes last.
struct ParkedTopologyRun {
    repo: PathBuf,
    run_id: String,
    source: SharedTopologyStubs,
    record: QuestionRecord,
    log: Vec<u8>,
    _tree: ScratchTree,
}

/// The one open question a fresh read of the schema 4 log reports, as a record.
fn the_sole_open_question(repo: &Path, run_id: &str) -> QuestionRecord {
    let observed = crate::engine::topology::observe::observe(repo, run_id)
        .expect("the observer reads the run")
        .expect("a schema-4 log");
    let open = observed.open_questions();
    let [asked] = open.as_slice() else {
        panic!(
            "the log holds exactly one open question: {:?}",
            open.iter().map(|asked| &asked.question).collect::<Vec<_>>()
        );
    };
    QuestionRecord::open(asked.question.clone())
}

fn a_parked_schema_4_run(tag: &str) -> ParkedTopologyRun {
    let (tree, repo) = temp_engine_repo(tag);
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    let run_id = parked.run_id.clone();
    assert_eq!(
        first_line_of_the_log(&repo, &run_id)["data"]["schema"],
        4,
        "{tag}: the run wrote schema 4"
    );
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");

    let [record] = parked.questions.as_slice() else {
        panic!("{tag}: the run reports one question: {parked:#?}");
    };
    assert!(record.is_open(), "{tag}: nothing answered it: {record:?}");
    assert_eq!(record.question.kind, QuestionKind::Clarify, "{record:?}");
    assert_eq!(
        record.question.affected_tasks,
        [TaskId("t1".to_owned())],
        "{record:?}"
    );
    assert!(
        record
            .question
            .context
            .contains("which of the two widget formats does the spec mean?"),
        "{tag}: the context quotes the agent's question: {}",
        record.question.context
    );
    assert_eq!(
        record.question.options,
        [
            "retry this task (typed text un-parks it and reaches the agent and its reviewer)",
            "give up on this task (`skip`) — its dependents will be blocked",
        ],
        "{tag}: the options schema 4 offers for a clarification"
    );

    let paths = paths_of(&repo, &run_id);
    assert!(
        !paths.questions().exists(),
        "{tag}: a schema-4 run keeps its question in the log alone"
    );
    let summary = parked.render();
    assert!(
        !summary.contains("payloads:"),
        "{tag}: the summary names no payload directory: {summary}"
    );
    assert_eq!(
        &the_sole_open_question(&repo, &run_id),
        record,
        "{tag}: the log reads back as the question the run reported"
    );

    until_released(&repo, &run_id);
    let log = fs::read(paths.events()).expect("the log");
    ParkedTopologyRun {
        repo,
        run_id,
        source,
        record: record.clone(),
        log,
        _tree: tree,
    }
}

/// The events of a log, each line read as JSON.
fn events_in(log: &[u8]) -> Vec<serde_json::Value> {
    String::from_utf8_lossy(log)
        .lines()
        .map(|line| serde_json::from_str(line).expect("an event"))
        .collect()
}

/// The `event` of the last line of the repository's latest run's log, or
/// `None` when the run, the log or that line cannot be read.
fn last_event_of_the_latest_run(repo: &Path) -> Option<String> {
    let run_id = rundir::latest_run(repo)?;
    let log = fs::read_to_string(paths_of(repo, &run_id).events()).ok()?;
    let last: serde_json::Value = serde_json::from_str(log.lines().last()?).ok()?;
    last["event"].as_str().map(str::to_owned)
}

/// An unattended answer source whose poll aborts the process once the log ends
/// at `attempt_finished`. The schema 4 loop polls each open question at the
/// head of every step, so its first poll for the parked question comes after
/// the parking settlement is durable and before `run_finished` is written.
struct AbortOnceTheQuestionIsDurable {
    repo: PathBuf,
}

impl AnswerSource for AbortOnceTheQuestionIsDurable {
    fn id(&self) -> &'static str {
        "unattended"
    }

    fn resolve(&self, _question: &Question) -> Result<Answer, UpstrokeError> {
        Ok(Answer::Unanswered)
    }

    fn poll(&self, _question: &Question) -> Result<Answer, UpstrokeError> {
        // A failed read answers as the unattended source does, without the
        // abort: the parent checks the cause of death and the log itself.
        if last_event_of_the_latest_run(&self.repo).as_deref() == Some("attempt_finished") {
            std::process::abort();
        }
        Ok(Answer::Unanswered)
    }
}

pub(super) fn run_schema_4_parking_settlement_kill_child() {
    let Ok(repo) = std::env::var("UPSTROKE_CRASH_REPO") else {
        return;
    };
    let repo = PathBuf::from(repo);
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let answers = AbortOnceTheQuestionIsDurable { repo: repo.clone() };
    let outcome = run_harness(
        &topology_options(&repo),
        &Harness {
            adapters: &source,
            answers: Some(&answers),
            sleeper: None,
        },
    )
    .map(|report| report.outcome());
    panic!("the run went on past its durable question: {outcome:?}");
}

/// A schema 4 run whose coordinator, in a child process, aborted once its
/// question was durable: the log ends at the parking `attempt_finished`, with
/// no `run_finished` and no payload directory.
fn a_schema_4_run_killed_once_its_parking_settlement_is_durable(tag: &str) -> ParkedTopologyRun {
    let (tree, repo) = temp_engine_repo(tag);
    let temporary = tree.path().as_os_str();
    let Some(killed) = crate::workspace_manager::fixture::run_kill_child_within(
        SCHEMA_4_PARKING_SETTLEMENT_KILL_CHILD,
        &[
            ("UPSTROKE_CRASH_REPO", repo.as_os_str()),
            ("TMPDIR", temporary),
            ("TMP", temporary),
            ("TEMP", temporary),
        ],
        KILL_CHILD_BOUND,
    ) else {
        panic!(
            "{tag}: the schema 4 parking run did not end within {KILL_CHILD_BOUND:?}, and was \
             killed and reaped"
        );
    };
    assert!(
        crate::workspace_manager::fixture::died_by_abort(&killed),
        "{tag}: the run must die once its question is durable: {killed:?}"
    );
    let run_id = rundir::latest_run(&repo).expect("the child started a run");
    assert_eq!(
        first_line_of_the_log(&repo, &run_id)["data"]["schema"],
        4,
        "{tag}: the run wrote schema 4"
    );
    let paths = paths_of(&repo, &run_id);
    let log = fs::read(paths.events()).expect("the log");
    let events = events_in(&log);
    let last = events.last().expect("events");
    assert_eq!(
        last["event"], "attempt_finished",
        "{tag}: the log ends at the parking settlement: {last}"
    );
    assert!(
        !events.iter().any(|event| event["event"] == "run_finished"),
        "{tag}: the run died before it finished"
    );
    assert!(
        !paths.questions().exists(),
        "{tag}: a schema-4 run keeps its question in the log alone"
    );
    until_released(&repo, &run_id);
    assert!(
        !rundir::is_running(&paths.public),
        "{tag}: nothing holds the run"
    );

    let record = the_sole_open_question(&repo, &run_id);
    assert!(record.is_open(), "{tag}: nothing answered it: {record:?}");
    assert_eq!(record.question.kind, QuestionKind::Clarify, "{record:?}");
    ParkedTopologyRun {
        repo,
        run_id,
        source: SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
            TOPOLOGY_STUB_EDIT,
            0,
        ))),
        record,
        log,
        _tree: tree,
    }
}

pub(super) fn run_a_schema_4_run_killed_once_its_question_is_durable_parks_on_it_again_when_resumed()
 {
    let tag = "s4-killed-parked";
    let run = a_schema_4_run_killed_once_its_parking_settlement_is_durable(tag);

    a_resume_parks_on_the_logged_question_again(&run, tag);

    let paths = paths_of(&run.repo, &run.run_id);
    let events = events_in(&fs::read(paths.events()).expect("the log"));
    let last = events.last().expect("events");
    assert_eq!(
        last["event"], "run_finished",
        "{tag}: the resume closed the run: {last}"
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| event["event"] == "run_finished")
            .count(),
        1,
        "{tag}: the log finishes the run once"
    );
    assert!(
        !paths.questions().exists(),
        "{tag}: the resume made no questions directory"
    );
}

/// What the child's poisoned ambient cell reports in place of a join.
#[cfg(windows)]
const POISONED_AMBIENT: &str = "it could not be created (simulated by the schema 4 resume child)";

/// Where the child leaves its refusal: beside the repository, in the scratch
/// tree, outside the run's public directory and its private half.
#[cfg(windows)]
fn refusal_beside(repo: &Path) -> PathBuf {
    repo.with_file_name("refusal.txt")
}

#[cfg(windows)]
pub(super) fn run_schema_4_poisoned_ambient_resume_child() {
    let Ok(repo) = std::env::var("UPSTROKE_CRASH_REPO") else {
        return;
    };
    let repo = PathBuf::from(repo);
    assert!(
        crate::agent::proc::poison_ambient_for_tests(POISONED_AMBIENT),
        "the ambient cell was already spent, so this child measures nothing"
    );
    let run_id = rundir::latest_run(&repo).expect("the parent's run");
    let mut resume = resume_options(&repo, &run_id);
    resume.private_root = None;
    resume.interaction = Some(interaction::InteractionMode::Never);
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let before = crate::runner::host::containment_establishments();
    let refused =
        resume_with(&resume, &source).expect_err("a resume whose ambient join fails refuses");
    assert_eq!(
        crate::runner::host::containment_establishments(),
        before,
        "a containment was counted although the join failed: {refused}"
    );
    fs_write(refusal_beside(&repo), refused.to_string()).expect("the refusal, for the parent");
}

#[cfg(windows)]
pub(super) fn run_schema_4_ambient_job_join_error_resume() {
    let tag = "s4-ambient-join-error-resume";
    let run = a_parked_schema_4_run(tag);
    let paths = paths_of(&run.repo, &run.run_id);
    let private = private_dir_of(&run.repo, &run.run_id);
    let refusal = refusal_beside(&run.repo);
    let private_before = private_snapshot(&private);
    let public_before = private_snapshot(&paths.public);

    // Held while the child runs. A resume that went past its join would reach
    // this lease and name it in its refusal.
    let lease = WorktreeLock::acquire(&run.repo).expect("nothing holds the worktree lease");
    let temporary = run._tree.path().as_os_str();
    let ended = crate::workspace_manager::fixture::run_kill_child_within(
        SCHEMA_4_POISONED_AMBIENT_RESUME_CHILD,
        &[
            ("UPSTROKE_CRASH_REPO", run.repo.as_os_str()),
            ("TMPDIR", temporary),
            ("TMP", temporary),
            ("TEMP", temporary),
        ],
        KILL_CHILD_BOUND,
    );
    drop(lease);
    let Some(status) = ended else {
        panic!(
            "{tag}: the poisoned resume did not end within {KILL_CHILD_BOUND:?}, and was killed \
             and reaped"
        );
    };
    assert!(
        status.success(),
        "{tag}: the poisoned resume's own assertions failed: {status:?}"
    );
    let refused = fs::read_to_string(&refusal).expect("the child wrote its refusal");
    assert!(
        refused.contains("INV-18")
            && refused.contains(POISONED_AMBIENT)
            && refused.contains("No process was spawned"),
        "{tag}: the refusal is the containment step's, for the poisoned join: {refused}"
    );
    assert!(
        !refused.contains("already driving worktree"),
        "{tag}: the resume reached the lock the parent held before it joined: {refused}"
    );
    assert_eq!(
        fs::read(paths.events()).expect("the log"),
        run.log,
        "{tag}: the resume went on and appended: {refused}"
    );
    assert!(
        !paths.questions().exists(),
        "{tag}: the resume went on and made a questions directory: {refused}"
    );
    assert_eq!(
        private_snapshot(&private),
        private_before,
        "{tag}: the resume went on and wrote the run's private half: {refused}"
    );
    assert_eq!(
        private_snapshot(&paths.public),
        public_before,
        "{tag}: the resume went on and wrote the run's public directory: {refused}"
    );
    assert!(
        !rundir::is_running(&paths.public),
        "{tag}: nothing holds the run"
    );

    // Here, in the parent, the join works and the next resume converges.
    a_resume_parks_on_the_logged_question_again(&run, tag);
}

pub(super) fn run_a_schema_4_resume_is_contained_before_it_is_prepared() {
    let tag = "s4-contained-first";
    let run = a_parked_schema_4_run(tag);
    let paths = paths_of(&run.repo, &run.run_id);
    let plan = paths.plan_json();
    let frozen = fs::read(&plan).expect("the frozen plan");
    let mut spaced = frozen.clone();
    spaced.push(b' ');
    fs_write(&plan, &spaced).expect("the frozen plan, one space longer");

    let mut resume = resume_options(&run.repo, &run.run_id);
    resume.private_root = None;
    resume.interaction = Some(interaction::InteractionMode::Never);
    let before = crate::runner::host::containment_establishments();
    let refused = resume_with(&resume, &run.source)
        .expect_err("preparing the resume refuses a plan whose digest moved");
    let established = crate::runner::host::containment_establishments();
    let refused = refused.to_string();
    assert!(
        refused.contains("digests to"),
        "{tag}: the preparation refused the plan by its digest: {refused}"
    );
    assert_eq!(
        established,
        before + 1,
        "{tag}: the resume joined its ambient job once, before the preparation refused: \
         {refused}"
    );
    assert_eq!(
        fs::read(paths.events()).expect("the log"),
        run.log,
        "{tag}: the refused resume appended: {refused}"
    );

    fs_write(&plan, &frozen).expect("the frozen plan's own bytes");
    a_resume_parks_on_the_logged_question_again(&run, tag);
}

pub(super) fn run_a_schema_4_resume_reports_the_logged_question_whatever_its_payload_file_says() {
    let run = a_parked_schema_4_run("s4payload");
    // A payload file for the same question that disagrees with the log on
    // everything but the id, and claims an answer.
    let questions = paths_of(&run.repo, &run.run_id).questions();
    fs_create_dir_all(&questions).expect("the questions directory");
    let injected = QuestionRecord {
        question: Question {
            id: run.record.question.id.clone(),
            kind: QuestionKind::Unblock,
            affected_tasks: vec![TaskId("t2".to_owned())],
            context: "a payload file's own account of the question".to_owned(),
            options: vec!["an option only the payload file offers".to_owned()],
        },
        answer: Some(Answer::Answered {
            text: "an answer only the payload file holds".to_owned(),
        }),
    };
    assert_ne!(injected, run.record, "the file disagrees with the log");
    write_question_file(&questions, &injected).expect("the injected payload");
    let payload = question_payload(&run.repo, &run.run_id, &injected);
    let written = fs::read(&payload).expect("the injected payload's bytes");

    let mut resume = resume_options(&run.repo, &run.run_id);
    resume.private_root = None;
    resume.interaction = Some(interaction::InteractionMode::Never);
    let resumed = resume_with(&resume, &run.source).expect("the resume runs");
    until_released(&run.repo, &run.run_id);
    assert_eq!(
        resumed.outcome(),
        RunOutcome::Parked,
        "the logged question is still open, so the run parks again: {resumed:#?}"
    );
    assert_eq!(
        resumed.questions.as_slice(),
        std::slice::from_ref(&run.record),
        "the report names the question the log holds"
    );
    assert_eq!(
        the_sole_open_question(&run.repo, &run.run_id),
        run.record,
        "the log still holds the question open"
    );

    let log = fs::read(paths_of(&run.repo, &run.run_id).events()).expect("the log");
    let appended = log
        .strip_prefix(run.log.as_slice())
        .expect("the resume appended after the log it found");
    assert!(
        !String::from_utf8_lossy(appended)
            .lines()
            .any(|line| line.contains("\"question_answered\"")),
        "the file's answer was not taken as the question's"
    );

    assert_eq!(
        fs::read(&payload).expect("the injected payload"),
        written,
        "the injected payload is as the test wrote it"
    );
    let names: Vec<_> = fs::read_dir(&questions)
        .expect("the questions directory")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    assert_eq!(
        names,
        [payload.file_name().expect("a file name").to_owned()],
        "the directory holds the one injected file"
    );
}

fn a_parked_schema_4_run_killed_at_its_payload_write(
    phase: crate::topology::effects::HookPhase,
    tag: &str,
) -> ParkedTopologyRun {
    use crate::observations::{OBSERVATIONS_ENV, ObservationRecord};
    use crate::topology::effects::{
        EffectSiteId, EntryPhase, HookPhase, Observation, ResourceRow, ResumeAction, RunDirSite,
    };

    let site = EffectSiteId::RunDir(RunDirSite::WriteQuestionPayload);
    // The scratch tree's tag is short: the killed run keeps its temporary
    // files under the tree, and Windows bounds the path.
    let (tree_tag, entry, observed_phases, rows, action) = match phase {
        HookPhase::Before => (
            "s4-kill-before",
            EntryPhase::Before,
            vec![HookPhase::Before],
            vec![],
            ResumeAction::ResumeUnperformed,
        ),
        HookPhase::After => (
            "s4-kill-after",
            EntryPhase::After,
            vec![HookPhase::Before, HookPhase::After],
            vec![ResourceRow::R21],
            ResumeAction::AdoptPerformed,
        ),
        HookPhase::Point { .. } => panic!("the payload's coordinates are its two phases"),
    };
    let run = a_schema_4_run_killed_once_its_parking_settlement_is_durable(tree_tag);
    fs_create_dir_all(paths_of(&run.repo, &run.run_id).questions())
        .expect("the empty questions directory");
    let exports = run._tree.path().join("observations");
    fs_create_dir_all(&exports).expect("the child's export directory");
    let coordinate = format!("{phase:?}");
    let temporary = run._tree.path().as_os_str();
    let Some(killed) = crate::workspace_manager::fixture::run_kill_child_within(
        QUESTION_PAYLOAD_KILL_CHILD,
        &[
            ("UPSTROKE_CRASH_REPO", run.repo.as_os_str()),
            (
                "UPSTROKE_TEST_KILL_COORDINATE",
                std::ffi::OsStr::new(&coordinate),
            ),
            ("TMPDIR", temporary),
            ("TMP", temporary),
            ("TEMP", temporary),
            (OBSERVATIONS_ENV, exports.as_os_str()),
        ],
        KILL_CHILD_BOUND,
    ) else {
        panic!(
            "{tag}: the payload writer armed at the {phase} phase did not end within \
             {KILL_CHILD_BOUND:?}, and was killed and reaped"
        );
    };
    assert!(
        crate::workspace_manager::fixture::died_by_abort(&killed),
        "{tag}: the payload writer must die at the {phase} phase: {killed:?}"
    );

    let exported: Vec<PathBuf> = fs::read_dir(&exports)
        .expect("the child's export directory")
        .map(|entry| entry.expect("an entry").path())
        .collect();
    let [export] = exported.as_slice() else {
        panic!("{tag}: the child exported exactly one file: {exported:?}");
    };
    let record: ObservationRecord =
        serde_json::from_slice(&fs::read(export).expect("the export's bytes"))
            .expect("the export is an observation record");
    assert_eq!(
        record.test, QUESTION_PAYLOAD_KILL_CHILD,
        "{tag}: the export names the child"
    );
    let at_the_site: Vec<&Observation> = record
        .observed
        .iter()
        .filter(|seen| seen.site == site)
        .collect();
    let expected: Vec<Observation> = observed_phases
        .into_iter()
        .map(|phase| Observation {
            site,
            phase,
            count: 1,
        })
        .collect();
    assert_eq!(
        at_the_site,
        expected.iter().collect::<Vec<_>>(),
        "{tag}: the child reached `{site}` up to the {phase} phase, once each"
    );
    if let Ok(suite) = std::env::var(OBSERVATIONS_ENV) {
        fs_copy(
            export,
            Path::new(&suite).join(export.file_name().expect("the export's file name")),
        )
        .expect("the export joins the suite's observations");
    }

    let semantics = site.semantics(entry);
    assert_eq!(
        semantics.rows, rows,
        "{tag}: the rows the authority tables for `{site}` ({phase})"
    );
    assert_eq!(
        semantics.action, action,
        "{tag}: the action the authority tables for `{site}` ({phase})"
    );

    assert_eq!(
        fs::read(paths_of(&run.repo, &run.run_id).events()).expect("the log"),
        run.log,
        "{tag}: the killed payload write appended nothing to the log"
    );
    until_released(&run.repo, &run.run_id);
    assert!(
        !rundir::is_running(&paths_of(&run.repo, &run.run_id).public),
        "{tag}: nothing holds the run"
    );
    run
}

fn a_resume_parks_on_the_logged_question_again(run: &ParkedTopologyRun, tag: &str) {
    let mut resume = resume_options(&run.repo, &run.run_id);
    resume.private_root = None;
    resume.interaction = Some(interaction::InteractionMode::Never);
    let resumed = resume_with(&resume, &run.source).expect("the resume runs");
    until_released(&run.repo, &run.run_id);
    assert_eq!(
        resumed.outcome(),
        RunOutcome::Parked,
        "{tag}: the logged question is still open, so the run parks again: {resumed:#?}"
    );
    assert_eq!(
        resumed.questions.as_slice(),
        std::slice::from_ref(&run.record),
        "{tag}: the report names the question the log holds"
    );
    assert_eq!(
        the_sole_open_question(&run.repo, &run.run_id),
        run.record,
        "{tag}: the log still holds the question open"
    );
    let rendered = crate::status::render(&replay_of(&run.repo, &run.run_id));
    let answer = format!("upstroke answer {}", run.record.question.id.as_str());
    assert!(
        rendered.contains(&answer),
        "{tag}: the status tells the operator to run `{answer}`: {rendered}"
    );

    let log = fs::read(paths_of(&run.repo, &run.run_id).events()).expect("the log");
    let appended = log
        .strip_prefix(run.log.as_slice())
        .expect("the resume appended after the log it found");
    let kinds: Vec<String> = String::from_utf8_lossy(appended)
        .lines()
        .map(|line| {
            let event: serde_json::Value = serde_json::from_str(line).expect("an event");
            event["event"].as_str().expect("an event kind").to_owned()
        })
        .collect();
    assert!(
        kinds.iter().any(|kind| kind == "run_resumed"),
        "{tag}: the resume recorded itself: {kinds:?}"
    );
    for absent in [
        "question_raised",
        "question_answered",
        "task_dispatched",
        "attempt_started",
        "attempt_finished",
    ] {
        assert!(
            !kinds.iter().any(|kind| kind == absent),
            "{tag}: the resume appended no `{absent}`: {kinds:?}"
        );
    }
    assert!(
        !rundir::is_running(&paths_of(&run.repo, &run.run_id).public),
        "{tag}: nothing holds the run"
    );
}

pub(super) fn run_a_kill_before_a_parked_questions_payload_write_recovers_the_question_from_the_log_without_a_file()
 {
    let tag = "s4-payload-kill-before";
    let run = a_parked_schema_4_run_killed_at_its_payload_write(
        crate::topology::effects::HookPhase::Before,
        tag,
    );
    let questions = paths_of(&run.repo, &run.run_id).questions();
    let payload = question_payload(&run.repo, &run.run_id, &run.record);
    assert_eq!(
        fs::read(&payload)
            .expect_err("the kill came before the payload was written")
            .kind(),
        std::io::ErrorKind::NotFound,
        "{tag}: no payload at {}",
        payload.display()
    );
    assert_eq!(
        fs::read_dir(&questions)
            .expect("the questions directory")
            .count(),
        0,
        "{tag}: the questions directory is empty"
    );

    a_resume_parks_on_the_logged_question_again(&run, tag);

    assert_eq!(
        fs::read_dir(&questions)
            .expect("the questions directory")
            .count(),
        0,
        "{tag}: the resume made no payload file"
    );
}

pub(super) fn run_a_kill_after_a_parked_questions_payload_write_retains_the_file_and_recovers_the_question_from_the_log()
 {
    let tag = "s4-payload-kill-after";
    let run = a_parked_schema_4_run_killed_at_its_payload_write(
        crate::topology::effects::HookPhase::After,
        tag,
    );
    let questions = paths_of(&run.repo, &run.run_id).questions();
    let files: Vec<PathBuf> = fs::read_dir(&questions)
        .expect("the questions directory")
        .map(|entry| entry.expect("an entry").path())
        .collect();
    let [file] = files.as_slice() else {
        panic!("{tag}: the killed write left one file: {files:?}");
    };
    let stem = crate::util::filename_component(run.record.question.id.as_str());
    assert_eq!(
        file.file_stem(),
        Some(std::ffi::OsStr::new(&stem)),
        "{tag}: the file is named for the question"
    );
    let left = fs::read(file).expect("the payload's bytes");
    let written: QuestionRecord =
        serde_json::from_slice(&left).expect("the payload is a question record");
    assert_eq!(
        written, run.record,
        "{tag}: the payload holds the logged question"
    );

    a_resume_parks_on_the_logged_question_again(&run, tag);

    let after: Vec<PathBuf> = fs::read_dir(&questions)
        .expect("the questions directory")
        .map(|entry| entry.expect("an entry").path())
        .collect();
    assert_eq!(&after, &files, "{tag}: the directory holds the one file");
    assert_eq!(
        fs::read(file).expect("the payload"),
        left,
        "{tag}: the resume left the payload's bytes alone"
    );
}

pub(super) fn run_a_schema_4_question_with_a_payload_file_takes_its_answer_from_the_runs_answer_file()
 {
    let tag = "s4-payload-answer-file";
    let run = a_parked_schema_4_run_killed_at_its_payload_write(
        crate::topology::effects::HookPhase::After,
        tag,
    );
    let paths = paths_of(&run.repo, &run.run_id);
    let id = run.record.question.id.as_str();
    let payload = question_payload(&run.repo, &run.run_id, &run.record);
    let left = fs::read(&payload).expect("the payload the killed write left");
    let log = fs::read(paths.events()).expect("the log");
    let answers = paths.public.join("answers");

    let shown = crate::answer::show(&run.repo, id)
        .expect_err("the id names a payload file and a logged question");
    let submitted = submit_answer(
        &run.repo,
        id,
        crate::answer::Reply::Text("the first format".to_owned()),
    )
    .expect_err("the id names a payload file and a logged question");
    for refused in [shown.to_string(), submitted.to_string()] {
        assert!(
            refused.contains(id) && refused.contains("cannot say which run it is for"),
            "{tag}: the refusal names the id and why: {refused}"
        );
    }
    assert!(!answers.exists(), "{tag}: the refusals wrote no answer");
    assert_eq!(
        fs::read(&payload).expect("the payload"),
        left,
        "{tag}: the refusals left the payload alone"
    );
    assert_eq!(
        fs::read(paths.events()).expect("the log"),
        log,
        "{tag}: the refusals appended nothing"
    );

    fs_create_dir_all(&answers).expect("the run's answers directory");
    write_answer_file(
        &answers,
        &run.record.question.id,
        &interaction::AnswerRecord::unattributed(Answer::Answered {
            text: "the first format".to_owned(),
        }),
    )
    .expect("the answer is delivered");
    let answer_path = interaction::answer_path(&answers, &run.record.question.id);
    let delivered = fs::read(&answer_path).expect("the answer's bytes");

    let mut resume = resume_options(&run.repo, &run.run_id);
    resume.private_root = None;
    let resumed = resume_with(&resume, &run.source).expect("the resume runs");
    until_released(&run.repo, &run.run_id);
    assert_eq!(
        resumed.outcome(),
        RunOutcome::Complete,
        "{tag}: the answer file un-parks the task: {resumed:#?}"
    );

    let after = fs::read(paths.events()).expect("the log");
    let appended = after
        .strip_prefix(log.as_slice())
        .expect("the resume appended after the log it found");
    let answered: Vec<serde_json::Value> = String::from_utf8_lossy(appended)
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).expect("an event"))
        .filter(|event| event["event"] == "question_answered")
        .collect();
    let [answered] = answered.as_slice() else {
        panic!("{tag}: the resume answered the question once: {answered:?}");
    };
    assert_eq!(
        answered["data"]["question"], id,
        "{tag}: the answer is for the parked question"
    );
    let observed = crate::engine::topology::observe::observe(&run.repo, &run.run_id)
        .expect("the observer reads the run")
        .expect("a schema-4 log");
    assert!(
        observed.open_questions().is_empty(),
        "{tag}: no question is open"
    );
    assert_eq!(
        fs::read(&answer_path).expect("the answer file"),
        delivered,
        "{tag}: the resume left the answer file alone"
    );
    assert_eq!(
        fs::read(&payload).expect("the payload"),
        left,
        "{tag}: the resume left the payload alone"
    );
}
