#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

#[cfg(unix)]
use super::*;
#[cfg(unix)]
use crate::workspace_manager::fixture::say_on_stderr;

/// How long [`run_parked_fork_scenario`] gives the scenario process before
/// it kills it: a bound on a scenario that wedges, never a measure of one
/// that runs, which ends in well under a second.
#[cfg(unix)]
pub(super) const SCENARIO_BOUND: Duration = Duration::from_secs(120);
/// How long each step of ending the scenario's group may take, once the
/// scenario process has ended or its bound has passed: the collection of the
/// killed leader, the observation of the group until no member is left, and
/// the drain of the stderr to EOF. A scenario that ends leaves no process of
/// its own behind, so each step ends at once; the bound is for a member the
/// scenario left stopped or parked, or a copy of the pipe held outside the
/// group.
#[cfg(unix)]
pub(super) const SCENARIO_GROUP_BOUND: Duration = Duration::from_secs(2);
/// How many reads one turn of the stderr drain makes before it returns to
/// its caller with the pipe still readable, 4 KiB each: a bound on the work
/// a turn can do, so that a scenario writing without pause cannot keep the
/// owner inside the drain past the deadlines its caller checks between
/// turns ([`drain_turn`]).
#[cfg(unix)]
const DRAIN_TURN_READS: usize = 64;
/// Names, in a scenario process's environment, the process group of the
/// test harness that holds the scenario's lifeline: the one group no warden
/// may ever arm in ([`the_warden_may_arm`]). Its presence is also what tells
/// a scenario that it was handed a lifeline, and a scenario passes it on to
/// the scenarios it runs itself, with the lifeline ([`ScenarioLifeline`]).
#[cfg(unix)]
pub(super) const SCENARIO_HARNESS_GROUP: &str = "UPSTROKE_TEST_SCENARIO_HARNESS_GROUP";
/// The scenario a warden runs ([`end_the_group_when_the_lifeline_is_cut`]).
#[cfg(unix)]
pub(super) const WARDEN: &str = "end-the-group-when-the-lifeline-is-cut";
/// How long a scenario gives its warden to say whether it armed: a bound on
/// a warden that wedges before it answers, never a measure of one that
/// starts, which answers in milliseconds.
#[cfg(unix)]
pub(super) const WARDEN_BOUND: Duration = Duration::from_secs(60);
/// How long a test gives what a scenario left to be gone once the wrapper
/// has returned, before the lifeline is cut: the wrapper observed the group
/// empty before returning, so every process that held the lifeline has
/// already exited, and the bound is for a copy a sibling's fork carried into
/// its exec window, or for a leftover the wrapper failed to end, which a
/// failing run then pays for once.
#[cfg(unix)]
pub(super) const LEFTOVER_BOUND: Duration = Duration::from_secs(5);
/// What a test's lifeline found of a scenario once the wrapper had returned,
/// in the order it was found ([`Lifeline::account`]).
#[cfg(unix)]
#[derive(Debug)]
pub(super) struct Leftovers {
    /// Before anything was done: whether every process of the scenario had
    /// exited, the presence end answering EOF within [`LEFTOVER_BOUND`].
    pub(super) when_the_wrapper_returned: Result<(Duration, u32), SentinelHeldPastBound>,
    /// The cut's own answer, read by [`cut_answered`]: made, or nothing
    /// held the other end any more; any other failure cut nothing.
    pub(super) cut: Result<Cut, String>,
    /// After the cut, the same observation within [`LEASE_RELEASE_BOUND`].
    pub(super) after_the_cut: Result<(Duration, u32), SentinelHeldPastBound>,
    /// After the cut, each group named, observed without a signal to have
    /// no process running ([`group_observed_empty_within`]).
    pub(super) groups: Vec<(libc::pid_t, Result<(), String>)>,
}
#[cfg(unix)]
impl Leftovers {
    /// Whether the test ended everything it started: cut, every process of
    /// the scenario gone, and every group named observed empty.
    pub(super) fn cleaned(&self) -> bool {
        self.cut.is_ok()
            && self.after_the_cut.is_ok()
            && self.groups.iter().all(|(_, empty)| empty.is_ok())
    }

