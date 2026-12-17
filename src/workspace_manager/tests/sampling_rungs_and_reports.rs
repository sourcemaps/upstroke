#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

/// What [`kill_git_child`] recorded for the one child it launched, handed
/// back to its caller (in [`sample_site`], the sample that launched it):
/// the very record it handed to the recorder it was given (there, one that
/// pushes it to [`SAMPLED_LAUNCHES`]), and the child itself, reaped.
pub(super) struct SampleKill {
    pub(super) launch: SampledLaunch,
    /// The reaped child, kept so that [`report_sample`] can ask whether a
    /// process of the sample is alive ([`sample_alive`]): its process group
    /// on Unix, its job on Windows. The job stays open, and so can be
    /// counted, until this drops.
    pub(super) child: SampledChild,
}

/// Launch the sampled Git child, wait out the rung `after` its kill is
/// aimed at ([`wait_out_rung`]), kill it, reap it, and build the launch's
/// record and hand it to `record`: the one function that does each of
/// those, for every sample. The record is built here, after the reap, and
/// handed to the recorder here, once.
///
/// The wait's clock (`elapsed`, read off the instant the child was
/// spawned), its sleeper (`sleep`) and the recorder (`record`) are
/// arguments so that a test can hand the sampler's own kill path a fake
/// clock, a fake sleeper and a recorder that pushes the launch to a `Vec`
/// the test owns, and fail when the wait stops going through
/// [`wait_out_rung`]:
/// `kill_git_child_waits_out_its_rung_on_the_clock_and_sleeper_it_is_given`.
///
/// What no test shows is that [`sample_site`] hands it the real clock
/// (`std::time::Instant::elapsed`), `std::thread::sleep` and a recorder
/// that pushes the launch to [`SAMPLED_LAUNCHES`]. An early clock there
/// fails the sampler's `fired >= after`, and a recorder that pushes the
/// launch anywhere but there fails its 4 × N launch count. A late clock
/// delays every kill. No assertion bounds one firing from above, so a
/// single late firing passes; a clock late enough that no kill lands fails
/// the kill floor (`killed > 0`).
pub(super) fn kill_git_child(
    cwd: &Path,
    args: &[String],
    after: std::time::Duration,
    mut elapsed: impl FnMut(&std::time::Instant) -> std::time::Duration,
    sleep: impl FnMut(std::time::Duration),
    record: impl FnOnce(SampledLaunch),
) -> SampleKill {
    let mut child = SampledChild::spawn(cwd, args);
    wait_out_rung(after, || elapsed(&child.spawned), sleep);
    // Kept, not discarded. A kill can answer an error without anything being
    // wrong -- while the Windows kill was `Child::kill`, `TerminateProcess`
    // answered `ERROR_ACCESS_DENIED` for a child that had already exited --
    // so this is not an `expect`; what it is is evidence, and the per-shape
    // assertion pairs it with how the child ended.
    let kill_error = child.kill().err().map(|error| error.to_string());
    // Reaped rather than discarded: this status is the whole observation.
    let status = child.wait().expect("reap the sampled git child");
    let launch = SampledLaunch {
        argv: args.to_vec(),
        after,
        fired: child.fired,
        kill_error,
        end: launch_end(&status),
        group_ended: child.group_ended.unwrap_or_default(),
    };
    record(launch.clone());
    SampleKill { launch, child }
}

/// How close to its rung [`wait_out_rung`] stops sleeping and spins on the
/// clock. It is wider than the lateness measured. On hosted macOS on
/// 2026-11-27 (run 46020861627, job 140579863888) the wait before each of
/// the 32 kills of `sampled_git_child_kills_every_residue_classified_and_recovered`
/// was `std::thread::sleep(after)`, and every kill fired late. The job
/// measured each kill's lateness, 2.48 to 148.31 ms after its rung, read in
/// [`SampledChild::kill`] after the wait had returned. It did not show when
/// the sleeps returned: a sleep that returned on time, followed by a pause
/// before the reading, reads the same as a late sleep. Why the kills fired
/// late is not established.
pub(super) const RUNG_SPIN_WITHIN: std::time::Duration = std::time::Duration::from_millis(250);

