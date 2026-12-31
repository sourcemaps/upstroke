//! Guard and reaper acknowledgements, including the fixed-size setup failure report.
//! Helpers encode failures after fork. Only the parent formats diagnostics.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::time::Duration;

#[cfg(target_os = "macos")]
use super::saturating_tv_sec;
use super::{HELPER_ABORT, last_errno};

const SETUP_FAILURE_FRAME_LEN: usize = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::agent::proc) enum SetupStep {
    SignalDispositions,
    OwnProcessGroup,
    OpenCleanupLease,
    LockCleanupLease,
    ForkProbe,
}

impl SetupStep {
    pub(super) fn to_byte(self) -> u8 {
        match self {
            Self::SignalDispositions => 1,
            Self::OwnProcessGroup => 2,
            Self::OpenCleanupLease => 3,
            Self::LockCleanupLease => 4,
            Self::ForkProbe => 5,
        }
    }

    pub(super) fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            1 => Some(Self::SignalDispositions),
            2 => Some(Self::OwnProcessGroup),
            3 => Some(Self::OpenCleanupLease),
            4 => Some(Self::LockCleanupLease),
            5 => Some(Self::ForkProbe),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::agent::proc) struct SetupFailure {
    pub(in crate::agent::proc) step: SetupStep,
    pub(in crate::agent::proc) index: u8,
    pub(in crate::agent::proc) errno: libc::c_int,
}

impl SetupFailure {
    pub(super) fn at(step: SetupStep, errno: libc::c_int) -> Self {
        Self {
            step,
            index: 0,
            errno,
        }
    }

    pub(super) fn encode(self) -> [u8; SETUP_FAILURE_FRAME_LEN] {
        let [e0, e1, e2, e3] = self.errno.to_ne_bytes();
        [
            HELPER_ABORT,
            self.step.to_byte(),
            self.index,
            e0,
            e1,
            e2,
            e3,
        ]
    }

    pub(super) fn decode(frame: [u8; SETUP_FAILURE_FRAME_LEN]) -> Option<Self> {
        let [marker, step, index, e0, e1, e2, e3] = frame;
        if marker != HELPER_ABORT {
            return None;
        }
        Some(Self {
            step: SetupStep::from_byte(step)?,
            index,
            errno: libc::c_int::from_ne_bytes([e0, e1, e2, e3]),
        })
    }
}