    /// The four findings as text, one bracketed line each.
    pub(super) fn notes(&self) -> String {
        let mut notes = match &self.when_the_wrapper_returned {
            Ok((took, _)) => format!(
                "\n[the lifeline: every process of the scenario had exited when the wrapper \
                 returned, its presence end answering EOF after {took:?}]"
            ),
            Err(held) => format!(
                "\n[the lifeline: a process of the scenario still held it when the wrapper \
                 returned: {held}]"
            ),
        };
        notes.push_str(&match &self.cut {
            Ok(Cut::Made) => String::from("\n[the lifeline was cut]"),
            Ok(Cut::NothingHeldIt(answer)) => format!(
                "\n[the lifeline was cut: no process held its other end any more ({answer})]"
            ),
            Err(error) => format!("\n[the lifeline could not be cut: {error}]"),
        });
        notes.push_str(&match &self.after_the_cut {
            Ok((took, _)) => format!(
                "\n[the lifeline: every process of the scenario had exited {took:?} after the cut]"
            ),
            Err(held) => format!(
                "\n[the lifeline: a process of the scenario still held it after the cut: {held}]"
            ),
        });
        for (group, empty) in &self.groups {
            notes.push_str(&match empty {
                Ok(()) => {
                    format!("\n[the scenario's group {group} was observed empty after the cut]")
                }
                Err(why) => format!(
                    "\n[the scenario's group {group} was not observed empty after the cut: {why}]"
                ),
            });
        }
        notes
    }
}
/// What cutting a lifeline did ([`cut_answered`]).
#[cfg(unix)]
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Cut {
    /// The test's end was shut down: every warden holding the other end
    /// reads its EOF.
    Made,
    /// No process held the other end any more -- the scenario process, its
    /// descendants and every warden had closed their copies -- so no warden
    /// was left to wake: macOS answers `ENOTCONN` for a stream socket whose
    /// peer every holder has closed, where Linux shuts the end down all the
    /// same. Taken only beside the presence end's EOF, read before the cut:
    /// the platform's answer never stands in for the observation. The
    /// answer, as the OS gave it.
    NothingHeldIt(String),
}
/// Read the cut's `shutdown`, beside whether the presence end had already
/// answered EOF (`presence_closed`): done is [`Cut::Made`]; not connected
/// with the presence end closed is [`Cut::NothingHeldIt`], a lifeline whose
/// other end every holder had already closed -- which native macOS answers
/// once the wrapper's group kill has ended the scenario and its warden, and
/// which was read as a cut not made until its CI run said so
/// (`cutting_a_lifeline_whose_other_end_every_holder_has_closed_is_a_cut`).
///
/// # Errors
///
/// Not connected while the presence end was still held -- the two answers
/// disagree, so the cut is not taken as made -- and any other answer: the
/// cut was not made, and nothing the lifeline holds was released by it.
#[cfg(unix)]
pub(super) fn cut_answered(
    answer: std::io::Result<()>,
    presence_closed: bool,
) -> Result<Cut, String> {
    match answer {
        Ok(()) => Ok(Cut::Made),
        Err(error) if error.kind() == std::io::ErrorKind::NotConnected && presence_closed => {
            Ok(Cut::NothingHeldIt(error.to_string()))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotConnected => Err(format!(
            "{error}, while a process of the scenario still held the presence end: the two \
             answers disagree, and the cut is not taken as made"
        )),
        Err(error) => Err(error.to_string()),
    }
}

#[cfg(unix)]
impl Lifeline {
    /// Account for a scenario the wrapper has returned from, before anything
    /// about it is asserted: observe whether every process of the scenario
    /// has exited ([`LEFTOVER_BOUND`]), then cut, then observe the same
    /// within [`LEASE_RELEASE_BOUND`], then observe each of `groups` -- the
    /// scenario's own and any it named as a leader of its own -- to have no
    /// process running, without signalling it
    /// ([`group_observed_empty_within`]). Every observation is bounded and
    /// made one attempt at a time. The first finding is the state the
    /// wrapper left, kept for the test's own assertions; the rest are this
    /// test's cleanup of it, which ran whatever the wrapper did.
    ///
    /// The presence end's EOF says every holder has closed it, not that a
    /// group is empty: a process that closed or replaced its stdin, or left
    /// its group, escapes it, and the group observations cover the first.
    /// None of the scenarios here does either: every process they make keeps
    /// the stdin it inherits -- the children they spawn inherit it, a parked
    /// fork keeps stdio, and a scenario owner inside a scenario passes the
    /// lifeline on -- and none leaves its group but a scenario leader, which
    /// leads a group of its own with a warden of its own; a warden holds the
    /// cut end, never the presence end.
    pub(super) fn account(&mut self, groups: &[libc::pid_t]) -> Leftovers {
        let when_the_wrapper_returned =
            sentinel_closed_within(&mut self.presence, LEFTOVER_BOUND, &mut |_| {});
        let shutdown_answer = self.cut.shutdown(std::net::Shutdown::Write);
        Self::account_after_cut(
            when_the_wrapper_returned,
            shutdown_answer,
            &mut self.presence,
            groups,
        )
    }

    pub(super) fn account_after_cut(
        when_the_wrapper_returned: Result<(Duration, u32), SentinelHeldPastBound>,
        shutdown_answer: std::io::Result<()>,
        presence: &mut impl std::io::Read,
        groups: &[libc::pid_t],
    ) -> Leftovers {
        // Even a late EOF proves the presence peer had closed before shutdown.
        let presence_closed = match when_the_wrapper_returned {
            Ok(_) => true,
            Err(held) => held.eof_late,
        };
        let cut = cut_answered(shutdown_answer, presence_closed);
        let after_the_cut = sentinel_closed_within(presence, LEASE_RELEASE_BOUND, &mut |_| {});
        let groups = groups
            .iter()
            .map(|&group| {
                (
                    group,
                    group_observed_empty_within(group, SCENARIO_GROUP_BOUND),
                )
            })
            .collect();
        Leftovers {
            when_the_wrapper_returned,
            cut,
            after_the_cut,
            groups,
        }
    }
}

/// Observe the process group `pgid` until no process of it is running or
/// `bound` runs out, without signalling it: [`group_observed_empty_within_by`]
/// with the wall clock.
#[cfg(unix)]
pub(super) fn group_observed_empty_within(
    pgid: libc::pid_t,
    bound: Duration,
) -> Result<(), String> {
    group_observed_empty_within_by(pgid, bound, &mut || Instant::now())
}
/// [`group_observed_empty_within`] with `now` as the clock: [`group_seen_by`],
/// one pass at a time, each answering to the same absolute deadline, and one
/// capped rest between two. `Err` with what was seen: a process of the group
/// running -- at the end of the bound, or at the last pass that finished when
/// a later one met the deadline, since a pass the deadline cuts short says
/// nothing of the group and the rest before it, capped at the deadline, may
/// leave it no step to take
/// (`a_group_observation_that_found_a_process_running_says_so_when_a_later_pass_meets_its_deadline`)
/// -- the deadline met before any pass finished, or an observation that
/// failed.
#[cfg(unix)]
pub(super) fn group_observed_empty_within_by(
    pgid: libc::pid_t,
    bound: Duration,
    now: &mut dyn FnMut() -> Instant,
) -> Result<(), String> {
    let deadline = now() + bound;
    let mut found_running = false;
    loop {
        match group_seen_by(pgid, deadline, now) {
            Ok(GroupSeen::Ended) => return Ok(()),
            Ok(GroupSeen::MemberRunning) => found_running = true,
            Ok(GroupSeen::Unfinished { listed }) if found_running => {
                return Err(format!(
                    "a process of it was still running at the last pass that finished, and the \
                     next met the deadline of {bound:?} after {listed} entries"
                ));
            }
            Ok(GroupSeen::Unfinished { listed }) => {
                return Err(format!(
                    "the observation met its deadline after {listed} entries"
                ));
            }
            Err(error) => return Err(format!("it could not be observed: {error}")),
        }
        let reading = now();
        if reading >= deadline {
            return Err(format!(
                "a process of it was still running at the end of {bound:?}"
            ));
        }
        rest_within(
            Duration::from_millis(10),
            deadline.saturating_duration_since(reading),
        );
    }
}
/// Whether a scenario's text says, in its lifeline's own notes
/// ([`Leftovers::notes`]), that every process of the scenario had exited
/// when the wrapper returned: the reading taken before the cut.
#[cfg(unix)]
pub(super) fn every_process_had_exited_when_the_wrapper_returned(text: &str) -> bool {
    text.contains(
        "[the lifeline: every process of the scenario had exited when the wrapper returned",
    )
}
/// Whether a scenario's lifeline notes say the cut was made -- or found no
/// process holding the other end any more ([`Cut`]) -- and ended everything:
/// every process of the scenario gone after it, and every group named
/// observed empty.
#[cfg(unix)]
pub(super) fn the_cut_ended_everything(text: &str) -> bool {
    text.lines()
        .any(|line| line.starts_with("[the lifeline was cut"))
        && text.lines().any(|line| {
            line.starts_with("[the lifeline: every process of the scenario had exited")
                && line.ends_with("after the cut]")
        })
        && !text.contains("was not observed empty after the cut")
}
/// The process groups a scenario's text names as its own: `pid`'s, and each
/// that a scenario owner inside it wrote as `leader=`.
#[cfg(unix)]
fn scenario_groups(pid: libc::pid_t, text: &str) -> Vec<libc::pid_t> {
    let mut groups = vec![pid];
    groups.extend(
        text.lines()
            .filter_map(|line| line.strip_prefix("leader="))
            .filter_map(|leader| leader.trim().parse::<libc::pid_t>().ok()),
    );
    groups
}
/// Run `parked_fork_isolation_kill_child` in a process of its own with the
/// scenario named, bounded: its exit status and its stderr, or `None` and the
/// stderr so far once it has been killed at the end of [`SCENARIO_BOUND`].
/// It owns nothing of this process but the pipe and a [`Lifeline`], whose
/// ends are its stdin and stdout.
/// The process is owned from its spawn ([`ScenarioChild`]): it leads a
/// process group of its own, so the processes it forks are the group's and a
/// kill reaches them; its stderr is read as it arrives, a bounded turn at a
/// time, and never joined; its exit is peeked before it is collected, so
/// that the group can be killed while the group id is still its own; and
/// once it has ended or run past its bound the group is killed, the leader
/// collected, the group observed until no member is left and the pipe
/// drained to EOF, each within [`SCENARIO_GROUP_BOUND`], the pipe's EOF being
/// read as what it is -- every copy closed -- and never as the group empty.
/// What the wrapper had to do, and what it could not, is appended to the
/// text it returns; then what the lifeline found of the scenario once the
/// wrapper had returned, and the cut that ended whatever was left
/// ([`Lifeline::account`]), before the text is returned to any assertion.
#[cfg(unix)]
pub(super) fn run_parked_fork_scenario(
    scenario: &str,
) -> (Option<std::process::ExitStatus>, String) {
    let (mut held, given) = lifeline();
    let owned = std::cell::Cell::new(0);
    let (status, mut text) =
        run_parked_fork_scenario_within(scenario, SCENARIO_BOUND, given, |pid| owned.set(pid));
    let leftovers = held.account(&scenario_groups(owned.get(), &text));
    text.push_str(&leftovers.notes());
    (status, text)
}
/// [`run_parked_fork_scenario`] with `bound` in place of [`SCENARIO_BOUND`],
/// the lifeline the caller hands it, and `once_owned` run with the scenario
/// process's pid the moment it is owned: the seams through which the
/// wrapper's own tests shorten its bound, hold the lifeline themselves --
/// so that what the wrapper leaves is theirs to end, whatever the wrapper
/// does -- and unwind through it.
#[cfg(unix)]
pub(super) fn run_parked_fork_scenario_within(
    scenario: &str,
    bound: Duration,
    lifeline: ScenarioLifeline,
    once_owned: impl FnOnce(libc::pid_t),
) -> (Option<std::process::ExitStatus>, String) {
    let mut owned = ScenarioChild::spawn(scenario, lifeline);
    once_owned(owned.pid());
    let deadline = Instant::now() + bound;
    let ended = loop {
        owned.drain();
        if owned.has_ended() {
            break true;
        }
        if Instant::now() >= deadline {
            break false;
        }
        rest_within(
            Duration::from_millis(10),
            deadline.saturating_duration_since(Instant::now()),
        );
    };
    if !ended {
        owned.note(&format!("the scenario did not end within {bound:?}"));
    }
    // Ended and not yet collected, or past its bound: either way the
    // process's pid, and its group's id, is still its own, and the group is
    // ended and accounted for before the leader is collected.
    let status = owned.end(ended);
    (status, owned.text())
}

#[cfg(unix)]
impl ScenarioChild {
    /// The scenario process's pid, which is also its group's id.
    pub(super) fn pid(&self) -> libc::pid_t {
        libc::pid_t::try_from(self.child.id()).expect("a pid fits its type")
    }

    /// One turn of the stderr drain ([`drain_turn`]), the text kept and a
    /// failed read noted: `true` once the pipe has answered EOF or failed.
    /// Never retries: the caller's loop, and its deadline, decide whether
    /// another turn is made.
    pub(super) fn drain(&mut self) -> bool {
        if self.eof {
            return true;
        }
        match drain_turn(&mut self.stderr, &mut self.text) {
            DrainTurn::Eof => self.eof = true,
            DrainTurn::Failed(error) => {
                self.note(&format!("the scenario's stderr could not be read: {error}"));
                self.eof = true;
            }
            DrainTurn::Drained | DrainTurn::Interrupted | DrainTurn::Budget => {}
        }
        self.eof
    }

    /// Drain until the pipe answers EOF or `bound` runs out: whether it did.
    fn drain_until_eof(&mut self, bound: Duration) -> bool {
        let deadline = Instant::now() + bound;
        loop {
            if self.drain() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            rest_within(
                Duration::from_millis(10),
                deadline.saturating_duration_since(Instant::now()),
            );
        }
    }

    /// [`Self::drain_until_eof`], noting a pipe still open at the end of the
    /// bound: every process of the group is dead by then, so a copy still
    /// open is held outside it, which nothing here owns.
    fn drain_until_eof_or_note(&mut self, bound: Duration) {
        if !self.drain_until_eof(bound) {
            self.note(&format!(
                "the scenario's stderr did not answer EOF within {bound:?} of the group's kill: a \
                 process outside the group holds a copy"
            ));
        }
    }

    /// `SIGKILL` to the group, before any collection: `true` when the group
    /// is now dead or was already empty (`ESRCH`); a refusal by the OS is
    /// noted and answered `false`, and nothing here reads it as a kill.
    pub(super) fn kill_group(&mut self) -> bool {
        match crate::workspace_manager::fixture::kill_process_group(&mut self.child) {
            Ok(()) => {
                self.note("the scenario's process group was killed");
                true
            }
            Err(error) if error.raw_os_error() == Some(libc::ESRCH) => {
                self.note("the scenario's process group was already empty");
                true
            }
            Err(error) => {
                self.note(&format!(
                    "the scenario's process group could not be killed: {error}"
                ));
                false
            }
        }
    }

    /// Collect the scenario process within `bound`, `try_wait` every 5 ms:
    /// its status, or `None` for a process still there at the end of the
    /// bound or one that could not be polled, either noted with the pid.
    /// Never `Child::wait`, which would hold the owner for as long as the
    /// process lives, a kill the OS refused included (`PR320-R3-MAIN-002`).
    pub(super) fn collect_within(&mut self, bound: Duration) -> Option<std::process::ExitStatus> {
        if let Some(status) = self.collected {
            return Some(status);
        }
        let deadline = Instant::now() + bound;
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => {
                    self.collected = Some(status);
                    return Some(status);
                }
                Ok(None) => {}
                Err(error) => {
                    self.note(&format!(
                        "the scenario process {} could not be polled: {error}",
                        self.pid()
                    ));
                    return None;
                }
            }
            if Instant::now() >= deadline {
                self.note(&format!(
                    "the scenario process {} was not collected within {bound:?}",
                    self.pid()
                ));
                return None;
            }
            rest_within(
                Duration::from_millis(5),
                deadline.saturating_duration_since(Instant::now()),
            );
        }
    }

    /// End the scenario's group and account for it, the process having ended
    /// (`ended`) or run past its bound: the group is killed while the
    /// leader's id is still its own, the leader is collected, the group is
    /// observed until no member of it is left ([`group_ended`]) and the
    /// stderr is drained to EOF, each within [`SCENARIO_GROUP_BOUND`], and
    /// whatever a step could not do is noted. The status is the scenario's
    /// own, for a process that ended; a process killed at its bound has
    /// none, whatever its collection read. A kill the OS refused leaves a
    /// leader that has not ended uncollected and the pipe undrained, and
    /// says so, rather than waiting on either: the status is then `None` and
    /// the notes name the refusal and the pid. The pipe's EOF is never what
    /// says the group is empty: it says every copy of the pipe is closed,
    /// which a member that redirected or closed its stderr leaves true while
    /// it lives (`PR320-R3-MAIN-001`).
    fn end(&mut self, ended: bool) -> Option<std::process::ExitStatus> {
        let killed = self.kill_group();
        let status = if killed || ended {
            self.collect_within(SCENARIO_GROUP_BOUND).filter(|_| ended)
        } else {
            self.note(&format!(
                "the scenario process {} is left uncollected: alive, in a group that could not \
                 be killed",
                self.pid()
            ));
            None
        };
        if killed {
            self.await_group_end_or_note(SCENARIO_GROUP_BOUND);
            self.drain_until_eof_or_note(SCENARIO_GROUP_BOUND);
        } else {
            self.drain();
            if !self.eof {
                self.note("the scenario's stderr is left open: its holders could not be killed");
            }
        }
        status
    }

    /// Observe the scenario's group, killed a moment ago, every 10 ms until
    /// no member of it is left or `bound` runs out, and note which: whether
    /// it was found empty. A group that could not be observed is noted as
    /// not accounted for, never as empty. [`Self::await_group_end_or_note_by`]
    /// with the wall clock.
    pub(super) fn await_group_end_or_note(&mut self, bound: Duration) -> bool {
        self.await_group_end_or_note_by(bound, &mut || Instant::now())
    }

    /// [`Self::await_group_end_or_note`] with `now` as the clock: one
    /// absolute deadline, `bound` from the first reading, that every pass
    /// over the group answers to as well as this loop ([`group_seen_by`]).
    /// Only a pass that completed before the deadline can say the group is
    /// empty: a pass whose steps all succeed but together outlast it answers
    /// that it was not finished, which is noted as the group not accounted
    /// for and never read as empty, and the loop ends there -- the deadline
    /// having passed, there is no second pass to make. A pass cut short after
    /// one that found a member running notes that member as still running at
    /// the last pass that finished, not only the unfinished pass: the rest
    /// before it, capped at the deadline, may leave it no step to take
    /// (`a_scenario_owners_group_observation_that_found_a_member_running_says_so_when_a_later_pass_meets_its_deadline`).
    /// Before
    /// `PR320-R6-MAIN-001` the pass took no deadline and an empty answer
    /// returned before the loop looked at its own, so a pass of successful
    /// steps held the owner 646 ms against a 100 ms bound and its drop 3.2 s
    /// against 2 s. The clock is a parameter so that the permanent regression
    /// drives it over the real `/proc`
    /// (`a_scenario_owners_group_observation_whose_steps_all_succeed_but_outlast_its_deadline_is_not_read_as_empty`).
    pub(super) fn await_group_end_or_note_by(
        &mut self,
        bound: Duration,
        now: &mut dyn FnMut() -> Instant,
    ) -> bool {
        let started = now();
        let deadline = started + bound;
        let mut found_running = false;
        loop {
            match group_seen_by(self.pid(), deadline, now) {
                Ok(GroupSeen::Ended) => {
                    self.note(&format!(
                        "the scenario's group was empty {:?} after the kill",
                        now().saturating_duration_since(started)
                    ));
                    return true;
                }
                Ok(GroupSeen::MemberRunning) => found_running = true,
                Ok(GroupSeen::Unfinished { listed }) => {
                    let seen = if found_running {
                        "a member of it was still running at the last pass that finished, and the \
                         next met the deadline"
                    } else {
                        "the observation met its deadline"
                    };
                    self.note(&format!(
                        "the scenario's group was not observed to its end within {bound:?}: \
                         {seen} after {listed} entries; its members are not accounted for"
                    ));
                    return false;
                }
                Err(error) => {
                    self.note(&format!(
                        "the scenario's group could not be observed: {error}; its members are \
                         not accounted for"
                    ));
                    return false;
                }
            }
            let reading = now();
            if reading >= deadline {
                self.note(&format!(
                    "a member of the scenario's group was still running {bound:?} after the kill"
                ));
                return false;
            }
            rest_within(
                Duration::from_millis(10),
                deadline.saturating_duration_since(reading),
            );
        }
    }

    fn note(&mut self, note: &str) {
        self.notes.push_str("\n[");
        self.notes.push_str(note);
        self.notes.push(']');
    }

    /// The stderr read so far and the notes, as text.
    pub(super) fn text(&self) -> String {
        let mut text = String::from_utf8_lossy(&self.text).into_owned();
        text.push_str(&self.notes);
        text
    }
}