/// Return once `elapsed()` reads `after` or later: the rung a sampled kill
/// is aimed at, waited out on the clock rather than on a sleep's return.
///
/// While more than [`RUNG_SPIN_WITHIN`] is left it sleeps for what is left
/// less that margin, planned from a fresh reading. The margin covers two
/// things together: any pause between that reading and the sleep planned
/// from it, and that sleep's overshoot. A sleep returns short of the rung
/// when the two, counted from that reading, come to less than the margin.
/// Past that, the kill fires late by the excess, as a thread preempted in
/// the spin does. On a fake clock, the wait for a rung of 735.527593 ms
/// returned 18.311690 ms past it after a 120 ms pause before its sleep and
/// an overshoot of 148.311690 ms ([`RUNG_TEST_OVERSHOOT`]). On this file's
/// fake clock ([`on_a_fake_clock`]), with an overshoot of exactly 250 ms,
/// the wait returned 1 µs past the rung: the reading's own tick
/// ([`RUNG_TEST_TICK`]).
///
/// Inside the margin it spins, on `std::hint::spin_loop` and not on
/// `std::thread::yield_now`, which hands the core away and gets it back
/// when the scheduler pleases, as a sleep does. It reads `elapsed()` afresh
/// after every sleep and every spin, and returns at the first reading at or
/// past `after`.
///
/// What it cannot do. A thread paused between a reading and the sleep
/// planned from it for longer than the margin leaves after the sleep's
/// overshoot, or preempted inside the margin, while it spins or between
/// its last reading and the kill, still fires late: the wait cannot see
/// time that passes between a reading and the sleep's start, and the spin
/// keeps the core only for as long as the scheduler leaves it there. And on
/// one core the spin delays the child it times: for up to the whole margin
/// on every rung, the parent spins on the core the child needs.
///
/// `fixture::KillableGitChild::run_until` is not this wait. It reaps before
/// it decides and sends no kill to a child already gone, which the
/// sampler's exact per-command firing count forbids, and it sleeps to
/// within 4 ms of its aim, less than the 148.31 ms by which the macOS job's
/// latest kill was late. `elapsed` and `sleep` are arguments so that the
/// tests in `residue_and_locks` and `kill_git_child_waits_out_its_rung_on_the_clock_and_sleeper_it_is_given`
/// below can hand this a fake clock and a fake sleeper.
fn wait_out_rung(
    after: std::time::Duration,
    mut elapsed: impl FnMut() -> std::time::Duration,
    mut sleep: impl FnMut(std::time::Duration),
) {
    loop {
        let now = elapsed();
        if now >= after {
            return;
        }
        let left = after - now;
        if left > RUNG_SPIN_WITHIN {
            sleep(left - RUNG_SPIN_WITHIN);
        } else {
            std::hint::spin_loop();
        }
    }
}

/// How far each reading of the [`wait_out_rung`] tests' fake clock moves it
/// on, so that a spin ends: 1 µs, the unit the sampler prints its ladder
/// in, and far under the 2.48 ms by which the least late of the macOS job's
/// 32 kills fired after its rung.
pub(super) const RUNG_TEST_TICK: std::time::Duration = std::time::Duration::from_micros(1);

/// How late the fake clock's sleeps return: 148.311690 ms, a test input
/// taken from the lateness of the latest of the macOS job's 32 kills, which
/// fired 148.31 ms after its rung. It is not a measured sleep: the job
/// measured when its kills fired, not when its sleeps returned
/// ([`RUNG_SPIN_WITHIN`]).
pub(super) const RUNG_TEST_OVERSHOOT: std::time::Duration =
    std::time::Duration::from_nanos(148_311_690);

/// What [`wait_out_rung`] did on the fake clock of [`on_a_fake_clock`],
/// run there directly ([`wait_out_rung_on_a_fake_clock`]) or by
/// [`kill_git_child`].
pub(super) struct RungWait {
    /// Every reading it took of the clock, in order.
    pub(super) readings: Vec<std::time::Duration>,
    /// Every sleep it asked for, in order.
    pub(super) sleeps: Vec<std::time::Duration>,
}

