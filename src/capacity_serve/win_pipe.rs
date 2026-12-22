//! The Win32 half of the Windows named-pipe transport for `upstroke capacity
//! serve`: every Win32 call the transport makes is in this module.
//!
//! The decisions it acts on are in the pure sibling `pipe_model`, which
//! compiles and is tested on every host. Every public item here exists on every
//! target, and off Windows every call refuses with [`PipeError::Unsupported`].

// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause.
#![allow(clippy::disallowed_methods)]
#![forbid(clippy::disallowed_types, clippy::disallowed_macros)]

use thiserror::Error;

#[cfg(windows)]
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
#[cfg(windows)]
use std::sync::Arc;

#[cfg(windows)]
use windows_sys::Win32::Foundation::{GetLastError, WAIT_TIMEOUT};
#[cfg(windows)]
use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};

#[cfg(windows)]
use super::pipe_model::{Win32Class, classify_win32};

/// Why a call of the Windows named-pipe transport failed.
#[derive(Debug, Error)]
pub enum PipeError {
    /// The transport exists only on Windows, and this is another target.
    #[error("the named-pipe transport is available only on Windows")]
    Unsupported,
    /// No pipe of that name exists.
    #[error("no pipe of that name exists")]
    NotFound,
    /// Windows refused the access asked for.
    #[error("access was denied")]
    AccessDenied,
    /// An object the transport checked admits someone other than the user.
    #[error("the pipe is not private to this user: {reason}")]
    Insecure {
        /// Why, in plain words.
        reason: String,
    },
    /// The process at the other end could not be shown to run as this user.
    #[error("the other end of the pipe could not be authenticated: {reason}")]
    PeerAuthFailed {
        /// Why, in plain words.
        reason: String,
    },
    /// Every instance of the pipe is in use.
    #[error("every instance of the pipe is busy")]
    Busy,
    /// The deadline passed before the operation finished.
    #[error("the operation timed out")]
    TimedOut,
    /// The server was asked to stop.
    #[error("the server was asked to stop")]
    Stopped,
    /// The other end of the pipe has gone.
    #[error("the other end of the pipe has closed")]
    BrokenPipe,
    /// What the transport installs once in a process is installed already.
    #[error("it is already installed in this process")]
    AlreadyInstalled,
    /// Any other failure of a Win32 call.
    #[error("{operation} failed with Windows error {code}")]
    Os {
        /// The Win32 call that failed.
        operation: &'static str,
        /// The Win32 error code it failed with.
        code: u32,
    },
}

/// The error for `code`, the Win32 error the call `operation` failed with.
#[cfg(windows)]
fn os_error(operation: &'static str, code: u32) -> PipeError {
    match classify_win32(code) {
        Win32Class::Missing => PipeError::NotFound,
        Win32Class::AccessDenied => PipeError::AccessDenied,
        Win32Class::Busy => PipeError::Busy,
        Win32Class::PeerClosed => PipeError::BrokenPipe,
        Win32Class::Other(code) => PipeError::Os { operation, code },
    }
}

/// The error the Win32 call `operation` failed with, read from the calling
/// thread's last error. Call it directly after the call that failed, before
/// anything else can set that value again.
#[cfg(windows)]
fn last_error(operation: &'static str) -> PipeError {
    // SAFETY: `GetLastError` takes no argument and only reads the calling
    // thread's last-error value.
    let code = unsafe { GetLastError() };
    os_error(operation, code)
}

/// A switch that tells every holder of a clone that the server is to stop.
///
/// On Windows it is a manual-reset event with no name, created not signalled
/// and with a handle no child process inherits. [`StopSignal::stop`] signals it
/// and nothing resets it, so a stop is final.
#[derive(Debug, Clone)]
pub struct StopSignal {
    /// The event, shared by every clone and closed with the last one.
    #[cfg(windows)]
    event: Arc<OwnedHandle>,
}

impl StopSignal {
    /// A new signal that is not stopped.
    ///
    /// # Errors
    ///
    /// [`PipeError::Unsupported`] off Windows; on Windows, the error
    /// `CreateEventW` failed with.
    pub fn create() -> Result<StopSignal, PipeError> {
        #[cfg(windows)]
        {
            let manual_reset = 1;
            let initially_signalled = 0;
            // SAFETY: every argument is a value or a null pointer. No security
            // attributes give the event the default descriptor and a handle no
            // child inherits, and no name leaves it unnamed, so no other
            // process can open it.
            let raw = unsafe {
                CreateEventW(
                    std::ptr::null(),
                    manual_reset,
                    initially_signalled,
                    std::ptr::null(),
                )
            };
            if raw.is_null() {
                return Err(last_error("CreateEventW"));
            }
            // SAFETY: `CreateEventW` succeeded, so `raw` is a valid handle that
            // nothing else owns, and it is wrapped exactly once, here.
            let event = unsafe { OwnedHandle::from_raw_handle(raw) };
            Ok(StopSignal {
                event: Arc::new(event),
            })
        }
        #[cfg(not(windows))]
        {
            Err(PipeError::Unsupported)
        }
    }