#[cfg(unix)]
impl Drop for ScenarioChild {
    fn drop(&mut self) {
        // Best effort by nature, as `ParkedFork`'s drop is: a caller that is
        // unwinding has nothing to answer to, and a panic here would abort
        // it. A process already collected has had its group killed, or the
        // kill refused and noted, before the collection (`end`); one not yet
        // collected is killed with its group, before the collection,
        // collected within the bound and its group observed until no member
        // is left -- or, after a kill the OS refused, polled once and left.
        // Whichever of those steps could not be done is said on stderr, the
        // one channel a drop has, each state as it is: a refused kill is a
        // refusal whether or not the leader could be collected, and a
        // collected leader is not the group ended (`PR320-R4-MAIN-003`,
        // `PR320-R4-REG-003`). Said through `say_on_stderr`, not a print
        // macro: the macro retries an interrupted write forever and panics on
        // a failed one, and a panic here while the caller unwinds is an abort
        // (`PR320-R5-MAIN-001`, `PR320-R5-REG-001`, `PR320-R5-REG-002`).
        if self.collected.is_some() {
            return;
        }
        let killed = self.kill_group();
        let bound = if killed {
            SCENARIO_GROUP_BOUND
        } else {
            Duration::ZERO
        };
        let status = self.collect_within(bound);
        let group_ended = killed && self.await_group_end_or_note(SCENARIO_GROUP_BOUND);
        if killed && status.is_some() && group_ended {
            return;
        }
        say_on_stderr(&format!(
            "[the scenario process {} was dropped by its owner with its cleanup incomplete: the \
             group {}; the process {}; the group {}:{}]\n",
            self.pid(),
            if killed {
                "was killed"
            } else {
                "could not be killed"
            },
            match status {
                Some(status) => format!("was collected ({status})"),
                None => String::from("is left uncollected"),
            },
            if !killed {
                "is not accounted for"
            } else if group_ended {
                "was empty"
            } else {
                "was not observed empty within the bound"
            },
            self.notes
        ));
    }
}

