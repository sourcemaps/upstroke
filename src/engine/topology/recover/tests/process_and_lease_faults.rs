#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

fn the_root_the_pid_keyed_helper_gave_a_first_fixture(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("upstroke-pr7e-{}-{tag}-0", std::process::id()))
}

pub(super) const FIRST_RESUMER: &str = "01KZTFFFFFFFFFFFFFFFFFFFFF";

pub(super) fn the_runs_first_resume_by_an_incarnation_that_then_dies(
    fixture: &Fixture,
    tag: &str,
) -> usize {
    let (_, handle) = resume_as(
        fixture,
        FIRST_RESUMER,
        &runtime_holding_the_record(),
        &mut HarnessTopologyHooks::new(harness()),
    )
    .expect("the run's first resume");
    drop(handle);
    assert_the_creation_prefix_is_complete(fixture, tag);
    assert_eq!(
        durable_kinds(fixture),
        vec!["run_started", "run_resumed"],
        "{tag}: the first resume recorded itself and nothing else"
    );
    assert_no_process_holds_the_run(fixture, tag);
    durable_kinds(fixture).len()
}

/// The first incarnation's death, observed: no process holds the run once
/// this process's own copies of its cleanup lease are released. The first
/// resume's integration-ref write held the lease in this process, and a fork
/// another thread made during it keeps a copy until it execs or exits
/// (`rundir::hold_cleanup_lease_for_child`). So the copies are waited out
/// first (`await_own_lease_copies_release`), with the bound every later
/// resume's wait has, and only a lease an observation finds held is waited
/// on: an observation that fails fails here at once, as the single
/// observation before the wait did, and a copy that outlives the bound still
/// fails. Then `rundir::is_running` is read once, so the run lock, this
/// process's claim and a lock that cannot be inspected read running at once
/// too. A failure names what the wait stopped on and what acquiring the run
/// lock answers.
pub(super) fn assert_no_process_holds_the_run(fixture: &Fixture, tag: &str) {
    let public = fixture.public();
    let released = await_own_lease_copies_release(fixture);
    assert!(
        released.is_ok() && !rundir::is_running(&public),
        "{tag}: and no process holds the run: the cleanup lease's wait {released:?}, the run \
         lock's acquisition {:?}",
        rundir::RunLock::acquire(&public).map(drop)
    );
}

/// What [`await_own_lease_copies_release`] stopped on.
#[derive(Debug)]
pub(super) enum LeaseCopyWait {
    /// An observation answered neither held nor free: the lease file would
    /// not open, or `flock` failed otherwise. `rundir::observe_cleanup_hold`
    /// reads that held, fail-closed; it is no holder, and nothing waits on it.
    Unobservable {
        observation: u32,
        error: std::io::Error,
    },
    /// A lease the observations found held, every one of them, to the bound.
    PastBound(CleanupHoldPastBound),
}

impl std::fmt::Display for LeaseCopyWait {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unobservable { observation, error } => write!(
                f,
                "observation {observation} of the run's cleanup.lock answered neither held nor \
                 free: {error}"
            ),
            Self::PastBound(held) => write!(f, "{held}"),
        }
    }
}

/// The wait for this process's own copies of the run's cleanup lease that
/// comes before the first incarnation's death is read and before a creation
/// body's first resume. It is #320's wait
/// (`wait_for_cleanup_hold_release_observing`), with its bound
/// (`release_bound`), its rest and its acknowledgement of each held reading
/// (`Fixture::holder_observed`), over observations told apart
/// (`workspace_manager::fixture::observe_cleanup_lease`). The production
/// observation reads an inspection error as held, and a wait that trusted it
/// retried the error until it passed (I5-1); here only a lease an observation
/// finds held is waited on, and an observation that fails ends the wait at
/// once with its error.
pub(super) fn await_own_lease_copies_release(fixture: &Fixture) -> Result<(), LeaseCopyWait> {
    let public = fixture.public();
    let bound = fixture.release_bound.get();
    let started = crate::util::test_ambient::instant_now();
    let mut observations = 0_u32;
    loop {
        observations += 1;
        match crate::workspace_manager::fixture::observe_cleanup_lease(&public) {
            Ok(false) => return Ok(()),
            Ok(true) => {}
            Err(error) => {
                return Err(LeaseCopyWait::Unobservable {
                    observation: observations,
                    error,
                });
            }
        }
        fixture.holder_observed(observations);
        let waited = started.elapsed();
        if waited >= bound {
            return Err(LeaseCopyWait::PastBound(CleanupHoldPastBound {
                bound,
                waited,
                observations,
            }));
        }
        crate::workspace_manager::fixture::rest_within(
            Duration::from_millis(50),
            bound.saturating_sub(started.elapsed()),
        );
    }
}

