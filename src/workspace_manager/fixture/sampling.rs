#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::Path;

use super::{KillableGitChild, git_out};

/// Whether `status` is the death `std::process::abort()` produces.
///
/// **Not `!status.success()`.** A kill child that reaches its own
/// `unreachable!` panics, and a panic also fails to succeed — so a parent
/// that accepted any unsuccessful exit would read "the injection stopped
/// killing" as "the injection killed", and would then go on to inspect a
/// directory the panicking child's `Drop` had already deleted. Measured:
/// exactly that, on a kill armed at a site the child never reached.
///
/// **A value per platform, as [`died_by_kill`] is.** On Unix it is `SIGABRT`,
/// which no Rust panic raises and no exit carries. On Windows it is the exit
/// status `std::process::abort()` ends a process with there, `0xC0000409`
/// (`STATUS_STACK_BUFFER_OVERRUN`, the status of a fast fail). Measured on the
/// Windows guest, through this test binary's own abort, beside exits of 1, 2
/// and 134 and a panic, each of which ended with its own code (#292's review
/// round 5). Until then this arm was the negation of the panic's 101, which
/// read every one of those exits as an abort.
/// `the_abort_oracle_separates_an_abort_from_an_exit_of_one` applies this
/// predicate to a real abort on every run, so a Windows whose abort ended with
/// another status would fail there.
pub(crate) fn died_by_abort(status: &std::process::ExitStatus) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::process::ExitStatusExt::signal(status) == Some(libc::SIGABRT)
    }
    #[cfg(windows)]
    {
        /// `STATUS_STACK_BUFFER_OVERRUN`, the status a fast-failed process
        /// exits with, as `ExitStatus::code` reads it.
        const FAST_FAIL: i32 = 0xC000_0409_u32 as i32;
        status.code() == Some(FAST_FAIL)
    }
}

/// Whether `status` carries this platform's signature of a
/// [`std::process::Child::kill`].
///
/// A **value** per platform, not `!status.success()`: a command that merely
/// failed also fails to succeed, and reading that as a kill is how a
/// kill-count keeps counting after the kill is gone.
pub(crate) fn died_by_kill(status: &std::process::ExitStatus) -> bool {
    // `Child::kill` sends `SIGKILL`, and no exit a child reaches on its own
    // carries a signal at all.
    #[cfg(unix)]
    {
        std::os::unix::process::ExitStatusExt::signal(status) == Some(libc::SIGKILL)
    }
    // `Child::kill` is `TerminateProcess(handle, 1)`; the sampler's probe
    // asserts the same command exits 0 when nothing kills it, so 1 is not
    // an end these commands reach by themselves.
    #[cfg(windows)]
    {
        status.code() == Some(1)
    }
}

