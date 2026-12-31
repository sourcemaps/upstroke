#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

// Protocol (standards §10): the policy owns its writer. The verification
// that plants the tear stores it once; `finish`, or the drop when a test
// unwinds first, cancels it through its channel and joins it, so nothing it
// does lands after the fixture is reclaimed. The lock (§6) guards only that
// handle, stored once and taken once: `problem` takes `&self` on a
// pipeline's thread.
pub(in super::super) struct TearsAForeignRegistration {
    admin: PathBuf,
    head: String,
    common: PathBuf,
    finishes: bool,
    watchdog: Duration,
    remaining: std::sync::atomic::AtomicUsize,
    writer: std::sync::Mutex<Option<ForeignWriter>>,
}

struct ForeignWriter {
    cancel: std::sync::mpsc::Sender<()>,
    handle: std::thread::JoinHandle<Result<(), String>>,
}

impl TearsAForeignRegistration {
    pub(in super::super) fn new(
        admin: PathBuf,
        head: String,
        common: PathBuf,
        finishes: bool,
        watchdog: Duration,
    ) -> Self {
        Self {
            admin,
            head,
            common,
            finishes,
            watchdog,
            remaining: std::sync::atomic::AtomicUsize::new(1),
            writer: std::sync::Mutex::new(None),
        }
    }

    pub(in super::super) fn finish(&self) -> Result<(), String> {
        self.settle(true)
    }

    pub(in super::super) fn settle(&self, cancel: bool) -> Result<(), String> {
        let writer = self
            .writer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let Some(ForeignWriter {
            cancel: canceller,
            handle,
        }) = writer
        else {
            return Err(format!(
                "no writer was started for the registration at {}: no verification planted \
                 the tear, or it was planted with `finishes` false",
                self.admin.display()
            ));
        };
        if cancel {
            let _ = canceller.send(());
        }
        handle.join().unwrap_or_else(|_| {
            Err(format!(
                "the writer of the registration at {} panicked",
                self.admin.display()
            ))
        })
    }

    fn start_writer(&self) -> ForeignWriter {
        let before = crate::workspace_manager::contended_attempts(&self.common);
        let (admin, common, watchdog) = (self.admin.clone(), self.common.clone(), self.watchdog);
        let (cancel, cancelled) = std::sync::mpsc::channel::<()>();
        let handle = std::thread::spawn(move || {
            let deadline = crate::util::test_ambient::instant_now() + watchdog;
            loop {
                if crate::workspace_manager::contended_attempts(&common) > before {
                    crate::workspace_manager::fixture::write_file(
                        &admin.join("commondir"),
                        b"../..\n",
                    );
                    return Ok(());
                }
                let left =
                    deadline.saturating_duration_since(crate::util::test_ambient::instant_now());
                if left.is_zero() {
                    return Err(format!(
                        "no registry access failed on the registration planted at {} within \
                         {watchdog:?}, so its writer wrote nothing",
                        admin.display()
                    ));
                }
                match cancelled.recv_timeout(left.min(Duration::from_millis(1))) {
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        return Err(format!(
                            "the writer of the registration planted at {} was cancelled \
                             before any registry access failed on it, and wrote nothing",
                            admin.display()
                        ));
                    }
                }
            }
        });
        ForeignWriter { cancel, handle }
    }
}

impl Drop for TearsAForeignRegistration {
    fn drop(&mut self) {
        let held = self
            .writer
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some();
        if !held {
            return;
        }
        if let Err(why) = self.settle(true) {
            if std::thread::panicking() {
                crate::workspace_manager::fixture::say(&why);
            } else {
                panic!("{why}");
            }
        }
    }
}

