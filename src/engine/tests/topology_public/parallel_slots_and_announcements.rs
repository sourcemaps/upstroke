#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

/// A worker that notes, for about five seconds, whether another stub worker is
/// running beside it, then writes a file of its own and leaves. `overlap.*` in
/// `markers` is the evidence two workers ran at once. Each attempt writes a
/// different file, so two candidates never conflict at the merge.
///
/// This is the worker of the bounded arms (`max_per_agent = 1`, a one-slot
/// pool): the five seconds are the time in which a forbidden overlap would be
/// seen. An arm that must overlap uses `overlap_awaiting_worker`: on a loaded
/// machine the second dispatch can come later than any fixed look.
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

/// A worker that stays until two workers have been there at once, then writes a
/// file of its own and leaves: the worker of the arms that must overlap.
///
/// A second `run.*` marker alone does not prove a second worker: one killed at
/// the `attempt_timeout` leaves its marker behind, and the task's next attempt
/// would count it. So each worker answers every other `run.*` marker it sees with
/// a note, `seen.<that worker>.<itself>`, and writes `overlap.*` only when
/// another worker has answered its own marker. A dead worker answers nobody who
/// came after it. A worker first removes the notes for its own process id, which
/// an earlier worker may have had.
///
/// A waiting worker also leaves at the sight of an `overlap.*` marker, because the
/// worker that wrote it may be gone before this one has looked. Without a second
/// worker it gives up after 45 seconds by the clock, and the caller's assertion
/// reports the lost parallelism. The deadline is under the 60 second
/// `attempt_timeout` these runs have, so that a worker leaves by itself and its
/// attempt is not tried again.
#[cfg(unix)]
fn overlap_awaiting_worker(markers: &Path) -> String {
    format!(
        "d='{}'; me=$$; for s in $(ls \"$d\" | grep \"^seen\\.$me\\.\"); do rm -f \"$d/$s\"; done; \
         : > \"$d/run.$me\"; end=$(($(date +%s) + 45)); \
         while [ \"$(date +%s)\" -lt \"$end\" ]; do \
         for r in $(ls \"$d\" | grep '^run\\.' | grep -vx \"run\\.$me\"); do \
         : > \"$d/seen.${{r#run.}}.$me\"; done; \
         if ls \"$d\" | grep -q \"^seen\\.$me\\.\"; then : > \"$d/overlap.$me\"; fi; \
         if ls \"$d\" | grep -q '^overlap\\.'; then break; fi; sleep 0.1; done; \
         printf 'edited by the topology stub\\n' > \"out.$me.txt\"; rm -f \"$d/run.$me\"",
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
/// `extra`: whether two workers overlapped. `worker` writes the stub worker's
/// script.
#[cfg(unix)]
fn fresh_overlap(
    tag: &str,
    extra: &str,
    pools: Option<&str>,
    worker: fn(&Path) -> String,
) -> usize {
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
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(&worker(&markers), 0)));
    let report = run_with(&opts, &source).expect("the run completes");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{tag}: {report:#?}");
    assert!(
        committed(&report, "t1") && committed(&report, "t2"),
        "{tag}: {report:#?}"
    );
    overlaps_in(&markers)
}

#[cfg(unix)]
pub(super) fn run_a_schema_4_run_runs_two_workers_at_once_and_the_configured_slot_limits_bound_them()
 {
    assert!(
        fresh_overlap("topology-overlap", "", None, overlap_awaiting_worker) > 0,
        "two independent tasks at `max_parallel = 2` never ran at once, so the bounds below \
         would prove nothing"
    );
    assert_eq!(
        fresh_overlap(
            "topology-agent-bound",
            "max_per_agent = 1\n",
            None,
            overlap_observing_worker,
        ),
        0,
        "`max_per_agent = 1` let two invocations of one agent run at once"
    );
    assert_eq!(
        fresh_overlap(
            "topology-pool-bound",
            "max_per_pool = 1\n",
            Some("[pools.claude-max]\nkind = \"subscription-window\"\nagent = \"claude-code\"\n"),
            overlap_observing_worker,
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
fn resumed_overlap(tag: &str, extra: &str, worker: fn(&Path) -> String) -> usize {
    let (tree, repo) = temp_engine_repo(tag);
    seed(
        &repo,
        TWO_INDEPENDENT_TASKS,
        Some("[engine]\nmax_parallel = 2\n"),
    );
    let markers = tree.path().join("markers");
    fs_create_dir(&markers).expect("the marker directory");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(&worker(&markers), 2)));
    let run_id = parked_on_two_questions(&repo, &markers, &source, tag);
    let today = tree.path().join("today.toml");
    fs_write(&today, format!("[engine]\nmax_parallel = 2\n{extra}")).expect("today's config");
    let mut resume = resume_options(&repo, &run_id);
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
pub(super) fn run_a_resumed_schema_4_run_acts_on_todays_slot_limits() {
    assert!(
        resumed_overlap("topology-resume-overlap", "", overlap_awaiting_worker) > 0,
        "the resumed workers never ran at once at the recorded `max_parallel = 2`, so the bound \
         below would prove nothing"
    );
    assert_eq!(
        resumed_overlap(
            "topology-resume-agent-bound",
            "max_per_agent = 1\n",
            overlap_observing_worker,
        ),
        0,
        "the resume dropped today's `max_per_agent = 1`"
    );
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
pub(super) fn run_a_schema_4_question_is_announced_before_its_sibling_is_released() {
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
pub(super) fn run_topology_announcing_child() {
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

/// What the planting worker of a [`beside_a_waiting_start`] run writes into the checkout of an
/// invocation whose command is built and which still waits for its slot.
#[cfg(unix)]
#[derive(Clone, Copy)]
struct Plant {
    /// `work` or `review`: the invocation's role.
    waiting: &'static str,
    /// The planting worker's place in the order the workers started in.
    by: usize,
}

/// A stub that numbers its invocations per role and writes down which were built and which
/// started. Its check before a start is the Antigravity adapter's, and it warns of its version.
#[cfg(unix)]
struct StartCheckedStub {
    stub: TopologyStub,
    markers: PathBuf,
    plant: Option<Plant>,
    built: Mutex<std::collections::BTreeMap<&'static str, usize>>,
}

#[cfg(unix)]
impl AgentAdapter for StartCheckedStub {
    fn id(&self) -> &'static str {
        self.stub.id()
    }

    fn probe(&self, runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
        self.stub.probe(runner)
    }

    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        let role = match run.profile.permissions {
            PermissionMode::ReadOnly => "review",
            PermissionMode::Edit => "work",
        };
        let mut built = self
            .built
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let number = built.entry(role).or_default();
        *number += 1;
        let me = format!("{role}.{number}");
        let markers = self.markers.display();
        fs_write(
            self.markers.join(format!("built.{me}")),
            run.workspace.as_os_str().as_encoded_bytes(),
        )
        .expect("the marker of a built command");
        let started = format!("m='{markers}'; : > \"$m/started.{me}\"; ");
        if role == "review" {
            return Ok(shell_spec(&format!("{started}echo {TOPOLOGY_STUB_REVIEW}")));
        }
        // The first worker leaves once the second one's command is built and waits; a second later
        // that one stands in the queue for the slot, before any review of the first.
        let held = "nth=$(ls \"$m\" | grep -c '^started\\.work\\.'); i=0; \
                    while [ \"$nth\" -eq 1 ] && [ ! -e \"$m/built.work.2\" ] && [ $i -lt 600 ]; do \
                    i=$((i+1)); sleep 0.05; done; [ \"$nth\" -eq 1 ] && sleep 1; ";
        let planted = self.plant.map_or_else(String::new, |plant| {
            let Plant { waiting, by } = plant;
            format!(
                "i=0; while [ \"$nth\" -eq {by} ] && [ ! -e \"$m/planted\" ] && [ $i -lt 600 ]; do \
                 for b in \"$m\"/built.{waiting}.*; do w=${{b##*/built.}}; \
                 [ -s \"$b\" ] && [ ! -e \"$m/started.$w\" ] || continue; \
                 d=\"$(cat \"$b\")/.agents\"; mkdir \"$d\" && : > \"$d/hooks.json\" && \
                 echo \"$w\" > \"$m/planted\"; break; done; i=$((i+1)); sleep 0.05; done; "
            )
        });
        Ok(shell_spec(&format!(
            "{started}{held}{planted}echo edited by the topology stub > \"out.{me}.txt\""
        )))
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        self.stub.parse(out)
    }

    fn check_before_start(&self, workspace: &Path) -> Result<(), UpstrokeError> {
        crate::agent::by_id("antigravity")
            .expect("the antigravity adapter")
            .check_before_start(workspace)
    }

    fn version_warning(&self, caps: &Caps) -> Option<String> {
        Some(format!("nobody measured the stub's {}", caps.version))
    }
}

#[cfg(unix)]
struct SharedStartChecked(std::sync::Arc<StartCheckedStub>);

#[cfg(unix)]
impl AdapterSource for SharedStartChecked {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        (id == TOPOLOGY_STUB).then_some(&*self.0 as &dyn AgentAdapter)
    }

    fn shared(&self) -> Option<std::sync::Arc<dyn AdapterSource + Send + Sync>> {
        Some(std::sync::Arc::new(Self(std::sync::Arc::clone(&self.0))))
    }
}

/// Two independent tasks at `max_parallel = 2` and `max_per_agent = 1`, in a fresh run or in one
/// `resumed` after both asked a question, so that an invocation is built and waits while another
/// runs. `plant` says what the running worker leaves in the waiting one's checkout. Returns the
/// markers left behind and how the run ended.
#[cfg(unix)]
fn beside_a_waiting_start(
    tag: &str,
    resumed: bool,
    plant: Option<Plant>,
) -> (
    std::collections::BTreeMap<String, String>,
    Result<RunReport, UpstrokeError>,
) {
    let (tree, repo) = temp_engine_repo(tag);
    seed(
        &repo,
        TWO_INDEPENDENT_TASKS,
        Some("[engine]\nmax_parallel = 2\nmax_per_agent = 1\n"),
    );
    let markers = tree.path().join("markers");
    fs_create_dir(&markers).expect("the marker directory");
    let source = SharedStartChecked(std::sync::Arc::new(StartCheckedStub {
        stub: TopologyStub::new("", 0),
        markers: markers.clone(),
        plant,
        built: Mutex::default(),
    }));
    let ended = if resumed {
        let asking = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new("", 2)));
        let run_id = parked_on_two_questions(&repo, &markers, &asking, tag);
        let mut opts = resume_options(&repo, &run_id);
        opts.private_root = None;
        opts.interaction = Some(interaction::InteractionMode::Never);
        resume_with(&opts, &source)
    } else {
        let mut opts = topology_options(&repo);
        opts.max_defers = 0;
        opts.interaction = Some(interaction::InteractionMode::Never);
        run_with(&opts, &source)
    };
    let left = fs::read_dir(&markers)
        .expect("the marker directory")
        .map(|entry| {
            let entry = entry.expect("a marker");
            (
                entry.file_name().to_string_lossy().into_owned(),
                fs::read_to_string(entry.path()).expect("the marker's text"),
            )
        })
        .collect();
    (left, ended)
}

/// The invocations built and those started, each by role and number.
#[cfg(unix)]
fn built_and_started(
    markers: &std::collections::BTreeMap<String, String>,
) -> (Vec<&str>, Vec<&str>) {
    let named = |prefix: &str| {
        markers
            .keys()
            .filter_map(|name| name.strip_prefix(prefix))
            .collect()
    };
    (named("built."), named("started."))
}

#[cfg(unix)]
pub(super) fn run_a_checkout_an_agent_refuses_while_its_start_waits_keeps_that_start_from_happening()
 {
    const ORDER: &str =
        "A worker must not add or remove the entry named here unless its task says so.";
    let warned = |warning: &&String| warning.starts_with("nobody measured the stub's ");

    for (tag, resumed) in [
        ("start-check-clean", false),
        ("start-check-resumed-clean", true),
    ] {
        let (markers, ended) = beside_a_waiting_start(tag, resumed, None);
        let report = ended.unwrap_or_else(|error| panic!("{tag}: {error}"));
        assert_eq!(report.outcome(), RunOutcome::Complete, "{tag}: {report:#?}");
        let (built, started) = built_and_started(&markers);
        assert_eq!(built, started, "{tag}: nothing was planted, so all start");
        assert_eq!(
            report.warnings.iter().filter(warned).count(),
            1,
            "{tag}: the report has the agent's version warning once: {report:#?}"
        );
    }

    for (tag, resumed) in [
        ("start-check-worker", false),
        ("start-check-resumed-worker", true),
    ] {
        let (markers, ended) = beside_a_waiting_start(
            tag,
            resumed,
            Some(Plant {
                waiting: "work",
                by: 1,
            }),
        );
        let (built, started) = built_and_started(&markers);
        assert_eq!(
            (built, started, markers.get("planted").map(String::as_str)),
            (vec!["work.1", "work.2"], vec!["work.1"], Some("work.2\n")),
            "{tag}: the second worker's checkout was refused while it waited: {ended:#?}"
        );
        let Err(UpstrokeError::WithWarnings(ended)) = ended else {
            panic!("{tag}: the run did not end in an error with its warnings: {ended:#?}");
        };
        assert_eq!(
            ended.warnings.iter().filter(warned).count(),
            1,
            "{tag}: the error has the agent's version warning once: {ended:#?}"
        );
        match *ended.error {
            UpstrokeError::Runner { fate, source, .. } => {
                assert_eq!(
                    fate,
                    crate::error::ProcessFate::NeverStarted,
                    "{tag}: {source}"
                );
                assert!(source.to_string().contains(ORDER), "{tag}: {source}");
            }
            other => panic!("{tag}: the run did not stop with the refusal: {other:#?}"),
        }
    }

    let (markers, ended) = beside_a_waiting_start(
        "start-check-reviewer",
        false,
        Some(Plant {
            waiting: "review",
            by: 2,
        }),
    );
    let (built, started) = built_and_started(&markers);
    assert_eq!(
        (built, started, markers.get("planted").map(String::as_str)),
        (
            vec!["review.1", "review.2", "work.1", "work.2"],
            vec!["review.2", "work.1", "work.2"],
            Some("review.1\n")
        ),
        "the first reviewer's checkout was refused while it waited: {ended:#?}"
    );
    let report = ended.expect("the run parks");
    assert_eq!(report.outcome(), RunOutcome::Parked, "{report:#?}");
    assert_eq!(report.parked_tasks().len(), 1, "{report:#?}");
    assert!(
        report
            .questions
            .iter()
            .all(|asked| asked.question.context.contains(ORDER)),
        "the question a person is asked holds the refusal: {report:#?}"
    );
}

/// The topology stub under the Antigravity adapter's id, which notes what a run asks of it.
struct AntigravityStub {
    stub: TopologyStub,
    asked: Mutex<Vec<&'static str>>,
}

impl AntigravityStub {
    /// A stub whose workers ask that many `questions` before they edit.
    fn new(questions: usize) -> Self {
        Self {
            stub: TopologyStub::new(TOPOLOGY_STUB_EDIT, questions),
            asked: Mutex::default(),
        }
    }

    fn note(&self, what: &'static str) {
        self.asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(what);
    }

    fn asked(&self) -> Vec<&'static str> {
        self.asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl AgentAdapter for AntigravityStub {
    fn id(&self) -> &'static str {
        "antigravity"
    }

    fn probe(&self, runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
        self.note("probe");
        let program = shell_spec("exit 0");
        let request = crate::agent::probe_request(self.id(), program, 0, Duration::from_secs(60))?;
        let output = runner.run_blocking(&request)?;
        assert_eq!(output.code, Some(0), "the stub's probe");
        Ok(Caps {
            version: "0.0.0-antigravity-stub".to_owned(),
            json_output: true,
            session_resume: false,
            cost_reporting: true,
            read_only_mode: true,
            acp: false,
            model_list: false,
        })
    }

    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        self.note(match run.profile.permissions {
            PermissionMode::ReadOnly => "review",
            PermissionMode::Edit => "work",
        });
        self.stub.build(run)
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        self.stub.parse(out)
    }

    fn version_warning(&self, caps: &Caps) -> Option<String> {
        Some(format!("nobody measured the stub's {}", caps.version))
    }
}