#[cfg(target_os = "linux")]
pub(super) fn run_a_later_resume_whose_every_rest_is_refused_child() {
    use crate::workspace_manager::fixture::{ParkedFork, refuse_rests_on_this_thread};

    let trunk = crate::util::test_ambient::env_var("UPSTROKE_TEST_REST_REFUSED_TRUNK")
        .expect("the parent names the trunk");
    let fixture = Fixture::healthy(&format!("rest-refused-{trunk}"));
    fixture.release_bound.set(Duration::from_millis(100));
    let parked = ParkedFork::holding_the_lease_of(&fixture.public());
    assert!(
        parked.is_alive() && rundir::observe_cleanup_hold(&fixture.public(), &mut NoHooks),
        "the parked fork {} holds the run's cleanup lease",
        parked.pid()
    );
    let before = fixture.log_bytes();
    let first = resume_through(&fixture, &trunk)
        .expect_err("production refuses a first resume at once while the lease is held");
    assert!(
        message(&first).contains("still has a process of its own alive"),
        "the first resume is production's own refusal: {}",
        message(&first)
    );
    assert_eq!(
        fixture.resume_attempts.get(),
        1,
        "the first resume is counted once"
    );
    assert!(
        fixture.hold_past_bound.get().is_none(),
        "a first resume waits for nothing"
    );
    refuse_rests_on_this_thread().expect("every rest of this thread is refused");
    let started = crate::util::test_ambient::instant_now();
    let later = resume_through(&fixture, &trunk).expect_err(
        "a later resume whose wait ran out still reaches production, which refuses the held lease",
    );
    let took = started.elapsed();
    let text = message(&later);
    assert!(
        text.contains("still has a process of its own alive") && text.contains(RUN_ID),
        "production's refusal, naming the run: {text}"
    );
    assert!(
        text.contains("still held after the full 100ms bound"),
        "with the wait's report that its whole bound ran out, every rest refused: {text}"
    );
    assert!(
        took >= Duration::from_millis(100) && took < Duration::from_secs(30),
        "the wait spent its bound and came back to it: {took:?}"
    );
    assert_eq!(
        fixture.resume_attempts.get(),
        2,
        "the later resume is counted once"
    );
    assert_eq!(fixture.log_bytes(), before, "nothing was appended");
    assert!(parked.is_alive(), "the holder outlived both refusals");
    let status = parked.release();
    assert!(
        status.success(),
        "the released fork exited cleanly: {status:?}"
    );
}

#[cfg(target_os = "linux")]
fn resume_through(fixture: &Fixture, trunk: &str) -> Result<(Recovered, RunHandle), UpstrokeError> {
    let mut hooks = HarnessTopologyHooks::new(harness());
    let runtime = runtime_holding_the_record();
    match trunk {
        "resume_with" => {
            resume_with(
                fixture,
                &mut hooks,
                &Given::healthy(fixture, &runtime, &AlwaysCertifies),
            )
            .0
        }
        "resume_as_certified_by" => {
            resume_as_certified_by(fixture, RESUMER, &runtime, &AlwaysCertifies, &mut hooks)
        }
        "resume_holding_manager" => resume_holding_manager(fixture, &fixture.manager(), &mut hooks),
        other => panic!("no trunk is named {other}"),
    }
}

fn worktree_lease_answer(fixture: &Fixture) -> String {
    let exe = std::env::current_exe().expect("the test binary");
    let spec = CommandSpec::new(exe.to_string_lossy().into_owned())
        .arg("--exact")
        .arg("rundir::tests::worktree_lease_probe_child")
        .arg("--ignored")
        .arg("--nocapture")
        .env(
            "UPSTROKE_TEST_WORKTREE_DIR",
            fixture.repo_root.to_string_lossy().into_owned(),
        )
        .env(
            "UPSTROKE_TEST_WORKTREE_GIT_DIR",
            fixture.git_dir.to_string_lossy().into_owned(),
        );
    let output = crate::runner::host::HostRunner::new()
        .run_blocking(&crate::runner::gate_request(
            spec,
            fixture.root.clone(),
            Duration::from_secs(60),
            crate::runner::InvocationId::attempt(
                ALPHA,
                GEN,
                crate::topology::events::AttemptNumber(1),
                crate::runner::invocation::AttemptRole::Gate(0),
                0,
            ),
        ))
        .expect("the lease probe runs through the process funnel");
    assert_eq!(
        output.code,
        Some(0),
        "the lease probe failed: {}",
        output.stderr
    );
    output
        .stdout
        .lines()
        .find(|line| matches!(*line, "absent" | "free" | "refused"))
        .unwrap_or_else(|| panic!("the lease probe gave no answer: {}", output.stdout))
        .to_owned()
}

