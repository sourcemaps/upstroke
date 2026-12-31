#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

#[cfg(unix)]
use super::*;

/// P12-W2 and P12-W16 (D6): a schema-4 run whose process dies by SIGKILL,
/// SIGTERM or SIGINT inside an attempt leaves a log that ends mid-attempt; the
/// resume settles that attempt as interrupted, appends `run_resumed`, and
/// continues to the end. No graceful drain is claimed: the signal ends the
/// command.
#[cfg(unix)]
pub(super) fn run_a_schema_4_run_ended_by_a_signal_mid_attempt_resumes_and_settles_the_attempt() {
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
pub(super) fn run_the_signal_tests_helper_is_settled_when_its_readiness_or_its_signal_fails() {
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
pub(super) fn run_the_signal_tests_helper_is_settled_when_the_command_delivering_its_signal_never_exits()
 {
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
pub(super) fn run_topology_signalled_child() {
    let Some(repo) = std::env::var_os("UPSTROKE_TOPOLOGY_SIGNAL_REPO").map(PathBuf::from) else {
        return;
    };
    // Each worker writes its pid where the parent finds it, then sleeps as before.
    let workers = signalled_workers(&repo);
    let stub = TopologyStub::new(&format!("echo $$ >> '{}'; sleep 30", workers.display()), 0);
    let _ = run_with(&topology_options(&repo), &BorrowedTopologyStub(&stub));
}

/// What the run of `topology_priced_child` has under way when the signal comes. Each process that
/// had returned reported a price of 0.01; the held one never does.
#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    /// The worker has returned and a gate runs.
    Gate,
    /// The worker has returned and its reviewer runs.
    Reviewer,
    /// A merge check's first reply had no verdict, and its second reviewer runs.
    MergeCheck,
    /// As `Gate`, beside a second task whose pipeline never returns.
    StuckPipeline,
}

/// The file in which the held process writes its pid, beside the repository.
#[cfg(unix)]
fn held_pid(repo: &Path) -> PathBuf {
    repo.with_file_name("held-pid")
}

/// What the worker of the pipeline that never returns prints.
#[cfg(unix)]
const NEVER_ANSWERED: &str = "UPSTROKE-TOPOLOGY-NEVER-ANSWERED";

/// The file that says the second pipeline is stuck, beside the repository.
#[cfg(unix)]
fn stuck_marker(repo: &Path) -> PathBuf {
    repo.with_file_name("pipeline-stuck")
}

#[cfg(unix)]
impl Held {
    const ALL: [Self; 4] = [
        Self::Gate,
        Self::Reviewer,
        Self::MergeCheck,
        Self::StuckPipeline,
    ];

    /// The event that keeps the price.
    fn record(self) -> &'static str {
        match self {
            Self::Gate | Self::Reviewer | Self::StuckPipeline => "attempt_charged",
            Self::MergeCheck => "merge_verification_charged",
        }
    }

    fn plan(self) -> &'static str {
        match self {
            Self::Gate | Self::Reviewer => WORKER_ONLY_PLAN,
            // The second of two tasks that start on one base is checked again when it merges.
            Self::MergeCheck | Self::StuckPipeline => TWO_INDEPENDENT_TASKS,
        }
    }

    fn config(self, repo: &Path) -> String {
        let pid = held_pid(repo);
        match self {
            Self::Gate => format!(
                "[[gates]]\nname = \"held\"\ncmd = 'echo $$ > \"{}\"; sleep 30'\n",
                pid.display()
            ),
            Self::Reviewer => "[engine]\nmax_parallel = 1\n".to_owned(),
            Self::MergeCheck => "[engine]\nmax_parallel = 2\n".to_owned(),
            Self::StuckPipeline => format!(
                "[engine]\nmax_parallel = 2\n\n[[gates]]\nname = \"held\"\n\
                 cmd = 'case \"${{PWD##*/}}\" in k0-*) echo $$ > \"{}\"; sleep 30 ;; esac'\n",
                pid.display()
            ),
        }
    }

    /// One edit a task, inside the paths its plan entry names.
    fn worker(self) -> String {
        let second = if self == Self::StuckPipeline {
            format!(" && echo {NEVER_ANSWERED}")
        } else {
            String::new()
        };
        format!(
            "case \"${{PWD##*/}}\" in \
             k0-*) mkdir -p widget && echo x >> widget/out.txt ;; \
             *) mkdir -p gadget && echo x >> gadget/out.txt{second} ;; \
             esac"
        )
    }

    fn reviewer(self, repo: &Path) -> String {
        let pid = held_pid(repo);
        let asked = repo.with_file_name("merge-check-asked");
        match self {
            Self::Gate | Self::StuckPipeline => format!("echo {TOPOLOGY_STUB_REVIEW}"),
            Self::Reviewer => format!("echo $$ > '{}'; sleep 30", pid.display()),
            Self::MergeCheck => format!(
                "case \"${{PWD##*/}}\" in \
                 s*-review*) if [ -e '{asked}' ]; then echo $$ > '{pid}'; sleep 30; \
                 else : > '{asked}'; echo no verdict in this reply; fi ;; \
                 *) echo {TOPOLOGY_STUB_REVIEW} ;; \
                 esac",
                asked = asked.display(),
                pid = pid.display()
            ),
        }
    }
}