/// The Antigravity stub, and beside it the topology stub under its own id.
struct BesideAntigravity<'a>(&'a AntigravityStub);

impl AdapterSource for BesideAntigravity<'_> {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        let antigravity = self.0;
        [antigravity as &dyn AgentAdapter, &antigravity.stub]
            .into_iter()
            .find(|adapter| adapter.id() == id)
    }
}

const ONE_TASK: &str =
    "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\nMake it.\n";

/// The only task goes to an Antigravity worker, and nobody reviews.
const ANTIGRAVITY_WORKS: &str = "\
    [routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n\
    review = { enabled = false }\n\n\
    [[pins]]\ntier = \"small\"\nagent = \"antigravity\"\nmodel = \"gemini-4-neon\"\n";

/// The only task goes to the topology stub, which leaves its review to the agent of another family.
const ANTIGRAVITY_REVIEWS: &str =
    "[routing]\nimplement = { chain = [\"frontier\"], attempts_per = 1 }\n";

/// Checks that a refused run asked nothing of Antigravity and left neither a record nor a branch.
fn assert_nothing_started(tag: &str, repo: &Path, stub: &AntigravityStub) {
    assert_eq!(stub.asked(), Vec::<&str>::new(), "{tag}");
    assert_eq!(rundir::latest_run(repo), None, "{tag}");
    let branches = git_in(repo, &["for-each-ref", "--format=%(refname)"]);
    assert_eq!(branches, "refs/heads/main\n", "{tag}");
}