impl RungWait {
    /// Assert that the wait returned at its first reading at or past
    /// `rung`. The fake clock refuses a reading taken after one at or past
    /// the rung, so every reading before the last was short of it; this
    /// asserts that there was a last reading, and that it was at or past
    /// the rung.
    #[track_caller]
    pub(super) fn assert_returned_at_first_reading_past(&self, rung: std::time::Duration) {
        let Some(last) = self.readings.last() else {
            panic!(
                "the wait for {rung:?} returned without reading the clock, after asking for \
                 the sleeps {:?}",
                self.sleeps
            );
        };
        assert!(
            *last >= rung,
            "the wait for {rung:?} returned at its reading {last:?}, short of the rung, after \
             {} readings and the sleeps {:?}",
            self.readings.len(),
            self.sleeps
        );
    }
}

/// A fake clock whose first reading is `start`, for a wait on `rung`: it
/// hands `body` a reading of the clock and a sleeper, and returns every
/// reading taken and every sleep asked for. The reading reads the clock,
/// then moves it on by [`RUNG_TEST_TICK`]; the sleeper records each
/// duration it is asked for and moves the clock on by that much plus
/// `overshoot`, how late the sleep returns. That is a test input and not a
/// measured sleep: the tests here pass [`RUNG_TEST_OVERSHOOT`], taken from
/// the lateness of the macOS job's latest kill.
///
/// Each refuses, with a panic, what a wait on this clock never does. A
/// reading taken after one at or past the rung: the wait should have
/// returned, and one that never does would read for ever. A sleep asked
/// with no reading of this clock since the last sleep, or since the start:
/// the wait asking it ignores the clock it was given, and fails at once
/// rather than asking this sleeper for sleeps that pass no time on the
/// clock it reads.
fn on_a_fake_clock<B>(
    rung: std::time::Duration,
    start: std::time::Duration,
    overshoot: std::time::Duration,
    body: B,
) -> RungWait
where
    B: FnOnce(&mut dyn FnMut() -> std::time::Duration, &mut dyn FnMut(std::time::Duration)),
{
    let clock = std::cell::Cell::new(start);
    // Whether the clock has been read since the last sleep, or since the
    // start.
    let read_since_sleep = std::cell::Cell::new(false);
    let mut readings: Vec<std::time::Duration> = Vec::new();
    let mut sleeps: Vec<std::time::Duration> = Vec::new();
    body(
        &mut || {
            let now = clock.get();
            if let Some(passed) = readings.last().filter(|last| **last >= rung) {
                panic!(
                    "the wait read the clock again, at {now:?}, after its reading {passed:?} \
                     was at or past its rung {rung:?}"
                );
            }
            readings.push(now);
            read_since_sleep.set(true);
            clock.set(now + RUNG_TEST_TICK);
            now
        },
        &mut |asked| {
            if !read_since_sleep.replace(false) {
                let since = match sleeps.last() {
                    Some(last) => format!("its last sleep, of {last:?}"),
                    None => "the start".to_owned(),
                };
                panic!(
                    "the wait asked to sleep {asked:?} with no reading of the fake clock since \
                     {since}: it ignores the clock it was given"
                );
            }
            sleeps.push(asked);
            clock.set(clock.get() + asked + overshoot);
        },
    );
    RungWait { readings, sleeps }
}

/// Run [`wait_out_rung`] for `rung` on the fake clock of
/// [`on_a_fake_clock`], whose first reading is `start` and whose sleeps
/// return `overshoot` late.
pub(super) fn wait_out_rung_on_a_fake_clock(
    rung: std::time::Duration,
    start: std::time::Duration,
    overshoot: std::time::Duration,
) -> RungWait {
    on_a_fake_clock(rung, start, overshoot, |reading, sleeper| {
        wait_out_rung(rung, reading, sleeper);
    })
}

