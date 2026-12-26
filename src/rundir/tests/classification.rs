#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

/// A valid `run_started` line, terminated, whose total length is exactly
/// `total` bytes.
///
/// The padding is a field *inside* the object, so the line stays a valid
/// `run_started` at every length — a fixture that padded outside the JSON
/// would refuse on the parse and could never distinguish a length bound
/// from a parse failure. That confound is the `bounded_grid` shape recorded
/// four times in `48f2af7a:reviews/FINDINGS.md`, and `PR5B-CLASSIFIER-TERMINATOR-
/// UNTESTED` is the same file's most recent instance.
fn committed_line_of_exactly(run_id: &str, total: usize) -> Vec<u8> {
    let line = committed_line(run_id, 3);
    let head = &line[..line.len() - 1];
    let overhead = head.len() + ",\"pad\":\"".len() + "\"}".len() + "\n".len();
    assert!(
        total >= overhead,
        "a {total}-byte line cannot hold a run_started at all"
    );
    let padded = format!("{head},\"pad\":\"{}\"}}\n", "x".repeat(total - overhead));
    assert_eq!(padded.len(), total, "the padding arithmetic is off");
    padded.into_bytes()
}
/// `FIRST_LINE_WINDOW` decides how many syscalls the probe makes, and
/// nothing about what a directory *is*.
///
/// `startup_census` defines `Committed` as "`events.jsonl` exists and its
/// first **newline-terminated** line is a valid `run_started`" and states no
/// size exception, so every length classifies the same way. Six lengths
/// straddling the window in both directions, including a line four times
/// the window — which is `PR5-CORRECTNESS-002`'s failure sequence at
/// `FIRST_LINE_WINDOW + 1` and three orders of magnitude past it.
///
/// The lengths are written relative to the constant on purpose: the claim
/// is *independence*, so shrinking the constant must leave this test
/// passing. What would fail is any re-introduction of a length bound —
/// which is the mutation that matters here, and it is witnessed in
/// `48f2af7a:reviews/FINDINGS.md`.
#[test]
fn classification_does_not_depend_on_the_probe_window() {
    let tree = scratch("window");
    let root = tree.path();
    let window = usize::try_from(FIRST_LINE_WINDOW).expect("the window fits a usize");
    let mut lengths = std::collections::BTreeSet::new();
    for (label, total) in [
        ("tiny", 512),
        ("just under a chunk", SCAN_CHUNK - 1),
        ("exactly a chunk", SCAN_CHUNK),
        ("just under the window", window - 1),
        ("exactly the window", window),
        ("one past the window", window + 1),
        ("four windows", window * 4),
    ] {
        lengths.insert(total);
        let public = root.join(label.replace(' ', "-"));
        write(
            &public.join(EVENT_LOG),
            &committed_line_of_exactly("01WINDOW", total),
        );
        assert_eq!(
            classify_run_dir(&public),
            RunDirClass::Committed,
            "a {total}-byte valid run_started line ({label}) is committed at every length"
        );
    }
    assert_eq!(lengths.len(), 7, "seven distinct lengths: {lengths:?}");
    assert!(
        lengths.iter().filter(|len| **len > window).count() >= 2,
        "at least two lengths past the window, or the claim is untested: {lengths:?}"
    );
}
/// The terminator is still the whole of the difference, at every length.
///
/// `PR5B-CLASSIFIER-TERMINATOR-UNTESTED` added the un-terminated shape at
/// one small length; the fall-back path this slice added is a *second*
/// implementation of "is there a newline", so it gets the same question.
/// The two files differ in exactly one byte's presence.
#[test]
fn a_complete_first_line_with_no_terminator_is_a_husk_at_every_length() {
    let tree = scratch("unterminated");
    let root = tree.path();
    let window = usize::try_from(FIRST_LINE_WINDOW).expect("the window fits a usize");
    for (label, total) in [
        ("inside the window", 4096),
        ("past the window", window + 4096),
    ] {
        let terminated = committed_line_of_exactly("01TERM", total);
        let unterminated = &terminated[..terminated.len() - 1];
        assert_eq!(
            terminated.last(),
            Some(&b'\n'),
            "{label}: the fixture must be terminated"
        );
        assert!(
            !unterminated.contains(&b'\n'),
            "{label}: dropping the terminator must leave no newline at all"
        );

        let committed = root.join(format!("{}-terminated", label.replace(' ', "-")));
        write(&committed.join(EVENT_LOG), &terminated);
        assert_eq!(
            classify_run_dir(&committed),
            RunDirClass::Committed,
            "{label}: the terminated fixture"
        );

        let husk = root.join(format!("{}-torn", label.replace(' ', "-")));
        write(&husk.join(EVENT_LOG), unterminated);
        assert_eq!(
            classify_run_dir(&husk),
            RunDirClass::Husk,
            "{label}: the same bytes without the terminator"
        );
    }
}
/// The line the probe hands to the parser is the line, exactly.
///
/// An off-by-one in the fall-back's newline offset is the defect the new
/// code could carry: one byte short truncates the closing brace and one
/// byte long splices the newline into the JSON, and *both* refuse on the
/// parse — so `Husk` would look like a correct answer for the wrong reason.
/// This asserts the bytes rather than the verdict, on both paths.
#[test]
fn the_probe_returns_the_lines_exact_bytes_on_both_paths() {
    let tree = scratch("exact");
    let root = tree.path();
    let window = usize::try_from(FIRST_LINE_WINDOW).expect("the window fits a usize");
    for (label, total) in [("window path", 4096), ("scan path", window + 7)] {
        let line = committed_line_of_exactly("01EXACT", total);
        let mut bytes = line.clone();
        // A second event after it, so "read to end of file" and "read to
        // the first newline" are different answers.
        bytes.extend_from_slice(b"{\"ts\":\"2026-08-20T00:00:01Z\",\"event\":\"noise\"}\n");
        let path = root.join(label.replace(' ', "-")).join(EVENT_LOG);
        write(&path, &bytes);

        let mut file = File::open(&path).expect("open");
        let Observed::Found(read) = first_line(&mut file) else {
            panic!("{label}: a newline-terminated first line");
        };
        assert_eq!(
            read,
            line[..line.len() - 1].to_vec(),
            "{label}: the probe returned {} bytes for a {}-byte line",
            read.len(),
            line.len() - 1
        );
    }
}
/// A `Read + Seek` that serves one buffer until its first absolute seek and a
/// different one afterwards -- the source that changed between the probe's two
/// reads, which no single-threaded test can build out of a real file.
struct Rewritten {
    before: Vec<u8>,
    after: Vec<u8>,
    at: usize,
    rewound: bool,
}
impl Read for Rewritten {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let at = self.at;
        let bytes: &[u8] = if self.rewound {
            &self.after
        } else {
            &self.before
        };
        let take = buf.len().min(bytes.len().saturating_sub(at));
        buf[..take].copy_from_slice(&bytes[at..at + take]);
        self.at = at + take;
        Ok(take)
    }
}
impl Seek for Rewritten {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let SeekFrom::Start(at) = to else {
            return Err(io::Error::other(
                "only the probe's absolute rewind is scripted",
            ));
        };
        self.rewound = true;
        self.at = usize::try_from(at).map_err(io::Error::other)?;
        Ok(at)
    }
}
/// Every property of the returned line is re-established on the **re-read**,
/// and none of them carried over from the scan.
///
/// `first_line_within` reads twice: a constant-memory scan that finds the
/// newline's offset, then a re-read of that many bytes from the start. What the
/// scan proved is about bytes that may be gone by the time the second read
/// happens, so a source that changed in between can hand the re-read something
/// that is not a first line at all. Before this the only guard was the *length*,
/// which catches a source that shrank and nothing else: a rewrite that kept the
/// length returned bytes with a newline inside them, or bytes with none at the
/// end, as "the first newline-terminated line".
///
/// One case per guard, so no guard is witnessed by another's, plus the
/// unchanged-source control -- without it three refusals would also be what a
/// probe that refused everything answers.
#[test]
fn a_source_rewritten_between_the_scan_and_the_reread_has_no_first_line() {
    let window = usize::try_from(FIRST_LINE_WINDOW).expect("the window fits a usize");
    // Past the window, so the seek happens at all.
    let length = window + 100;
    let mut before = vec![b'x'; length];
    before.push(b'\n');
    let bound = before.len() as u64;

    // The newline moved earlier: the length and the terminator both still agree,
    // so only "no newline inside the line" refuses this.
    let mut earlier = vec![b'y'; length];
    earlier[10] = b'\n';
    earlier.push(b'\n');
    // The newline moved later: the length still agrees, so only the terminator
    // refuses this.
    let mut later = vec![b'y'; length + 100];
    later.push(b'\n');
    // Shorter, and still newline-terminated, so only the length refuses this.
    let mut shorter = vec![b'y'; length - 50];
    shorter.push(b'\n');

    for (label, after) in [
        ("a newline moved earlier", earlier),
        ("a newline moved later", later),
        ("a source that shrank", shorter),
    ] {
        let mut source = Rewritten {
            before: before.clone(),
            after,
            at: 0,
            rewound: false,
        };
        assert_eq!(
            first_line_within(&mut source, bound),
            Observed::Absent,
            "{label}: a first line the re-read cannot vouch for is a husk — and an \
             *absence*, which is a completed observation, not the unfinished one"
        );
        assert!(
            source.rewound,
            "{label}: the scan-and-re-read path was never reached, so nothing here is measured"
        );
    }

    let mut steady = Rewritten {
        before: before.clone(),
        after: before.clone(),
        at: 0,
        rewound: false,
    };
    assert_eq!(
        first_line_within(&mut steady, bound),
        Observed::Found(before[..length].to_vec()),
        "a source that did not change still has its first line"
    );
}
/// A source that never ends: every read hands back non-newline bytes and
/// it is never at end of file. `/dev/zero`, on a host that has one and on a
/// host that does not.
///
/// It refuses rather than looping once it is asked for more than the budget
/// the probe was given, so an unbounded probe **fails this test in
/// milliseconds** instead of hanging the suite or eating the machine's
/// memory. That is deliberate: the defect this guards (`PR5-RD-001`) is
/// non-termination, and a guard against non-termination that itself does
/// not terminate is no guard.
#[derive(Default)]
struct Endless {
    handed: u64,
    ceiling: u64,
}
impl Read for Endless {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.handed + buf.len() as u64 > self.ceiling {
            return Err(io::Error::other(format!(
                "the probe read past its budget: {} bytes handed out, ceiling {}",
                self.handed, self.ceiling
            )));
        }
        buf.fill(b'x');
        self.handed += buf.len() as u64;
        Ok(buf.len())
    }
}
impl Seek for Endless {
    fn seek(&mut self, _to: SeekFrom) -> io::Result<u64> {
        Ok(0)
    }
}
/// The probe **terminates** on a source with no end, and spends exactly the
/// budget it was given — not one byte more (`PR5-RD-001`).
///
/// The byte count is the assertion, not the verdict. `Husk` is what a probe
/// that read the first byte and gave up answers too, so a test that checked
/// only the class would pass for a probe that had stopped being able to see
/// a committed run at all. And the previous test of this shape asserted
/// `Husk` over one finite regular file, which every implementation of this
/// function — including the one that never returned — satisfies.
#[test]
fn the_first_line_probe_spends_its_budget_and_stops() {
    let budget = FIRST_LINE_WINDOW * 4 + 1234;
    let mut endless = Endless {
        handed: 0,
        // Generous, so what fails is the count below rather than the read:
        // an over-reading probe is caught by an assertion that names the
        // number, not by a mysterious io error.
        ceiling: budget + FIRST_LINE_WINDOW,
    };
    assert_eq!(
        first_line_within(&mut endless, budget),
        Observed::Absent,
        "a source with no newline in it has no first line, and spending the budget is a \
         completed observation rather than an unfinished one"
    );
    assert_eq!(
        endless.handed, budget,
        "the probe is bounded by the length the file declares, and by nothing else"
    );

    // A device, a fifo or a socket declares no length, so the budget is
    // zero and the probe reads nothing at all. This is the shape a symlink
    // to /dev/zero presents to `first_line`.
    let mut device = Endless {
        handed: 0,
        ceiling: 1,
    };
    assert_eq!(first_line_within(&mut device, 0), Observed::Absent);
    assert_eq!(device.handed, 0, "a source with no length is not read");
}