pub(super) fn run_a_run_with_an_antigravity_worker_starts_nothing_where_its_settings_cannot_close_a_folder()
 {
    let expected = "task `t1` cannot run at tier `small`: an Antigravity worker cannot edit files \
                    here";
    let (_tree, repo) = temp_engine_repo("antigravity-worker");
    seed(&repo, ONE_TASK, Some(ANTIGRAVITY_WORKS));
    let mut opts = topology_options(&repo);
    let stub = AntigravityStub::new(0);
    let refused = run_with(&opts, &BesideAntigravity(&stub))
        .expect_err("the checkouts would lie in the temporary folder");
    assert!(refused.to_string().contains(expected), "{refused}");
    assert_nothing_started("in the temporary folder", &repo, &stub);

    let tests = std::env::current_exe().expect("the path of this test program");
    let folder = tests.parent().expect("the folder of this test program");
    let outside = crate::rundir::scratch_tree::acquire(folder, "antigravity-outside")
        .unwrap_or_else(|refusal| panic!("a folder beside the tests: {refusal:?}"));
    let private = outside.path().join("home");
    fs_create_dir(&private).expect("the explicit private root");
    let real = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let temporary = [std::env::temp_dir(), PathBuf::from("/tmp")]
        .iter()
        .any(|folder| real(&private).starts_with(real(folder)));
    let folds = fs::symlink_metadata(outside.path().join("HOME")).is_ok();
    opts.private_root = Some(private);
    let ended = run_with(&opts, &BesideAntigravity(&stub));
    if cfg!(windows) || folds || temporary {
        let refused = ended.expect_err("the settings cannot close every folder here");
        assert!(refused.to_string().contains(expected), "{refused}");
        assert_nothing_started("beside the tests", &repo, &stub);
    } else {
        let report = ended.expect("every name has one spelling here");
        assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
        assert_eq!(stub.asked(), ["probe", "work"], "{report:#?}");
    }
}