/// [`kill_git_child`], the sampler's own kill path, waits out its rung
/// through [`wait_out_rung`], on the clock and the sleeper it is handed. A
/// real `git --version` child is aimed at a rung of 735.527593 ms, on a fake
/// clock at zero whose sleeps return [`RUNG_TEST_OVERSHOOT`] late (a test
/// input, not a measured sleep): the wait sleeps once, on the fake sleeper,
/// for the rung less the 250 ms margin, and returns at its first reading of
/// the fake clock at or past the rung; and the one launch is handed to the
/// recorder it is given, which pushes it to a `Vec` the test owns, aimed at
/// that rung and fired at.
///
/// Three regressions of the kill path fail here. A sleep of the whole rung
/// put back in place of the wait asks the fake sleeper for nothing. A wait
/// on the child's own clock asks it for a sleep before any reading of the
/// fake clock, which it refuses at once. A launch pushed to the sampler's
/// own log in place of the recorder leaves the test's `Vec` empty. The
/// three tests in `residue_and_locks` (`a_rung_inside_the_spin_margin_is_never_slept`,
/// `a_sleep_that_overshoots_inside_the_margin_does_not_make_the_kill_late`,
/// `a_rung_already_passed_returns_without_waiting`) drive [`wait_out_rung`] itself, and stayed green with
/// the first.
///
/// The 735.527593 ms pass on the fake clock alone, so the launch's `fired`,
/// which [`SampledChild::kill`] reads off the real clock, is asserted to be
/// there and not when. Nothing is asserted of how the child ended either:
/// the kill races `git --version`'s own exit.
#[test]
fn kill_git_child_waits_out_its_rung_on_the_clock_and_sleeper_it_is_given() {
    let tree = scratch("sampled-git-rung-wait");
    let args = ["--version".to_string()];
    // A log of its own: the sampler's is asserted to hold exactly the 4 × N
    // launches of its four sites.
    let mut launches: Vec<SampledLaunch> = Vec::new();
    let rung = std::time::Duration::from_nanos(735_527_593);
    let wait = on_a_fake_clock(
        rung,
        std::time::Duration::ZERO,
        RUNG_TEST_OVERSHOOT,
        |reading, sleeper| {
            kill_git_child(
                tree.path(),
                &args,
                rung,
                |_| reading(),
                sleeper,
                |launch| launches.push(launch),
            );
        },
    );
    // What was left at the first reading, the whole rung, less the 250 ms
    // margin: a number, for the reason
    // `a_rung_inside_the_spin_margin_is_never_slept` gives.
    assert_eq!(
        wait.sleeps,
        [std::time::Duration::from_nanos(485_527_593)],
        "kill_git_child's wait for {rung:?} from a fake clock at zero sleeps once, on the \
         sleeper it is handed, for the rung less the 250 ms margin"
    );
    wait.assert_returned_at_first_reading_past(rung);
    let [launch] = launches.as_slice() else {
        panic!(
            "kill_git_child handed {} launches to the recorder it was given, not one",
            launches.len()
        );
    };
    assert_eq!(
        launch.after, rung,
        "the launch kill_git_child logged is aimed at the rung it was handed"
    );
    assert!(
        launch.fired.is_some(),
        "kill_git_child logged a launch it never fired at"
    );
}

/// Which of [`recover_sample`]'s two removals refused, with its error.
///
/// Returned rather than panicked on inside the recovery, so that the panic
/// `sample_site` raises can carry the report it took before the recovery
/// deleted the slot.
#[derive(Debug)]
pub(super) enum RecoveryRefused {
    Forced(UpstrokeError),
    Intent(UpstrokeError),
}