impl ReviewInputPolicy for TearsAForeignRegistration {
    fn problem(
        &self,
        worktree: &std::path::Path,
        _tree: &str,
    ) -> Result<Option<String>, UpstrokeError> {
        let verifying = worktree.parent().and_then(std::path::Path::file_name)
            == Some(std::ffi::OsStr::new("merge"));
        if verifying
            && self
                .remaining
                .compare_exchange(
                    1,
                    0,
                    std::sync::atomic::Ordering::SeqCst,
                    std::sync::atomic::Ordering::SeqCst,
                )
                .is_ok()
        {
            let checkout = self.admin.join("foreign-checkout").join(".git");
            crate::workspace_manager::fixture::write_file(
                &self.admin.join("HEAD"),
                format!("{}\n", self.head).as_bytes(),
            );
            crate::workspace_manager::fixture::write_file(
                &self.admin.join("gitdir"),
                format!(
                    "{}\n",
                    crate::workspace_manager::fixture::as_git_writes_it(&checkout)
                )
                .as_bytes(),
            );
            crate::workspace_manager::fixture::write_file(&self.admin.join("commondir"), b"");
            if self.finishes {
                let writer = self.start_writer();
                *self
                    .writer
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(writer);
            }
        }
        Ok(None)
    }
}

pub(in super::super) fn registry_drive(
    wide: &mut Wide,
    policy: Arc<dyn ReviewInputPolicy + Send + Sync>,
) -> Result<Progress, UpstrokeError> {
    let mut hooks = wide.env.hooks();
    let mut pipelines = wide.env.pipelines();
    pipelines.input_policy = policy;
    let runner = Arc::clone(&wide.env.runner);
    let mut scheduler = Scheduler::first(&runner);
    wide.run.run_concurrently(
        &wide.env.seams(),
        &pipelines,
        &mut hooks,
        Some(&mut scheduler),
    )
}

pub(in super::super) fn tearing(
    wide: &Wide,
    name: &str,
    finishes: bool,
) -> (Arc<TearsAForeignRegistration>, PathBuf) {
    let common = wide.env.fixture.manager.common_git_dir().to_path_buf();
    let admin = common.join("worktrees").join(name);
    let policy = Arc::new(TearsAForeignRegistration::new(
        admin.clone(),
        wide.env.fixture.head.clone(),
        common,
        finishes,
        BOUND,
    ));
    (policy, admin)
}

#[derive(Clone, Copy)]
pub(in super::super) enum TearAt {
    Fold(fn(&TopologyEventBody) -> bool),
    Access(fn(&TopologyEventBody) -> bool, usize),
}

