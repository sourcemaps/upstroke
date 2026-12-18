#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

/// How long [`super::ParkedFork::holding`] waits for the child's report before it
/// collects the child and fails: a bound on a child that wedges before it
/// parks, never a measure of a healthy one, which reports in microseconds.
#[cfg(unix)]
pub(crate) const READY_BOUND: std::time::Duration = std::time::Duration::from_secs(60);

/// The tick of each read the constructor makes while it waits for the report:
/// the handshake socket's own timeout, set once, before the fork, while both
/// ends are open. The bound on the whole wait is [`READY_BOUND`], one deadline
/// from the fork that no tick, interruption or short read restarts
/// ([`read_report_within`]); the tick only bounds a single read so that the
/// deadline is looked at.
#[cfg(unix)]
pub(crate) const READY_TICK: std::time::Duration = std::time::Duration::from_millis(100);

/// How long a release, or a drop, waits for the released child to exit
/// before it kills it.
#[cfg(unix)]
pub(crate) const REAP_BOUND: std::time::Duration = std::time::Duration::from_secs(10);

/// The child's report: a tag byte and two native-endian `c_int`s -- the
/// pid and zero after a complete sweep, the descriptor and the errno after
/// a close that failed.
#[cfg(unix)]
pub(crate) const REPORT_LEN: usize = 9;
#[cfg(unix)]
pub(super) const REPORT_PARKED: u8 = 0;
#[cfg(unix)]
pub(super) const REPORT_CLOSE_FAILED: u8 = 1;

/// Clamps `seconds` to the representable range of a Unix `tv_sec` field
/// (`i64` on 64-bit Unix and time64 targets, `i32` on legacy 32-bit Unix),
/// letting the field's concrete integer type choose the width.
#[cfg(unix)]
fn saturating_tv_sec<T>(seconds: u64) -> T
where
    T: TryFrom<u64> + TryFrom<i64> + From<i32>,
{
    T::try_from(seconds)
        .or_else(|_| T::try_from(i64::MAX))
        .unwrap_or_else(|_| T::from(i32::MAX))
}

/// Rest for `span`, once: one `nanosleep`, whatever it answers. A signal that
/// interrupts it, or a policy that refuses it, ends the rest early, and the
/// rest is not made again: the caller's loop, and the bound it keeps, decide
/// what happens next. `std::thread::sleep` makes an interrupted sleep again
/// inside itself for what it had left, and a refused one again for all of it,
/// so an owner whose rests were refused never came back to look at its bound
/// (`PR320-R5-MAIN-006`).
#[cfg(unix)]
pub(crate) fn rest(span: std::time::Duration) {
    let request = libc::timespec {
        tv_sec: saturating_tv_sec(span.as_secs()),
        tv_nsec: libc::c_long::from(span.subsec_nanos()),
    };
    // SAFETY: `nanosleep` reads the one `timespec` it is handed, which lives
    // for the call, and writes nothing: the remainder pointer is null.
    if unsafe { libc::nanosleep(&request, std::ptr::null_mut()) } == -1 {
        // Interrupted or refused: the rest ended early, which is all a rest
        // can do wrong, and the caller's bound is what ends its loop.
    }
}

/// [`rest`] on Windows: `std::thread::sleep`, which there is one wait of the
/// span -- a high-resolution waitable timer, or `Sleep` where there is none --
/// and nothing it makes again, no signal interrupting it and no thread policy
/// refusing it. For the waits shared with the Unix suites
/// (`wait_for_cleanup_hold_release_observing`, `await_signal_by`), whose rest
/// is one attempt on every platform.
#[cfg(windows)]
pub(crate) fn rest(span: std::time::Duration) {
    std::thread::sleep(span);
}

/// [`rest`] for `tick`, or for `remaining` when that is less: the rest an
/// owner's loop takes between two turns never carries it past the bound it
/// keeps, and one cut short costs less than the tick.
#[cfg(any(unix, windows))]
pub(crate) fn rest_within(tick: std::time::Duration, remaining: std::time::Duration) {
    rest(tick.min(remaining));
}

/// This process's descriptor table as `/dev/fd` lists it now, sorted: the
/// numbers the child's sweep is verified against after a range close, and
/// what the ceiling below is read from. Computed by the parent before it
/// forks: listing a directory is not something the forked child of a
/// threaded process may do. The listing's own directory descriptor is among
/// the numbers and is closed again before the fork, so the child finds it
/// closed like any other.
///
/// # Panics
///
/// When `/dev/fd` cannot be listed: the domain of the child's sweep would
/// then be a guess, and a helper that guesses announces an isolation it did
/// not check. Linux and macOS, the two Unix targets CI runs, both have it.
#[cfg(unix)]
pub(super) fn listed_descriptors() -> Vec<libc::c_int> {
    let mut listed: Vec<libc::c_int> = std::fs::read_dir("/dev/fd")
        .expect("list this process's descriptor table through /dev/fd")
        .filter_map(|entry| {
            entry
                .expect("an entry of /dev/fd")
                .file_name()
                .to_string_lossy()
                .parse::<libc::c_int>()
                .ok()
        })
        .collect();
    listed.sort_unstable();
    listed
}