/// The tabled recovery for whatever the sample left: forced removal of the
/// worktree and its intent, which is the before-phase action every
/// `Internal` residue routes to and is idempotent for the other two.
///
/// It runs under [`WriterProof::NoWriterAlive`], which [`SampledChild::wait`]
/// established on each platform before it: on Unix the child's process group
/// awaited empty, on Windows its job, until no process in it was active.
///
/// `Ok` says whether the slot and its registration are gone; `Err` is a
/// removal that refused.
pub(super) fn recover_sample(fixture: &Fixture, slot: &Slot) -> Result<bool, RecoveryRefused> {
    // Every process the sampled child started is gone before this runs —
    // the child reaped and everything it started, `git worktree add`'s own
    // `reset --hard` among them, dead. On Unix that is its whole process
    // group, every member dead and reaped (`fixture::await_group_end`; until
    // PR10's round 5 the leader alone was killed and reaped here, and CI's
    // macOS leg at `869e336a` met the member still writing: `PR136`'s first
    // fingerprint). On Windows it is its job, terminated whole and polled
    // until its active process count was 0 (`SampledChild::wait`); until the
    // job the direct child alone was killed there, and a writer it started
    // could outlive the reap. So no writer of the execution root is alive:
    // the proof under which a registration the kill left naming nothing is
    // passed over rather than refused.
    fixture
        .manager
        .remove_worktree_proving(&mut NoHooks, slot, WriterProof::NoWriterAlive)
        .map_err(RecoveryRefused::Forced)?;
    fixture
        .manager
        .remove_intent(&mut NoHooks, slot)
        .map_err(RecoveryRefused::Intent)?;
    let path = fixture.manager.slot_path(slot);
    Ok(!path.exists()
        && !fixture
            .manager
            .worktree_records()
            .expect("records")
            .iter()
            .any(|record| canonical_prefix(record.path()).ok() == canonical_prefix(&path).ok()))
}

/// The most of a sample's `HEAD` reflog [`report_sample`] prints: all of a
/// reflog this long or shorter, and the last this many bytes of a longer one.
const REPORTED_REFLOG_BYTES: usize = 4096;

/// What one sample left, in words a red run can be read by
/// (`CI-FLAKE-WINDOWS-SAMPLER-FSCK-TORN-REFLOG`, whose guard asks for it).
///
/// That finding holds three readings of a classifier refusal the logs could
/// not tell apart — the kill reached Git mid-append; it reached only part of
/// Git's tree, which ran on; the kill never landed — because each sample's
/// kill error and [`LaunchEnd`] sat in [`SAMPLED_LAUNCHES`], read only after
/// every site passed, and nothing recorded the reflog or whether a process of
/// the sample was alive. So the report holds:
///
/// 1. what [`kill_git_child`] recorded for this sample's own child: when the
///    kill fired against the rung it was aimed at, its error or none, its
///    [`LaunchEnd`] and how long its group outlived the leader's reap;
/// 2. whether a process of the sample is alive now ([`sample_alive`]);
/// 3. the bytes of the slot's `HEAD` reflog ([`head_reflog`]);
/// 4. for each object id `refusal` names after `invalid reflog entry `,
///    whether the fixture's base repository has it ([`object_presence`]).
///
/// `sample_site` takes it once per sample, after the classifier and before
/// the recovery, which deletes the slot; it prints it only when the
/// classifier refused or the recovery failed, so a green run prints what it
/// printed before. It reads and never writes: `git rev-parse`, a file read,
/// `kill(-pgid, 0)` on Unix or the job's accounting on Windows, and
/// `git cat-file -e`.
pub(super) fn report_sample(
    fixture: &Fixture,
    slot: &Path,
    kill: &SampleKill,
    refusal: Option<&str>,
) -> String {
    // First, so "now" is as near the classifier's run as the report gets.
    let alive = sample_alive(&kill.child);
    let launch = &kill.launch;
    let fired = match launch.fired {
        Some(fired) if fired >= launch.after => format!(
            "fired {fired:?}, {:?} past the {:?} rung it was aimed at",
            fired - launch.after,
            launch.after
        ),
        Some(fired) => format!(
            "fired {fired:?}, {:?} BEFORE the {:?} rung it was aimed at",
            launch.after - fired,
            launch.after
        ),
        None => format!("never fired (aimed at {:?})", launch.after),
    };
    let mut lines = vec![
        format!("report of the sample at {}:", slot.display()),
        format!(
            "  kill: {fired}; kill error: {}; end: {:?}; group gone {:?} after the leader's reap",
            launch.kill_error.as_deref().unwrap_or("none"),
            launch.end,
            launch.group_ended
        ),
        format!("  alive: {alive}"),
        format!("  HEAD reflog: {}", head_reflog(slot)),
    ];
    for id in refusal.map(reflog_entry_ids).unwrap_or_default() {
        lines.push(format!(
            "  object {id}: {}",
            object_presence(&fixture.base, &id)
        ));
    }
    lines.join("\n")
}