pub(super) fn a_fault_at_the_worktree_lease_ends_the_resume_and_the_next_resume_converges(
    site: LockSite,
    phase: HookPhase,
    tag: &str,
) {
    use crate::topology::effects::{EntryPhase, ResourceRow, ResumeAction};

    let fixture = Fixture::healthy(tag);
    let lock_file = fixture.worktree_lock_file();
    assert!(
        !lock_file.exists(),
        "{tag}: the planted run has never taken its worktree lease"
    );
    let create = EffectSiteId::Lock(LockSite::CreateWorktreeLockFile);
    let site = EffectSiteId::Lock(site);
    let semantics = site.semantics(match phase {
        HookPhase::Before => EntryPhase::Before,
        HookPhase::After => EntryPhase::After,
        HookPhase::Point { .. } => panic!("a lease site's coordinates are its two hook phases"),
    });
    assert_eq!(
        semantics.rows,
        match (phase, site == create) {
            (HookPhase::After, true) => vec![ResourceRow::R25],
            (HookPhase::After, false) => vec![ResourceRow::R17],
            _ => Vec::new(),
        },
        "{tag}"
    );
    assert_eq!(
        semantics.action,
        if phase == HookPhase::Before {
            ResumeAction::ResumeUnperformed
        } else {
            ResumeAction::AdoptPerformed
        },
        "{tag}"
    );
    let planted = durable_kinds(&fixture).len();
    let before = fixture.log_bytes();

    let faulted = harness();
    let mut armed = ArmedFinalization::new(&faulted, (site, phase));
    let error = message(
        &resume_with_real_refs_hooked(&fixture, &mut armed)
            .expect_err("the fault at the lease ends the resume"),
    );
    drop(armed);
    assert!(
        error.contains(&format!("`{site}` ({phase})")),
        "{tag}: the injected error is the one returned: {error}"
    );
    {
        let seen = faulted.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(
            seen.observed(site, phase),
            "{tag}: the armed coordinate was reached"
        );
        assert!(
            !seen.touched(EffectSiteId::Event(EventSite::OpenLog))
                && !seen.touched(EffectSiteId::RunDir(RunDirSite::RemoveMarker))
                && !seen.touched(EffectSiteId::Event(EventSite::Append)),
            "{tag}: nothing after the lease ran"
        );
    }
    assert_eq!(fixture.log_bytes(), before, "{tag}: nothing was appended");
    let create_performed = (site, phase) != (create, HookPhase::Before);
    assert_eq!(
        lock_file.exists(),
        create_performed,
        "{tag}: the lease's file is left exactly when its create was performed"
    );
    assert!(
        !rundir::is_running(&fixture.public()),
        "{tag}: the run lock went with the command"
    );
    if create_performed {
        assert_eq!(
            worktree_lease_answer(&fixture),
            "free",
            "{tag}: the command that ended holds no lease"
        );
        crate::workspace_manager::fixture::write_file(&lock_file, b"adopted");
    } else {
        assert_eq!(worktree_lease_answer(&fixture), "absent", "{tag}");
    }

    let observed = harness();
    let (_, handle) =
        resume_with_real_refs(&fixture, &observed).expect("the next resume takes the lease");
    {
        let seen = observed.lock().unwrap_or_else(PoisonError::into_inner);
        for (converged, phase) in [
            (LockSite::CreateWorktreeLockFile, HookPhase::Before),
            (LockSite::CreateWorktreeLockFile, HookPhase::After),
            (LockSite::AcquireWorktree, HookPhase::Before),
            (LockSite::AcquireWorktree, HookPhase::After),
        ] {
            assert!(
                seen.observed(EffectSiteId::Lock(converged), phase),
                "{tag}: the next resume runs `Lock.{}` ({phase})",
                converged.name()
            );
        }
    }
    assert_eq!(
        worktree_lease_answer(&fixture),
        "refused",
        "{tag}: the next resume holds the lease"
    );
    drop(handle);
    assert_eq!(
        worktree_lease_answer(&fixture),
        "free",
        "{tag}: and releases it with its handle"
    );
    if create_performed {
        assert_eq!(
            std::fs::read(&lock_file).expect("the lock file reads"),
            b"adopted",
            "{tag}: the file the faulted command created was adopted, not replaced"
        );
    }
    assert_eq!(
        kinds_after(&fixture, planted),
        vec!["run_resumed"],
        "{tag}: the next resume appends after the planted prefix"
    );
    assert_replays_twice_equal(&fixture, tag);
}

pub(super) const SPAWNED_WORKER_PID: &str = "spawned-worker.pid";

struct SpawnPhaseFault {
    inner: crate::runner::HarnessHooks,
    at: Option<(crate::topology::effects::ProcessSite, HookPhase)>,
    injection: Injection,
    pid_file: Option<PathBuf>,
}

impl crate::agent::proc::SpawnHooks for SpawnPhaseFault {
    fn point(&mut self, point: SubEffectPoint) -> Injection {
        self.inner.point(point)
    }

    fn point_mode(&mut self, point: SubEffectPoint, mode: InjectionMode) -> Injection {
        self.inner.point_mode(point, mode)
    }

    fn phase(
        &mut self,
        site: crate::topology::effects::ProcessSite,
        phase: HookPhase,
    ) -> Injection {
        let answered = self.inner.phase(site, phase);
        if Some((site, phase)) == self.at {
            crate::observations::Exported::new(Arc::clone(self.inner.harness()))
                .carried(self.injection)
        } else {
            answered
        }
    }

    fn child_created(&mut self, pid: u32) {
        self.inner.child_created(pid);
        if let Some(file) = &self.pid_file {
            #[cfg(windows)]
            let record = format!(
                "{pid} {}",
                crate::agent::proc::process_creation_time(pid).unwrap_or(0)
            );
            #[cfg(not(windows))]
            let record = pid.to_string();
            crate::workspace_manager::fixture::write_file(file, record.as_bytes());
        }
    }
}

struct SpawningRunner {
    host: crate::runner::host::HostRunner,
    editing: RecordingRunner,
    program: CommandSpec,
    timeout: Option<Duration>,
}