pub(in super::super) struct Prober {
    pub(in super::super) cancel: std::sync::mpsc::Sender<()>,
    pub(in super::super) handle: std::thread::JoinHandle<Result<(), String>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum Wakes {
    Entered,
    Ended,
    Contended,
    Never,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum Torn {
    CommondirEmpty,
    GitdirMissing,
    /// A registration whose `gitdir` cannot be read: a directory stands
    /// where the file should be. The removal's scan and the registry read
    /// that discovers earlier incarnations' instances both fail on it,
    /// where they pass over the two shapes above (the follow-up C record,
    /// §6.11).
    GitdirUnreadable,
}

#[derive(Clone)]
pub(in super::super) struct Plant {
    pub(in super::super) admin: PathBuf,
    pub(in super::super) head: String,
    pub(in super::super) runner: Arc<RecordingRunner>,
    pub(in super::super) wakes: Wakes,
    pub(in super::super) common: PathBuf,
    pub(in super::super) torn: Torn,
}

impl Plant {
    pub(in super::super) fn finish_tear(&self) {
        if self.torn == Torn::GitdirUnreadable {
            crate::workspace_manager::fixture::remove_dir(&self.admin.join("gitdir"));
        }
        if matches!(self.torn, Torn::GitdirMissing | Torn::GitdirUnreadable) {
            self.whole();
        }
        crate::workspace_manager::fixture::write_file(&self.admin.join("commondir"), b"../..\n");
        if self.torn == Torn::GitdirMissing {
            crate::workspace_manager::fixture::remove_file(&self.admin.join("locked"));
        }
    }

    pub(in super::super) fn whole(&self) {
        let checkout = self.admin.join("foreign-checkout").join(".git");
        crate::workspace_manager::fixture::write_file(
            &self.admin.join("HEAD"),
            format!("{}\n", self.head).as_bytes(),
        );
        crate::workspace_manager::fixture::write_file(
            &self.admin.join("gitdir"),
            format!(
                "{}\n",
                crate::workspace_manager::fixture::as_git_writes_it(&checkout)
            )
            .as_bytes(),
        );
    }

    pub(in super::super) fn tear(&self) -> Prober {
        self.tear_sampling_every(Duration::from_millis(1))
    }

    pub(in super::super) fn tear_sampling_every(&self, every: Duration) -> Prober {
        match self.torn {
            Torn::CommondirEmpty => {
                self.whole();
                crate::workspace_manager::fixture::write_file(&self.admin.join("commondir"), b"");
            }
            Torn::GitdirMissing => {
                crate::workspace_manager::fixture::write_file(
                    &self.admin.join("locked"),
                    b"initializing\n",
                );
            }
            Torn::GitdirUnreadable => {
                crate::workspace_manager::fixture::write_file(
                    &self.admin.join("HEAD"),
                    format!("{}\n", self.head).as_bytes(),
                );
                crate::workspace_manager::fixture::write_file(
                    &self.admin.join("commondir"),
                    b"../..\n",
                );
                crate::workspace_manager::fixture::create_dir(&self.admin.join("gitdir"));
            }
        }
        let (cancel, cancelled) = std::sync::mpsc::channel::<()>();
        if self.wakes == Wakes::Never {
            let handle = std::thread::spawn(move || {
                let _ = cancelled.recv_timeout(BOUND);
                Ok(())
            });
            return Prober { cancel, handle };
        }
        let (wakes, common) = (self.wakes, self.common.clone());
        let progress = move |runner: &RecordingRunner| match wakes {
            Wakes::Entered => runner.ran().len(),
            Wakes::Ended => runner.endings().len(),
            Wakes::Contended => crate::workspace_manager::contended_attempts(&common),
            Wakes::Never => 0,
        };
        let before = progress(&self.runner);
        let (admin, runner, finishing) =
            (self.admin.clone(), Arc::clone(&self.runner), self.clone());
        let handle = std::thread::spawn(move || {
            let deadline = crate::util::test_ambient::instant_now() + BOUND;
            loop {
                let left =
                    deadline.saturating_duration_since(crate::util::test_ambient::instant_now());
                let cancelled_now = !matches!(
                    cancelled.recv_timeout(left.min(every)),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                );
                if progress(&runner) > before {
                    finishing.finish_tear();
                    return Ok(());
                }
                if cancelled_now {
                    return Err(format!(
                        "{} before the prober of the tear planted at {} was cancelled, so \
                         the registration stayed torn",
                        wakes.not_seen(),
                        admin.display()
                    ));
                }
                if left.is_zero() {
                    return Err(format!(
                        "{} within {BOUND:?} of the tear planted at {}, so nothing finished \
                         it",
                        wakes.not_seen(),
                        admin.display()
                    ));
                }
            }
        });
        Prober { cancel, handle }
    }
}

impl Wakes {
    fn not_seen(self) -> &'static str {
        match self {
            Wakes::Entered => "no invocation reached the runner",
            Wakes::Ended => "no invocation left the runner",
            Wakes::Contended => "no registry access failed on the tear",
            Wakes::Never => "nothing was awaited",
        }
    }
}

pub(in super::super) type FoldAct = (fn(&TopologyEventBody) -> bool, Box<dyn FnMut()>);

pub(in super::super) const WITNESS_REGISTRY_DEADLINE: Duration = Duration::from_secs(10);

pub(in super::super) struct TearHeld {
    pub(in super::super) inner: crate::engine::topology::seams::HarnessTopologyHooks,
    pub(in super::super) at: TearAt,
    pub(in super::super) plant: Plant,
    pub(in super::super) prober: std::rc::Rc<std::cell::RefCell<Option<Prober>>>,
    pub(in super::super) planting: Option<crate::workspace_manager::fixture::AccessPlanting>,
    pub(in super::super) armed: bool,
    pub(in super::super) also: Option<FoldAct>,
    pub(in super::super) _deadline: crate::workspace_manager::RegistryDeadline,
}

impl TearHeld {
    pub(in super::super) fn new(wide: &Wide, name: &str, at: TearAt) -> Self {
        Self::waking(wide, name, at, Wakes::Entered)
    }

