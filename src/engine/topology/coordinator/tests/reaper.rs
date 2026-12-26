#[cfg(unix)]
use super::*;

#[cfg(unix)]
const REAPER_BOUND: Duration = Duration::from_secs(60);

#[cfg(unix)]
fn reaper_listing(
    program: &std::path::Path,
    private: &std::path::Path,
    incarnation: &str,
) -> Vec<String> {
    crate::runner::container::census::ReaperContainerScope::new(program, private, incarnation)
        .expect("the incarnation's container scope")
        .list_argv()
        .into_iter()
        .skip(1)
        .collect()
}

#[cfg(unix)]
fn reaper_finished(relay: &std::path::Path, reclaimed: usize) -> Vec<Vec<String>> {
    use crate::runner::container::FakeRuntime;
    let done = |calls: &[Vec<String>]| {
        calls.len() >= 2 + 2 * reclaimed
            && calls
                .last()
                .and_then(|call| call.first())
                .map(String::as_str)
                == Some("ps")
    };
    let started = crate::util::test_ambient::instant_now();
    while !done(&FakeRuntime::reaper_calls(relay)) && started.elapsed() < REAPER_BOUND {
        crate::workspace_manager::fixture::rest_within(
            Duration::from_millis(20),
            REAPER_BOUND.saturating_sub(started.elapsed()),
        );
    }
    FakeRuntime::reaper_calls(relay)
}

#[cfg(unix)]
struct Reclaimed<'a> {
    host: &'a crate::runner::container::FakeRuntime,
    relay: &'a std::path::Path,
    program: &'a std::path::Path,
    private: &'a std::path::Path,
    incarnation: &'a str,
    expected: &'a [String],
    censused_before_the_death: usize,
}

#[cfg(unix)]
fn reclaimed_by_its_reaper(reclaimed: &Reclaimed<'_>) {
    use crate::runner::container::runtime::RuntimeOp;
    let calls = reaper_finished(reclaimed.relay, reclaimed.expected.len());
    let listing = reaper_listing(reclaimed.program, reclaimed.private, reclaimed.incarnation);
    let of = |verb: &str| -> Vec<String> {
        sorted(
            calls
                .iter()
                .filter(|call| call.first().map(String::as_str) == Some(verb))
                .filter_map(|call| call.last().cloned())
                .collect(),
        )
    };
    assert_eq!(
        (
            calls.first(),
            calls.last(),
            of("kill"),
            of("rm"),
            calls.len()
        ),
        (
            Some(&listing),
            Some(&listing),
            reclaimed.expected.to_vec(),
            reclaimed.expected.to_vec(),
            2 + 2 * reclaimed.expected.len()
        ),
        "one reaper listed the containers labeled with the dead coordinator's private root and \
         incarnation, killed and removed each, and listed again to find none left: {calls:?}"
    );
    let delivered = reclaimed.host.deliver_reaper_calls(reclaimed.relay);
    let journal = reclaimed.host.journal();
    assert_eq!(
        (
            sorted(by(&journal, "reaper", RuntimeOp::Stop)),
            sorted(by(&journal, "reaper", RuntimeOp::Remove))
        ),
        (reclaimed.expected.to_vec(), reclaimed.expected.to_vec()),
        "each was stopped and removed at the daemon by the reaper's own calls: {delivered:?}"
    );
    assert!(
        reclaimed
            .expected
            .iter()
            .all(|name| reclaimed.host.container(name).is_none()),
        "none of the dead coordinator's containers is left: {:?}",
        reclaimed.host.container_names()
    );
    assert_eq!(
        censused(reclaimed.host),
        reclaimed.censused_before_the_death,
        "no census listed the runtime after the coordinator died: its reaper reclaimed the \
         containers before any census ran"
    );
}

#[cfg(unix)]
#[derive(Clone, Copy, Debug)]
enum ProbeSchedule {
    Free,
    #[cfg(target_os = "linux")]
    HeldAtItsListing,
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy, PartialEq, Eq)]
enum GateState {
    Unarmed,
    Armed,
    LetGo,
}