/// One past the highest number a descriptor of this process can have at a
/// fork made now: the larger of `_SC_OPEN_MAX` -- the soft limit every open
/// made from here on stays below -- and one past the highest number this
/// process's own table holds as `/dev/fd` lists it (`listed`, from
/// [`listed_descriptors`]), which is where a descriptor opened before the
/// soft limit was lowered still sits, above what `sysconf` alone would say.
#[cfg(unix)]
pub(super) fn descriptor_ceiling(listed: &[libc::c_int]) -> libc::c_int {
    // SAFETY: `sysconf` reads a process limit and touches no memory.
    let soft = unsafe { libc::sysconf(libc::_SC_OPEN_MAX) };
    // A limit `sysconf` cannot report (-1) contributes nothing; the listing
    // still covers every descriptor that exists. A limit above what a
    // `c_int` holds exists on neither supported Unix and is read the same.
    let soft = libc::c_int::try_from(soft).unwrap_or(0).max(0);
    let highest = listed.last().copied().unwrap_or(-1);
    soft.max(highest.saturating_add(1))
}

/// The nine bytes of a report.
#[cfg(unix)]
pub(super) fn encode_report(tag: u8, first: libc::c_int, second: libc::c_int) -> [u8; REPORT_LEN] {
    let mut report = [0_u8; REPORT_LEN];
    let (head, numbers) = report.split_at_mut(1);
    let (first_bytes, second_bytes) = numbers.split_at_mut(4);
    head.copy_from_slice(&[tag]);
    first_bytes.copy_from_slice(&first.to_ne_bytes());
    second_bytes.copy_from_slice(&second.to_ne_bytes());
    report
}

/// The tag and the two numbers of a report.
#[cfg(unix)]
pub(super) fn decode_report(report: &[u8; REPORT_LEN]) -> (u8, libc::c_int, libc::c_int) {
    let (head, numbers) = report.split_at(1);
    let (first_bytes, second_bytes) = numbers.split_at(4);
    let mut first = [0_u8; 4];
    let mut second = [0_u8; 4];
    first.copy_from_slice(first_bytes);
    second.copy_from_slice(second_bytes);
    (
        head.first().copied().unwrap_or(u8::MAX),
        libc::c_int::from_ne_bytes(first),
        libc::c_int::from_ne_bytes(second),
    )
}

/// Read one report from `reader` before `deadline`: the nine bytes, or the
/// error. One absolute deadline for the whole report, whatever the reads
/// answer, looked at before every turn: a read that is interrupted, would
/// block or times out -- the reader's own tick, [`READY_TICK`] on the
/// handshake socket -- is made again against the same deadline and never a
/// fresh one; the bytes a short read did deliver are kept and the next read
/// is made against the same deadline too; and a report complete only after
/// the deadline is not accepted, so progress and completion cross the one
/// deadline exactly as interruptions do (`PR320-R4-MAIN-002`,
/// `PR320-R4-REG-001`). `read_exact` would retry an interruption itself,
/// each retry a fresh socket timeout, so a signal handled more often than
/// the timeout would hold the caller for as long as the signals came
/// (`PR320-R3-MAIN-004`). EOF before the report is the child gone before it
/// reported: an error saying how much arrived.
///
/// # Errors
///
/// `TimedOut` once the deadline has passed, saying how many bytes had
/// arrived and what the last read answered; `UnexpectedEof` for a reader
/// that ended early; and any other error the reader answered, as it was.
#[cfg(unix)]
pub(crate) fn read_report_within(
    reader: &mut impl std::io::Read,
    deadline: std::time::Instant,
) -> std::io::Result<[u8; REPORT_LEN]> {
    read_report_within_by(reader, deadline, std::time::Instant::now)
}

/// [`read_report_within`] with `now` in place of `Instant::now`: the clock
/// the deadline is read against, once at the top of every turn, so that a
/// test drives what the clock answers between reads rather than arranging
/// it with a scheduler -- the seam `readiness::await_signal_by` gives its
/// wait, for the same reason.
///
/// # Errors
///
/// As [`read_report_within`].
#[cfg(unix)]
pub(crate) fn read_report_within_by(
    reader: &mut impl std::io::Read,
    deadline: std::time::Instant,
    mut now: impl FnMut() -> std::time::Instant,
) -> std::io::Result<[u8; REPORT_LEN]> {
    let mut report = [0_u8; REPORT_LEN];
    let mut filled = 0_usize;
    let mut reads = 0_u32;
    let mut last: Option<std::io::Error> = None;
    loop {
        if now() >= deadline {
            let answered = match (reads, last.as_ref()) {
                (0, _) => String::from("no read was made"),
                (_, None) => String::from("the last read delivered bytes"),
                (_, Some(error)) => format!("the last read answered: {error}"),
            };
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!(
                    "the report deadline passed with {filled} of {REPORT_LEN} bytes read; {answered}"
                ),
            ));
        }
        let Some(rest) = report.get_mut(filled..).filter(|rest| !rest.is_empty()) else {
            return Ok(report);
        };
        reads += 1;
        match reader.read(rest) {
            Ok(0) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    format!("the child's end closed after {filled} of {REPORT_LEN} report bytes"),
                ));
            }
            Ok(count) => {
                filled += count;
                last = None;
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::Interrupted
                        | std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                ) =>
            {
                last = Some(error);
            }
            Err(error) => return Err(error),
        }
    }
}