// =======================================================================
// SWEEP-CLASSIFY-001: a source that answers `Interrupted`
// =======================================================================

/// When an otherwise ordinary source starts answering `Interrupted`, which is
/// the same thing as which of the probe's three reads it stops.
///
/// [`first_line_within`] reads three times and the finding's warning is about
/// exactly that: `SWEEP-CLASSIFY-001` had "two independent unbounded doors" and
/// "a successor who closes only (i) will believe the probe terminates". One
/// variant per read, one test per variant, and each test asserts *which* read
/// it stopped in rather than trusting the construction.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum InterruptAfter {
    /// Nothing: the first window read never completes. Door (i) — on master
    /// this is `Take` + `read_to_end`, and the retry is `std::io`'s.
    Nothing,
    /// This many bytes: the window read completes and the scan does not. Door
    /// (ii) — on master the retry is `newline_offset_from`'s own `continue`.
    Delivered(u64),
    /// The seek back to the start: the window read and the scan both complete
    /// and the re-read does not. The third read, which the finding does not
    /// number because on master it is door (i)'s `read_to_end` again.
    TheSeek,
}
/// A source that serves `bytes` until [`InterruptAfter`] says to stop, and
/// answers `Interrupted` for ever afterwards.
///
/// **Past `ceiling` it answers a *different* error instead**, which is what
/// lets an unbounded probe fail these tests in milliseconds rather than hang
/// the suite — the trade [`Endless`] makes, for the reason its comment gives: a
/// guard against non-termination that does not itself terminate is no guard.
///
/// The ceiling is [`INTERRUPT_CEILING`], a literal, and is deliberately **not**
/// derived from the allowance it measures. A threshold computed from the
/// constant under test grows with every mutation of that constant and so
/// catches none of them.
struct Interrupting {
    bytes: Vec<u8>,
    at: usize,
    when: InterruptAfter,
    ceiling: u64,
    /// Observed, not configured: which stage the probe actually reached.
    delivered: u64,
    rewound: bool,
    interruptions: u64,
}
impl Interrupting {
    fn new(bytes: Vec<u8>, when: InterruptAfter, ceiling: u64) -> Self {
        Self {
            bytes,
            at: 0,
            when,
            ceiling,
            delivered: 0,
            rewound: false,
            interruptions: 0,
        }
    }