/// The topology stub with a reviewer of its own.
#[cfg(unix)]
struct PricedStub {
    worker: TopologyStub,
    reviewer: String,
    stuck: PathBuf,
}

#[cfg(unix)]
impl AgentAdapter for PricedStub {
    fn id(&self) -> &'static str {
        self.worker.id()
    }

    fn probe(&self, runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
        self.worker.probe(runner)
    }

    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        if run.profile.permissions == PermissionMode::ReadOnly {
            return Ok(shell_spec(&self.reviewer));
        }
        self.worker.build(run)
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        if out.stdout.contains(NEVER_ANSWERED) {
            fs_write(&self.stuck, "").expect("the marker of the stuck pipeline");
            loop {
                std::thread::sleep(Duration::from_secs(1));
            }
        }
        self.worker.parse(out)
    }
}

/// The stub, shareable, so that the concurrent driver runs, as it does for every real run.
#[cfg(unix)]
struct SharedPricedStub(std::sync::Arc<PricedStub>);

#[cfg(unix)]
impl AdapterSource for SharedPricedStub {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        (id == TOPOLOGY_STUB).then_some(&*self.0 as &dyn AgentAdapter)
    }

    fn shared(&self) -> Option<std::sync::Arc<dyn AdapterSource + Send + Sync>> {
        Some(std::sync::Arc::new(Self(std::sync::Arc::clone(&self.0))))
    }
}