impl crate::runner::contract::tests::InlineRunner for SpawningRunner {
    fn run_inline(&self, request: &RunnerRequest) -> Result<ProcessOutput, RunnerError> {
        if request.role == crate::runner::ExecutionRole::Implement {
            self.host.run_blocking(&RunnerRequest {
                command: self.program.clone(),
                timeout: self.timeout.unwrap_or(request.timeout),
                ..request.clone()
            })?;
        }
        self.editing.run_blocking(request)
    }
}

fn this_binary_running(test: &str) -> CommandSpec {
    CommandSpec::new(
        std::env::current_exe()
            .expect("the test binary")
            .to_string_lossy()
            .into_owned(),
    )
    .arg("--exact")
    .arg(test)
    .arg("--ignored")
}

fn spawn_point_named(name: &str) -> SubEffectPoint {
    crate::runner::SPAWN_SITE
        .sub_effects()
        .iter()
        .copied()
        .find(|point| point.name() == name)
        .unwrap_or_else(|| panic!("`{name}` is not a point of `Process.Spawn`"))
}

pub(super) fn run_process_spawn_kill_child() {
    use crate::engine::topology::select::Ceiling;

    let root = PathBuf::from(
        crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_ROOT")
            .expect("the parent names the fixture root"),
    );
    let coordinate = crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_COORDINATE")
        .expect("the parent names the coordinate");
    let fixture = Fixture::adopted_by_a_kill_child(root, plan());
    let harness = harness();
    let at = if coordinate == "After" {
        Some((
            crate::topology::effects::ProcessSite::Spawn,
            HookPhase::After,
        ))
    } else {
        harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .arm(
                crate::runner::SPAWN_SITE,
                spawn_point_named(&coordinate),
                InjectionMode::Kill,
            )
            .expect("the point supports a kill");
        None
    };
    let mut hooks = SpawnPhaseFault {
        inner: crate::runner::HarnessHooks::new(Arc::clone(&harness)),
        at,
        injection: Injection::Kill,
        pid_file: Some(fixture.root.join(SPAWNED_WORKER_PID)),
    };
    if coordinate == "AmbientJobJoined" {
        let contained = crate::runner::host::contain_write_command(&mut hooks);
        panic!("the kill at `{coordinate}` did not take this process: {contained:?}");
    }
    crate::runner::host::contain_write_command(&mut crate::agent::proc::NoHooks)
        .expect("the coordinator is contained, as every write command is before it spawns");
    let runner = SpawningRunner {
        host: crate::runner::host::HostRunner::new().with_hooks(Box::new(hooks)),
        editing: RecordingRunner::editing(),
        program: this_binary_running("engine::topology::coverage::tests::sleeps_until_terminated"),
        timeout: None,
    };
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    with_live_run_hooked_runner(
        &fixture,
        &harness,
        Ceiling::unlimited(),
        &adapters,
        &runner,
        |run, seams, hooks| {
            let stepped = run.step(seams, hooks).map(|_| ());
            panic!("the kill at `{coordinate}` did not take this process: {stepped:?}");
        },
    );
}

pub(super) fn a_fault_at_the_workers_termination_ends_the_step_and_the_next_resume_converges(
    phase: HookPhase,
    tag: &str,
) {
    use crate::engine::topology::select::Ceiling;
    use crate::topology::effects::ProcessSite;

    let fixture = Fixture::healthy(tag);
    let planted = durable_kinds(&fixture).len();
    let site = EffectSiteId::Process(ProcessSite::Terminate);
    let faulted = harness();
    let runner = SpawningRunner {
        host: crate::runner::host::HostRunner::new().with_hooks(Box::new(SpawnPhaseFault {
            inner: crate::runner::HarnessHooks::new(Arc::clone(&faulted)),
            at: Some((ProcessSite::Terminate, phase)),
            injection: Injection::Error,
            pid_file: None,
        })),
        editing: RecordingRunner::editing(),
        program: this_binary_running("engine::topology::coverage::tests::sleeps_until_terminated"),
        timeout: Some(Duration::from_secs(1)),
    };
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let stepped = with_live_run_hooked_runner(
        &fixture,
        &faulted,
        Ceiling::unlimited(),
        &adapters,
        &runner,
        |run, seams, hooks| run.step(seams, hooks),
    );
    let error = message(&stepped.expect_err("the fault at the worker's termination ends the step"));
    assert!(
        error.contains("Terminate") && error.contains(&format!("({phase})")),
        "{tag}: the injected error is the one the step returns: {error}"
    );
    assert!(
        faulted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .observed(site, phase),
        "{tag}: the worker outlived its timeout and the funnel reached `{site}` ({phase})"
    );
    assert_eq!(
        kinds_after(&fixture, planted),
        vec!["run_resumed", "task_dispatched", "attempt_started"],
        "{tag}: the attempt is left in flight"
    );
    assert!(
        wait_for_cleanup_hold_release(&fixture.public()),
        "{tag}: no hold outlives the step: the funnel settled the worker it could not terminate \
         cleanly"
    );

    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed));
    let (recovered, handle) = resume_as(
        &fixture,
        "01KZTCCCCCCCCCCCCCCCCCCCCC",
        &runtime_holding_the_record(),
        &mut hooks,
    )
    .expect("the next resume converges");
    assert_eq!(
        recovered.interrupted, 1,
        "{tag}: step (d) settles the attempt"
    );
    let runner = RecordingRunner::editing();
    let driven = drive_handle(
        &fixture,
        handle,
        &DriveSeams::default(),
        1,
        &runner,
        &mut hooks,
    );
    drop(hooks);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Settled {
                key: ALPHA,
                accepted: true,
                ..
            }))
        ),
        "{tag}: the next attempt is accepted: {:?}",
        driven
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
    );
    assert_replays_twice_equal(&fixture, tag);
}

