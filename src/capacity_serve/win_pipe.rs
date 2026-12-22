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
use std::sync::{Arc, Mutex, PoisonError};

#[cfg(windows)]
use windows_sys::Win32::Foundation::{GetLastError, WAIT_TIMEOUT};
#[cfg(windows)]
use windows_sys::Win32::System::Console::{
    CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT, CTRL_SHUTDOWN_EVENT, SetConsoleCtrlHandler,
};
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

/// What this module undoes when a value it handed out is dropped. Each kind of
/// teardown is a variant, so the module has one `Drop` and the effect policy
/// one row for it.
#[cfg(windows)]
#[derive(Debug)]
enum Release {
    /// Unregisters [`console_handler`] and then empties [`ACTIVE_STOP`].
    ConsoleHandler,
}

#[cfg(windows)]
impl Drop for Release {
    fn drop(&mut self) {
        match self {
            Release::ConsoleHandler => {
                // Unregister before emptying the slot, and without its lock
                // held, for the reason `install_console_stop` gives. A handler
                // Windows started before this still finds a signal it can stop,
                // or an empty slot.
                // SAFETY: the pointer is `console_handler`, the function
                // `install_console_stop` registered, which lives for the whole
                // process; the call passes no memory. A failure is ignored:
                // the slot is emptied below, so a handler left registered
                // returns 0 and the default handler acts.
                let _ = unsafe { SetConsoleCtrlHandler(Some(console_handler), 0) };
                // The signal is taken out and dropped after the lock is let go.
                drop(
                    ACTIVE_STOP
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .take(),
                );
            }
        }
    }
}

/// The signal the console handler stops, `Some` while a [`ConsoleStopGuard`]
/// lives, which makes it the claim that admits one guard at a time. It holds a
/// clone, so the event cannot close while the handler can still run.
#[cfg(windows)]
static ACTIVE_STOP: Mutex<Option<StopSignal>> = Mutex::new(None);

/// The console handler that [`install_console_stop`] registers. Windows runs it
/// on a thread of its own for each console event.
///
/// For Ctrl-C, Ctrl-Break, a console close and a shutdown it stops the signal
/// in [`ACTIVE_STOP`] and returns 1, which tells Windows the event is handled.
/// With no signal in the slot, for a signal that cannot be stopped and for any
/// other event it returns 0, so that the next handler, and in the end the
/// default one, acts.
#[cfg(windows)]
extern "system" fn console_handler(event: u32) -> i32 {
    if !matches!(
        event,
        CTRL_C_EVENT | CTRL_BREAK_EVENT | CTRL_CLOSE_EVENT | CTRL_SHUTDOWN_EVENT
    ) {
        return 0;
    }
    let slot = ACTIVE_STOP.lock().unwrap_or_else(PoisonError::into_inner);
    match slot.as_ref().map(StopSignal::stop) {
        Some(Ok(())) => 1,
        Some(Err(_)) | None => 0,
    }
}

/// While it lives, Ctrl-C, Ctrl-Break, a console close and a shutdown stop the
/// [`StopSignal`] given to [`install_console_stop`]. Dropping it unregisters
/// the handler and then lets go of the signal.
#[derive(Debug)]
pub struct ConsoleStopGuard {
    /// The teardown that runs when the guard is dropped, held for that alone.
    #[cfg(windows)]
    _release: Release,
}

/// Makes the console's Ctrl-C, Ctrl-Break, close and shutdown events stop
/// `signal`, as `SIGINT` and `SIGTERM` stop the Unix server, until the guard it
/// returns is dropped. One guard can live in a process at a time.
///
/// After a close or a shutdown event Windows may end the process soon after the
/// handler returns, whatever the server is doing then. Anything that must
/// survive the stop has to be on disk before then.
///
/// # Errors
///
/// [`PipeError::Unsupported`] off Windows; on Windows,
/// [`PipeError::AlreadyInstalled`] while another guard lives, or the error
/// `SetConsoleCtrlHandler` failed with.
pub fn install_console_stop(signal: &StopSignal) -> Result<ConsoleStopGuard, PipeError> {
    #[cfg(windows)]
    {
        // The slot's lock is never held across `SetConsoleCtrlHandler`. Windows
        // may hold its own lock on the handler list while it runs a handler,
        // and the handler waits for the slot's lock, so a thread that called in
        // holding the slot's lock could wait on Windows forever while the
        // handler waits on it.
        {
            let mut slot = ACTIVE_STOP.lock().unwrap_or_else(PoisonError::into_inner);
            if slot.is_some() {
                return Err(PipeError::AlreadyInstalled);
            }
            *slot = Some(signal.clone());
        }
        // SAFETY: `console_handler` has the signature and the `system` calling
        // convention of a `PHANDLER_ROUTINE`, and a function lives for the whole
        // process, so Windows may call it from any thread at any time.
        let added = unsafe { SetConsoleCtrlHandler(Some(console_handler), 1) };
        if added == 0 {
            let error = last_error("SetConsoleCtrlHandler");
            drop(
                ACTIVE_STOP
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .take(),
            );
            return Err(error);
        }
        Ok(ConsoleStopGuard {
            _release: Release::ConsoleHandler,
        })
    }
    #[cfg(not(windows))]
    {
        // Off Windows there is no console handler to give the signal to.
        let _ = signal;
        Err(PipeError::Unsupported)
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
        // Off Windows a stop signal has no field, so a literal makes one.
        let signal = StopSignal {};
        assert!(
            matches!(install_console_stop(&signal), Err(PipeError::Unsupported)),
            "the console guard is refused off Windows"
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
    fn the_console_guard_admits_one_owner_and_empties_its_slot() {
        // No console event Windows defines has this number.
        const UNKNOWN_EVENT: u32 = u32::MAX;

        let signal = StopSignal::create().expect("a stop signal is created");
        let guard = install_console_stop(&signal).expect("the first install succeeds");
        assert!(
            matches!(
                install_console_stop(&signal),
                Err(PipeError::AlreadyInstalled)
            ),
            "a second install is refused while the first guard lives"
        );

        assert_eq!(
            console_handler(UNKNOWN_EVENT),
            0,
            "an unknown event is left to the default handler"
        );
        assert!(
            !signal.is_stopped(),
            "an unknown event leaves the signal alone"
        );

        assert_eq!(
            console_handler(CTRL_BREAK_EVENT),
            1,
            "Ctrl-Break is handled"
        );
        assert!(signal.is_stopped(), "Ctrl-Break stops the signal");

        drop(guard);
        assert_eq!(
            console_handler(CTRL_BREAK_EVENT),
            0,
            "with the guard dropped the slot is empty, so the default handler acts"
        );

        let other = StopSignal::create().expect("another stop signal is created");
        let again = install_console_stop(&other).expect("an install after the drop succeeds");
        drop(again);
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