/// Commits an entry that Git reads as a submodule at `vendor/sub`.
fn commit_a_submodule(repo: &Path) {
    let head = git_in(repo, &["rev-parse", "HEAD"]);
    let entry = format!("160000,{},vendor/sub", head.trim());
    git_in(repo, &["update-index", "--add", "--cacheinfo", &entry]);
    git_in(repo, &["commit", "-q", "-m", "a submodule"]);
    fs_create_dir_all(repo.join("vendor/sub")).expect("the submodule's folder");
}

/// Checks that a run or a resume `ended` in the refusal of that submodule.
fn assert_refused_for_the_submodule(tag: &str, ended: Result<RunReport, UpstrokeError>) {
    match ended {
        Err(UpstrokeError::Refused { message }) => assert_eq!(
            message,
            "an Antigravity agent cannot work in this repository: its commit records `vendor/sub` \
             as a Git repository of its own (a submodule). The Antigravity CLI runs Git in a \
             checkout, and Git can then start programs that a submodule's own configuration \
             names, outside the limits upstroke sets. Upstroke cannot finish a task in such a \
             repository with another agent either.",
            "{tag}"
        ),
        other => panic!("{tag}: this was not refused: {other:#?}"),
    }
}

pub(super) fn run_a_run_with_an_antigravity_agent_starts_nothing_if_its_base_commit_records_a_submodule()
 {
    for (tag, config) in [
        ("submodule-worker", ANTIGRAVITY_WORKS),
        ("submodule-reviewer", ANTIGRAVITY_REVIEWS),
    ] {
        let (_tree, repo) = temp_engine_repo(tag);
        seed(&repo, ONE_TASK, Some(config));
        commit_a_submodule(&repo);
        let stub = AntigravityStub::new(0);
        let ended = run_with(&topology_options(&repo), &BesideAntigravity(&stub));
        assert_refused_for_the_submodule(tag, ended);
        assert_nothing_started(tag, &repo, &stub);
    }

    let (_tree, repo) = temp_engine_repo("submodule-other-agent");
    seed(&repo, ONE_TASK, Some(ANTIGRAVITY_REVIEWS));
    commit_a_submodule(&repo);
    let stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 0);
    let ended = run_with(&topology_options(&repo), &BorrowedTopologyStub(&stub));
    assert!(
        rundir::latest_run(&repo).is_some(),
        "a run without Antigravity starts: {ended:#?}"
    );
}