pub(super) fn run_an_error_before_the_workers_process_is_spawned_spawns_nothing_and_the_next_step_spawns_it()
 {
    use crate::engine::topology::select::Ceiling;

    let tag = "spawn-error-before";
    let fixture = Fixture::healthy(tag);
    let planted = durable_kinds(&fixture).len();
    let site = crate::runner::SPAWN_SITE;
    let faulted = harness();
    let created_in_the_refused_step = fixture.root.join("created-in-the-refused-step.pid");
    let runner = SpawningRunner {
        host: crate::runner::host::HostRunner::new().with_hooks(Box::new(SpawnPhaseFault {
            inner: crate::runner::HarnessHooks::new(Arc::clone(&faulted)),
            at: Some((
                crate::topology::effects::ProcessSite::Spawn,
                HookPhase::Before,
            )),
            injection: Injection::Error,
            pid_file: Some(created_in_the_refused_step.clone()),
        })),
        editing: RecordingRunner::editing(),
        program: this_binary_running("a_test_this_tree_does_not_contain_and_never_will"),
        timeout: None,
    };
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let first = with_live_run_hooked_runner(
        &fixture,
        &faulted,
        Ceiling::unlimited(),
        &adapters,
        &runner,
        |run, seams, hooks| run.step(seams, hooks),
    );
    {
        let seen = faulted.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(
            seen.observed(site, HookPhase::Before) && !seen.observed(site, HookPhase::After),
            "{tag}: the error came at the spawn's before phase"
        );
    }
    assert!(
        !created_in_the_refused_step.exists(),
        "{tag}: the funnel created a worker process before the refusal: {:?}",
        std::fs::read_to_string(&created_in_the_refused_step)
    );
    let kinds = kinds_after(&fixture, planted);
    assert!(
        kinds.starts_with(&[
            "run_resumed".to_owned(),
            "task_dispatched".to_owned(),
            "attempt_started".to_owned()
        ]) && !kinds.iter().any(|kind| kind == "candidate_prepared"),
        "{tag}: the attempt started and produced no candidate: {kinds:?} ({first:?})"
    );
    assert!(
        wait_for_cleanup_hold_release(&fixture.public()),
        "{tag}: no hold outlives a spawn that never happened"
    );

    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed));
    let (_, handle) = resume_as(
        &fixture,
        "01KZTCCCCCCCCCCCCCCCCCCCCC",
        &runtime_holding_the_record(),
        &mut hooks,
    )
    .expect("the next resume converges");
    let created_in_the_next_step = fixture.root.join("created-in-the-next-step.pid");
    let runner = SpawningRunner {
        host: crate::runner::host::HostRunner::new().with_hooks(Box::new(SpawnPhaseFault {
            inner: crate::runner::HarnessHooks::new(harness()),
            at: None,
            injection: Injection::Proceed,
            pid_file: Some(created_in_the_next_step.clone()),
        })),
        editing: RecordingRunner::editing(),
        program: this_binary_running("a_test_this_tree_does_not_contain_and_never_will"),
        timeout: None,
    };
    let driven = drive_handle(
        &fixture,
        handle,
        &DriveSeams::default(),
        2,
        &runner,
        &mut hooks,
    );
    drop(hooks);
    assert!(
        created_in_the_next_step.exists(),
        "{tag}: the next attempt's worker process was created through the funnel"
    );
    assert!(
        driven.progress.iter().any(|step| matches!(
            step,
            Ok(Progress::Settled {
                key: ALPHA,
                accepted: true,
                ..
            })
        )),
        "{tag}: the attempt whose worker was spawned is accepted: {:?}",
        driven
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
    );
    assert_replays_twice_equal(&fixture, tag);
}

struct ContainerKilledAt {
    inner: crate::runner::container::HarnessHooks,
    at: (EffectSiteId, HookPhase),
}

impl crate::runner::container::ContainerHooks for ContainerKilledAt {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        let answered = self.inner.phase(site, phase);
        if (site, phase) == self.at {
            crate::observations::Exported::new(Arc::clone(self.inner.harness()))
                .carried(Injection::Kill)
        } else {
            answered
        }
    }

    fn trace(&self) -> ContainerTrace {
        self.inner.trace()
    }
}

fn mount_phase_named(name: &str) -> HookPhase {
    match name {
        "Before" => HookPhase::Before,
        "After" => HookPhase::After,
        other => panic!("`{other}` is not a phase of `Container.MountGitView`"),
    }
}