/// Time one uninterrupted run of `git -C cwd <args>`.
///
/// The kill ladder is fractions of this duration, which is the only
/// variance a replay can pin — see `mod tests`'s `measure_budget` for the
/// argument, and for why the measurement runs in a **probe slot of its
/// own** rather than in the worktree the samples will kill in.
pub(crate) fn time_git(cwd: &Path, args: &[String]) -> std::time::Duration {
    let start = crate::util::test_ambient::instant_now();
    let output = git_out(cwd, &args.iter().map(String::as_str).collect::<Vec<_>>());
    let elapsed = start.elapsed();
    assert!(
        output.status.success(),
        "the probe must really run: git {args:?} in {}: {}",
        cwd.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    elapsed
}

impl KillableGitChild {
    /// Leave the child running until `aim` after its spawn or until it
    /// exits on its own, and say which the parent saw: `Some` with how long
    /// it ran, as the parent saw it, if a poll found it gone before the
    /// parent read the aim passed; `None` if none did — and then **the kill
    /// has been attempted**, straight after the last poll, which did not
    /// find the child gone, and [`Self::fired`] says when the attempt
    /// returned. Not finding it gone is all that poll observed: its
    /// `try_wait` answered either that the child was still running or with
    /// an error — `ECHILD`, say, if another reaper had collected it — and
    /// [`Self::exited`] answers `None` to both alike. That poll came before
    /// the clock read that found the aim passed — by however long the
    /// parent took between the two, descheduled or not — so it fell at a
    /// time this does not claim is the aim: `None` says the last poll did
    /// not find the child gone, not that the child was running then, at the
    /// aim or at the kill.
    ///
    /// Polled, never slept through. `sleep(aim)` then `kill` reports nothing
    /// about the child and wakes when the scheduler pleases, so on a loaded
    /// host the kill is late by the wake-up and the sampler cannot tell a
    /// child it missed from one it never aimed inside. Here [`Self::exited`]
    /// is asked once a millisecond while the aim is far and continuously
    /// once it is within [`Self::SPIN_WITHIN`], each poll that does not find
    /// the child gone is followed by a read of the clock, and when that read
    /// finds the aim passed the kill is attempted at once, with no return to
    /// the caller between that poll and the kill. What remains is the
    /// platform's: between that poll's `try_wait` and the kill's own system
    /// call the parent can be descheduled, and a child that exits in that
    /// window, whether before the aim or after it, is missed by the kill and
    /// ends on its own terms — its status is a completion, not the kill's
    /// signature, and the samplers feed it back like any completion, as
    /// [`Self::reaped`], the clock once [`Self::wait`] has returned that
    /// status.
    pub(crate) fn run_until(&mut self, aim: std::time::Duration) -> Option<std::time::Duration> {
        let deadline = self.origin + aim;
        loop {
            if let Some(ran) = self.exited() {
                return Some(ran);
            }
            let now = crate::util::test_ambient::instant_now();
            if now >= deadline {
                self.kill();
                return None;
            }
            if deadline - now > Self::SPIN_WITHIN {
                std::thread::sleep(std::time::Duration::from_millis(1));
            } else {
                std::thread::yield_now();
            }
        }
    }

    /// How close to its aim [`Self::run_until`] stops sleeping and polls
    /// continuously: wider than a loaded host's wake-up from a
    /// one-millisecond sleep.
    const SPIN_WITHIN: std::time::Duration = std::time::Duration::from_millis(4);

    /// Leave the child running until `path` exists or it exits on its own,
    /// and say which the parent saw, as [`Self::run_until`] does: `Some` with
    /// how long it ran if a poll found it gone first; `None` if none did, and
    /// then the kill has been attempted, straight after the poll that found
    /// `path` there. `path` must not exist before the spawn. The samplers
    /// name a worktree's `index.lock`. Git takes it before it reads the index
    /// and can let it go without writing, so a kill that finds it has found a
    /// pick under way, not proof that the pick had written: what the kill
    /// left behind is for the caller to classify. A look at `path` that fails
    /// counts as not there, which can cost a sample and never credits one. A
    /// child still running at [`Self::WATCH_LIMIT`] is killed too, and was
    /// not seen holding the lock.
    pub(crate) fn run_until_exists(&mut self, path: &Path) -> Option<std::time::Duration> {
        loop {
            if let Some(ran) = self.exited() {
                return Some(ran);
            }
            if path.exists()
                || crate::util::test_ambient::instant_now() >= self.origin + Self::WATCH_LIMIT
            {
                self.kill();
                return None;
            }
            std::thread::yield_now();
        }
    }

    /// How long [`Self::run_until_exists`] watches before it kills anyway:
    /// [`Self::exited`] answers `None` to a wait error as well, so the
    /// child's own exit alone does not bound the loop.
    const WATCH_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

    /// The clock once `Command::spawn` had returned, from the origin read
    /// before it: the spawn's own latency, which [`Self::fired`],
    /// [`Self::exited`] and [`Self::reaped`] all include. The two samplers
    /// of this fixture aim from the origin, feed back from it and subtract
    /// nothing. The `T-ATTEMPT` sampler (`engine::topology::attempt::tests`)
    /// sets each rung as a delay after the spawn's return and asserts that
    /// its kill fired no sooner than the rung, so it subtracts this from
    /// `fired`, and from the clock `exited` read, to bring both to the
    /// reference its rungs and its retry budget have. Read from the origin,
    /// its `fired` counted the spawn's latency toward the rung: the ultra
    /// review of `ec87d6ed` (finding 1) paused the spawn one second after
    /// the origin and removed that sampler's deadline loop, and every kill,
    /// fired the instant the spawn returned, read 1.0002 s against rungs of
    /// 0.66–7.5 ms and passed.
    pub(crate) fn spawned(&self) -> std::time::Duration {
        self.spawned
    }

    /// The clock once a kill attempt at this child had returned, if one was
    /// ever made — whatever it returned. It orders the attempt against the
    /// child's clock and says nothing else: not that the signal was sent
    /// ([`Self::kill_error`]), not that the child had exited
    /// ([`Self::reaped`]).
    pub(crate) fn fired(&self) -> Option<std::time::Duration> {
        self.fired
    }

    /// What the kill attempt returned when it was not `Ok`: nothing was
    /// sent, and the child ran on to an end of its own.
    pub(crate) fn kill_error(&self) -> Option<&std::io::Error> {
        self.kill_error.as_ref()
    }

    /// The clock once [`Self::wait`] had returned the child's status, if it
    /// has, from the origin read before its spawn — whichever way the child
    /// ended: killed, missed by the kill, or never reached by a failed
    /// attempt. For a child that ended with a completion's status this is
    /// what the samplers feed back.
    pub(crate) fn reaped(&self) -> Option<std::time::Duration> {
        self.reaped
    }

    /// How long after the leader's reap its whole process group was gone
    /// ([`super::await_group_end`]), once [`Self::wait`] has run.
    pub(crate) fn group_ended(&self) -> Option<std::time::Duration> {
        self.group_ended
    }
}

/// A kill sampler's budget: how long an uninterrupted run of the sampled
/// command takes on this machine, now.
///
/// A sampler aims its kills at fixed fractions of one duration, and every
/// sampler in this tree that took that duration from a single measured run
/// has been red on a hosted macOS runner with every kill landing after its
/// child had already finished (`PR7-SAMPLER-SCHEDULES-FROM-A-COLD-PROBE`,
/// `PR80-MACOS-WORKSPACE-SAMPLER-COLD-PROBE-RECURRENCE`,
/// `RECOVER-CHERRY-PICK-SAMPLER-COLD-PROBE`,
/// `G4B-O10-REPAIR-MATERIALIZE-SAMPLER-MACOS-KILL-FLOOR`). So the budget is
/// never one number. It starts as the median of a probe's runs after a
/// discarded warm-up, and it follows the sampled children themselves: a
/// child that finished before its kill has measured the command under the
/// sampler's own conditions, at that moment, and the next kill is aimed
/// inside what it took. An inflated probe is corrected by the first child
/// that outruns it; a host that drifts is tracked rung by rung.
///
/// It follows in both directions and is not capped at the probe: a host
/// that slows after the probe needs rungs past it to reach the pick's
/// writes, and a completion the parent saw late — woken after the exit, or
/// a child the kill did not stop, fed back as the clock once its `wait` had
/// returned — is followed as it was read, never as a ceiling. What the
/// ladder follows is the median of the last [`KillBudget::RECENT`] such
/// completions, over however many exist: the first sets the budget alone,
/// of two the longer is taken, and from three on one late observation
/// among three is outvoted by the other two while two are not — so a late
/// first observation holds until two shorter completions follow it, and
/// three late ones hold until two do ([`KillBudget::current`]).
pub(crate) struct KillBudget {
    probe: std::time::Duration,
    /// The clock at which the parent established the exit of each child
    /// that ended with a completion's status, from the origin read before
    /// its spawn, oldest first.
    completed: Vec<std::time::Duration>,
}

impl KillBudget {
    /// No budget below this: a measurement that small is the clock's, not
    /// the command's.
    pub(crate) const FLOOR: std::time::Duration = std::time::Duration::from_micros(200);

    /// How many of the most recent completions the budget follows: three,
    /// so that once three exist one late observation among them is outvoted
    /// by the other two, and so that the first completion replaces the probe
    /// at once. Until three exist nothing is outvoted: one completion sets
    /// the ladder alone, and of two the longer is taken.
    pub(crate) const RECENT: usize = 3;

    /// From a probe's uninterrupted runs, in order. The first is the
    /// warm-up and is discarded — the first run in a fresh worktree pays
    /// for cold caches and, on Windows, an antivirus pass — and the budget
    /// is the median of the rest, because the failure mode of one
    /// measurement is one outlier, which a median discards and a mean
    /// keeps.
    pub(crate) fn probed(runs: &[std::time::Duration]) -> Self {
        assert!(
            runs.len() > 1,
            "a budget needs a warm-up run and at least one after it: {runs:?}"
        );
        let after_warm_up = runs.get(1..).unwrap_or_default();
        Self {
            probe: median(after_warm_up)
                .unwrap_or(Self::FLOOR)
                .max(Self::FLOOR),
            completed: Vec::new(),
        }
    }

    /// What the probe measured, for the record a red run carries.
    pub(crate) fn probe(&self) -> std::time::Duration {
        self.probe
    }

    /// The budget now: the median of the last [`Self::RECENT`] children
    /// that finished before their kill, over however many have — one alone,
    /// the longer of two, the middle of three — or the probe's while none
    /// has. [`median`] takes the upper of an even count, so a late first
    /// completion is not displaced by one shorter one; two are needed.
    pub(crate) fn current(&self) -> std::time::Duration {
        let recent: Vec<std::time::Duration> = self
            .completed
            .iter()
            .rev()
            .take(Self::RECENT)
            .copied()
            .collect();
        median(&recent).unwrap_or(self.probe).max(Self::FLOOR)
    }

    /// Where the kill of rung `rung` (from zero) of `rungs` is aimed: the
    /// ladder's fraction `(rung + 1) / (rungs + 1)` of the current budget,
    /// so the rungs stay spread through the command and never reach its
    /// measured end.
    pub(crate) fn aim(&self, rung: u32, rungs: u32) -> std::time::Duration {
        self.current()
            .mul_f64(f64::from(rung + 1) / f64::from(rungs + 1))
    }

    /// A child ended with a completion's status: `clock` is the clock at
    /// which the parent established its exit, from the origin read before
    /// its spawn — the poll that found it gone, or, when the kill attempt
    /// did not stop it, the return of the `wait` that reaped it. The two
    /// differ in what the parent did, not in where the exit fell against
    /// the aim, which the parent cannot see: on the first, no poll reached
    /// the aim with the child running and no kill was sent — a parent
    /// descheduled across the aim and the exit alike finds the child gone
    /// at its next poll, whichever of the two came first; on the second, the
    /// parent read the aim passed with no poll having found the child gone,
    /// and attempted the kill against a child whose state at that instant it
    /// had not observed — one that may have exited after the last poll,
    /// before the aim or after it — and the attempt missed it, or sent
    /// nothing ([`super::KillableGitChild::kill_error`]). The budget follows what
    /// the child took either way, as the parent read it.
    pub(crate) fn completed(&mut self, clock: std::time::Duration) {
        self.completed.push(clock);
    }

    /// How many children have moved the budget.
    pub(crate) fn completions(&self) -> usize {
        self.completed.len()
    }
}

/// The median of `durations`; `None` of none.
pub(crate) fn median(durations: &[std::time::Duration]) -> Option<std::time::Duration> {
    let mut sorted = durations.to_vec();
    sorted.sort_unstable();
    sorted.get(sorted.len() / 2).copied()
}