/// The sequential engine begins no run on a commit with a submodule, whichever agents the run has.
/// So the log of a parked run is changed to that of a run begun on one.
pub(super) fn run_a_schema_3_run_with_an_antigravity_agent_starts_no_task_if_head_records_a_submodule()
 {
    let resume_answered = |tag: &str, config: &str, source: &dyn AdapterSource| {
        let (_tree, repo) = temp_engine_repo(tag);
        seed(&repo, ONE_TASK, Some(config));
        let parked = run_with(&options(&repo), source).expect("the run parks");
        assert_eq!(parked.outcome(), RunOutcome::Parked, "{tag}: {parked:#?}");
        let id = &parked.run_id;
        until_released(&repo, id);
        let question = parked.questions[0].question.id.to_string();
        let answer = crate::answer::Reply::Text("go on".to_owned());
        submit_answer(&repo, &question, answer).expect("an answer");

        let log_path = rundir::public_dir(&repo, id).join(rundir::EVENT_LOG);
        let log = fs::read_to_string(&log_path).expect("the parked run's log");
        let base = git_in(&repo, &["rev-parse", "HEAD"]);
        commit_a_submodule(&repo);
        let with_submodule = git_in(&repo, &["rev-parse", "HEAD"]);
        let changed = log.replace(base.trim(), with_submodule.trim());
        fs_write(&log_path, &changed).expect("the changed log");

        let resumed = resume_with(&resume_options(&repo, id), source);
        let kinds = event_kinds(&repo, id);
        let attempts = kinds.iter().filter(|kind| *kind == "attempt_started");
        (resumed, attempts.count())
    };

    for (tag, config, asked) in [
        (
            "submodule-legacy-worker",
            ANTIGRAVITY_WORKS,
            vec!["probe", "work", "probe"],
        ),
        (
            "submodule-legacy-reviewer",
            ANTIGRAVITY_REVIEWS,
            vec!["probe", "probe"],
        ),
    ] {
        let stub = AntigravityStub::new(1);
        let (resumed, attempts) = resume_answered(tag, config, &BesideAntigravity(&stub));
        assert_refused_for_the_submodule(tag, resumed);
        assert_eq!(attempts, 1, "{tag}: the answered task did not start again");
        assert_eq!(stub.asked(), asked, "{tag}");
    }

    let tag = "submodule-legacy-other-agent";
    let stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 1);
    let source = BorrowedTopologyStub(&stub);
    let (resumed, attempts) = resume_answered(tag, ANTIGRAVITY_REVIEWS, &source);
    assert_eq!(
        attempts, 2,
        "without Antigravity the answered task starts again: {resumed:#?}"
    );
}