pub(super) fn run_container_mount_kill_child() {
    use crate::topology::effects::ContainerSite;

    let root = PathBuf::from(
        crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_ROOT")
            .expect("the parent names the fixture root"),
    );
    let phase = mount_phase_named(
        &crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_COORDINATE")
            .expect("the parent names the phase"),
    );
    let fixture = Fixture::adopted_by_a_kill_child(root, plan_with(true));
    let fake = runtime_holding_the_record();
    let runner =
        production_container_runner(&fixture, &fake).with_hooks(Box::new(ContainerKilledAt {
            inner: crate::runner::container::HarnessHooks::new(harness()),
            at: (EffectSiteId::Container(ContainerSite::MountGitView), phase),
        }));
    let driven = drive_with(
        &fixture,
        &DriveSeams::default(),
        1,
        &runner,
        &mut HarnessTopologyHooks::new(harness()),
    );
    panic!(
        "the kill at the git view's mount ({phase}) did not take this process: {:?}",
        driven
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
    );
}

#[derive(Clone, Copy, Debug)]
pub(super) struct CleanupHoldPastBound {
    bound: Duration,
    waited: Duration,
    observations: u32,
}

impl std::fmt::Display for CleanupHoldPastBound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the run's cleanup.lock was still held after the full {:?} bound, every one of {} \
             observations over {:?} finding it held",
            self.bound, self.observations, self.waited
        )
    }
}

pub(super) const RELEASE_BOUND: Duration = Duration::from_secs(20);

pub(super) fn wait_for_cleanup_hold_release_within(
    public: &Path,
    bound: Duration,
) -> Result<(), CleanupHoldPastBound> {
    wait_for_cleanup_hold_release_observing(public, bound, &mut |_| {})
}

fn wait_for_cleanup_hold_release_observing(
    public: &Path,
    bound: Duration,
    on_held: &mut dyn FnMut(u32),
) -> Result<(), CleanupHoldPastBound> {
    let started = crate::util::test_ambient::instant_now();
    let mut observations = 0_u32;
    loop {
        observations += 1;
        if !rundir::observe_cleanup_hold(public, &mut crate::rundir::NoHooks) {
            return Ok(());
        }
        on_held(observations);
        let waited = started.elapsed();
        if waited >= bound {
            return Err(CleanupHoldPastBound {
                bound,
                waited,
                observations,
            });
        }
        crate::workspace_manager::fixture::rest_within(
            Duration::from_millis(50),
            bound.saturating_sub(started.elapsed()),
        );
    }
}

pub(super) fn wait_for_cleanup_hold_release(public: &Path) -> bool {
    wait_for_cleanup_hold_release_within(public, RELEASE_BOUND).is_ok()
}

pub(super) fn await_previous_incarnations_release(
    fixture: &Fixture,
) -> Option<CleanupHoldPastBound> {
    let attempts = fixture.resume_attempts.get();
    fixture.resume_attempts.set(attempts + 1);
    if attempts == 0 {
        return None;
    }
    let past_bound = wait_for_cleanup_hold_release_observing(
        &fixture.public(),
        fixture.release_bound.get(),
        &mut |observation| fixture.holder_observed(observation),
    )
    .err();
    fixture.hold_past_bound.set(past_bound);
    past_bound
}

pub(super) fn refusal_after_an_expired_wait(
    error: UpstrokeError,
    past_bound: Option<CleanupHoldPastBound>,
) -> UpstrokeError {
    match (error, past_bound) {
        (UpstrokeError::Refused { message }, Some(held))
            if message.contains("holds the run's cleanup lease") =>
        {
            UpstrokeError::Refused {
                message: format!(
                    "{message} -- after the fixture had waited for the previous incarnation's \
                     release: {held}"
                ),
            }
        }
        (error, _) => error,
    }
}