    pub(in super::super) fn waking(wide: &Wide, name: &str, at: TearAt, wakes: Wakes) -> Self {
        Self {
            inner: wide.env.hooks(),
            at,
            plant: Plant {
                admin: wide
                    .env
                    .fixture
                    .manager
                    .common_git_dir()
                    .join("worktrees")
                    .join(name),
                head: wide.env.fixture.head.clone(),
                runner: Arc::clone(&wide.env.runner),
                wakes,
                common: wide.env.fixture.manager.common_git_dir().to_path_buf(),
                torn: Torn::CommondirEmpty,
            },
            prober: std::rc::Rc::new(std::cell::RefCell::new(None)),
            planting: None,
            armed: false,
            also: None,
            _deadline: crate::workspace_manager::RegistryDeadline::hold(
                wide.env.fixture.manager.common_git_dir(),
                WITNESS_REGISTRY_DEADLINE,
            ),
        }
    }

    pub(in super::super) fn tearing(&mut self, torn: Torn) {
        self.plant.torn = torn;
    }

    pub(in super::super) fn planted(&self) -> impl Fn() -> bool + 'static {
        let prober = std::rc::Rc::clone(&self.prober);
        move || prober.borrow().is_some()
    }

    pub(in super::super) fn finish(&mut self) -> Result<(), String> {
        let Some(Prober { cancel, handle }) = self.prober.borrow_mut().take() else {
            return Err(format!(
                "the tear at {} was never planted",
                self.plant.admin.display()
            ));
        };
        let _ = cancel.send(());
        handle
            .join()
            .unwrap_or_else(|_| Err("the prober panicked".to_owned()))
    }
}

impl Drop for TearHeld {
    fn drop(&mut self) {
        self.planting = None;
        if self.prober.borrow().is_none() {
            return;
        }
        if let Err(why) = self.finish() {
            if std::thread::panicking() {
                crate::workspace_manager::fixture::say(&why);
            } else {
                panic!("{why}");
            }
        }
    }
}

impl crate::engine::topology::seams::TopologyHooks for TearHeld {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        self.inner.effects()
    }

    fn rundir(&mut self) -> &mut dyn crate::rundir::RunDirHooks {
        self.inner.rundir()
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        self.inner.events()
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.inner.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        self.inner.spawn()
    }

    fn folded(&mut self, fold: &TopologyFold, events: &[TopologyEvent]) {
        self.inner.folded(fold, events);
        let Some(last) = events.last() else {
            return;
        };
        if self.also.as_ref().is_some_and(|(when, _)| when(&last.body)) {
            if let Some((_, mut act)) = self.also.take() {
                act();
            }
        }
        if self.armed {
            return;
        }
        match self.at {
            TearAt::Fold(when) if when(&last.body) => {
                self.armed = true;
                *self.prober.borrow_mut() = Some(self.plant.tear());
            }
            TearAt::Access(when, nth) if when(&last.body) => {
                self.armed = true;
                let (plant, slot) = (self.plant.clone(), std::rc::Rc::clone(&self.prober));
                self.planting = Some(crate::workspace_manager::fixture::before_registry_access(
                    nth,
                    Box::new(move |_| {
                        *slot.borrow_mut() = Some(plant.tear());
                    }),
                ));
            }
            TearAt::Fold(_) | TearAt::Access(..) => {}
        }
    }
}

pub(in super::super) fn two_independent() -> [WideTask; 2] {
    [
        WideTask::independent("beta"),
        WideTask::independent("alpha"),
    ]
}

pub(in super::super) fn attempt_started_of(key: u32) -> fn(&TopologyEventBody) -> bool {
    match key {
        0 => {
            |body| matches!(body, TopologyEventBody::AttemptStarted { data } if data.key == TaskKey(0))
        }
        _ => {
            |body| matches!(body, TopologyEventBody::AttemptStarted { data } if data.key == TaskKey(1))
        }
    }
}