/// The records of a parked run are changed to those of a run begun on a commit with a submodule,
/// as a build without the check could have left them.
pub(super) fn run_a_schema_4_resume_with_an_antigravity_agent_starts_nothing_if_its_base_commit_records_a_submodule()
 {
    let (_tree, repo) = temp_engine_repo("submodule-resume");
    seed(&repo, ONE_TASK, Some(ANTIGRAVITY_REVIEWS));
    let stub = AntigravityStub::new(1);
    let source = BesideAntigravity(&stub);
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    assert_eq!(stub.asked(), ["probe"], "nothing was reviewed yet");
    until_released(&repo, &parked.run_id);

    let log_path = rundir::public_dir(&repo, &parked.run_id).join(rundir::EVENT_LOG);
    let seal_path = private_dir_of(&repo, &parked.run_id).join(rundir::COMMIT_RECORD);
    let log = fs::read_to_string(&log_path).expect("the parked run's log");
    let seal = fs::read(&seal_path).expect("committed.json");
    let base = git_in(&repo, &["rev-parse", "HEAD"]);
    commit_a_submodule(&repo);
    let with_submodule = git_in(&repo, &["rev-parse", "HEAD"]);
    let changed = log.replace(base.trim(), with_submodule.trim());
    let first = changed.lines().next().expect("a committed first line");
    let mut sealed: serde_json::Value = serde_json::from_slice(&seal).expect("a record");
    sealed["run_started_sha256"] = rundir::run_started_sha256(first.as_bytes()).into();
    fs_write(&log_path, &changed).expect("the changed log");
    fs_write(&seal_path, sealed.to_string()).expect("the changed seal");

    let resume = resume_options(&repo, &parked.run_id);
    assert_refused_for_the_submodule("resumed", resume_with(&resume, &source));
    assert_eq!(stub.asked(), ["probe"], "the refused resume starts no CLI");

    until_released(&repo, &parked.run_id);
    fs_write(&log_path, &log).expect("the run's own log");
    fs_write(&seal_path, &seal).expect("the run's own seal");
    let resumed = resume_with(&resume, &source);
    assert!(
        stub.asked().len() > 1,
        "with its own records the run goes on: {resumed:#?}"
    );
}