#[cfg(unix)]
struct KeptForItsBackstop {
    env: Option<crate::engine::topology::scaffold::WideEnv>,
    logs: Option<crate::rundir::scratch_tree::ScratchTree>,
    schedule: ProbeSchedule,
    #[cfg(target_os = "linux")]
    gate: std::path::PathBuf,
    #[cfg(target_os = "linux")]
    gate_state: std::cell::Cell<GateState>,
}

#[cfg(unix)]
impl KeptForItsBackstop {
    fn new(
        env: crate::engine::topology::scaffold::WideEnv,
        logs: crate::rundir::scratch_tree::ScratchTree,
        schedule: ProbeSchedule,
    ) -> Self {
        #[cfg(target_os = "linux")]
        let gate = logs.path().join("backstop-gate");
        Self {
            env: Some(env),
            logs: Some(logs),
            schedule,
            #[cfg(target_os = "linux")]
            gate,
            #[cfg(target_os = "linux")]
            gate_state: std::cell::Cell::new(GateState::Unarmed),
        }
    }

    fn env(&self) -> &crate::engine::topology::scaffold::WideEnv {
        self.env
            .as_ref()
            .expect("the real fixture is kept until its owner drops")
    }

    fn logs(&self) -> &std::path::Path {
        self.logs
            .as_ref()
            .expect("the kill directory is kept until its owner drops")
            .path()
    }

    fn child_environment(&self) -> Vec<(&'static str, &std::ffi::OsStr)> {
        let named = [
            ("UPSTROKE_TEST_CHILD_ROLE", std::ffi::OsStr::new("resume")),
            (
                "UPSTROKE_TEST_CHILD_ROOT",
                self.env().fixture.root.as_os_str(),
            ),
            (
                "UPSTROKE_TEST_CHILD_INCARNATION",
                std::ffi::OsStr::new(INC_2),
            ),
        ];
        #[cfg(target_os = "linux")]
        let gate = matches!(self.schedule, ProbeSchedule::HeldAtItsListing)
            .then_some((crate::agent::proc::BACKSTOP_GATE, self.gate.as_os_str()));
        #[cfg(not(target_os = "linux"))]
        let gate = None;
        named.into_iter().chain(gate).collect()
    }