pub(in super::super) fn task_dispatched_of(key: u32) -> fn(&TopologyEventBody) -> bool {
    match key {
        0 => {
            |body| matches!(body, TopologyEventBody::TaskDispatched { data } if data.key == TaskKey(0))
        }
        _ => {
            |body| matches!(body, TopologyEventBody::TaskDispatched { data } if data.key == TaskKey(1))
        }
    }
}

pub(in super::super) fn beta_settles_while_alpha_holds_its_first_gate(
    view: &Quiescent<'_>,
) -> Option<Release> {
    let beta_live = view.live.iter().any(
        |(_, identity)| matches!(identity, Identity::Attempt { key, .. } if *key == TaskKey(0)),
    );
    released(view, |invocation| {
        attempt_key(invocation) == Some(1) && role_of(invocation) == Some(AttemptRole::Worker)
    })
    .or_else(|| {
        released(view, |invocation| {
            attempt_key(invocation) == Some(if beta_live { 0 } else { 1 })
        })
    })
}

pub(in super::super) fn candidate_created_of_beta(body: &TopologyEventBody) -> bool {
    matches!(body, TopologyEventBody::TaskCandidateCreated { data } if data.candidate.key == TaskKey(0))
}

pub(in super::super) fn merge_prepared_of_beta(body: &TopologyEventBody) -> bool {
    matches!(body, TopologyEventBody::MergePrepared { data } if data.key == TaskKey(0))
}

pub(in super::super) fn retained_attempt_finished_of_beta(body: &TopologyEventBody) -> bool {
    matches!(body, TopologyEventBody::AttemptFinished { data } if data.key == TaskKey(0))
}

pub(in super::super) fn alpha_waits_for_the_tear(
    planted: impl Fn() -> bool + 'static,
) -> Script<'static> {
    Box::new(move |view: &Quiescent<'_>| {
        if planted() {
            return beta_settles_while_alpha_holds_its_first_gate(view);
        }
        let beta_live = view.live.iter().any(
            |(_, identity)| matches!(identity, Identity::Attempt { key, .. } if *key == TaskKey(0)),
        );
        released(view, |invocation| {
            attempt_key(invocation) == Some(1) && role_of(invocation) == Some(AttemptRole::Worker)
        })
        .or_else(|| {
            if beta_live {
                released(view, |invocation| attempt_key(invocation) == Some(0))
            } else {
                None
            }
        })
        .or(Some(Release::Nothing))
    })
}

pub(in super::super) fn alpha_waits_for_gammas_integration(
    view: &Quiescent<'_>,
) -> Option<Release> {
    let gamma_live = view.live.iter().any(
        |(_, identity)| matches!(identity, Identity::Attempt { key, .. } if *key == TaskKey(2)),
    );
    if gamma_live {
        released(view, |invocation| attempt_key(invocation) != Some(1))
    } else {
        released(view, |invocation| attempt_key(invocation) == Some(1))
    }
}

pub(in super::super) fn alpha_waits_for_gammas_merge(view: &Quiescent<'_>) -> Option<Release> {
    let merged = view.run.events().iter().any(|event| {
        matches!(&event.body, TopologyEventBody::TaskMerged { data } if data.satisfies.contains(&TaskKey(2)))
    });
    if merged {
        released(view, |invocation| attempt_key(invocation) == Some(1))
    } else {
        released(view, |invocation| attempt_key(invocation) != Some(1))
    }
}

pub(in super::super) fn candidate_created_of_gamma(body: &TopologyEventBody) -> bool {
    matches!(body, TopologyEventBody::TaskCandidateCreated { data } if data.candidate.key == TaskKey(2))
}

pub(in super::super) fn task_merged_of_gamma(body: &TopologyEventBody) -> bool {
    matches!(body, TopologyEventBody::TaskMerged { data } if data.satisfies.contains(&TaskKey(2)))
}