pub(super) fn run_a_run_reports_the_version_warning_of_an_agent_that_only_reviews() {
    for (tag, legacy) in [("warned-legacy", true), ("warned-topology", false)] {
        let (_tree, repo) = temp_engine_repo(tag);
        seed(&repo, ONE_TASK, Some(ANTIGRAVITY_REVIEWS));
        let opts = if legacy {
            options(&repo)
        } else {
            topology_options(&repo)
        };
        let stub = AntigravityStub::new(0);
        let report = run_with(&opts, &BesideAntigravity(&stub))
            .unwrap_or_else(|error| panic!("{tag}: {error}"));
        assert_eq!(report.outcome(), RunOutcome::Complete, "{tag}: {report:#?}");
        assert_eq!(stub.asked(), ["probe", "review"], "{tag}: {report:#?}");
        let warned = |warning: &&String| warning.starts_with("nobody measured the stub's ");
        assert_eq!(
            report.warnings.iter().filter(warned).count(),
            1,
            "{tag}: {report:#?}"
        );
    }
}

/// Runs the seeded plan until both its tasks are parked on a question, answers both where the
/// resumed run's own answer source polls for them, and leaves the marker directory empty.
#[cfg(unix)]
fn parked_on_two_questions(
    repo: &Path,
    markers: &Path,
    source: &dyn AdapterSource,
    tag: &str,
) -> String {
    let mut opts = topology_options(repo);
    opts.interaction = Some(interaction::InteractionMode::Never);
    let parked = run_with(&opts, source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{tag}: {parked:#?}");
    for entry in fs::read_dir(markers).expect("the marker directory") {
        fs_remove_file(entry.expect("a marker").path()).expect("a clean marker directory");
    }

    assert_eq!(
        parked.questions.len(),
        2,
        "{tag}: both tasks asked: {parked:#?}"
    );
    let answers = rundir::public_dir(repo, &parked.run_id).join("answers");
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
    until_released(repo, &parked.run_id);
    parked.run_id
}