/// What ended one turn of a drain ([`drain_turn`]).
#[cfg(unix)]
#[derive(Debug)]
pub(super) enum DrainTurn {
    /// The pipe answered EOF: every copy of its write end is closed.
    Eof,
    /// Nothing more to read now (`WouldBlock`).
    Drained,
    /// A handled signal ended a read (`Interrupted`): the turn ends, and the
    /// caller's deadline decides whether another is made.
    Interrupted,
    /// The turn's work budget ran out with the pipe still readable.
    Budget,
    /// A read failed otherwise, with this error.
    Failed(std::io::Error),
}
/// One turn of a non-blocking drain of `reader` into `text`: at most
/// [`DRAIN_TURN_READS`] reads of 4 KiB, ended early by EOF, by nothing more
/// to read, by an interruption or by an error, each returned to the caller
/// as what it was. Nothing is retried here: the caller's loop checks its own
/// deadline between turns, so no answer the pipe gives -- an interruption
/// repeated, or output that never pauses -- can hold the owner inside the
/// drain past that deadline (`PR320-R3-MAIN-003`). Any reader, so that the
/// answers are driven in an order a test chooses.
#[cfg(unix)]
pub(super) fn drain_turn(reader: &mut impl std::io::Read, text: &mut Vec<u8>) -> DrainTurn {
    let mut buffer = [0_u8; 4096];
    for _ in 0..DRAIN_TURN_READS {
        match reader.read(&mut buffer) {
            Ok(0) => return DrainTurn::Eof,
            Ok(count) => text.extend_from_slice(buffer.get(..count).unwrap_or_default()),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                return DrainTurn::Drained;
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {
                return DrainTurn::Interrupted;
            }
            Err(error) => return DrainTurn::Failed(error),
        }
    }
    DrainTurn::Budget
}
/// What one pass over a process group found ([`group_seen_by`]).
#[cfg(unix)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GroupSeen {
    /// The pass completed before its deadline and no process of the group
    /// was left running.
    Ended,
    /// A process of the group was running.
    MemberRunning,
    /// The deadline came before the pass completed -- after `listed`
    /// entries of the listing, its last step included -- so the pass says
    /// nothing of the group's end: not accounted for, and never read as
    /// empty (`PR320-R6-MAIN-001`).
    Unfinished {
        /// How many entries the listing had produced when the deadline came.
        listed: usize,
    },
}
/// The pass of [`group_seen_by`] over any listing and any reader of a listed
/// process's `stat`, the seam through which the deadline's two checks are
/// driven with answers a test chooses. Every step that returns -- the
/// `readdir` that produced an entry, and the one that ended the listing --
/// is followed by a reading of `now` against `deadline` before anything more
/// is made of it: so a pass stops within one entry of its deadline however
/// many successful steps lie ahead
/// (`a_group_pass_whose_steps_outlast_its_deadline_stops_there_and_is_unfinished`),
/// and a pass whose last step returns after the deadline is not accepted as
/// having found the group empty
/// (`a_group_pass_that_completes_after_its_deadline_is_unfinished_not_empty`).
/// A listed name that is not a pid is not a process; a process gone between
/// the listing and its read (`stat_of` answering `None`) is skipped.
///
/// # Errors
///
/// A listing step or a `stat` read that failed, as it was.
#[cfg(target_os = "linux")]
pub(super) fn group_seen_in(
    pgid: libc::pid_t,
    listing: &mut dyn Iterator<Item = std::io::Result<std::ffi::OsString>>,
    stat_of: &mut dyn FnMut(&std::ffi::OsStr) -> std::io::Result<Option<Vec<u8>>>,
    deadline: Instant,
    now: &mut dyn FnMut() -> Instant,
) -> std::io::Result<GroupSeen> {
    let mut listed = 0_usize;
    loop {
        let entry = listing.next();
        if now() >= deadline {
            return Ok(GroupSeen::Unfinished { listed });
        }
        let Some(entry) = entry else {
            return Ok(GroupSeen::Ended);
        };
        listed += 1;
        let name = entry?;
        if !name
            .to_string_lossy()
            .bytes()
            .all(|byte| byte.is_ascii_digit())
        {
            continue;
        }
        let Some(stat) = stat_of(&name)? else {
            continue;
        };
        let text = String::from_utf8_lossy(&stat);
        // `pid (comm) state ppid pgrp ...`: the comm may hold spaces and
        // parentheses, so the fields are read after the last `)`.
        let Some((_, after_comm)) = text.rsplit_once(')') else {
            continue;
        };
        let mut fields = after_comm.split_whitespace();
        let state = fields.next().unwrap_or("");
        let group = fields
            .nth(1)
            .and_then(|group| group.parse::<libc::pid_t>().ok());
        if group == Some(pgid) && state != "Z" && state != "X" {
            return Ok(GroupSeen::MemberRunning);
        }
    }
}
/// The `stat` of the process `/proc` listed as `name`: one open
/// ([`open_once`]) and one `read`, each answered as it was, and `None` for a
/// process gone between the listing and its read (`ENOENT`, `ESRCH`).
///
/// # Errors
///
/// The open or the read, for any other reason, an interruption included.
#[cfg(target_os = "linux")]
pub(super) fn proc_stat_of(name: &std::ffi::OsStr) -> std::io::Result<Option<Vec<u8>>> {
    let gone = |error: &std::io::Error| {
        error.kind() == std::io::ErrorKind::NotFound || error.raw_os_error() == Some(libc::ESRCH)
    };
    let mut stat = match open_once(&Path::new("/proc").join(name).join("stat")) {
        Ok(stat) => stat,
        Err(error) if gone(&error) => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut buffer = [0_u8; 4096];
    match stat.read(&mut buffer) {
        Ok(count) => Ok(Some(buffer.get(..count).unwrap_or_default().to_vec())),
        Err(error) if gone(&error) => Ok(None),
        Err(error) => Err(error),
    }
}
/// Every pid a scenario wrote to its stderr as `descendant=<pid>`, at least
/// `expected` of them.
#[cfg(unix)]
pub(super) fn descendants_named_in(text: &str, expected: usize) -> Vec<libc::pid_t> {
    let named: Vec<libc::pid_t> = text
        .lines()
        .filter_map(|line| line.strip_prefix("descendant="))
        .filter_map(|pid| pid.trim().parse().ok())
        .collect();
    assert!(
        named.len() >= expected,
        "the scenario named {expected} descendants before it was killed or exited: {text}"
    );
    named
}
/// The state letter of `pid` as `/proc` reads it -- `T` for a stopped
/// process, `S` or `R` for one that runs, `Z` for one ended and uncollected
/// -- or `gone` for a pid with no entry: what a scenario writes after its
/// drop, for the parent to read. A reading, never a signal: a scenario reads
/// its own uncollected children with it, or a member no one can have ended
/// yet, its group's kill having been refused and the lifeline not yet cut.
#[cfg(target_os = "linux")]
pub(super) fn state_by_proc(pid: libc::pid_t) -> String {
    match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::from("gone"),
        Err(error) => panic!("read /proc/{pid}/stat: {error}"),
        Ok(stat) => stat
            .rsplit(')')
            .next()
            .and_then(|after_comm| after_comm.split_whitespace().next())
            .unwrap_or("")
            .to_string(),
    }
}
/// A scenario that never ends is killed at the end of the wrapper's bound
/// with every process of its group: the bound shortened to a second, the
/// scenario parks a fork and stops it, spawns a child that holds its stderr,
/// and waits to be killed. The wrapper returns `None` and the stderr the
/// scenario wrote before the kill, within its own bounds and without joining
/// anything; both processes the scenario left behind are dead -- the stopped
/// fork, which could read neither a release nor an EOF, and the child that
/// ran on holding the pipe; the scenario process is collected. The wrapper
/// runs on a thread of its own with the test's failure bound around it, so a
/// wrapper that blocked would fail this test rather than hang it.
///
/// This test owns the end of what it started, whatever the wrapper does
/// (`PR320-R6-REG-002`, `PR320-R6-MAIN-002`): it holds the scenario's
/// lifeline, and before any assertion it reads whether every process of the
/// scenario had exited when the wrapper returned, cuts the lifeline -- the
/// warden of the scenario's group then ends the group, stopped fork
/// included, which also releases a wrapper blocked on it -- and reads again
/// ([`Lifeline::account`]). No number is signalled, and the assertions are
/// the ones this test always made, against the reading taken first.
#[cfg(unix)]
#[test]
fn a_scenario_that_never_ends_is_killed_at_the_bound_with_the_fork_it_left_stopped() {
    let (mut held, given) = lifeline();
    let (pid_sender, pid_receiver) = std::sync::mpsc::channel();
    let (answered, running) = on_a_thread_within(Duration::from_secs(60), move || {
        let started = Instant::now();
        let answer = run_parked_fork_scenario_within(
            "park-a-stopped-fork-and-never-end",
            Duration::from_secs(1),
            given,
            |pid| pid_sender.send(pid).expect("the test waits for the pid"),
        );
        (answer, started.elapsed())
    });
    let scenario_pid = pid_receiver.recv_timeout(Duration::from_secs(60));
    let leftovers = held.account(&scenario_pid.iter().copied().collect::<Vec<_>>());
    running.join().expect("the wrapper's thread ends");
    let scenario_pid = scenario_pid.expect("the wrapper owned the scenario process and said which");
    let ((status, text), took) = answered.expect(
        "the wrapper returned within the test's bound; a wrapper that blocks past its own bounds \
         is the defect this test holds",
    );
    let notes = leftovers.notes();
    assert!(
        status.is_none(),
        "a scenario killed at the bound has no status: {status:?}\n{text}{notes}"
    );
    assert!(
        took < Duration::from_secs(20),
        "and the wrapper returned within its own bounds: {took:?}\n{text}{notes}"
    );
    assert!(
        text.contains("the scenario did not end within 1s")
            && text.contains("the scenario's process group was killed"),
        "the wrapper says what it did: {text}{notes}"
    );
    let descendants = descendants_named_in(&text, 2);
    assert!(
        is_reaped(scenario_pid),
        "the scenario process {scenario_pid} was collected"
    );
    assert!(
        leftovers.when_the_wrapper_returned.is_ok(),
        "both processes the scenario left behind, {descendants:?}, had ended when the wrapper \
         returned: {text}{notes}"
    );
    assert!(
        leftovers.cleaned(),
        "and the lifeline's cut ended whatever was left: {notes}"
    );
}
/// A scenario whose process exits abnormally -- 23, its own cleanup never
/// run -- leaving a child that holds its stderr and runs on: the wrapper
/// returns that status and the stderr written before it, within its bounds,
/// and the group is killed once the scenario has ended, the pipe answering
/// EOF once its holder is dead, so the wrapper never waits on a process that
/// will not let go. As the test above, this test holds the scenario's
/// lifeline and, before any assertion, reads what the scenario left, cuts,
/// and reads again: a wrapper that skipped the group's kill failed this test
/// at its assertions with the child still running, for the test's driver to
/// end (`PR320-R6-REG-002`); now the cut ends it through the group's warden,
/// before the assertion that fails.
#[cfg(unix)]
#[test]
fn a_scenario_that_exits_leaving_a_child_holding_its_stderr_returns_its_status_and_kills_the_child()
{
    let (mut held, given) = lifeline();
    let (pid_sender, pid_receiver) = std::sync::mpsc::channel();
    let (answered, running) = on_a_thread_within(Duration::from_secs(60), move || {
        let started = Instant::now();
        let answer = run_parked_fork_scenario_within(
            "exit-23-leaving-a-child-holding-stderr",
            SCENARIO_BOUND,
            given,
            |pid| {
                pid_sender.send(pid).expect("the test waits for the pid");
            },
        );
        (answer, started.elapsed())
    });
    let scenario_pid = pid_receiver.recv_timeout(Duration::from_secs(60));
    let leftovers = held.account(&scenario_pid.iter().copied().collect::<Vec<_>>());
    running.join().expect("the wrapper's thread ends");
    let scenario_pid = scenario_pid.expect("the wrapper owned the scenario process and said which");
    let ((status, text), took) = answered.expect(
        "the wrapper returned within the test's bound; a wrapper that blocks past its own bounds \
         is the defect this test holds",
    );
    let notes = leftovers.notes();
    assert_eq!(
        status.and_then(|status| status.code()),
        Some(23),
        "the scenario's own exit status is returned: {status:?}\n{text}{notes}"
    );
    assert!(
        took < Duration::from_secs(20),
        "and the wrapper returned within its own bounds: {took:?}\n{text}{notes}"
    );
    assert!(
        text.contains("the scenario's process group was killed")
            && text.contains("the scenario's group was empty")
            && !text.contains("did not answer EOF"),
        "the wrapper says what it did: {text}{notes}"
    );
    let descendants = descendants_named_in(&text, 1);
    assert!(
        is_reaped(scenario_pid),
        "the scenario process {scenario_pid} was collected"
    );
    assert!(
        leftovers.when_the_wrapper_returned.is_ok(),
        "the child holding stderr, {descendants:?}, had ended when the wrapper returned: \
         {text}{notes}"
    );
    assert!(
        leftovers.cleaned(),
        "and the lifeline's cut ended whatever was left: {notes}"
    );
}
/// A caller that unwinds after the scenario process is spawned leaves no
/// child behind: the process is owned from its spawn, and the unwinding
/// drops the owner, which kills the scenario's group and collects the
/// process. The test holds the scenario's lifeline and, before any
/// assertion, reads what the unwinding left, cuts and reads again; an owner
/// that left the process uncollected is then reported with the process
/// ended by the cut and never signalled by number -- the reading that it was
/// left is no longer a reap that frees the number before a signal
/// (`PR320-R6-MAIN-002`).
#[cfg(unix)]
#[test]
fn a_panic_after_the_scenario_process_is_spawned_leaves_no_child_behind() {
    let (mut held, given) = lifeline();
    let pid = std::cell::Cell::new(0);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_parked_fork_scenario_within(
            "park-a-stopped-fork-and-never-end",
            SCENARIO_BOUND,
            given,
            |owned| {
                pid.set(owned);
                panic!("a setup step after the spawn fails");
            },
        )
    }));
    let pid = pid.get();
    let leftovers = held.account(
        &[pid]
            .into_iter()
            .filter(|&pid| pid != 0)
            .collect::<Vec<_>>(),
    );
    let notes = leftovers.notes();
    assert!(unwound.is_err(), "the closure unwound");
    assert_ne!(
        pid, 0,
        "the scenario process was spawned before the unwinding"
    );
    assert!(
        is_reaped(pid),
        "the unwinding dropped the scenario's owner, which kills and collects the scenario \
         process: {pid} is still this process's child{notes}"
    );
    assert!(
        leftovers.when_the_wrapper_returned.is_ok(),
        "nothing the scenario made outlived the unwinding: {notes}"
    );
    assert!(
        leftovers.cleaned(),
        "and the lifeline's cut ended whatever was left: {notes}"
    );
}
/// A scenario whose process exits leaving a member of its group that holds
/// nothing of the scenario's -- its stderr sent to `/dev/null` -- so that the
/// pipe answers EOF the moment the scenario exits while the member runs on:
/// the wrapper returns the scenario's status only once the group has been
/// killed and observed empty, so the member has ended by the time the
/// wrapper returns, without any wait by this test. A pipe's EOF says every
/// copy of it is closed and nothing about the group
/// (`PR320-R3-MAIN-001`, `PR320-R3-REG-003`). The reading that says whether
/// the member had ended is the lifeline's, made before any assertion, and a
/// member the wrapper left running is ended by the cut that follows it,
/// through its group's warden: this test no longer reads the member's state
/// by its number and then signals the number (`PR320-R6-MAIN-002`). Linux,
/// as it was: the group's observation after the cut reads `/proc`.
#[cfg(target_os = "linux")]
#[test]
fn a_scenario_that_exits_leaving_a_silent_member_in_its_group_has_the_group_ended_before_it_returns()
 {
    let (mut held, given) = lifeline();
    let (pid_sender, pid_receiver) = std::sync::mpsc::channel();
    let (answered, running) = on_a_thread_within(Duration::from_secs(60), move || {
        let started = Instant::now();
        let answer = run_parked_fork_scenario_within(
            "exit-23-leaving-a-silent-member-in-the-group",
            SCENARIO_BOUND,
            given,
            |pid| {
                pid_sender.send(pid).expect("the test waits for the pid");
            },
        );
        (answer, started.elapsed())
    });
    let scenario_pid = pid_receiver.recv_timeout(Duration::from_secs(60));
    let leftovers = held.account(&scenario_pid.iter().copied().collect::<Vec<_>>());
    running.join().expect("the wrapper's thread ends");
    let scenario_pid = scenario_pid.expect("the wrapper owned the scenario process and said which");
    let ((status, text), took) = answered.expect(
        "the wrapper returned within the test's bound; a wrapper that blocks past its own bounds \
         is the defect this test holds",
    );
    let notes = leftovers.notes();
    let descendants = descendants_named_in(&text, 1);
    assert_eq!(
        status.and_then(|status| status.code()),
        Some(23),
        "the scenario's own exit status is returned: {status:?}\n{text}{notes}"
    );
    assert!(
        took < Duration::from_secs(20),
        "and the wrapper returned within its own bounds: {took:?}\n{text}{notes}"
    );
    assert!(
        text.contains("the scenario's process group was killed")
            && text.contains("the scenario's group was empty"),
        "the wrapper killed the group and observed it empty: {text}{notes}"
    );
    assert!(
        is_reaped(scenario_pid),
        "the scenario process {scenario_pid} was collected"
    );
    assert!(
        leftovers.when_the_wrapper_returned.is_ok(),
        "the member the scenario left in its group, {descendants:?}, had ended when the wrapper \
         returned, its stderr EOF notwithstanding: {text}{notes}"
    );
    assert!(
        leftovers.cleaned(),
        "and the lifeline's cut ended whatever was left: {notes}"
    );
}
/// A group kill the OS refuses -- a policy answering `EPERM` to `kill`,
/// installed on the wrapper's own thread the moment it owns the scenario --
/// leaves the wrapper bounded: it returns within its own bounds with no
/// status, saying that the group could not be killed and that the process
/// is left alive and uncollected, and never waits on the process it could
/// not kill (`PR320-R3-MAIN-002`, `PR320-R3-REG-004`).
///
/// The body runs in a process of its own
/// (`run-a-wrapper-whose-group-kill-the-os-refuses`,
/// [`run_a_wrapper_whose_group_kill_the_os_refuses`]): the policy binds the
/// wrapper's thread for good, so a wrapper that waited on the process it
/// could not kill, or made its refused kill again, would hold a thread
/// nothing can release, and this test's join of it would never return.
/// Hosted, that failure ends with the host process, and what the wrapper was
/// given to run ends with the lifeline this test cuts; the host itself ends
/// the group and collects the process the wrapper left it, the process being
/// its own uncollected child, where this test used to signal the group by a
/// number whose leader the wrapper under test might already have collected
/// (`PR320-R6-MAIN-002`). Linux, for the policy.
#[cfg(target_os = "linux")]
#[test]
fn a_group_kill_the_os_refuses_leaves_the_wrapper_bounded_and_the_refusal_in_its_text() {
    let text = assert_the_scenario_ran_to_its_end("run-a-wrapper-whose-group-kill-the-os-refuses");
    assert!(
        text.contains(
            "the refused kill left the scenario process uncollected; this scenario ended its \
             group and collected it"
        ),
        "the wrapper left its caller the process it could not kill: {text}"
    );
}
/// Dropping a parked fork whose kill the OS refuses says so, and what is
/// left: in a process of its own (`drop-a-parked-fork-whose-kill-is-refused`),
/// the drop returns within its bounds and prints on stderr that the child
/// was left uncollected, with the refused kill, its errno and the child
/// alive at the last observation, and the stopped child is still there after
/// it -- which the wrapper's kill of the scenario's group then ends
/// (`PR320-R4-MAIN-003`). Linux, for the policy.
#[cfg(target_os = "linux")]
#[test]
fn dropping_a_parked_fork_whose_kill_the_os_refuses_says_so_and_what_is_left() {
    let (status, text) = run_parked_fork_scenario("drop-a-parked-fork-whose-kill-is-refused");
    let pid = descendants_named_in(&text, 1)
        .first()
        .copied()
        .expect("the scenario named its fork");
    assert!(
        status.is_some_and(|status| status.success()),
        "the scenario ran to its end: {status:?}\n{text}"
    );
    assert!(
        text.contains(&format!(
            "[the parked child {pid} was left uncollected by its owner's drop: kill the parked \
             child {pid} at the end of 100ms: Operation not permitted (os error 1); the child \
             is left uncollected, alive at the last observation]"
        )),
        "the drop said what it could not do and what is left: {text}"
    );
    assert!(
        text.lines().any(|line| line.ends_with("left=T")),
        "the stopped child was still there after the drop: {text}"
    );
    assert!(
        text.contains("the scenario's process group was killed")
            && text.contains("the scenario's group was empty"),
        "the wrapper ended the group the scenario left: {text}"
    );
    assert!(
        every_process_had_exited_when_the_wrapper_returned(&text),
        "the stopped child had ended with the group when the wrapper returned: {text}"
    );
}
/// Dropping a scenario owner whose group kill the OS refuses reports the
/// refusal although its leader was collected: in a process of its own
/// (`drop-a-scenario-owner-whose-group-kill-is-refused-after-its-leader-exited`),
/// the owner's leader has exited 23 leaving a silent member in its group,
/// the kill is refused, the leader is collected, and the drop prints on
/// stderr the refusal with its errno, the collection with its status and the
/// group not accounted for; the member is alive after the drop, and it is
/// this test that ends it -- it is in the dropped leader's group, which the
/// wrapper's kill of the scenario's group does not reach
/// (`PR320-R4-MAIN-003`, `PR320-R4-REG-003`). Linux, for the policy.
///
/// This test ends it with the lifeline it holds, before any assertion: the
/// member keeps the lifeline its dropped leader passed on, and the dropped
/// leader's group has a warden of its own, which the cut sets off. The
/// reading that the member was still running when the wrapper returned is
/// the lifeline's -- the member is the one process of the scenario left to
/// hold it, the wardens holding none -- where it was a reading of the
/// member's number followed by a signal to it (`PR320-R6-MAIN-002`).
#[cfg(target_os = "linux")]
#[test]
fn dropping_a_scenario_owner_whose_group_kill_the_os_refuses_reports_it_although_its_leader_was_collected()
 {
    let (status, text) = run_parked_fork_scenario(
        "drop-a-scenario-owner-whose-group-kill-is-refused-after-its-leader-exited",
    );
    let leader: libc::pid_t = text
        .lines()
        .find_map(|line| line.strip_prefix("leader="))
        .and_then(|pid| pid.trim().parse().ok())
        .expect("the scenario named the leader it dropped");
    assert!(
        status.is_some_and(|status| status.success()),
        "the scenario ran to its end: {status:?}\n{text}"
    );
    assert!(
        text.contains(&format!(
            "[the scenario process {leader} was dropped by its owner with its cleanup \
             incomplete: the group could not be killed; the process was collected (exit \
             status: 23); the group is not accounted for:"
        )),
        "the drop said the refusal, the collection and the group's standing: {text}"
    );
    assert!(
        text.contains(
            "the scenario's process group could not be killed: Operation not permitted (os \
             error 1)"
        ),
        "with the refusal's errno: {text}"
    );
    assert!(
        text.lines().any(|line| {
            line.ends_with("left=S") || line.ends_with("left=R") || line.ends_with("left=D")
        }),
        "the member was alive after the drop: {text}"
    );
    assert!(
        text.contains(
            "[the lifeline: a process of the scenario still held it when the wrapper returned"
        ),
        "the member the refused kill could not end was still running when the wrapper \
         returned: {text}"
    );
    assert!(
        the_cut_ended_everything(&text)
            && text.contains(&format!(
                "[the scenario's group {leader} was observed empty after the cut]"
            )),
        "and this test ended it, through the dropped leader's group's own warden: {text}"
    );
}
/// A reader whose every read answers what `answer` says: the seam through
/// which the drain, the report read and the sentinel observation are driven
/// with the answers a pipe or a socket gives -- bytes, EOF, `WouldBlock`,
/// `TimedOut`, `Interrupted` -- in an order a test chooses, without a signal
/// or a policy to arrange them.
#[cfg(unix)]
struct Answering<F: FnMut(&mut [u8]) -> std::io::Result<usize>>(F);
#[cfg(unix)]
impl<F: FnMut(&mut [u8]) -> std::io::Result<usize>> std::io::Read for Answering<F> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        (self.0)(buffer)
    }
}
/// A writer whose every write answers what `answer` says: the seam through
/// which the release write is driven with the answers a socket gives -- the
/// byte taken, nothing taken, an interruption -- and its attempts counted.
#[cfg(unix)]
pub(super) struct Writing<F: FnMut(&[u8]) -> std::io::Result<usize>>(pub(super) F);
#[cfg(unix)]
impl<F: FnMut(&[u8]) -> std::io::Result<usize>> std::io::Write for Writing<F> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        (self.0)(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
/// A drain turn ends on the first interruption and hands the question of
/// another turn back to its caller: a pipe that answers `Interrupted` to
/// every read costs one read per turn, never a retry inside the drain
/// (`PR320-R3-MAIN-003`, `PR320-R3-REG-005`).
#[cfg(unix)]
#[test]
fn a_drain_turn_ends_on_an_interruption_and_leaves_the_deadline_to_its_caller() {
    let mut reads = 0_u32;
    let mut interrupted = Answering(|_: &mut [u8]| {
        reads += 1;
        Err(std::io::Error::from(std::io::ErrorKind::Interrupted))
    });
    let mut text = Vec::new();
    let turn = drain_turn(&mut interrupted, &mut text);
    assert!(
        matches!(turn, DrainTurn::Interrupted),
        "an interrupted read ends the turn as what it was: {turn:?}"
    );
    assert_eq!(reads, 1, "and the drain made no second read of its own");
    assert!(text.is_empty());
}
/// A drain turn has a work budget: a pipe that never pauses ends the turn
/// after `DRAIN_TURN_READS` reads with what they read kept, so the caller's
/// deadline is checked between turns however much the scenario writes.
#[cfg(unix)]
#[test]
fn a_drain_turn_with_output_that_never_pauses_ends_at_its_work_budget() {
    let mut reads = 0_usize;
    let mut endless = Answering(|buffer: &mut [u8]| {
        reads += 1;
        buffer.fill(b'x');
        Ok(buffer.len())
    });
    let mut text = Vec::new();
    let turn = drain_turn(&mut endless, &mut text);
    assert!(
        matches!(turn, DrainTurn::Budget),
        "the turn ended at its budget: {turn:?}"
    );
    assert_eq!(reads, DRAIN_TURN_READS);
    assert_eq!(
        text.len(),
        DRAIN_TURN_READS * 4096,
        "everything read was kept"
    );
    let mut ending = Answering(|buffer: &mut [u8]| {
        buffer.fill(b'y');
        Ok(2)
    });
    let mut text = Vec::new();
    let mut turns = 0;
    let turn = loop {
        turns += 1;
        match drain_turn(&mut ending, &mut text) {
            DrainTurn::Budget if turns < 3 => {}
            other => break other,
        }
    };
    assert!(matches!(turn, DrainTurn::Budget), "{turn:?}");
    assert_eq!(
        text.len(),
        3 * DRAIN_TURN_READS * 2,
        "three turns, each its budget of short reads"
    );
}
/// A drain turn ends on EOF, on nothing more to read, and on a failed read,
/// each returned as what it was with the bytes before it kept.
#[cfg(unix)]
#[test]
fn a_drain_turn_returns_eof_a_pause_and_a_failure_as_what_they_were() {
    let mut answers = vec![
        Err(std::io::Error::other("the pipe's read failed")),
        Err(std::io::Error::from(std::io::ErrorKind::WouldBlock)),
        Ok(0),
        Ok(3),
    ];
    let mut scripted = Answering(move |buffer: &mut [u8]| match answers.pop() {
        Some(Ok(count)) => {
            buffer
                .get_mut(..count)
                .expect("the answer fits the buffer")
                .fill(b'a');
            Ok(count)
        }
        Some(Err(error)) => Err(error),
        None => Err(std::io::Error::from(std::io::ErrorKind::WouldBlock)),
    });
    let mut text = Vec::new();
    assert!(matches!(
        drain_turn(&mut scripted, &mut text),
        DrainTurn::Eof
    ));
    assert_eq!(text, b"aaa", "the bytes before EOF were kept");
    assert!(matches!(
        drain_turn(&mut scripted, &mut text),
        DrainTurn::Drained
    ));
    match drain_turn(&mut scripted, &mut text) {
        DrainTurn::Failed(error) => assert_eq!(error.to_string(), "the pipe's read failed"),
        other => panic!("a failed read ends the turn with its error: {other:?}"),
    }
}
/// The `stat` line of a process `pid` in group 1 and running, which no
/// group these seam tests observe contains.
#[cfg(target_os = "linux")]
fn a_stat_outside_the_group(pid: &std::ffi::OsStr) -> Vec<u8> {
    format!("{} (sleeper) S 0 1 1 0 -1", pid.to_string_lossy()).into_bytes()
}
/// A pass over a process group whose every step succeeds but whose steps
/// together outlast its deadline stops at the deadline and answers that it
/// did not finish: fifty processes, none of them in the group, each `stat`
/// read costing 10 ms of a clock the test drives, and the deadline 100 ms
/// away. The pass reads ten, meets the deadline at the next step and
/// answers `Unfinished` after ten entries -- never `Ended`, and never after
/// all fifty. A pass that read its clock only between passes made all fifty
/// reads and answered the group empty (`PR320-R6-MAIN-001`); one that read it
/// only on completion made all fifty and answered late.
#[cfg(target_os = "linux")]
#[test]
fn a_group_pass_whose_steps_outlast_its_deadline_stops_there_and_is_unfinished() {
    const STEP: Duration = Duration::from_millis(10);
    let origin = Instant::now();
    let deadline = origin + Duration::from_millis(100);
    let clock = std::cell::Cell::new(origin);
    let mut listing = (1..=50).map(|pid| Ok(std::ffi::OsString::from(pid.to_string())));
    let mut reads = 0_usize;
    let seen = group_seen_in(
        4_000_000,
        &mut listing,
        &mut |name| {
            reads += 1;
            clock.set(clock.get() + STEP);
            Ok(Some(a_stat_outside_the_group(name)))
        },
        deadline,
        &mut || clock.get(),
    )
    .expect("every step succeeds");
    assert_eq!(
        seen,
        GroupSeen::Unfinished { listed: 10 },
        "the pass stops at the first step past its deadline and says it did not finish"
    );
    assert_eq!(
        reads, 10,
        "no stat is read once the deadline has come: {reads} of 50 were"
    );
}
/// A pass whose steps all succeed and whose last step returns after its
/// deadline is not accepted as having found the group empty: three
/// processes outside the group, the driven clock short of the deadline until
/// the third `stat` read carries it past, and the listing's end -- the one
/// step left -- read after the deadline. The pass answers `Unfinished`: an
/// empty answer made after the deadline is late whatever it says. The same
/// listing with the clock left short answers `Ended`, so it is the deadline
/// and not the listing that decides. A pass that accepted its completion
/// without reading the clock again answered empty (`PR320-R6-MAIN-001`, the
/// late completion).
#[cfg(target_os = "linux")]
#[test]
fn a_group_pass_that_completes_after_its_deadline_is_unfinished_not_empty() {
    let origin = Instant::now();
    let deadline = origin + Duration::from_millis(100);
    let clock = std::cell::Cell::new(origin);
    let names = ["11", "12", "13"];
    let mut listing = names.iter().map(|name| Ok(std::ffi::OsString::from(*name)));
    let late = group_seen_in(
        4_000_000,
        &mut listing,
        &mut |name| {
            if name == "13" {
                clock.set(deadline + Duration::from_millis(1));
            }
            Ok(Some(a_stat_outside_the_group(name)))
        },
        deadline,
        &mut || clock.get(),
    )
    .expect("every step succeeds");
    assert_eq!(
        late,
        GroupSeen::Unfinished { listed: 3 },
        "a pass whose last step returned after its deadline is not finished"
    );

    let mut listing = names.iter().map(|name| Ok(std::ffi::OsString::from(*name)));
    let in_time = group_seen_in(
        4_000_000,
        &mut listing,
        &mut |name| Ok(Some(a_stat_outside_the_group(name))),
        deadline,
        &mut || origin,
    )
    .expect("every step succeeds");
    assert_eq!(
        in_time,
        GroupSeen::Ended,
        "the same pass inside its deadline finds the group empty"
    );
}
/// The report read keeps one deadline across interruptions: a socket that
/// answers `Interrupted` to every read is asked again until the deadline,
/// which no answer restarts, and the read then fails with `TimedOut`
/// (`PR320-R3-MAIN-004`). `read_exact` would retry inside itself, each
/// retry a fresh socket timeout.
#[cfg(unix)]
#[test]
fn a_report_read_keeps_one_deadline_across_interruptions() {
    use crate::workspace_manager::fixture::read_report_within;

    let mut reads = 0_u32;
    let mut interrupted = Answering(|_: &mut [u8]| {
        reads += 1;
        Err(std::io::Error::from(std::io::ErrorKind::Interrupted))
    });
    let bound = Duration::from_millis(100);
    let started = Instant::now();
    let error = read_report_within(&mut interrupted, started + bound)
        .expect_err("a report that never arrives is a timeout, not a wait");
    let took = started.elapsed();
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut, "{error}");
    assert!(
        took >= bound && took < bound * 20,
        "the deadline was kept, once: {took:?} against {bound:?} after {reads} interrupted reads"
    );
    assert!(reads > 1, "the interrupted read was made again: {reads}");
    assert!(
        error.to_string().contains("0 of 9 bytes read"),
        "the error says how much arrived: {error}"
    );
}
/// The report read keeps what a short read delivered: a socket answering one
/// byte at a time, with timeouts and interruptions between, assembles the
/// nine bytes; one that closes early fails with how much had arrived.
#[cfg(unix)]
#[test]
fn a_report_read_assembles_short_answers_and_reports_an_early_close() {
    use crate::workspace_manager::fixture::{REPORT_LEN, read_report_within};

    let report: Vec<u8> = (1..=REPORT_LEN).map(|byte| byte as u8).collect();
    let mut next = 0_usize;
    let mut interruptions = 0_u32;
    let mut byte_at_a_time = Answering(|buffer: &mut [u8]| {
        if interruptions < 2 * next as u32 + 1 {
            interruptions += 1;
            return Err(std::io::Error::from(if next % 2 == 0 {
                std::io::ErrorKind::Interrupted
            } else {
                std::io::ErrorKind::TimedOut
            }));
        }
        let byte = *report
            .get(next)
            .expect("the script ends at the report's length");
        *buffer.first_mut().expect("a buffer with room") = byte;
        next += 1;
        Ok(1)
    });
    let read = read_report_within(&mut byte_at_a_time, Instant::now() + Duration::from_secs(5))
        .expect("the report assembles from short reads");
    assert_eq!(read.to_vec(), report);
    assert_eq!(next, REPORT_LEN);
    let mut remaining = 3_usize;
    let mut early_close = Answering(|buffer: &mut [u8]| {
        if remaining == 0 {
            return Ok(0);
        }
        remaining -= 1;
        *buffer.first_mut().expect("a buffer with room") = 7;
        Ok(1)
    });
    let error = read_report_within(&mut early_close, Instant::now() + Duration::from_secs(5))
        .expect_err("a reader that closes before the report is an error");
    assert_eq!(error.kind(), std::io::ErrorKind::UnexpectedEof);
    assert!(
        error.to_string().contains("after 3 of 9 report bytes"),
        "{error}"
    );
}
/// The report read looks at its deadline before every turn, a successful
/// short read included: a reader answering one byte per read, under a clock
/// that advances thirty milliseconds a reading against a fifty millisecond
/// deadline, is asked twice and the third turn is the timeout, naming the
/// two bytes; a deadline consulted only on a read that failed would accept
/// all nine bytes at 270 ms (`PR320-R4-MAIN-002`, `PR320-R4-REG-001`).
#[cfg(unix)]
#[test]
fn a_report_read_looks_at_its_deadline_before_every_turn_a_successful_short_read_included() {
    use crate::workspace_manager::fixture::read_report_within_by;

    let origin = Instant::now();
    let mut readings = 0_u32;
    let mut reads = 0_u32;
    let mut one_byte = Answering(|buffer: &mut [u8]| {
        reads += 1;
        *buffer.first_mut().expect("a buffer with room") = 7;
        Ok(1)
    });
    let error = read_report_within_by(&mut one_byte, origin + Duration::from_millis(50), || {
        let now = origin + Duration::from_millis(30) * readings;
        readings += 1;
        now
    })
    .expect_err("a report still arriving when the deadline passes is a timeout");
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut, "{error}");
    assert_eq!(
        reads, 2,
        "two reads were made before the deadline was found passed"
    );
    assert_eq!(
        readings, 3,
        "the clock was read at the top of each of the three turns"
    );
    assert!(
        error
            .to_string()
            .contains("2 of 9 bytes read; the last read delivered bytes"),
        "the error says how much arrived and what the last read answered: {error}"
    );
}
/// A report complete only after its deadline is not accepted: a reader that
/// answers the nine bytes in one read, under a clock that reads past the
/// deadline on the completion turn, is a timeout naming nine of nine bytes,
/// and the same reader under a clock that has not passed it is the report.
/// One deadline, on completion as on progress.
#[cfg(unix)]
#[test]
fn a_report_complete_only_after_its_deadline_is_not_accepted() {
    use crate::workspace_manager::fixture::{REPORT_LEN, read_report_within_by};

    let origin = Instant::now();
    let deadline = origin + Duration::from_millis(50);
    let whole = |buffer: &mut [u8]| {
        assert_eq!(
            buffer.len(),
            REPORT_LEN,
            "the first read is offered the whole report"
        );
        buffer.fill(7);
        Ok(REPORT_LEN)
    };
    let mut readings = 0_u32;
    let error = read_report_within_by(&mut Answering(whole), deadline, || {
        readings += 1;
        // Before the deadline at the first turn, before the read; past it at
        // the second, the completion turn.
        origin + Duration::from_millis(60) * (readings - 1)
    })
    .expect_err("a report complete only after the deadline is not accepted");
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut, "{error}");
    assert_eq!(readings, 2, "the clock was read at both turns");
    assert!(
        error.to_string().contains("9 of 9 bytes read"),
        "the error says the whole report had arrived, late: {error}"
    );
    let report = read_report_within_by(&mut Answering(whole), deadline, || origin)
        .expect("a report complete before the deadline is accepted");
    assert_eq!(report, [7; REPORT_LEN]);
}
/// An interrupted sentinel read is made again within the same bound: it
/// observed nothing, so it is neither counted nor acknowledged, and a socket
/// that answers `Interrupted` to every read ends in the bound's report with
/// zero observations, never a panic and never past the bound
/// (`PR320-R3-MAIN-005`); interruptions between timeouts and the EOF change
/// neither the count nor the acknowledgements.
#[cfg(unix)]
#[test]
fn an_interrupted_sentinel_read_is_made_again_within_the_same_bound() {
    let mut reads = 0_u32;
    let mut interrupted = Answering(|_: &mut [u8]| {
        reads += 1;
        Err(std::io::Error::from(std::io::ErrorKind::Interrupted))
    });
    let bound = Duration::from_millis(100);
    let mut acknowledged = Vec::new();
    let started = Instant::now();
    let held = sentinel_closed_within(&mut interrupted, bound, &mut |read| acknowledged.push(read))
        .expect_err("a sentinel that is never read as closed is reported at the bound");
    let took = started.elapsed();
    assert_eq!(
        held.observations, 0,
        "an interrupted read observed nothing: {held}"
    );
    assert!(
        held.waited >= bound && took < bound * 20,
        "the bound was kept, once, across {reads} interruptions: {took:?}"
    );
    assert!(reads > 1, "the interrupted read was made again: {reads}");
    assert!(
        acknowledged.is_empty(),
        "and nothing was acknowledged: {acknowledged:?}"
    );

    let mut answers = vec![
        Ok(0),
        Err(std::io::Error::from(std::io::ErrorKind::Interrupted)),
        Err(std::io::Error::from(std::io::ErrorKind::TimedOut)),
        Err(std::io::Error::from(std::io::ErrorKind::Interrupted)),
        Err(std::io::Error::from(std::io::ErrorKind::Interrupted)),
        Err(std::io::Error::from(std::io::ErrorKind::WouldBlock)),
    ];
    let mut scripted = Answering(move |_: &mut [u8]| {
        answers
            .pop()
            .expect("the script ends at EOF, which ends the observation")
    });
    let mut acknowledged = Vec::new();
    let (_, observations) =
        sentinel_closed_within(&mut scripted, Duration::from_secs(5), &mut |read| {
            acknowledged.push(read);
        })
        .expect("EOF ends the observation");
    assert_eq!(
        observations, 3,
        "two reads found a copy open and the third read EOF; the interruptions counted for nothing"
    );
    assert_eq!(
        acknowledged,
        vec![1, 2],
        "each read that found a copy open was acknowledged, once"
    );
}
/// An EOF that a sentinel read begun within the bound answers only after it
/// is refused, on a real [`sentinel_pair`] with its own 50 ms read tick: the
/// other end is closed twenty milliseconds after a twenty millisecond bound,
/// and the read waiting on it returns EOF late
/// (`PR320-R8-SENTINEL-READER-ACCEPTS-A-LATE-EOF`). Before, EOF was returned
/// at once and the bound looked at only after a read that found a copy open,
/// so this read as a close within the bound. A closing thread held off past
/// the read's tick leaves the copy open at the tick instead, which is the
/// bound's report all the same. The closing thread is joined before any
/// assertion.
#[cfg(unix)]
#[test]
fn a_sentinel_eof_read_after_the_bound_on_a_real_socket_is_refused() {
    let (sentinel, mut observer) = sentinel_pair();
    let bound = Duration::from_millis(20);
    let started = Instant::now();
    let closing = std::thread::spawn(move || {
        let late = started + bound + Duration::from_millis(20);
        while Instant::now() < late {
            std::thread::sleep(late.saturating_duration_since(Instant::now()));
        }
        drop(sentinel);
    });
    let answer = sentinel_closed_within(&mut observer, bound, &mut |_| {});
    closing.join().expect("the closing thread ends");
    let held = match answer {
        Ok((took, observations)) => panic!(
            "an EOF read only after the bound is not a close within it: read as one after \
             {took:?} and {observations} reads, against {bound:?}"
        ),
        Err(held) => held,
    };
    assert!(
        held.waited >= held.bound,
        "reported at the bound's end, not before it: {held}"
    );
    let report = held.to_string();
    assert!(
        (held.eof_late && report.starts_with("the sentinel answered EOF only after the full 20ms"))
            || (!held.eof_late && report.starts_with("a copy of the sentinel was still open")),
        "the report says which it was, the EOF late or a copy open at the tick: {report}"
    );
}
/// An end closed before the observation answers EOF at the first read, well
/// within the bound, and is accepted: the refusal above is the EOF's
/// lateness, not the reader's.
#[cfg(unix)]
#[test]
fn a_sentinel_eof_read_within_the_bound_on_a_real_socket_is_accepted() {
    let (sentinel, mut observer) = sentinel_pair();
    drop(sentinel);
    let (_, observations) =
        sentinel_closed_within(&mut observer, Duration::from_secs(5), &mut |_| {})
            .expect("an EOF read within the bound is a close within it");
    assert_eq!(observations, 1, "the first read answered EOF");
}
/// A descriptor above the soft limit -- opened, then the limit lowered
/// beneath it, as a test that narrows `RLIMIT_NOFILE` leaves one -- is
/// still closed by the parked fork's sweep, whose ceiling comes from the
/// table itself and not from `sysconf` alone. In a process of its own,
/// because the limit is the process's.
#[cfg(unix)]
#[test]
fn a_parked_fork_closes_a_descriptor_above_a_lowered_soft_limit() {
    let (status, stderr) = run_parked_fork_scenario("a-descriptor-above-a-lowered-soft-limit");
    assert!(
        status.is_some_and(|status| status.success()),
        "the scenario held in its own process: {status:?}\n{stderr}"
    );
}
/// A close the sweep cannot make fails the parked fork's constructor,
/// naming the descriptor and the error, after the child has been
/// collected: the helper never announces a child it could not isolate. In
/// a process of its own, because the policy that refuses the close is the
/// thread's for good and would refuse this process's own close of the
/// sentinel.
#[cfg(target_os = "linux")]
#[test]
fn a_parked_fork_whose_sweep_cannot_close_a_descriptor_fails_before_announcing_the_child() {
    let (status, stderr) = run_parked_fork_scenario("a-close-that-fails");
    assert!(
        status.is_some_and(|status| status.success()),
        "the scenario held in its own process: {status:?}\n{stderr}"
    );
}
