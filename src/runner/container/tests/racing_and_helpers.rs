#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) type RacingObserver = Box<dyn FnMut(usize, RacingPause)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum RacingPerformed {
    Yielded,
    Slept(std::time::Duration),
}

thread_local! {
    static RACING_SCHEDULE: std::cell::RefCell<Vec<(usize, RacingPause, std::time::Instant)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static RACING_PERFORMED: std::cell::RefCell<Vec<(usize, RacingPerformed)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static RACING_OBSERVER: std::cell::RefCell<Option<RacingObserver>> =
        const { std::cell::RefCell::new(None) };
}

pub(in super::super) fn note_racing_performed(performed: RacingPerformed) {
    let after = RACING_SCHEDULE.with(|schedule| {
        schedule
            .try_borrow()
            .ok()
            .and_then(|schedule| schedule.last().map(|(failed, _, _)| *failed))
            .unwrap_or(0)
    });
    RACING_PERFORMED.with(|performed_log| {
        if let Ok(mut performed_log) = performed_log.try_borrow_mut() {
            performed_log.push((after, performed));
        }
    });
}

pub(in super::super) fn note_racing_attempt(failed: usize, pause: RacingPause) {
    RACING_SCHEDULE.with(|schedule| {
        if let Ok(mut schedule) = schedule.try_borrow_mut() {
            schedule.push((failed, pause, crate::util::test_ambient::instant_now()));
        }
    });
    RACING_OBSERVER.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            if let Some(observer) = slot.as_mut() {
                observer(failed, pause);
            }
        }
    });
}

#[cfg(windows)]
pub(super) struct RacingObservation {
    _not_send: std::marker::PhantomData<*const ()>,
}

#[cfg(windows)]
impl RacingObservation {
    pub(super) fn schedule(&self) -> Vec<(usize, RacingPause)> {
        RACING_SCHEDULE.with(|schedule| {
            schedule
                .borrow()
                .iter()
                .map(|(failed, pause, _)| (*failed, *pause))
                .collect()
        })
    }

    pub(super) fn assert_every_pause_was_performed_as_decided(&self, tag: &str) {
        use super::super::RACING_SLEEP;

        let decided = self.schedule();
        let expected: Vec<(usize, RacingPerformed)> = decided
            .iter()
            .filter_map(|(failed, pause)| match pause {
                RacingPause::Yield => Some((*failed, RacingPerformed::Yielded)),
                RacingPause::Sleep => Some((*failed, RacingPerformed::Slept(RACING_SLEEP))),
                RacingPause::Done => None,
            })
            .collect();
        RACING_PERFORMED.with(|performed| {
            assert_eq!(
                *performed.borrow(),
                expected,
                "[{tag}] what the performer asked of the thread after each failure must be what \
                 the schedule decided: a yield, a sleep of RACING_SLEEP, or nothing after the last"
            );
        });
    }

    pub(super) fn assert_every_sleep_was_slept(&self, tag: &str) {
        use super::super::RACING_SLEEP;

        RACING_SCHEDULE.with(|schedule| {
            let entries = schedule.borrow();
            for pair in entries.windows(2) {
                let [(failed, pause, at), (_, _, next)] = pair else {
                    continue;
                };
                if *pause == RacingPause::Sleep {
                    let gap = next.duration_since(*at);
                    assert!(
                        gap >= RACING_SLEEP,
                        "[{tag}] failure {failed} was to be followed by a {RACING_SLEEP:?} \
                         sleep and the next attempt came {gap:?} later"
                    );
                }
            }
        });
    }
}

#[cfg(windows)]
impl Drop for RacingObservation {
    fn drop(&mut self) {
        RACING_OBSERVER.with(|slot| {
            if let Ok(mut slot) = slot.try_borrow_mut() {
                *slot = None;
            }
        });
    }
}

#[cfg(windows)]
pub(super) fn observe_racing_attempts(observer: RacingObserver) -> RacingObservation {
    RACING_SCHEDULE.with(|schedule| schedule.borrow_mut().clear());
    RACING_PERFORMED.with(|performed| performed.borrow_mut().clear());
    RACING_OBSERVER.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            *slot = Some(observer);
        }
    });
    RacingObservation {
        _not_send: std::marker::PhantomData,
    }
}

pub(super) fn expected_racing_schedule(failures: usize) -> Vec<(usize, RacingPause)> {
    use super::super::{RACING_ACCESS_ATTEMPTS, RACING_YIELD_ATTEMPTS};

    let yields = (1..=RACING_YIELD_ATTEMPTS).map(|failed| (failed, RacingPause::Yield));
    let sleeps = (RACING_YIELD_ATTEMPTS + 1..RACING_ACCESS_ATTEMPTS)
        .map(|failed| (failed, RacingPause::Sleep));
    let done = std::iter::once((RACING_ACCESS_ATTEMPTS, RacingPause::Done));
    yields.chain(sleeps).chain(done).take(failures).collect()
}
pub(super) fn step_phrase(site: ContainerSite) -> &'static str {
    match site {
        ContainerSite::Stop => "could not be stopped",
        ContainerSite::Remove => "could not be removed",
        ContainerSite::UnmountGitView => "R19 Git view could not be pruned",
        ContainerSite::RemoveIntent => "R26 intent record could not be removed",
        _ => "unreachable",
    }
}