fn describe_setup_failure(failure: SetupFailure, lease_paths: &[std::ffi::CString]) -> String {
    use std::os::unix::ffi::OsStrExt;

    let lease = || match lease_paths.get(usize::from(failure.index)) {
        Some(path) => std::path::Path::new(std::ffi::OsStr::from_bytes(path.as_bytes()))
            .display()
            .to_string(),
        None => format!("number {}", failure.index),
    };
    let step = match failure.step {
        SetupStep::SignalDispositions => "installing its signal dispositions".to_owned(),
        SetupStep::OwnProcessGroup => "moving into its own process group".to_owned(),
        SetupStep::OpenCleanupLease => format!("opening the cleanup lease {}", lease()),
        SetupStep::LockCleanupLease => {
            format!("taking the shared lock on the cleanup lease {}", lease())
        }
        SetupStep::ForkProbe => "forking its probe".to_owned(),
    };
    format!(
        "{step} failed: {}",
        std::io::Error::from_raw_os_error(failure.errno)
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AckRead {
    Byte(u8),
    EndOfFile,
    TimedOut,
    Failed(libc::c_int),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Readiness {
    Readable,
    TimedOut,
    Failed(libc::c_int),
}

pub(super) fn read_guard_ack(fd: libc::c_int, timeout: Duration) -> AckRead {
    let started = crate::agent::proc::monotonic_now();
    loop {
        let remaining = timeout.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return AckRead::TimedOut;
        }
        match wait_readable(fd, remaining) {
            Readiness::Readable => {}
            Readiness::TimedOut => return AckRead::TimedOut,
            Readiness::Failed(libc::EINTR) => continue,
            Readiness::Failed(errno) => return AckRead::Failed(errno),
        }
        let mut ack = 0_u8;
        // SAFETY: `fd` is the dedicated helper-to-parent pipe and `ack` is
        // valid writable storage for exactly one byte.
        let read = unsafe { libc::read(fd, (&mut ack as *mut u8).cast(), 1) };
        if read == 1 {
            return AckRead::Byte(ack);
        }
        if read == 0 {
            return AckRead::EndOfFile;
        }
        let errno = last_errno();
        if errno != libc::EINTR {
            return AckRead::Failed(errno);
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn wait_readable(fd: libc::c_int, timeout: Duration) -> Readiness {
    let timeout_ms = libc::c_int::try_from(timeout.as_millis())
        .unwrap_or(libc::c_int::MAX)
        .max(1);
    let mut poll_fd = libc::pollfd {
        fd,
        events: libc::POLLIN | libc::POLLHUP,
        revents: 0,
    };
    // SAFETY: `poll_fd` is valid storage for exactly one entry for the
    // duration of the call, and the timeout is finite.
    let polled = unsafe { libc::poll(&mut poll_fd, 1, timeout_ms) };
    match polled {
        0 => Readiness::TimedOut,
        ready if ready > 0 => Readiness::Readable,
        _ => Readiness::Failed(last_errno()),
    }
}

#[cfg(target_os = "macos")]
// SAFETY: Darwin binds unlimited select to this C symbol. Its descriptor
// sets are arrays of 32-bit words sized for the supplied descriptor count.
unsafe extern "C" {
    #[link_name = "select$DARWIN_EXTSN"]
    fn select_beyond_fd_setsize(
        nfds: libc::c_int,
        readfds: *mut u32,
        writefds: *mut u32,
        errorfds: *mut u32,
        timeout: *mut libc::timeval,
    ) -> libc::c_int;
}

#[cfg(target_os = "macos")]
fn wait_readable(fd: libc::c_int, timeout: Duration) -> Readiness {
    const BITS_PER_WORD: usize = 32;
    let (Ok(slot), Some(nfds)) = (usize::try_from(fd), fd.checked_add(1)) else {
        return Readiness::Failed(libc::EBADF);
    };
    let mut readfds = vec![0_u32; slot / BITS_PER_WORD + 1];
    if let Some(word) = readfds.get_mut(slot / BITS_PER_WORD) {
        *word |= 1_u32 << (slot % BITS_PER_WORD);
    }
    // `subsec_micros` is below one million, so the second conversion
    // cannot fail; a `Duration` past `tv_sec`'s range is clamped, not
    // refused.
    let mut remaining = libc::timeval {
        tv_sec: saturating_tv_sec(timeout.as_secs()),
        tv_usec: libc::suseconds_t::try_from(timeout.subsec_micros()).unwrap_or(0),
    };
    // SAFETY: `readfds` holds `slot / 32 + 1` words, so every bit below
    // `nfds` lies inside it, which is the contract of the unlimited
    // variant; the write and error sets may be null; `remaining` is valid
    // for the call, which may write the time left back into it. The
    // function is `select(2)` under the symbol the header binds when
    // `_DARWIN_UNLIMITED_SELECT` is defined, with the same signature.
    let ready = unsafe {
        select_beyond_fd_setsize(
            nfds,
            readfds.as_mut_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut remaining,
        )
    };
    match ready {
        0 => Readiness::TimedOut,
        ready if ready > 0 => Readiness::Readable,
        _ => Readiness::Failed(last_errno()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::agent::proc) enum ReadyWait {
    Ready,
    SetupFailed(SetupFailure),
    TruncatedReport,
    Unexpected(u8),
    EndOfFile,
    TimedOut,
    Failed(libc::c_int),
}

pub(super) fn await_ready(fd: libc::c_int, ready: u8, budget: Duration) -> ReadyWait {
    let started = crate::agent::proc::monotonic_now();
    match read_guard_ack(fd, budget) {
        AckRead::Byte(byte) if byte == ready => ReadyWait::Ready,
        AckRead::Byte(HELPER_ABORT) => {
            let mut frame = [HELPER_ABORT; SETUP_FAILURE_FRAME_LEN];
            for slot in frame.iter_mut().skip(1) {
                match read_guard_ack(fd, budget.saturating_sub(started.elapsed())) {
                    AckRead::Byte(byte) => *slot = byte,
                    AckRead::EndOfFile | AckRead::TimedOut | AckRead::Failed(_) => {
                        return ReadyWait::TruncatedReport;
                    }
                }
            }
            SetupFailure::decode(frame).map_or(ReadyWait::TruncatedReport, ReadyWait::SetupFailed)
        }
        AckRead::Byte(other) => ReadyWait::Unexpected(other),
        AckRead::EndOfFile => ReadyWait::EndOfFile,
        AckRead::TimedOut => ReadyWait::TimedOut,
        AckRead::Failed(errno) => ReadyWait::Failed(errno),
    }
}

pub(super) fn describe_ready_wait(
    helper: &str,
    wait: ReadyWait,
    lease_paths: &[std::ffi::CString],
) -> String {
    match wait {
        ReadyWait::Ready => format!("the {helper} said READY"),
        ReadyWait::SetupFailed(failure) => format!(
            "the {helper} reported that {}",
            describe_setup_failure(failure, lease_paths)
        ),
        ReadyWait::TruncatedReport => format!("the {helper}'s failure report was cut short"),
        ReadyWait::Unexpected(byte) => {
            format!("the acknowledgement pipe carried {byte:#04x} where READY was expected")
        }
        ReadyWait::EndOfFile => "the acknowledgement pipe closed with no report".to_owned(),
        ReadyWait::TimedOut => {
            "the budget elapsed with nothing on the acknowledgement pipe".to_owned()
        }
        ReadyWait::Failed(errno) => format!(
            "waiting on the acknowledgement pipe failed: {}",
            std::io::Error::from_raw_os_error(errno)
        ),
    }
}

pub(super) fn acknowledged(fd: libc::c_int, expected: u8, timeout: Duration) -> bool {
    let started = crate::agent::proc::monotonic_now();
    loop {
        let remaining = timeout.saturating_sub(started.elapsed());
        match read_guard_ack(fd, remaining) {
            AckRead::Byte(byte) if byte == expected => return true,
            AckRead::Byte(_) => continue,
            AckRead::EndOfFile | AckRead::TimedOut | AckRead::Failed(_) => return false,
        }
    }
}

pub(super) fn read_guard_ack_blocking(fd: libc::c_int) -> Option<u8> {
    loop {
        let mut ack = 0_u8;
        // SAFETY: `fd` is the dedicated guard-to-parent pipe and `ack` is
        // valid writable storage for exactly one byte. This intentionally
        // blocks for the whole user-controlled suspension interval.
        let read = unsafe { libc::read(fd, (&mut ack as *mut u8).cast(), 1) };
        if read == 1 {
            return Some(ack);
        }
        if read == 0 {
            return None;
        }
        if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return None;
        }
    }
}
