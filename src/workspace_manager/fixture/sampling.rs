#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::Path;

use super::git_out;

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
    let start = std::time::Instant::now();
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