pub(super) fn daemon_already_stopped(name: &str) -> String {
    format!(
        "Error response from daemon: cannot kill container: {name}: container \
         0079320fdf5654fbf3aa45a154e4d49328c1cc1de3b1af4a6cc24540519ecede is not running"
    )
}

pub(super) fn daemon_absent_on_kill(name: &str) -> String {
    format!("Error response from daemon: cannot kill container: {name}: No such container: {name}")
}

pub(super) fn daemon_absent_on_stop(name: &str) -> String {
    format!("Error response from daemon: No such container: {name}")
}

pub(super) const SETTLED_TARGET: &str = "upstroke-c";

pub(super) fn observed(liveness: Liveness) -> impl FnOnce(&str) -> Result<Liveness, RuntimeError> {
    move |_| Ok(liveness)
}

pub(super) fn never_observed(target: &str) -> Result<Liveness, RuntimeError> {
    panic!("`{target}` was observed for an outcome that needed no observation")
}

pub(super) const SETTLES_NOTHING: &[(&str, &str)] = &[
    (
        "the reviewer's witness: TLS material missing under a directory named for the phrase, \
         which the CLI quotes back after failing before it contacted the daemon",
        "Failed to initialize: unable to resolve docker endpoint: open \
         /tmp/pr8-docker-classifier-witness/no such container/ca.pem: no such file or directory",
    ),
    (
        "the same local failure under a path that names the container as well as the phrase",
        "Failed to initialize: unable to resolve docker endpoint: open \
         /srv/upstroke-c/no such container/ca.pem: no such file or directory",
    ),
    (
        "the daemon answering about a different container",
        "Error response from daemon: No such container: upstroke-other",
    ),
];

pub(super) const TERMINATION_BUDGET: Duration = Duration::from_secs(30);

pub(super) const TERMINATION_PAUSE: Duration = Duration::from_millis(25);

#[derive(Debug)]
pub(super) struct StillRunningPastBudget {
    name: String,
    budget: Duration,
    pause: Duration,
    pub(super) waited: Duration,
    pub(super) observations: u32,
}

impl std::fmt::Display for StillRunningPastBudget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "`{}` is still running after {} observations over {:?}, the whole {:?} budget with \
             {:?} between observations",
            self.name, self.observations, self.waited, self.budget, self.pause
        )
    }
}

pub(super) fn wait_until_terminated_within(
    docker: &dyn ContainerRuntime,
    name: &str,
    budget: Duration,
    pause: Duration,
) -> Result<Liveness, StillRunningPastBudget> {
    let started = crate::util::test_ambient::instant_now();
    let mut observations = 0_u32;
    loop {
        observations += 1;
        let state = docker
            .observe(name, QuestionBound::Runtime)
            .expect("reachable");
        if state.is_terminated() {
            return Ok(state);
        }
        let waited = started.elapsed();
        if waited >= budget {
            return Err(StillRunningPastBudget {
                name: name.to_owned(),
                budget,
                pause,
                waited,
                observations,
            });
        }
        std::thread::sleep(pause);
    }
}

pub(super) fn wait_until_terminated(docker: &dyn ContainerRuntime, name: &str) -> Liveness {
    match wait_until_terminated_within(docker, name, TERMINATION_BUDGET, TERMINATION_PAUSE) {
        Ok(state) => state,
        Err(past_budget) => panic!("{past_budget}"),
    }
}

pub(super) fn observations_of(runtime: &FakeRuntime) -> usize {
    runtime
        .calls()
        .into_iter()
        .filter(|op| *op == RuntimeOp::Observe)
        .count()
}
pub(super) fn a_running_container(name: &str) -> FakeRuntime {
    let runtime = FakeRuntime::new(ContainerTrace::recording());
    runtime.add_image(IMAGE_ID, None);
    runtime.seed_container(name, BTreeMap::new(), IMAGE_ID, IMAGE_ID, Liveness::Running);
    runtime
}
#[cfg(windows)]
pub(super) fn windows_stalled_removal_budget() -> std::time::Duration {
    use super::super::{RACING_ACCESS_ATTEMPTS, RACING_SLEEP, RACING_YIELD_ATTEMPTS};

    let slept = u32::try_from(RACING_ACCESS_ATTEMPTS - RACING_YIELD_ATTEMPTS - 1)
        .expect("a small attempt count");
    RACING_SLEEP * slept
}

#[cfg(windows)]
pub(super) const WINDOWS_RELEASE_AFTER_FAILURES: usize = super::super::RACING_YIELD_ATTEMPTS + 4;

#[cfg(windows)]
pub(super) fn windows_stall_then_release(
    pending: fs::File,
    work: impl FnOnce(),
) -> Vec<(usize, RacingPause)> {
    let mut pending = Some(pending);
    let observation = observe_racing_attempts(Box::new(move |failed, _| {
        if failed == WINDOWS_RELEASE_AFTER_FAILURES {
            drop(pending.take());
        }
    }));
    work();
    let schedule = observation.schedule();
    observation.assert_every_pause_was_performed_as_decided("stall");
    observation.assert_every_sleep_was_slept("stall");
    drop(observation);
    schedule
}

#[cfg(windows)]
pub(super) fn windows_assert_converged_through_the_wait(
    tag: &str,
    schedule: &[(usize, RacingPause)],
) {
    assert_eq!(
        schedule,
        expected_racing_schedule(WINDOWS_RELEASE_AFTER_FAILURES),
        "[{tag}] the loser must fail exactly until the winner's close, on the documented \
         pause schedule, and converge on the attempt after it"
    );
}