    /// Tells every clone that the server is to stop. Nothing resets the
    /// signal, so it stays stopped.
    ///
    /// # Errors
    ///
    /// [`PipeError::Unsupported`] off Windows; on Windows, the error
    /// `SetEvent` failed with.
    pub fn stop(&self) -> Result<(), PipeError> {
        #[cfg(windows)]
        {
            // SAFETY: `self.event` owns a valid event handle for as long as
            // `self` lives, which covers the call.
            let set = unsafe { SetEvent(self.event.as_raw_handle()) };
            if set == 0 {
                return Err(last_error("SetEvent"));
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            Err(PipeError::Unsupported)
        }
    }

    /// Whether the signal is stopped.
    ///
    /// Only a wait that times out says it is not, so a wait that fails counts
    /// as stopped. Off Windows it is always stopped.
    pub fn is_stopped(&self) -> bool {
        #[cfg(windows)]
        {
            // SAFETY: `self.event` owns a valid event handle for as long as
            // `self` lives, which covers the call, and a wait of 0 ms only
            // reads the event's state.
            let waited = unsafe { WaitForSingleObject(self.event.as_raw_handle(), 0) };
            waited != WAIT_TIMEOUT
        }
        #[cfg(not(windows))]
        {
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    use std::sync::mpsc;
    #[cfg(windows)]
    use std::thread;
    #[cfg(windows)]
    use std::time::Duration;

    #[cfg(windows)]
    use crate::capacity_serve::pipe_model;

    #[cfg(not(windows))]
    #[test]
    fn the_transport_refuses_with_unsupported_off_windows() {
        assert!(
            matches!(StopSignal::create(), Err(PipeError::Unsupported)),
            "a stop signal is refused off Windows"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_stop_is_seen_by_every_clone_and_stays() {
        let signal = StopSignal::create().expect("a stop signal is created");
        let clone = signal.clone();
        assert!(!signal.is_stopped(), "a new signal is not stopped");
        assert!(!clone.is_stopped(), "nor is a clone of it");

        clone.stop().expect("a clone stops the signal");
        assert!(signal.is_stopped(), "the original sees its clone's stop");
        assert!(clone.is_stopped(), "the clone sees its own stop");
        assert!(
            signal.clone().is_stopped(),
            "a clone made after the stop sees it"
        );

        let (sender, receiver) = mpsc::channel();
        let elsewhere = signal.clone();
        // The thread is never joined: the answer it sends is awaited with a
        // deadline instead.
        let _detached = thread::spawn(move || sender.send(elsewhere.is_stopped()));
        assert_eq!(
            receiver.recv_timeout(Duration::from_secs(10)),
            Ok(true),
            "a clone on another thread sees the stop"
        );

        signal.stop().expect("a second stop succeeds");
        assert!(signal.is_stopped(), "a second stop leaves it stopped");
        assert!(clone.is_stopped(), "the stop stays");
    }

    #[cfg(windows)]
    #[test]
    fn the_model_uses_the_codes_of_the_windows_sdk() {
        // Each named constant of `pipe_model` beside the constant of the same
        // name in `windows_sys::Win32::Foundation`.
        macro_rules! same_names {
            ($($name:ident),+ $(,)?) => {
                [$((
                    stringify!($name),
                    pipe_model::$name,
                    windows_sys::Win32::Foundation::$name,
                )),+]
            };
        }
        let codes = same_names![
            ERROR_FILE_NOT_FOUND,
            ERROR_PATH_NOT_FOUND,
            ERROR_ACCESS_DENIED,
            ERROR_BROKEN_PIPE,
            ERROR_SEM_TIMEOUT,
            ERROR_PIPE_BUSY,
            ERROR_NO_DATA,
            ERROR_PIPE_NOT_CONNECTED,
            ERROR_PIPE_CONNECTED,
            ERROR_OPERATION_ABORTED,
            ERROR_IO_PENDING,
        ];
        for (name, model, sdk) in codes {
            assert_eq!(model, sdk, "{name} is the code the Windows SDK gives it");
        }
    }
}