    fn interrupting(&self) -> bool {
        match self.when {
            InterruptAfter::Nothing => true,
            InterruptAfter::Delivered(bytes) => self.delivered >= bytes,
            InterruptAfter::TheSeek => self.rewound,
        }
    }
}
impl Read for Interrupting {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.interrupting() {
            self.interruptions += 1;
            if self.interruptions > self.ceiling {
                return Err(io::Error::other(format!(
                    "the probe made {} interrupted reads and had not stopped, so it is \
                     unbounded on a source that answers Interrupted (SWEEP-CLASSIFY-001)",
                    self.interruptions
                )));
            }
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
        let Some(rest) = self.bytes.get(self.at..) else {
            return Ok(0);
        };
        let take = rest.len().min(buf.len());
        let (Some(from), Some(into)) = (rest.get(..take), buf.get_mut(..take)) else {
            return Ok(0);
        };
        into.copy_from_slice(from);
        self.at += take;
        self.delivered += take as u64;
        Ok(take)
    }
}
impl Seek for Interrupting {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.rewound = true;
        if let SeekFrom::Start(at) = to {
            self.at = usize::try_from(at).unwrap_or(usize::MAX);
        }
        Ok(self.at as u64)
    }
}
/// Every interrupted-source test's bound, as literals.
///
/// `CEILING` is what the fixture refuses past, and `DEADLINE` is what the
/// caller refuses past; both are here rather than at the call sites so that
/// "the same bound, for all three reads" is a fact about one pair of numbers.
/// Neither is computed from `INTERRUPTED_ALLOWANCE`, which is private to
/// `classify` for that reason.
const INTERRUPT_CEILING: u64 = 4_000_000;
const INTERRUPT_DEADLINE: Duration = Duration::from_secs(20);
/// Drive `source` through the probe and return what it answered, refusing to
/// take longer than [`INTERRUPT_DEADLINE`].
///
/// The elapsed check is an assertion rather than a watchdog: nothing here can
/// stop a probe that does not return, and that is what `INTERRUPT_CEILING`
/// inside the fixture is for. This is the second signal, and it is the one the
/// finding asks for in seconds.
fn probe_under_interruption(source: &mut Interrupting, bound: u64) -> Observed<Vec<u8>> {
    let started = crate::util::test_ambient::instant_now();
    let answer = first_line_within(source, bound);
    let elapsed = started.elapsed();
    assert!(
        elapsed < INTERRUPT_DEADLINE,
        "the probe took {elapsed:?} against an interrupting source; the census holds the \
         physical worktree lock across it (SWEEP-CLASSIFY-001)"
    );
    answer
}
/// Door (i): the **window read**, which on master is `Take` + `read_to_end`.
///
/// `std::io` retries `Interrupted` inside `read_to_end` without limit and an
/// interrupted read spends none of a `Take`'s byte budget, so master's probe
/// never returns here. Measured on master's own copy of these two functions,
/// lifted verbatim into a standalone binary: no return within 25 seconds at
/// rustc 1.85.0 and at 1.97.1.
///
/// **The answer is the assertion, not merely the return.** A probe that
/// terminated by calling an interrupted source a husk would pass a test that
/// only checked it came back — and that is precisely the repair PR #137 wrote
/// and withdrew, because `Husk` is the reclaiming classification. So this
/// asserts `Incomplete` and asserts it is not `Absent`.
#[test]
fn the_window_read_stops_on_an_interrupting_source_and_does_not_call_it_absent() {
    let mut source = Interrupting::new(Vec::new(), InterruptAfter::Nothing, INTERRUPT_CEILING);
    let answer = probe_under_interruption(&mut source, FIRST_LINE_WINDOW * 4);

    assert_eq!(
        source.delivered, 0,
        "this door is the window read: the source handed out no bytes at all"
    );
    assert!(
        !source.rewound,
        "the scan and the re-read were never reached"
    );
    assert!(
        source.interruptions > 0,
        "the fixture never interrupted, so nothing here is measured"
    );
    assert!(
        source.interruptions <= INTERRUPT_CEILING,
        "{} interrupted reads and the probe had not stopped: it is unbounded on a source \
         that answers Interrupted, which is SWEEP-CLASSIFY-001",
        source.interruptions
    );
    assert_eq!(
        answer,
        Observed::Incomplete,
        "an observation that could not be completed is not an absence"
    );
    assert_ne!(
        answer,
        Observed::Absent,
        "SWEEP-CLASSIFY-001: `Absent` is `Husk`, which is the reclaiming answer"
    );
}
/// Door (ii): the **scan**, which is this crate's own `Interrupted` arm.
///
/// The finding's warning is this test's reason for existing: "a successor who
/// closes only (i) will believe the probe terminates". The source satisfies the
/// whole first window with newline-free bytes, so `read_to_end` returns and the
/// probe is inside `newline_offset_from` when the interruptions start — which
/// the `delivered` assertion below states rather than assumes.
#[test]
fn the_scan_stops_on_an_interrupting_source_and_does_not_call_it_absent() {
    let window = FIRST_LINE_WINDOW;
    let bytes = vec![b'x'; usize::try_from(window).expect("the window fits a usize")];
    let mut source = Interrupting::new(bytes, InterruptAfter::Delivered(window), INTERRUPT_CEILING);
    let answer = probe_under_interruption(&mut source, window * 4);

    assert_eq!(
        source.delivered, window,
        "this door is the scan: the window read must have completed first, or this test \
         is measuring door (i) again"
    );
    assert!(
        !source.rewound,
        "the probe stopped in the scan, before the re-read's seek"
    );
    assert!(
        source.interruptions > 0,
        "the fixture never interrupted, so nothing here is measured"
    );
    assert!(
        source.interruptions <= INTERRUPT_CEILING,
        "{} interrupted reads and the probe had not stopped: it is unbounded on a source \
         that answers Interrupted, which is SWEEP-CLASSIFY-001",
        source.interruptions
    );
    assert_eq!(answer, Observed::Incomplete);
    assert_ne!(
        answer,
        Observed::Absent,
        "SWEEP-CLASSIFY-001: `Absent` is `Husk`, which is the reclaiming answer"
    );
}
/// The **re-read**, the third read, reached only after the seek.
///
/// The finding numbers two doors because on master this read is door (i)'s
/// `read_to_end` again. It is a third *site* all the same, and a repair that
/// bounded the first two would leave it: the fixture serves a newline-free
/// window, then a newline the scan finds, and only starts interrupting once the
/// probe has sought back to the start — which `rewound` states.
#[test]
fn the_reread_stops_on_an_interrupting_source_and_does_not_call_it_absent() {
    let window = usize::try_from(FIRST_LINE_WINDOW).expect("the window fits a usize");
    // Newline-free for the whole window, so the scan is reached; terminated
    // just past it, so the scan finds an offset and the re-read is reached.
    let mut bytes = vec![b'x'; window + 32];
    bytes.push(b'\n');
    let bound = bytes.len() as u64;
    let mut source = Interrupting::new(bytes, InterruptAfter::TheSeek, INTERRUPT_CEILING);
    let answer = probe_under_interruption(&mut source, bound);

    assert!(
        source.rewound,
        "the re-read was never reached, so this test is measuring one of the other two"
    );
    assert!(
        source.delivered > FIRST_LINE_WINDOW,
        "the window read and the scan both completed first: {} bytes",
        source.delivered
    );
    assert!(
        source.interruptions > 0,
        "the fixture never interrupted, so nothing here is measured"
    );
    assert!(
        source.interruptions <= INTERRUPT_CEILING,
        "{} interrupted reads and the probe had not stopped: it is unbounded on a source \
         that answers Interrupted, which is SWEEP-CLASSIFY-001",
        source.interruptions
    );
    assert_eq!(answer, Observed::Incomplete);
    assert_ne!(
        answer,
        Observed::Absent,
        "SWEEP-CLASSIFY-001: `Absent` is `Husk`, which is the reclaiming answer"
    );
}
/// A source that interrupts and then **recovers** still has its first line.
///
/// The control the three tests above cannot be: each of them shows the probe
/// stops, and a probe that answered `Incomplete` the moment it saw one
/// `Interrupted` would satisfy all three while classifying every interrupted
/// read as unreadable. A burst well inside the allowance must be absorbed and
/// the line returned, which is also the property a retry exists for at all.
#[test]
fn a_burst_of_interruptions_inside_the_allowance_is_absorbed() {
    let line = committed_line_of_exactly("01BURST", 4096);
    let bound = line.len() as u64;
    let mut source = Bursty {
        bytes: line.clone(),
        at: 0,
        left: 512,
        interruptions: 0,
    };
    assert_eq!(
        first_line_within(&mut source, bound),
        Observed::Found(line[..line.len() - 1].to_vec()),
        "a source that interrupts and then delivers has its first line"
    );
    assert_eq!(
        source.interruptions, 512,
        "the fixture must actually have interrupted, or this measures nothing"
    );
}
/// Answers `Interrupted` `left` times and then behaves like an ordinary file.
struct Bursty {
    bytes: Vec<u8>,
    at: usize,
    left: u64,
    interruptions: u64,
}
impl Read for Bursty {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.left > 0 {
            self.left -= 1;
            self.interruptions += 1;
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
        let Some(rest) = self.bytes.get(self.at..) else {
            return Ok(0);
        };
        let take = rest.len().min(buf.len());
        let (Some(from), Some(into)) = (rest.get(..take), buf.get_mut(..take)) else {
            return Ok(0);
        };
        into.copy_from_slice(from);
        self.at += take;
        Ok(take)
    }
}
impl Seek for Bursty {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        if let SeekFrom::Start(at) = to {
            self.at = usize::try_from(at).unwrap_or(usize::MAX);
        }
        Ok(self.at as u64)
    }
}
/// The probe retries `Interrupted` in **one** place, and reaches no retry it
/// does not own.
///
/// Three drivers above measure the three reads. This measures the shape that
/// makes three drivers enough: `SWEEP-CLASSIFY-001`'s two doors were two
/// independent retry sites — one in this crate's code and one inside
/// `std::io`'s `read_to_end` — and the finding's warning is that closing either
/// alone looks finished. So the count is the assertion, not the reads.
///
/// Comments and string literals are blanked first, because the prose in that
/// file says "Interrupted" many times; the test region is cut off first,
/// because this is a statement about the probe and not about its tests. Both
/// derivations are `crate::effects`'s own, which is what the classification
/// census uses.
///
/// **What this does not prove**: that the one site is bounded — the three tests
/// above are that — or that a read added later goes through it. It does catch
/// the two shapes that would reintroduce the defect, which are a second
/// `ErrorKind::Interrupted` arm and any return of `read_to_end`.
#[test]
fn the_probe_has_exactly_one_interrupted_retry_site() {
    let source = include_str!("../classify.rs");
    let code =
        crate::effects::blank_comments_and_strings(&crate::effects::production_region(source));

    // The positive control: a zero below is only evidence if this search can
    // see the file's code at all. `read_step` is the retry site's own name and
    // appears at its declaration and at both of its callers.
    assert!(
        code.matches("read_step").count() >= 3,
        "the blanked production region does not contain the probe's own code, so the \
         counts below measure nothing: {} bytes",
        code.len()
    );
    assert_eq!(
        code.matches("ErrorKind::Interrupted").count(),
        1,
        "SWEEP-CLASSIFY-001: every read in this module retries Interrupted through one \
         bounded site, and a second arm is the second door the finding warns about"
    );
    assert_eq!(
        code.matches("read_to_end").count(),
        0,
        "SWEEP-CLASSIFY-001 door (i): `read_to_end` retries Interrupted inside `std::io` \
         without limit, and an interrupted read spends none of a `Take`'s byte budget"
    );
}
/// The probe grows the line it is going to return through **one** fallible
/// reservation, and reaches no infallible growth beside it.
///
/// The sibling of `the_probe_has_exactly_one_interrupted_retry_site`, and for
/// a defect of the same shape one adverse condition over.
/// `by_ref().take(want).read_to_end(&mut into)` grew through `Vec::try_reserve`
/// inside `std::io` and reported a refusal as an `io::Error`; the hand-written
/// loop that replaced it grew through `Vec::extend_from_slice`, which aborts
/// the process. So the census that closed the door replaced an answer with a
/// death: on a 64 MiB first line under a 48 MiB address-space limit, `231c1aad`
/// answered `Husk` at exit 0 and that round answered nothing at exit 134.
///
/// `a_reservation_the_probe_cannot_make_answers_incomplete_rather_than_aborting`
/// drives the reservation itself and shows it answers. What it cannot show is
/// that the loop goes through it, because the only reservation the probe makes
/// on any host this crate builds for is at most one `SCAN_CHUNK` and succeeds.
/// This is that half: one `try_reserve` and one `extend_from_slice` in the
/// whole production region, which `reserve` and `append` are. A second
/// `extend_from_slice` is a growth that can abort, and a missing `try_reserve`
/// is the same defect with the helper deleted.
///
/// Comments and string literals are blanked and the test region is cut off
/// first, both through `crate::effects`' own derivations — the same two the
/// retry-site census uses.
#[test]
fn the_probe_grows_the_line_it_returns_through_a_fallible_reservation() {
    let source = include_str!("../classify.rs");
    let code =
        crate::effects::blank_comments_and_strings(&crate::effects::production_region(source));

    // The positive control, for the reason the retry-site census has one: a
    // count of one is only evidence if this search can see the code at all.
    assert!(
        code.matches("read_up_to").count() >= 3,
        "the blanked production region does not contain the probe's own code, so the counts \
         below measure nothing: {} bytes",
        code.len()
    );
    assert_eq!(
        code.matches("try_reserve").count(),
        1,
        "SWEEP-CLASSIFY-001, one condition over: the probe's answer buffer grows through one \
         fallible reservation, and without it an allocation the host refuses aborts the \
         command mid-census instead of classifying"
    );
    assert_eq!(
        code.matches("extend_from_slice").count(),
        1,
        "the one append is `append`'s, past a reservation that was granted; a second is a \
         growth that aborts rather than answers"
    );
}
/// Every production site that *dispatches* on a `RunDirClass` is an
/// exhaustive `match`, so a fourth classification is a compile error rather
/// than a silent default.
///
/// **This is the claim this pull request's body makes about why the signature
/// change is the safe shape, and round 1 made it while it was false.** The
/// census's own dispatch was `if class == RunDirClass::Indeterminate`, an
/// equality guard: adding a variant to one compiles, takes the other branch and
/// says nothing. Two independent review lenses reached that conclusion by
/// different routes, and the repair was to make the claim true rather than to
/// strike it — `scan_classified` and `discovery`'s three reader predicates are
/// exhaustive `match`es now, and this keeps them that way.
///
/// The four spellings refused are the four that compile past a new variant:
/// `==`, `!=`, `matches!` and `if let`. A `_ =>` arm would too, and is not
/// refused here — `RunDirClass` has no field to fall through on, so a
/// catch-all in one of these files would be visible in review as the thing it
/// is; what a census is for is the shape that reads as ordinary code.
///
/// Line-oriented on the blanked production region, which preserves newlines:
/// each of these forms is one line of `rustfmt` output at these widths.
#[test]
fn no_production_dispatch_on_a_classification_is_an_equality_guard() {
    let sources = [
        ("src/rundir/discovery.rs", include_str!("../discovery.rs")),
        ("src/rundir/classify.rs", include_str!("../classify.rs")),
        (
            "src/engine/topology/startup.rs",
            include_str!("../../engine/topology/startup.rs"),
        ),
    ];
    let mut dispatches = 0usize;
    let mut mentions = 0usize;
    for (path, source) in sources {
        let code =
            crate::effects::blank_comments_and_strings(&crate::effects::production_region(source));
        // The positive control: a file whose code this search cannot see
        // reports no guard for the same reason it reports no `match` arm.
        let named = code.matches("RunDirClass").count();
        assert!(
            named >= 3,
            "{path}: the blanked production region names RunDirClass {named} times, so the \
             search below measures nothing"
        );
        mentions += named;
        for (number, line) in code.lines().enumerate() {
            if !line.contains("RunDirClass") {
                continue;
            }
            for guard in ["==", "!=", "matches!", "if let"] {
                assert!(
                    !line.contains(guard),
                    "{path}:{}: `{guard}` on a classification compiles unchanged when a \
                     fourth one is added, and silently takes the other branch. The body of \
                     this pull request claims a missed arm is a compile error; only an \
                     exhaustive `match` makes that true.\n    {}",
                    number + 1,
                    line.trim()
                );
            }
            if line.trim_start().starts_with("RunDirClass::") && line.contains("=>") {
                dispatches += 1;
            }
        }
    }
    assert!(
        dispatches >= 12,
        "only {dispatches} exhaustive match arms over a classification were found across the \
         three files; the three reader predicates and `scan_classified` are four sites of \
         three arms each, so the search has stopped seeing them"
    );
    assert!(mentions > 20, "{mentions} mentions is not this tree");
}
/// `RetainReason::PROOF_KINDS` is `KINDS` without the classifier's one, and
/// nothing else.
///
/// Two censuses measure `RetainReason` and this is what stops them drifting:
/// the proof grid asserts it exercises every `PROOF_KINDS` entry, and
/// `every_retain_reason_kind_deletes_nothing` asserts the census's retain arm
/// covers every `KINDS` entry. Without this, a variant added to `KINDS` alone
/// would be exercised by the second and invisible to the first, and a variant
/// added to `PROOF_KINDS` alone would name a refusal that is not a reason.
#[test]
fn the_proof_kinds_are_the_retain_kinds_the_classifier_does_not_add() {
    let classifier_only = ["classification-incomplete"];
    let expected: Vec<&str> = RetainReason::PROOF_KINDS
        .iter()
        .copied()
        .chain(classifier_only)
        .collect();
    assert_eq!(
        RetainReason::KINDS.to_vec(),
        expected,
        "KINDS is PROOF_KINDS followed by the kinds the classifier produces"
    );
    assert_eq!(
        RetainReason::ClassificationIncomplete.kind(),
        classifier_only[0],
        "the classifier's reason is the one named above"
    );
    assert!(
        !RetainReason::PROOF_KINDS.contains(&RetainReason::ClassificationIncomplete.kind()),
        "the ownership proof never answers the classifier's reason"
    );
}
/// The budget really is *the file's own length*, and a line that runs past
/// the window is still found through it.
///
/// The pair matters: the first half is what makes the probe terminate, the
/// second is what stops that bound from becoming a classification cap — the
/// exact trade `FIRST_LINE_CAP` got wrong and a bound-shaped repair could
/// reintroduce.
#[test]
fn the_budget_is_the_files_length_and_a_line_past_the_window_is_still_read() {
    let tree = scratch("budget");
    let root = tree.path();
    let window = usize::try_from(FIRST_LINE_WINDOW).expect("the window fits a usize");
    let line = committed_line_of_exactly("01BUDGET", window + 4096);
    let path = root.join("long").join(EVENT_LOG);
    write(&path, &line);

    let mut file = File::open(&path).expect("open");
    assert_eq!(
        file.metadata().expect("stat").len(),
        line.len() as u64,
        "the bound the probe takes is this number"
    );
    assert_eq!(
        first_line(&mut file),
        Observed::Found(line[..line.len() - 1].to_vec()),
        "a line past the window is still a line"
    );
    assert_eq!(
        classify_run_dir(root.join("long").as_path()),
        RunDirClass::Committed,
        "a committed run over the window is never excluded by a read bound"
    );
}
/// A file with no newline anywhere is a husk, and is answered without
/// materialising it.
///
/// This is what the window was introduced for and the property the repair
/// had to keep: `newline_offset_from` scans a fixed `SCAN_CHUNK` buffer, so
/// the cost of "there is no newline" is independent of the file's size.
/// Sixteen windows of it, which the pre-repair probe would have read one
/// megabyte of and this one reads all of in 64 KiB at a time.
///
/// It does **not** establish termination and no longer claims to
/// (`PR5-RD-001`): one finite regular file reaches end of file under every
/// implementation of this function, including the one that never returned
/// for a source that has no end. `the_first_line_probe_spends_its_budget_
/// and_stops` and `a_run_directory_whose_log_never_ends_is_still_classified`
/// carry that.
///
/// `Husk` is the safe direction here, but **not for the reason this comment
/// used to give**. It said a husk is never deleted on shape alone because
/// deletion requires the ownership proof and the proof requires
/// `committed.json` to be absent. That is true of
/// `PrivateHalfOwnership::Proven` and false of `NothingBound`, which reclaims
/// the public half with no commit-record check at all. What retains this
/// directory is that `unbound_shape` reclaims only a bare directory or one
/// holding the staging file alone, and this one holds an `events.jsonl`.
/// `first_committed_line` carries the whole argument, including why a
/// directory whose listing fails is retained rather than read as bare
/// (`SWEEP-CLASSIFY-009`'s repair).
#[test]
fn a_log_with_no_newline_at_all_is_a_husk_however_long_it_is() {
    let tree = scratch("no-newline");
    let root = tree.path();
    let window = usize::try_from(FIRST_LINE_WINDOW).expect("the window fits a usize");
    // Valid JSON, so the answer cannot come from the parse.
    let head = committed_line_of_exactly("01NONL", 4096);
    let mut bytes = head[..head.len() - 1].to_vec();
    bytes.extend(std::iter::repeat_n(b'x', window * 16));
    assert!(!bytes.contains(&b'\n'));
    let public = root.join("long");
    write(&public.join(EVENT_LOG), &bytes);
    assert_eq!(classify_run_dir(&public), RunDirClass::Husk);

    let mut file = File::open(public.join(EVENT_LOG)).expect("open");
    assert_eq!(
        first_line(&mut file),
        Observed::Absent,
        "no newline is no first line, not an empty one"
    );
}
#[test]
fn latest_run_skips_a_husk_that_would_otherwise_shadow_it() {
    // The named change: "legacy husks that today shadow latest_run are no
    // longer listed". Asserted from the shadowing direction, because that
    // is the operator-visible symptom.
    let (_tree, repo) = repo_with_a_committed_run_between_two_husks("shadow");
    assert_eq!(latest_run(&repo).as_deref(), Some("01BBBRUN"));
    assert!(
        run_dir_names(&repo)
            .last()
            .is_some_and(|last| last == "01ZZZHUSK"),
        "the husk really is the newest directory, so the skip is doing work"
    );
}