pub(in super::super) fn merge_rejected_of_gamma(body: &TopologyEventBody) -> bool {
    matches!(body, TopologyEventBody::MergeRejected { data } if data.candidate.key == TaskKey(2))
}

pub(in super::super) fn repair_dispatched(body: &TopologyEventBody) -> bool {
    matches!(body, TopologyEventBody::TaskDispatched { data } if data.source_candidate.is_some())
}

pub(in super::super) fn a_shutdown_injected_once_the_tear_stands(
    planted: impl Fn() -> bool + 'static,
    injected: std::rc::Rc<std::cell::Cell<Option<usize>>>,
    finish: Option<Plant>,
    mut order: Script<'static>,
) -> Script<'static> {
    Box::new(move |view: &Quiescent<'_>| {
        if injected.get().is_none() && planted() {
            injected.set(Some(view.run.events().len()));
            assert!(view.injector.inject(ToCoordinator::Shutdown));
            if let Some(plant) = &finish {
                plant.finish_tear();
            }
            return Some(Release::Injected);
        }
        order(view)
    })
}

pub(in super::super) fn published_as_the_log_authorizes(wide: &Wide) {
    let started = wide.run.fold().started().expect("a started run").clone();
    let authorized =
        crate::engine::topology::integrate::authorized_head(&started, wide.run.events());
    assert_eq!(
        wide.env
            .fixture
            .manager
            .direct_ref_target(started.integration_ref.as_str())
            .expect("the integration ref reads"),
        Some(authorized.head.0),
        "the integration ref is where the log authorizes it, so nothing was published after \
         the shutdown"
    );
}

pub(in super::super) fn of_key(events: &[TopologyEvent], kind: &str, key: u32) -> usize {
    events
        .iter()
        .filter(|event| {
            event.body.kind() == kind
                && serde_json::to_value(&event.body)
                    .ok()
                    .as_ref()
                    .and_then(key_of)
                    == Some(u64::from(key))
        })
        .count()
}

pub(in super::super) fn run_finished(body: &TopologyEventBody) -> bool {
    matches!(body, TopologyEventBody::RunFinished { .. })
}

pub(in super::super) fn attempt_interrupted(body: &TopologyEventBody) -> bool {
    matches!(body, TopologyEventBody::AttemptInterrupted { .. })
}

pub(in super::super) fn stopped_inside_a_retrys_wait(
    wide: &mut Wide,
    at: TearAt,
    order: Script<'static>,
) -> (UpstrokeError, usize) {
    let common = wide.env.fixture.manager.common_git_dir().to_path_buf();
    let contended = crate::workspace_manager::contended_attempts(&common);
    let mut hooks = TearHeld::waking(wide, "foreign-held", at, Wakes::Never);
    hooks.tearing(Torn::CommondirEmpty);
    let injected = std::rc::Rc::new(std::cell::Cell::new(None));
    let script = a_shutdown_injected_once_the_tear_stands(
        hooks.planted(),
        std::rc::Rc::clone(&injected),
        Some(hooks.plant.clone()),
        order,
    );
    let pipelines = wide.env.pipelines();
    let runner = Arc::clone(&wide.env.runner);
    let mut scheduler = Scheduler::scripted(&runner, script);
    let slept = crate::workspace_manager::fixture::slept_pauses();
    let error = wide
        .run
        .run_concurrently(
            &wide.env.seams(),
            &pipelines,
            &mut hooks,
            Some(&mut scheduler),
        )
        .expect_err("a shutdown answered inside the retry's wait ends the command");
    drop(scheduler);
    hooks.finish().expect("the tear was planted");
    drop(hooks);
    let Some(at_shutdown) = injected.get() else {
        panic!(
            "the shutdown was injected while the tear stood: it was not, and the command \
             ended on {error}"
        );
    };
    assert!(
        crate::workspace_manager::contended_attempts(&common) > contended,
        "the retry's access failed on the tear first, so the shutdown came inside its wait"
    );
    assert_eq!(
        crate::workspace_manager::fixture::slept_pauses(),
        slept,
        "no wait of a registry access the coordinator made slept on its thread"
    );
    (error, at_shutdown)
}