thread_local! {
    static ABANDONED_AT: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

fn abandon_the_build(owner: &mut OwnerRecord) {
    ABANDONED_AT.set(Some(PathBuf::from(&owner.public_dir)));
    panic!("the build is abandoned half-way");
}

#[cfg(unix)]
pub(super) fn run_a_host_integration_reaper_holds_the_runs_cleanup_lease() {
    struct LeaseObserver {
        public: PathBuf,
        holds: Arc<Mutex<Vec<bool>>>,
    }

    impl crate::agent::proc::SpawnHooks for LeaseObserver {
        fn point(&mut self, point: SubEffectPoint) -> Injection {
            if point == SubEffectPoint::ReaperStarted {
                self.holds
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(rundir::observe_cleanup_hold(&self.public, &mut NoHooks));
            }
            Injection::Proceed
        }
    }

    let fixture = Fixture::build(
        "host-reaper-lease",
        Damage {
            two_tasks: true,
            host_runner: true,
            host_gate: Some("exit 1"),
            ..Damage::default()
        },
    );
    plant_stale_verification(&fixture);
    let holds = Arc::new(Mutex::new(Vec::new()));
    let runner = crate::runner::host::HostRunner::new().with_hooks(Box::new(LeaseObserver {
        public: fixture.public(),
        holds: Arc::clone(&holds),
    }));
    let driven = drive_with(
        &fixture,
        &DriveSeams::default(),
        1,
        &runner,
        &mut HarnessTopologyHooks::new(harness()),
    );
    assert!(
        matches!(driven.progress.first(), Some(Ok(Progress::Rejected { .. }))),
        "the re-verification ran its gate through the production host runner and the gate's \
         exit 1 rejected it: {:?}",
        driven.progress
    );
    let observed = holds.lock().unwrap_or_else(PoisonError::into_inner).clone();
    assert!(
        !observed.is_empty(),
        "no reaper was started for the gate, so nothing was observed"
    );
    assert!(
        observed.iter().all(|held| *held),
        "at ReaperStarted the gate's reaper held no lease on this run's cleanup.lock (R28), so a \
         resume after the coordinator's death would take the exclusive side while the reaper \
         still reclaims the group: {observed:?}"
    );
    if let Err(held) = wait_for_cleanup_hold_release_within(&fixture.public(), RELEASE_BOUND) {
        panic!("the hold outlived the reaper that took it: {held}");
    }
}

pub(super) fn run_a_fixture_never_builds_on_a_root_a_crashed_process_under_this_pid_left() {
    let tag = format!("recycled-{}", crate::ulid::ulid());
    let predecessor = Predecessor {
        root: the_root_the_pid_keyed_helper_gave_a_first_fixture(&tag),
    };
    let left = predecessor.root.join("a-crashed-fixtures-bytes");
    crate::workspace_manager::fixture::write_file(&left, b"a predecessor's fixture");

    let fixture = Fixture::healthy(&tag);

    assert_ne!(
        fixture.root, predecessor.root,
        "the fixture was built on the root a crashed process under this pid left"
    );
    assert!(
        !fixture.root.join("a-crashed-fixtures-bytes").exists(),
        "a fresh fixture holds a predecessor's bytes"
    );
    drop(fixture);
    assert_eq!(
        crate::util::read_file_bounded(&left).expect("the predecessor's bytes survive the fixture"),
        b"a predecessor's fixture",
        "the fixture's teardown removed a root it never owned"
    );
}

pub(super) fn run_a_build_that_panics_half_way_leaves_no_tree_behind() {
    let outcome = std::panic::catch_unwind(|| {
        Fixture::build(
            "abandoned-build",
            Damage {
                owner: Some(abandon_the_build),
                ..Damage::default()
            },
        )
    });
    assert!(outcome.is_err(), "the build has to actually panic");
    let public = ABANDONED_AT
        .take()
        .expect("the build reached the owner record before it was abandoned");
    let root = public
        .ancestors()
        .nth(4)
        .expect("the public directory is four levels below the fixture root");
    assert!(
        crate::rundir::scratch_tree::proves_absent(root),
        "the half-built fixture survived the panic: {}",
        root.display()
    );
}

#[cfg(unix)]
pub(super) fn run_a_lease_copy_a_sibling_fork_inherited_is_waited_out_before_the_next_incarnation_resumes()
 {
    use crate::workspace_manager::fixture::ParkedFork;

    let fixture = Fixture::two_tasks("inherited-lease-copy");
    plant_stale_verification(&fixture);
    let first = drive(&fixture, &DriveSeams::default(), 1);
    first
        .progress
        .first()
        .expect("one step")
        .as_ref()
        .expect("the previous incarnation re-verified and published");
    assert_eq!(
        fixture.resume_attempts.get(),
        1,
        "the previous incarnation was this process's first resume of the run"
    );

    let parked = ParkedFork::holding_the_lease_of(&fixture.public());
    let holder = parked.pid();
    assert!(parked.is_alive(), "the parked fork {holder} is alive");
    assert!(
        rundir::observe_cleanup_hold(&fixture.public(), &mut NoHooks),
        "and its inherited copy alone holds the run's cleanup lease, this process having closed \
         its own"
    );
    fixture.release_once_held.replace(Some(parked));
    let resumed = resume_as(
        &fixture,
        "resumer-after-the-fork",
        &runtime_holding_the_record(),
        &mut HarnessTopologyHooks::new(harness()),
    );
    let Some((released_at, status)) = fixture.holder_released.get() else {
        panic!(
            "the later resume's wait observed the copy held and, from inside that observation, \
             released the fork {holder}: without the wait there is no observation and no release"
        );
    };
    assert_eq!(
        released_at, 1,
        "the wait's first observation read the copy held, so the release came after it and the \
         resume after the release"
    );
    assert!(
        status.success(),
        "the released fork exited cleanly: {status:?}"
    );
    let (_, handle) =
        resumed.expect("the next incarnation resumes once the parked fork's copy is released");
    assert!(
        fixture.hold_past_bound.get().is_none(),
        "the wait ended inside its bound: {:?}",
        fixture.hold_past_bound.get()
    );
    drop(handle);
}

#[cfg(unix)]
pub(super) fn run_a_lease_holder_that_outlives_the_bound_still_refuses_the_next_incarnation() {
    use crate::workspace_manager::fixture::ParkedFork;

    let fixture = Fixture::two_tasks("lease-holder-past-bound");
    plant_stale_verification(&fixture);
    fixture.release_bound.set(Duration::from_millis(500));
    let first = drive(&fixture, &DriveSeams::default(), 1);
    first
        .progress
        .first()
        .expect("one step")
        .as_ref()
        .expect("the previous incarnation re-verified and published");
    let before = fixture.log_bytes();

    // Two parked copies of the lease: the holder that outlives the bound, and
    // a sibling -- a second fork in its own window -- whose copy outlasts the
    // holder's release, which is the condition the observation after that
    // release is bounded for.
    let parked = ParkedFork::holding_the_lease_of(&fixture.public());
    let sibling = ParkedFork::holding_the_lease_of(&fixture.public());
    let holder = parked.pid();
    let sibling_pid = sibling.pid();
    assert!(
        rundir::observe_cleanup_hold(&fixture.public(), &mut NoHooks),
        "the parked forks' copies hold the run's cleanup lease"
    );
    let started = crate::util::test_ambient::instant_now();
    let error = resume_as(
        &fixture,
        "resumer-past-the-bound",
        &runtime_holding_the_record(),
        &mut HarnessTopologyHooks::new(harness()),
    )
    .expect_err("a holder still alive after the bound is refused by the resume itself");
    let refused_after = started.elapsed();
    let text = message(&error);
    assert!(
        text.contains("still has a process of its own alive") && text.contains(RUN_ID),
        "the production refusal, naming the run: {text}"
    );
    assert!(
        text.contains("still held after the full 500ms bound"),
        "and the fixture's note that it waited the bound out first: {text}"
    );
    let held = fixture
        .hold_past_bound
        .get()
        .expect("the wait recorded that it ran out");
    assert!(
        held.waited >= held.bound,
        "the wait ran its whole bound: {held}"
    );
    assert!(
        refused_after >= Duration::from_millis(500),
        "the bound was waited out before the resume was made: {refused_after:?}"
    );
    assert!(
        parked.is_alive() && rundir::observe_cleanup_hold(&fixture.public(), &mut NoHooks),
        "the holder {holder} outlived the probe that refused: alive and holding after it"
    );
    assert_eq!(
        fixture.log_bytes(),
        before,
        "nothing was appended: resumable"
    );

    let status = parked.release();
    assert!(
        status.success(),
        "the released fork exited cleanly: {status:?}"
    );
    // The lease is still held, by the sibling's copy: observed within the
    // bound with the sibling's release in the observation's hands, so that
    // held, released, free is an order the observation acknowledged, and a
    // single observation right after the holder's release -- which reads the
    // sibling's copy -- is never made.
    let mut sibling = Some(sibling);
    let mut released = None;
    let observed = wait_for_cleanup_hold_release_observing(
        &fixture.public(),
        RELEASE_BOUND,
        &mut |observation| {
            if let Some(sibling) = sibling.take() {
                released = Some((observation, sibling.release()));
            }
        },
    );
    let (released_at, sibling_status) = released.expect(
        "the observation after the holder's release read the sibling's copy held, and only then \
         released the sibling",
    );
    assert_eq!(
        released_at, 1,
        "the sibling {sibling_pid} held its copy until the first observation had read it"
    );
    assert!(
        sibling_status.success(),
        "the released sibling exited cleanly: {sibling_status:?}"
    );
    if let Err(held) = observed {
        panic!("released with the forks' exits: {held}");
    }
    let (_, handle) = resume_as(
        &fixture,
        "resumer-after-the-holder",
        &runtime_holding_the_record(),
        &mut HarnessTopologyHooks::new(harness()),
    )
    .expect("with the holder gone the next incarnation resumes");
    drop(handle);
}

pub(super) fn run_a_call_census_needle_is_not_satisfied_by_a_longer_name_ending_in_it() {
    assert_eq!(
        crate::effects::census_domain::production_calls(
            "            .refuse_unexpected_refs(&namespace, &expected)?;\n",
            "expected_refs",
            crate::effects::census_domain::Call::Free
        ),
        0,
        "a longer identifier ending in the entry's name satisfied its census entry"
    );
    assert_eq!(
        crate::effects::census_domain::production_calls(
            "        let expected = crate::engine::topology::candidate::expected_refs(&r, f);\n",
            "expected_refs",
            crate::effects::census_domain::Call::Free
        ),
        1,
        "a genuine call through a path was rejected: `:` is not an identifier byte"
    );
    assert_eq!(
        crate::effects::census_domain::production_calls(
            "    let e = expected_refs(&run_id, fold);\n",
            "expected_refs",
            crate::effects::census_domain::Call::Free
        ),
        1,
        "a genuine bare call was rejected"
    );
    assert_eq!(
        crate::effects::census_domain::production_calls(
            "pub fn expected_refs(run_id: &str, fold: &TopologyFold) -> Vec<String> {\n",
            "expected_refs",
            crate::effects::census_domain::Call::Free
        ),
        0,
        "a definition is not a call: a function that calls only itself is what this census exists \
         to catch"
    );

    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let source =
        std::fs::read_to_string(manifest.join("src/workspace_manager.rs")).expect("a source file");
    let moved = std::fs::read_to_string(manifest.join("src/workspace_manager/tests.rs"))
        .expect("a source file");
    let code = crate::effects::production_code(&source);
    let whole = source.matches("expected_refs(").count() + moved.matches("expected_refs(").count();
    let region = code.matches("expected_refs(").count();
    assert!(
        whole >= 4 && region >= 1,
        "`workspace_manager` no longer carries the substring this test is about ({whole} in \
         the module, {region} in the production region), so the zero below proves nothing"
    );
    assert_eq!(
        crate::effects::census_domain::production_calls(
            &code,
            "expected_refs",
            crate::effects::census_domain::Call::Free
        ),
        0,
        "the production region of `workspace_manager.rs` has {region} occurrence(s) of \
         `expected_refs(` and every one of them belongs to `refuse_unexpected_refs`; counting \
         them is how a census entry gets proved by a function that is not the one it names"
    );
}