/// Sends `signals` to a run held at `held`, each later one a second after the record that the first
/// one asks for. The log then holds the one record more, with the one price, the process ended by
/// the signal `number`, and a resume whose ceiling that price passes starts nothing. Returns how
/// long the process lived after the first signal was sent.
#[cfg(unix)]
fn charged_once(held: Held, signals: &[&str], number: i32) -> Duration {
    use crate::workspace_manager::fixture::{LinkedChild, await_group_end, process_exists};
    use std::os::unix::process::ExitStatusExt as _;
    use std::sync::atomic::{AtomicU32, Ordering};

    let hold = format!("{held:?}");
    let what = format!("{hold}, {}", signals.join(" then "));
    let (_tree, repo) = temp_engine_repo(&format!("topology-priced-{hold}-{}", signals.join("-")));
    seed(&repo, held.plan(), Some(&held.config(&repo)));
    let helper = AtomicU32::new(0);
    let (child, _lines) = LinkedChild::spawn_with(
        "engine::tests::topology_public::topology_priced_child",
        &[
            ("UPSTROKE_TOPOLOGY_PRICED_REPO", repo.as_os_str()),
            ("UPSTROKE_TOPOLOGY_PRICED_HOLD", std::ffi::OsStr::new(&hold)),
        ],
        &repo.with_file_name("priced-child.stderr"),
        |pid| {
            helper.store(pid, Ordering::SeqCst);
            std::thread::Builder::new()
        },
    );
    let mut standing = None;
    for _ in 0..600 {
        let holder = fs::read_to_string(held_pid(&repo))
            .ok()
            // The whole line: a part of the number could be another process's.
            .and_then(|pid| pid.strip_suffix('\n')?.parse::<u32>().ok())
            .filter(|pid| process_exists(*pid));
        let stuck = held != Held::StuckPipeline || stuck_marker(&repo).exists();
        if let (true, Some(holder), Some(run_id)) = (stuck, holder, rundir::latest_run(&repo)) {
            standing = Some((holder, run_id));
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let (holder, run_id) =
        standing.unwrap_or_else(|| panic!("{what}: nothing was held within a minute"));
    let log = rundir::public_dir(&repo, &run_id).join("events.jsonl");
    let before = fs::read_to_string(&log).expect("the log");
    assert!(
        !before.contains("_charged\""),
        "{what}: the premise, no record stands before the signal:\n{before}"
    );

    let pid = helper.load(Ordering::SeqCst).to_string();
    let sent = std::time::Instant::now();
    for (nth, signal) in signals.iter().enumerate() {
        if nth > 0 {
            // The record first, however slow the machine is. The monitor saw the earlier signal
            // before that record, so a second later it no longer drops a repeat.
            let asked = std::time::Instant::now();
            while asked.elapsed() < crate::agent::proc::stop::RECORD_BOUND
                && !fs::read_to_string(&log).is_ok_and(|text| text.contains("_charged\""))
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        assert!(
            deliver_within_its_bound(Path::new("kill"), signal, &pid, &repo),
            "{what}: kill -s {signal}"
        );
    }
    let ended = child
        .wait_within(Duration::from_secs(30))
        .unwrap_or_else(|| panic!("{what}: the process outlived the signal by 30 s"));
    let lived = sent.elapsed();
    assert_eq!(
        ended.signal(),
        Some(number),
        "{what}: the process ends by the signal it was sent: {ended:?}"
    );

    let killed = fs::read_to_string(&log).expect("the log");
    let added: Vec<serde_json::Value> = killed
        .strip_prefix(before.as_str())
        .unwrap_or_else(|| panic!("{what}: the log lost a line:\n{killed}"))
        .lines()
        .map(|line| serde_json::from_str(line).expect("an event"))
        .collect();
    let [charge] = added.as_slice() else {
        panic!("{what}: the stop adds one record and settles nothing, and it added {added:?}");
    };
    assert_eq!(charge["event"], held.record(), "{what}: {charge}");
    let passes = charge["data"]["reviews"].as_array().map_or(0, Vec::len);
    let returned = usize::from(held == Held::MergeCheck);
    assert_eq!(passes, returned, "{what}: only a pass that returned");
    let known: f64 = charge["data"]["reviews"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(std::iter::once(&charge["data"]))
        .filter_map(|priced| priced["cost_usd"].as_f64())
        .sum();
    assert!(
        (known - 0.01).abs() < 1e-9,
        "{what}: the record holds the price that was reported, {known}: {charge}"
    );

    until_released(&repo, &run_id);
    let group = i32::try_from(holder).expect("a pid");
    await_group_end(group).unwrap_or_else(|outlived| panic!("{what}: {outlived}"));
    let others = crate::topology::fold::TopologyFold::parse_log(before.as_bytes())
        .expect("the log before the signal parses");
    let others = crate::engine::topology::select::Spend::replay(&others).run_total();
    let mut resume = resume_options(&repo, &run_id);
    resume.private_root = None;
    // Without the record the run stands below this ceiling and goes on.
    resume.budget_usd = Some(others + 0.005);
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let report = resume_with(&resume, &source).expect("the resume ends at its ceiling");
    assert_eq!(
        report.outcome(),
        RunOutcome::BudgetExceeded,
        "{what}: the resume counts the recorded price: {report:#?}"
    );
    let resumed = fs::read_to_string(&log).expect("the log");
    let after = resumed
        .strip_prefix(killed.as_str())
        .unwrap_or_else(|| panic!("{what}: the resume rewrote the log it adopted"));
    for absent in [
        "\"attempt_started\"",
        "\"merge_verification_started\"",
        "_charged\"",
    ] {
        assert!(
            !after.contains(absent),
            "{what}: the resume starts nothing and charges nothing again, and it appended \
             {absent}:\n{after}"
        );
    }
    lived
}

/// SIGNALLED-STOP-DROPS-REPORTED-SPEND: a worker had returned its price and a gate was running
/// when a signal ended the run, and no event held the price.
#[cfg(unix)]
pub(super) fn run_a_signal_while_a_gate_runs_keeps_the_price_its_worker_reported() {
    for (signal, number) in [("INT", 2), ("TERM", 15)] {
        let lived = charged_once(Held::Gate, &[signal], number);
        assert!(
            lived < crate::agent::proc::stop::RECORD_BOUND,
            "SIG{signal}: the process ends once the record is written, not at the bound: {lived:?}"
        );
    }
}

/// The same with a reviewer that the signal's kill ends.
#[cfg(unix)]
pub(super) fn run_a_signal_while_a_reviewer_runs_keeps_the_price_its_worker_reported() {
    for (signal, number) in [("INT", 2), ("TERM", 15)] {
        charged_once(Held::Reviewer, &[signal], number);
    }
}

/// The same with the second reviewer of a merge check, whose first reply had a price.
#[cfg(unix)]
pub(super) fn run_a_signal_during_a_merge_check_keeps_the_price_its_first_reply_reported() {
    for (signal, number) in [("INT", 2), ("TERM", 15)] {
        charged_once(Held::MergeCheck, &[signal], number);
    }
}

/// A pipeline that never returns holds neither the record of another nor the process.
#[cfg(unix)]
pub(super) fn run_a_signal_beside_a_stuck_pipeline_ends_the_process_at_its_bound() {
    let lived = charged_once(Held::StuckPipeline, &["TERM"], 15);
    assert!(
        lived >= Duration::from_millis(5_000),
        "the process waits out its bound for the pipeline that never returns: {lived:?}"
    );
}

/// Whoever does not want to wait sends the signal again.
#[cfg(unix)]
pub(super) fn run_a_second_signal_ends_the_wait_for_a_stuck_pipeline() {
    let lived = charged_once(Held::StuckPipeline, &["INT", "INT"], 2);
    assert!(
        lived < crate::agent::proc::stop::RECORD_BOUND,
        "the second signal ends the process before the bound: {lived:?}"
    );
}

#[cfg(unix)]
pub(super) fn run_topology_priced_child() {
    let Some(repo) = std::env::var_os("UPSTROKE_TOPOLOGY_PRICED_REPO").map(PathBuf::from) else {
        return;
    };
    let hold = std::env::var("UPSTROKE_TOPOLOGY_PRICED_HOLD").expect("the parent names a case");
    let held = Held::ALL
        .into_iter()
        .find(|held| format!("{held:?}") == hold)
        .expect("a case of these tests");
    let stub = PricedStub {
        worker: TopologyStub::new(&held.worker(), 0),
        reviewer: held.reviewer(&repo),
        stuck: stuck_marker(&repo),
    };
    let _ = run_with(
        &topology_options(&repo),
        &SharedPricedStub(std::sync::Arc::new(stub)),
    );
}