    fn arm(&self) {
        #[cfg(target_os = "linux")]
        if matches!(self.schedule, ProbeSchedule::HeldAtItsListing) {
            self.gate_state.set(GateState::Armed);
            for point in ["decided", "decided.arrived", "listed.arrived"] {
                crate::workspace_manager::fixture::write_file(&self.gate_point(point), b"");
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn gate_point(&self, point: &str) -> std::path::PathBuf {
        let mut name = self.gate.clone().into_os_string();
        name.push(".");
        name.push(point);
        std::path::PathBuf::from(name)
    }

    fn let_the_backstop_go(&self) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        if self.gate_state.get() == GateState::Armed {
            let release = self.gate_point("listed");
            let shown = release.display().to_string();
            std::thread::Builder::new()
                .name("backstop-gate-release".to_owned())
                .spawn(move || crate::workspace_manager::fixture::write_file(&release, b""))
                .map_err(|error| {
                    format!("no thread could release the backstop's gate at {shown}: {error}")
                })?
                .join()
                .map_err(|_| format!("the backstop's gate at {shown} could not be released"))?;
            self.gate_state.set(GateState::LetGo);
            let passed = self.gate_point("decided.arrived");
            let started = crate::util::test_ambient::instant_now();
            while !the_backstop_reached(&passed) {
                if started.elapsed() >= REAPER_BOUND {
                    return Err(format!(
                        "the backstop let go at its listing was not past its gate ({}) \
                         within {REAPER_BOUND:?}",
                        passed.display()
                    ));
                }
                crate::workspace_manager::fixture::rest_within(
                    Duration::from_millis(20),
                    REAPER_BOUND.saturating_sub(started.elapsed()),
                );
            }
        }
        Ok(())
    }
}

#[cfg(unix)]
impl Drop for KeptForItsBackstop {
    fn drop(&mut self) {
        let released = self.let_the_backstop_go();
        let unheld = match &self.env {
            Some(env) => no_cleanup_hold_is_left(&env.paths.public),
            None => Ok(()),
        };
        drop(self.env.take());
        drop(self.logs.take());
        for why in [released, unheld].into_iter().filter_map(Result::err) {
            if std::thread::panicking() {
                crate::workspace_manager::fixture::say(&why);
            } else {
                panic!("{why}");
            }
        }
    }
}

#[cfg(unix)]
fn no_cleanup_hold_is_left(public: &std::path::Path) -> Result<(), String> {
    let started = crate::util::test_ambient::instant_now();
    while crate::rundir::observe_cleanup_hold(public, &mut crate::rundir::NoHooks) {
        if started.elapsed() >= REAPER_BOUND {
            return Err(format!(
                "the cleanup lease of {} was still held after {REAPER_BOUND:?}, so the real \
                 fixture was let go under a holder",
                public.display()
            ));
        }
        crate::workspace_manager::fixture::rest_within(
            Duration::from_millis(20),
            REAPER_BOUND.saturating_sub(started.elapsed()),
        );
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn the_backstop_reached(arrival: &std::path::Path) -> bool {
    std::fs::metadata(arrival).is_ok_and(|metadata| metadata.len() > 0)
}

#[cfg(unix)]
struct DiedInItsProbe {
    kept: KeptForItsBackstop,
    host: crate::runner::container::FakeRuntime,
    relay: std::path::PathBuf,
    program: std::path::PathBuf,
    private: std::path::PathBuf,
    probe: String,
    censused_before_the_death: usize,
}

#[cfg(unix)]
impl DiedInItsProbe {
    fn its_lawful_paths_are_present(&self) {
        let env = self.kept.env();
        let lawful = [
            crate::rundir::worktree_lock_file(&env.fixture.base.join(".git")),
            crate::rundir::lock_file(&env.paths.public),
            env.paths.public.join("cleanup.lock"),
        ];
        let missing: Vec<&std::path::PathBuf> =
            lawful.iter().filter(|path| !path.is_file()).collect();
        assert!(
            missing.is_empty(),
            "after its helper returned ({:?}), the dead coordinator's real fixture still has \
             the worktree lock, the run lock and the cleanup lease its backstop opens after \
             its listing; missing: {missing:?}",
            self.kept.schedule
        );
    }

    #[cfg(target_os = "linux")]
    fn held_at_its_listing(&self) {
        let arrived = self.kept.gate_point("listed.arrived");
        within(
            REAPER_BOUND,
            "the dead coordinator's backstop held at its listing after its helper returned",
            || the_backstop_reached(&arrived),
        );
        assert_eq!(
            crate::runner::container::FakeRuntime::reaper_calls(&self.relay),
            vec![reaper_listing(&self.program, &self.private, INC_2)],
            "held at its listing, the backstop has listed the probe once and has killed and \
             removed nothing"
        );
    }

    #[cfg(target_os = "linux")]
    fn let_its_backstop_go(&self) {
        if let Err(why) = self.kept.let_the_backstop_go() {
            panic!("{why}");
        }
    }
}

#[cfg(unix)]
fn a_resume_killed_inside_its_pre_flight_probe(
    tag: &str,
    schedule: ProbeSchedule,
    beside: impl FnOnce(&crate::runner::container::FakeRuntime, &std::path::Path),
) -> DiedInItsProbe {
    let tasks = three();
    let Wide { run, env } = Wide::durable_contained(
        tag,
        &tasks,
        3,
        WidePlans::default(),
        RecordingRunner::new(),
        INC_1,
    );
    drop(run);
    holds_nothing(&env.paths.public, &env.fixture.base).expect("no earlier holds");
    let host = crate::engine::topology::scaffold::container_host();
    let logs = crate::engine::topology::scaffold::kill_dir(tag);
    let relay = logs.path().join("relay");
    let program = host.install_reaper_relay(&relay);
    let kept = KeptForItsBackstop::new(env, logs, schedule);
    let child = served(
        kept.logs(),
        "resume",
        &kept.child_environment(),
        host.acting_as(INC_2),
    );
    await_starts(&host, INC_2, 1);
    within(
        BOUND,
        "the resuming incarnation's pre-flight probe running",
        || running_in(&host).len() == 1,
    );
    let running = running_in(&host);
    let probe = running[0].clone();
    assert!(
        crate::runner::container::FakeRuntime::reaper_calls(&relay).is_empty(),
        "the reaper acts on nothing while its coordinator lives"
    );
    beside(&host, &kept.env().fixture.private);
    host.publish_for_reaper(&relay);
    let censused_before_the_death = censused(&host);
    kept.arm();
    let died = child.kill();
    assert!(
        !died.success(),
        "the resuming coordinator was killed: {died:?}"
    );
    drop(child);
    let private = kept.env().fixture.private.clone();
    DiedInItsProbe {
        kept,
        host,
        relay,
        program,
        private,
        probe,
        censused_before_the_death,
    }
}

#[cfg(unix)]
#[test]
fn a_resuming_incarnations_pre_flight_probe_container_is_killed_by_its_reaper_when_the_coordinator_dies_inside_it()
 {
    let died = a_resume_killed_inside_its_pre_flight_probe(
        "reaper-pre-flight",
        ProbeSchedule::Free,
        |_, _| {},
    );
    died.its_lawful_paths_are_present();
    reclaimed_by_its_reaper(&Reclaimed {
        host: &died.host,
        relay: &died.relay,
        program: &died.program,
        private: &died.private,
        incarnation: INC_2,
        expected: std::slice::from_ref(&died.probe),
        censused_before_the_death: died.censused_before_the_death,
    });
}

#[cfg(unix)]
#[test]
fn the_reapers_scope_is_the_runners_identity_and_selects_its_first_probe() {
    use crate::runner::container::FakeRuntime;
    use crate::runner::container::intent::{LABEL_INCARNATION, LABEL_PRIVATE_ROOT};
    let foreign = "upstroke-foreign-incarnation-beside-the-probe".to_owned();
    #[cfg(target_os = "linux")]
    let schedule = ProbeSchedule::HeldAtItsListing;
    #[cfg(not(target_os = "linux"))]
    let schedule = ProbeSchedule::Free;
    let died = a_resume_killed_inside_its_pre_flight_probe(
        "reaper-pre-flight-scope",
        schedule,
        |host, private| {
            host.seed_container(
                &foreign,
                [
                    (
                        LABEL_PRIVATE_ROOT.to_owned(),
                        crate::runner::container::intent::private_root_label(private),
                    ),
                    (LABEL_INCARNATION.to_owned(), INC_FOREIGN.to_owned()),
                ]
                .into_iter()
                .collect(),
                crate::engine::topology::scaffold::CONTAINER_IMAGE_ID,
                crate::engine::topology::scaffold::CONTAINER_IMAGE_ID,
                crate::runner::container::runtime::Liveness::Running,
            );
        },
    );
    #[cfg(target_os = "linux")]
    died.held_at_its_listing();
    died.its_lawful_paths_are_present();
    #[cfg(target_os = "linux")]
    died.let_its_backstop_go();
    let labels = died
        .host
        .container(&died.probe)
        .expect("the probe, as the daemon recorded it")
        .labels;
    let calls = reaper_finished(&died.relay, 1);
    let first = calls.first().cloned().unwrap_or_default();
    for key in [LABEL_PRIVATE_ROOT, LABEL_INCARNATION] {
        let filter = format!(
            "label={key}={}",
            labels.get(key).cloned().unwrap_or_default()
        );
        assert!(
            first.contains(&filter),
            "the reaper's first listing selects the probe's own `{key}` label as the daemon \
             recorded it, `{filter}`: {calls:?}"
        );
    }
    let delivered = died.host.deliver_reaper_calls(&died.relay);
    assert!(
        died.host.container(&died.probe).is_none(),
        "the probe was reclaimed: {delivered:?}"
    );
    assert!(
        died.host.container(&foreign).is_some_and(
            |container| container.state == crate::runner::container::runtime::Liveness::Running
        ) && !FakeRuntime::reaper_calls(&died.relay)
            .iter()
            .any(|call| call.last() == Some(&foreign)),
        "another incarnation's container under the same private root is not the dead \
         coordinator's, and its reaper's scope did not select it: {calls:?}"
    );
}

#[cfg(unix)]
pub(super) fn stranded_child(parent: &crate::engine::topology::scaffold::ParentSide) {
    let incarnation = child_env("UPSTROKE_TEST_CHILD_INCARNATION");
    let word = std::path::PathBuf::from(child_env("UPSTROKE_TEST_CHILD_WORD"));
    let tasks = three();
    let mut wide = Wide::durable_contained(
        "coordinator-child-stranded",
        &tasks,
        3,
        WidePlans::default(),
        RecordingRunner::new(),
        &incarnation,
    );
    parent.event(&serde_json::json!({
        "root": wide.env.fixture.root.to_string_lossy(),
        "private": wide.env.fixture.private.to_string_lossy(),
    }));
    let runner: std::sync::Arc<dyn crate::runner::Runner> =
        std::sync::Arc::new(crate::engine::topology::scaffold::container_runner(
            wide.env.identity(&incarnation),
            &wide.env.fixture.base,
            Box::new(parent.runtime()),
            Duration::from_millis(10),
        ));
    let pipelines = wide.env.pipelines_over(std::sync::Arc::clone(&runner));
    let mut hooks = wide.env.hooks();
    let ended =
        wide.run
            .run_concurrently(&wide.env.seams_over(&*runner), &pipelines, &mut hooks, None);
    parent.event(&serde_json::json!({
        "returned": match &ended {
            Ok(progress) => format!("{progress:?}"),
            Err(error) => error.to_string(),
        },
        "balanced": wide.run.invocations_balance(),
    }));
    drop(hooks);
    drop(pipelines);
    drop(runner);
    parent.event(&serde_json::json!({"dropped": true}));
    let started = crate::util::test_ambient::instant_now();
    while !word.exists() && started.elapsed() < BOUND {
        crate::workspace_manager::fixture::rest_within(
            Duration::from_millis(20),
            BOUND.saturating_sub(started.elapsed()),
        );
    }
    std::process::exit(0);
}

#[cfg(unix)]
#[test]
fn a_runner_whose_containers_are_unresolved_keeps_its_reaper_armed_past_its_last_handle_until_the_process_exits()
 {
    use crate::runner::container::FakeRuntime;
    use crate::runner::container::runtime::RuntimeOp;
    use std::ffi::OsStr;
    let host = crate::engine::topology::scaffold::container_host();
    let logs = crate::engine::topology::scaffold::kill_dir("reaper-stranded");
    let relay = logs.path().join("relay");
    let program = host.install_reaper_relay(&relay);
    let word = logs.path().join("exit");
    let child = served(
        logs.path(),
        "stranded",
        &[
            ("UPSTROKE_TEST_CHILD_ROLE", OsStr::new("stranded")),
            ("UPSTROKE_TEST_CHILD_INCARNATION", OsStr::new(INC_1)),
            ("UPSTROKE_TEST_CHILD_WORD", word.as_os_str()),
        ],
        host.acting_as(INC_1),
    );
    let fixture = child.event("the coordinator's fixture");
    let private = std::path::PathBuf::from(fixture["private"].as_str().expect("its private root"));
    await_starts(&host, INC_1, 3);
    within(BOUND, "the coordinator's three containers running", || {
        running_in(&host).len() == 3
    });
    let running = sorted(running_in(&host));
    let unreachable = [RuntimeOp::Observe, RuntimeOp::Stop, RuntimeOp::Remove];
    for op in unreachable {
        host.set_unreachable(op);
    }
    let returned = child.event("the coordinator returned its error");
    assert_eq!(
        returned["balanced"].as_bool(),
        Some(false),
        "the Runners could not establish their containers gone, so the coordinator returned \
         with their registrations held: {returned}"
    );
    let dropped = child.event("the coordinator dropped every handle on its runner");
    assert_eq!(dropped["dropped"].as_bool(), Some(true));
    assert_eq!(
        sorted(running_in(&host)),
        running,
        "the three containers outlived the error return and the last handle"
    );
    assert!(
        FakeRuntime::reaper_calls(&relay).is_empty(),
        "the reaper acts on nothing while its coordinator lives, past its last handle: {:?}",
        FakeRuntime::reaper_calls(&relay)
    );
    for op in unreachable {
        host.set_reachable(op);
    }
    host.publish_for_reaper(&relay);
    let censused_before_the_death = censused(&host);
    crate::workspace_manager::fixture::write_file(&word, b"exit\n");
    let exited = child.exited("the coordinator's process exits on its own");
    assert!(exited.success(), "{exited:?}: {}", child.stderr());
    drop(child);
    reclaimed_by_its_reaper(&Reclaimed {
        host: &host,
        relay: &relay,
        program: &program,
        private: &private,
        incarnation: INC_1,
        expected: &running,
        censused_before_the_death,
    });
}

#[cfg(unix)]
fn a_contained_run_with_its_reaper_relayed(
    tag: &str,
    unreachable: &[crate::runner::container::runtime::RuntimeOp],
) -> (
    Result<Progress, UpstrokeError>,
    crate::runner::container::FakeRuntime,
    crate::rundir::scratch_tree::ScratchTree,
    std::path::PathBuf,
    bool,
) {
    use crate::runner::container::FakeRuntime;
    let tasks = three();
    let mut wide = Wide::durable_contained(
        tag,
        &tasks,
        3,
        WidePlans::default(),
        RecordingRunner::new().answering(wide_responder(&tasks, &[])),
        INC_A,
    );
    let host = crate::engine::topology::scaffold::container_host();
    let logs = crate::engine::topology::scaffold::kill_dir(tag);
    let relay = logs.path().join("relay");
    host.install_reaper_relay(&relay);
    let checked =
        FakeRuntime::run_reaper_relay(&relay, &["ps", "--filter", "label=upstroke.relay=bound"]);
    assert_eq!(
        (checked, FakeRuntime::reaper_calls(&relay)),
        (
            Some(0),
            vec![vec![
                "ps".to_owned(),
                "--filter".to_owned(),
                "label=upstroke.relay=bound".to_owned()
            ]]
        ),
        "the relay is bound: its program, run by its path in a bounded child of this test \
         binary, records its call where this test reads"
    );
    for op in unreachable {
        host.set_unreachable(*op);
    }
    let contained = wide.env.contained(&host, INC_A);
    let mut hooks = wide.env.hooks();
    let pipelines = wide.env.pipelines_over(contained.clone());
    let ended = wide.run.run_concurrently(
        &wide.env.seams_over(&*contained),
        &pipelines,
        &mut hooks,
        None,
    );
    drop(hooks);
    drop(pipelines);
    drop(contained);
    let balanced = wide.run.invocations_balance();
    (ended, host, logs, relay, balanced)
}

#[cfg(unix)]
fn released_by_their_own_runner_and_never_reaped(
    host: &crate::runner::container::FakeRuntime,
    relay: &std::path::Path,
) {
    use crate::runner::container::FakeRuntime;
    use crate::runner::container::runtime::RuntimeOp;
    let calls = FakeRuntime::reaper_calls(relay);
    assert_eq!(
        calls.len(),
        1,
        "the reaper was cancelled when its runner was dropped and listed, killed and removed \
         nothing; the one call is the relay's own self-check: {calls:?}"
    );
    let journal = host.journal();
    assert!(
        by(&journal, "reaper", RuntimeOp::Stop).is_empty()
            && by(&journal, "reaper", RuntimeOp::Remove).is_empty()
            && by(&journal, INC_A, RuntimeOp::Remove).len() >= 3
            && host.container_names().is_empty(),
        "every container was released by its own runner, none by a reaper: {:?}",
        host.container_names()
    );
}

#[cfg(unix)]
#[test]
fn a_coordinator_that_ends_disarms_its_reaper_and_kills_nothing_at_width_three() {
    let (ended, host, _logs, relay, balanced) =
        a_contained_run_with_its_reaper_relayed("reaper-disarmed", &[]);
    let progress = ended.expect("the contained run completes");
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    assert!(balanced);
    released_by_their_own_runner_and_never_reaped(&host, &relay);
}

#[cfg(unix)]
#[test]
fn a_runner_whose_containers_all_ended_disarms_its_reaper_and_the_relay_is_never_called() {
    use crate::runner::container::runtime::RuntimeOp;
    let (ended, host, _logs, relay, balanced) =
        a_contained_run_with_its_reaper_relayed("reaper-ended-error", &[RuntimeOp::Observe]);
    assert!(
        ended.is_err(),
        "the lost observation fails the pipelines: {ended:?}"
    );
    assert!(
        balanced,
        "every Runner established its container gone, so the ledgers balance"
    );
    released_by_their_own_runner_and_never_reaped(&host, &relay);
}

#[cfg(unix)]
#[test]
fn every_container_an_incarnation_starts_is_covered_by_an_armed_reaper_with_its_scope() {
    use crate::runner::container::runtime::RuntimeOp;
    let tasks = three();
    let host = crate::engine::topology::scaffold::container_host();
    host.observing_covers();

    let Wide { run, env } = Wide::durable_contained(
        "reaper-covers-resume",
        &tasks,
        3,
        WidePlans::default(),
        RecordingRunner::new(),
        INC_1,
    );
    drop(run);
    let base = env.fixture.base.clone();
    let adapters = std::sync::Arc::clone(&env.adapters);
    let probes = crate::engine::topology::scaffold::container_runner(
        env.identity(INC_2),
        &base,
        Box::new(
            host.acting_as("probes")
                .starting(crate::engine::topology::scaffold::exiting()),
        ),
        Duration::from_millis(2),
    );
    let preflight = crate::engine::topology::preflight::RunPreflight::new(
        &probes,
        &*adapters,
        crate::gates::ShellKind::Sh,
        &base,
        Vec::new(),
    );
    let census = host.acting_as("census");
    let mut hooks = env.hooks();
    let (_, mut wide) = env
        .resume_over(
            INC_2,
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
            crate::engine::topology::select::Ceiling::unlimited(),
            &crate::engine::topology::scaffold::ResumingOver {
                runtime: &census,
                liveness: &crate::runner::container::runtime::LockProbe,
                preflight: &preflight,
                awaits_release: true,
            },
            &mut hooks,
        )
        .expect("the resuming incarnation's pre-flight certifies over its probe containers");
    drop(hooks);
    drop(preflight);
    drop(probes);
    let after_the_pre_flight = host.starts_observed().len();
    assert!(
        after_the_pre_flight >= 1,
        "the pre-flight started its shell probe in a container: {:?}",
        host.starts_observed()
    );

    let contained = wide.env.contained(&host, INC_2);
    let mut hooks = wide.env.hooks();
    let pipelines = wide.env.pipelines_over(contained.clone());
    let progress = wide
        .run
        .run_concurrently(
            &wide.env.seams_over(&*contained),
            &pipelines,
            &mut hooks,
            None,
        )
        .expect("the resumed contained run completes at width three");
    drop(hooks);
    drop(pipelines);
    drop(contained);
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    let after_the_coordinator = host.starts_observed().len();
    assert!(after_the_coordinator > after_the_pre_flight + 3);

    let chain = [
        WideTask::independent("alpha"),
        WideTask::after("beta", &["alpha"]),
    ];
    let mut narrow = Wide::durable_contained(
        "reaper-covers-step",
        &chain,
        1,
        WidePlans::default(),
        RecordingRunner::new().answering(wide_responder(&chain, &[])),
        INC_3,
    );
    let stepped = narrow.env.contained(&host, INC_3);
    let seams = narrow.env.seams_over(&*stepped);
    let mut hooks = narrow.env.hooks();
    let mut steps = 0_u32;
    loop {
        steps += 1;
        assert!(steps < 200, "the width-1 loop did not finish");
        match narrow.run.step(&seams, &mut hooks).expect("a step") {
            Progress::Finished { outcome, .. } => {
                assert_eq!(outcome, RunOutcome::Complete);
                break;
            }
            _ => continue,
        }
    }
    drop(hooks);
    drop(stepped);

    let observed = host.starts_observed();
    let uncovered: Vec<&(String, bool)> = observed.iter().filter(|(_, covered)| !covered).collect();
    assert!(
        uncovered.is_empty(),
        "every container start was covered by an armed reaper whose scope selects its labels: \
         uncovered {uncovered:?}"
    );
    let created = host
        .journal()
        .iter()
        .filter(|entry| entry.op == RuntimeOp::Create)
        .count();
    assert_eq!(
        observed.len(),
        created,
        "every container created was started under observation: {observed:?}"
    );
    assert!(
        observed.len() > after_the_coordinator,
        "the width-1 `step` started containers too: {observed:?}"
    );
}
