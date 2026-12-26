#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

#[cfg(unix)]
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
        let deadline = crate::util::test_ambient::instant_now() + Duration::from_secs(90);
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
                crate::util::test_ambient::instant_now() < deadline,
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
    let Some(repo) =
        crate::util::test_ambient::env_var_os("UPSTROKE_ANNOUNCE_REPO").map(PathBuf::from)
    else {
        return;
    };
    let gate = crate::util::test_ambient::env_var_os("UPSTROKE_ANNOUNCE_GATE")
        .map(PathBuf::from)
        .expect("the parent names the gate");
    let step = crate::util::test_ambient::env_var("UPSTROKE_ANNOUNCE_DRIVER")
        .is_ok_and(|driver| driver == "step");
    let run_id = crate::util::test_ambient::env_var("UPSTROKE_ANNOUNCE_RUN").unwrap_or_default();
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