/// Whether a process of the sample whose child is `child` is alive at this
/// moment, in [`report_sample`]'s words.
///
/// On Unix the child led a group of its own, and every process Git started
/// is in it, so the question is [`super::fixture::group_has_a_member`]'s.
/// On Windows the child ran in a job of its own, and every process Git
/// started is in that, so the answer is the job's active process count; a
/// count that cannot be read is said as that, never as no.
fn sample_alive(child: &SampledChild) -> String {
    let pgid = child.pgid();
    #[cfg(unix)]
    {
        if super::fixture::group_has_a_member(pgid) {
            format!("yes: process group {pgid} still has a member")
        } else {
            format!("no: process group {pgid} has no member")
        }
    }
    #[cfg(windows)]
    {
        match child.child.active_processes() {
            Ok(0) => format!("no: the job of pid {pgid} has an active process count of 0"),
            Ok(active) => {
                format!("yes: the job of pid {pgid} has an active process count of {active}")
            }
            Err(error) => {
                format!("not answered: the job of pid {pgid} could not be counted: {error}")
            }
        }
    }
}

/// The bytes of the `HEAD` reflog of the worktree at `slot`, located with
/// `git rev-parse --git-path logs/HEAD` run there, printed with
/// `escape_ascii` so a torn line shows exactly as it is: all of it up to
/// [`REPORTED_REFLOG_BYTES`], else its last that many. "absent" when the slot
/// or the file does not exist; any other failure is said as itself.
///
/// A slot with no `.git` of its own — a killed `worktree add` can leave one —
/// is "absent" too, before Git is asked: Git would search the directories
/// above it and could answer with another repository's reflog.
pub(super) fn head_reflog(slot: &Path) -> String {
    match slot.try_exists() {
        Ok(true) => {}
        Ok(false) => return format!("absent: there is no slot at {}", slot.display()),
        Err(error) => return format!("not read: the slot could not be inspected: {error}"),
    }
    match fs::symlink_metadata(slot.join(".git")) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return format!("absent: the slot at {} has no .git", slot.display());
        }
        Err(error) => return format!("not read: the slot's .git could not be inspected: {error}"),
    }
    let output = git_out(slot, &["rev-parse", "--git-path", "logs/HEAD"]);
    if !output.status.success() {
        return format!(
            "not located: `git rev-parse --git-path logs/HEAD` ended {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    // Git's answer stays bytes, less the run of `\r` and `\n` that ends it: a
    // path is never assumed to be UTF-8 (§8), and on Unix any bytes are one.
    let mut located = output.stdout.as_slice();
    while let [rest @ .., b'\r' | b'\n'] = located {
        located = rest;
    }
    let Ok(located) = super::parsers::decode_path(located) else {
        return "not located: `git rev-parse --git-path logs/HEAD` printed a path that is not \
                UTF-8"
            .to_owned();
    };
    // Relative to the directory it ran in when it is not absolute, and
    // `join` keeps an absolute one as it is.
    let file = slot.join(located);
    match fs::read(&file) {
        Ok(bytes) => {
            let shown = &bytes[bytes.len().saturating_sub(REPORTED_REFLOG_BYTES)..];
            let extent = if shown.len() == bytes.len() {
                format!("all {} bytes", bytes.len())
            } else {
                format!("the last {} of {} bytes", shown.len(), bytes.len())
            };
            format!(
                "{extent} of {}: \"{}\"",
                file.display(),
                shown.escape_ascii()
            )
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            format!("absent: there is no file at {}", file.display())
        }
        Err(error) => format!("not read: {}: {error}", file.display()),
    }
}

/// Every object id `refusal` names after `invalid reflog entry ` — fsck's
/// words for a reflog entry naming an object it did not find — once each, in
/// order: the hex digits that follow, when there are 40 (SHA-1) or 64
/// (SHA-256) of them.
fn reflog_entry_ids(refusal: &str) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for rest in refusal.split("invalid reflog entry ").skip(1) {
        let digits = rest.bytes().take_while(u8::is_ascii_hexdigit).count();
        // Hex digits are ASCII, so `digits` is a character boundary.
        let id = &rest[..digits];
        if matches!(digits, 40 | 64) && !ids.iter().any(|seen| seen == id) {
            ids.push(id.to_owned());
        }
    }
    ids
}

/// Whether `git cat-file -e <id>` finds the object in the repository at
/// `base`: "present" for its success, "missing" for its exit 1 with nothing
/// on stderr, which is how it answers a well-formed id it does not have, and
/// any other end said as itself.
fn object_presence(base: &Path, id: &str) -> String {
    let output = git_out(base, &["cat-file", "-e", id]);
    if output.status.success() {
        return "present".to_owned();
    }
    if output.status.code() == Some(1) && output.stderr.is_empty() {
        return "missing".to_owned();
    }
    format!(
        "not answered: `git cat-file -e` ended {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    )
}

/// [`report_sample`] names what a failed sample left, each field of it: a
/// slot built as `sample_site` builds one for `Object.ProposalCherryPick`,
/// whose `HEAD` reflog ends in a torn line naming an object no repository
/// holds, reported with a kill record and a refusal handed to it.
///
/// The reflog is written where the store binds the worktree's registration
/// (`registration_of`), not where the report looks for it, so a report that
/// read another reflog misses these bytes. The alive answer is asked twice,
/// of a child spawned as a sampled child is that waits on its stdin, and
/// then of the same child once it has ended, so neither a constant answer
/// nor a dropped one passes: on Unix it is the child's process group that
/// is asked, on Windows its job's active process count.
#[test]
fn the_census_sample_report_names_what_a_failed_sample_left() {
    let site = EffectSiteId::Object(ObjectSite::ProposalCherryPick);
    let fixture = Fixture::created("sample-report");
    let slot = sample_slot(site, &fixture, 0);
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("intent");
    let path = fixture.manager.slot_path(&slot);
    fixture
        .manager
        .add_worktree(&mut NoHooks, &slot, &fixture.head)
        .expect("worktree");
    populate_for_sampling(site, &path);
    let reflog_file = super::fixture::registration_of(&fixture.manager, &path)
        .join("logs")
        .join("HEAD");

    let zero = "0".repeat(40);
    let missing = "0123456789abcdef0123456789abcdef01234567";
    let head = &fixture.head;
    // The last line is torn mid-entry, without its newline.
    let reflog = format!(
        "{zero} {head} upstroke tests <tests@upstroke.local> 1700000000 +0000\treset: moving to \
         {head}\n{head} {missing} upstroke tests <tests@upstr"
    );
    write_file(&reflog_file, reflog.as_bytes());

    // A child that lives until its stdin closes, spawned as a sampled child
    // is: in a process group of its own on Unix, in a job of its own on
    // Windows.
    let mut waiting = SampledChild::command(
        SampledChild::program(),
        &path,
        &["cat-file".to_owned(), "--batch".to_owned()],
    );
    waiting.stdin(Stdio::piped());
    let live = SampledChild::spawn_command(waiting);
    let pgid = live.pgid();
    let mut kill = SampleKill {
        launch: SampledLaunch {
            argv: sampled_command(site, &fixture, &slot).0,
            after: std::time::Duration::from_millis(3),
            fired: Some(std::time::Duration::from_millis(5)),
            kill_error: Some("a kill error handed to the report".to_owned()),
            end: LaunchEnd::Failed(Some(7)),
            group_ended: std::time::Duration::from_micros(250),
        },
        child: live,
    };
    // fsck's words, naming the missing object twice, a present one once, and
    // a run of hex digits too short to be an id.
    let refusal = format!(
        "`git fsck --unreachable` failed (exit code 2): error: worktrees/s0/HEAD: invalid \
         reflog entry {missing}\nerror: worktrees/s0/HEAD: invalid reflog entry {head}\n\
         error: worktrees/s0/HEAD: invalid reflog entry {missing}\nerror: invalid reflog \
         entry abc123"
    );

    // The file is not compared by name: Git may spell the path it prints
    // otherwise than the store binds it (a resolved `/private/var` on macOS,
    // `/` for `\` on Windows). These bytes are this reflog's alone, and the
    // closing quote right after them is the torn line's end.
    let report = report_sample(&fixture, &path, &kill, Some(&refusal));
    assert!(
        report.contains(&format!("all {} bytes of ", reflog.len()))
            && report.contains(&format!(": \"{}\"", reflog.as_bytes().escape_ascii())),
        "the report holds the reflog's bytes, its torn last line exactly as it is: {report}"
    );
    assert!(
        report.contains(&format!("object {missing}: missing")),
        "the report says the id the refusal names is missing: {report}"
    );
    assert!(
        report.contains(&format!("object {head}: present")),
        "the report says an id the refusal names that the repository holds is present: {report}"
    );
    assert_eq!(
        (
            report.matches(&format!("object {missing}")).count(),
            report.matches("object ").count()
        ),
        (1, 2),
        "each 40-digit id the refusal names is reported once, and nothing shorter is: {report}"
    );
    assert!(
        report.contains("kill error: a kill error handed to the report;"),
        "the report holds the kill error it was handed: {report}"
    );
    assert!(
        report.contains(&format!("end: {:?};", LaunchEnd::Failed(Some(7)))),
        "the report holds the LaunchEnd it was handed: {report}"
    );
    assert!(
        report.contains(&format!(
            "fired {:?}, {:?} past the {:?} rung it was aimed at",
            std::time::Duration::from_millis(5),
            std::time::Duration::from_millis(2),
            std::time::Duration::from_millis(3)
        )),
        "the report holds when the kill fired against its rung: {report}"
    );
    // On Windows the count is git's to make, so only that it is a "yes" with
    // a count is asserted while the child lives.
    let alive_while_live = if cfg!(unix) {
        format!("alive: yes: process group {pgid} still has a member")
    } else {
        format!("alive: yes: the job of pid {pgid} has an active process count of ")
    };
    assert!(
        report.contains(&alive_while_live),
        "the report answers whether a process of the sample is alive: {report}"
    );

    drop(kill.child.child.stdin.take());
    // The sampler's own wait: the reap, then the group (Unix) or the job
    // (Windows) awaited empty within `fixture::GROUP_END_BOUND`.
    let status = kill.child.wait().expect("reap the waiting git child");
    assert!(status.success(), "the waiting child ended {status:?}");
    let ended = report_sample(&fixture, &path, &kill, None);
    let alive_once_ended = if cfg!(unix) {
        format!("alive: no: process group {pgid} has no member")
    } else {
        format!("alive: no: the job of pid {pgid} has an active process count of 0")
    };
    assert!(
        ended.contains(&alive_once_ended),
        "the alive answer is asked when the report is made: {ended}"
    );
    assert!(
        !ended.contains("object "),
        "without a refusal no object is named: {ended}"
    );

    // A reflog longer than the bound: its last bytes only.
    let long = [
        b"FIRST-BYTES".as_slice(),
        [b'x'; REPORTED_REFLOG_BYTES].as_slice(),
    ]
    .concat();
    write_file(&reflog_file, &long);
    let report = report_sample(&fixture, &path, &kill, None);
    assert!(
        report.contains(&format!(
            "the last {REPORTED_REFLOG_BYTES} of {} bytes of ",
            long.len()
        )) && report.contains(&format!(
            ": \"{}\"",
            long[long.len() - REPORTED_REFLOG_BYTES..].escape_ascii()
        )) && !report.contains("FIRST-BYTES"),
        "a longer reflog is reported by its last {REPORTED_REFLOG_BYTES} bytes: {report}"
    );

    let recovered = recover_sample(&fixture, &slot);
    assert!(
        matches!(recovered, Ok(true)),
        "the slot recovers: {recovered:?}"
    );
    let gone = report_sample(&fixture, &path, &kill, None);
    assert!(
        gone.contains(&format!(
            "HEAD reflog: absent: there is no slot at {}",
            path.display()
        )),
        "a slot the recovery removed is reported absent: {gone}"
    );
}
