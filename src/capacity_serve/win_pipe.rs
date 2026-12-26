//! The Win32 half of the Windows named-pipe transport for `upstroke capacity
//! serve`: every Win32 call the transport makes is in this module.
//!
//! The decisions it acts on are in the pure sibling `pipe_model`, which
//! compiles and is tested on every host. The items this module offers are the
//! crate's own: each exists on every target, and off Windows every call refuses
//! with [`PipeError::Unsupported`].

// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause.
#![allow(clippy::disallowed_methods)]
#![forbid(clippy::disallowed_types, clippy::disallowed_macros)]

use std::path::{Path, PathBuf};

use thiserror::Error;

#[cfg(windows)]
use std::ffi::c_void;
#[cfg(windows)]
use std::mem::offset_of;
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt as _;
#[cfg(windows)]
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
#[cfg(windows)]
use std::path::{Component, Prefix};
#[cfg(windows)]
use std::sync::{Arc, Mutex, PoisonError};
#[cfg(windows)]
use std::time::Instant;

#[cfg(windows)]
use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, ERROR_ARITHMETIC_OVERFLOW, ERROR_BAD_LENGTH, ERROR_CANNOT_MAKE,
    ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_ACL, ERROR_INVALID_NAME, ERROR_INVALID_SECURITY_DESCR,
    ERROR_INVALID_SID, ERROR_IO_PENDING, ERROR_SUCCESS, GetLastError, HLOCAL, INVALID_HANDLE_VALUE,
    LocalFree, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
#[cfg(windows)]
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
    SDDL_REVISION_1, SE_FILE_OBJECT, SE_KERNEL_OBJECT, SE_OBJECT_TYPE,
};
#[cfg(windows)]
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACCESS_DENIED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION,
    AclSizeInformation, DACL_SECURITY_INFORMATION, GetAce, GetAclInformation, GetLengthSid,
    GetSecurityDescriptorControl, GetSecurityDescriptorSacl, GetTokenInformation, IsValidSid,
    LABEL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, SE_DACL_PROTECTED, SECURITY_ATTRIBUTES,
    SID, SYSTEM_MANDATORY_LABEL_ACE, TOKEN_ELEVATION, TOKEN_INFORMATION_CLASS, TOKEN_OWNER,
    TOKEN_QUERY, TOKEN_USER, TokenElevation, TokenOwner, TokenUser,
};
#[cfg(windows)]
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateDirectoryW, CreateFileW, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_FIRST_PIPE_INSTANCE,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_FLAG_OVERLAPPED, FILE_GENERIC_READ, FILE_NAME_NORMALIZED,
    FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_NONE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FILE_TYPE_PIPE, FILE_TYPE_UNKNOWN, FILE_WRITE_DATA, GetFileInformationByHandle, GetFileType,
    GetFinalPathNameByHandleW, GetVolumeInformationByHandleW, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
    READ_CONTROL, ReadFile, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, VOLUME_NAME_DOS,
    WriteFile,
};
#[cfg(windows)]
use windows_sys::Win32::System::Console::{
    CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT, CTRL_SHUTDOWN_EVENT, SetConsoleCtrlHandler,
};
#[cfg(windows)]
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
#[cfg(windows)]
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_WAIT, WaitNamedPipeW,
};
#[cfg(windows)]
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, OpenProcessToken, SetEvent, WaitForMultipleObjects,
    WaitForSingleObject,
};

use super::pipe_model::PipeEndpoint;
#[cfg(windows)]
use super::pipe_model::{
    AcceptEnd, Anchor, Frame, Issued, LineAccumulator, MAX_FRAME_BYTES, MAX_PIPE_INSTANCES,
    MakeEnd, PIPE_BUFFER_BYTES, PIPE_DEFAULT_TIMEOUT_MS, SecurityView, SidString, Waited,
    accept_next, drive, has_colon_after_prefix, has_part_ending_in_dot_or_space,
    make_where_acls_persist, open_before_deadline, owner_only_dir_sddl, owner_only_pipe_sddl,
    verify_dir_security, verify_pipe_security, without_trailing_separators,
};
#[cfg(any(windows, test))]
use super::pipe_model::{
    AceKind, AceView, ERROR_SEM_TIMEOUT, IoEnd, OpenEnd, Win32Class, classify_win32,
};

/// Why a call of the Windows named-pipe transport failed.
#[derive(Debug, Error)]
pub enum PipeError {
    /// The transport exists only on Windows, and this is another target.
    #[error("the named-pipe transport is available only on Windows")]
    Unsupported,
    /// Windows looked up a name, a pipe's or a directory's, and it or a part of
    /// its path is missing.
    #[error("nothing of that name exists")]
    NotFound,
    /// Windows refused to look up or make a directory, or to make an instance
    /// of a pipe.
    #[error("access was denied")]
    AccessDenied,
    /// The pipe, the serve directory, the directory's path or its volume is
    /// refused, because it may not be private to this user. The reason names
    /// which of them it is.
    #[error("refused, because it may not be private to this user: {reason}")]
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
    /// Any other failure of a Win32 call or of `std::fs::create_dir_all`.
    #[error("{operation} failed with Windows error {code}")]
    Os {
        /// The call that failed: one of Win32, or `create_dir_all`.
        operation: &'static str,
        /// The Win32 error code the call failed with, or the one this module
        /// gives: when it refuses the argument or the answer of the call
        /// itself, and when `create_dir_all` fails with an error that has no
        /// Win32 code.
        code: u32,
    },
}

/// The error for `code`, the Win32 error the call `operation` failed with:
/// always [`PipeError::Os`] with that call and that code.
///
/// A failed call on an open handle, a token, an event, a security descriptor or
/// an identifier takes this function or [`last_error`]. Such a call asks about
/// something that exists, so none of its codes says that a name is missing:
/// `GetFinalPathNameByHandleW` can give the code for a missing path for a
/// directory that is open, when its volume has no drive letter.
///
/// A call that names a directory or a pipe takes [`name_error`],
/// [`instance_error`], [`open_error`] or [`wait_end`] instead, and an overlapped
/// operation takes [`io_end_error`]. Each of them gives some codes a meaning and
/// hands every other one to this function.
#[cfg(any(windows, test))]
fn os_error(operation: &'static str, code: u32) -> PipeError {
    PipeError::Os { operation, code }
}

/// The error for `code`, the Win32 error the call `operation` failed with, when
/// that call gives Windows a name to look up.
///
/// A missing file or path is [`PipeError::NotFound`], a refused access is
/// [`PipeError::AccessDenied`], and every other code goes to [`os_error`].
///
/// Three calls take this function, and no other: `CreateDirectoryW`,
/// `CreateFileW` in [`open_existing`], and `std::fs::create_dir_all` in
/// [`create_serve_dir`]. The calls that name a pipe take [`instance_error`],
/// [`open_error`] and [`wait_end`].
#[cfg(any(windows, test))]
fn name_error(operation: &'static str, code: u32) -> PipeError {
    match classify_win32(code) {
        Win32Class::Missing => PipeError::NotFound,
        Win32Class::AccessDenied => PipeError::AccessDenied,
        Win32Class::Busy | Win32Class::PeerClosed | Win32Class::Other(_) => {
            os_error(operation, code)
        }
    }
}

/// The error the Win32 call `operation` failed with, read from the calling
/// thread's last error and given by [`os_error`], for the calls that take that
/// function. Call it directly after the call that failed, before anything else
/// can set that value again.
#[cfg(windows)]
fn last_error(operation: &'static str) -> PipeError {
    // SAFETY: `GetLastError` takes no argument and only reads the calling
    // thread's last-error value.
    let code = unsafe { GetLastError() };
    os_error(operation, code)
}

/// `value`, a count the Win32 call `operation` reported, as a `usize`.
#[cfg(windows)]
fn widen(operation: &'static str, value: u32) -> Result<usize, PipeError> {
    usize::try_from(value).map_err(|_| os_error(operation, ERROR_ARITHMETIC_OVERFLOW))
}

/// `value`, a size to give the Win32 call `operation`, as the `u32` it takes.
#[cfg(windows)]
fn narrow(operation: &'static str, value: usize) -> Result<u32, PipeError> {
    u32::try_from(value).map_err(|_| os_error(operation, ERROR_ARITHMETIC_OVERFLOW))
}

/// The refusal of a serve directory or a pipe, for `reason`.
#[cfg(any(windows, test))]
fn insecure(reason: &str) -> PipeError {
    PipeError::Insecure {
        reason: reason.to_owned(),
    }
}

/// A new manual-reset event with no name, created not signalled and with a
/// handle no child process inherits, or the Win32 error `CreateEventW` failed
/// with.
#[cfg(windows)]
fn manual_reset_event() -> Result<OwnedHandle, u32> {
    let manual_reset = 1;
    let initially_signalled = 0;
    // SAFETY: every argument is a value or a null pointer. No security
    // attributes give the event the default descriptor and a handle no child
    // inherits, and no name leaves it unnamed, so no other process can open it.
    let raw = unsafe {
        CreateEventW(
            std::ptr::null(),
            manual_reset,
            initially_signalled,
            std::ptr::null(),
        )
    };
    if raw.is_null() {
        // SAFETY: `GetLastError` takes no argument and only reads the calling
        // thread's last-error value, directly after the call that failed.
        return Err(unsafe { GetLastError() });
    }
    // SAFETY: `CreateEventW` succeeded, so `raw` is a valid handle that nothing
    // else owns, and it is wrapped exactly once, here.
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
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
            let event = manual_reset_event().map_err(|code| os_error("CreateEventW", code))?;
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
    /// Frees with `LocalFree` a block that Windows allocated and left to this
    /// module to free.
    LocalFree(LocalBlock),
}

/// A block that Windows allocated with `LocalAlloc`, or null, which
/// [`Release::LocalFree`] frees. Nothing reads through the pointer while it is
/// held here.
#[cfg(windows)]
#[derive(Debug)]
struct LocalBlock(HLOCAL);

// SAFETY: a `LocalAlloc` block belongs to the process heap, which any thread may
// free it from, and nothing reads through the pointer while it is held, so the
// value may move to another thread. This keeps `Release`, and the guards that
// hold one, `Send` as their other variants are.
#[cfg(windows)]
unsafe impl Send for LocalBlock {}

// SAFETY: a shared reference to a `LocalBlock` gives access to the pointer's
// value alone and never to the memory it points to; only the owner's drop
// frees it.
#[cfg(windows)]
unsafe impl Sync for LocalBlock {}

#[cfg(windows)]
impl Drop for Release {
    fn drop(&mut self) {
        match self {
            Release::LocalFree(block) => {
                // SAFETY: the block is one Windows allocated for this process
                // and left to the caller to free with `LocalFree`, or null,
                // which `LocalFree` ignores. This is the one place it is freed,
                // and nothing reads it once the value holding it is dropped.
                // The result is ignored: a block that cannot be freed has no
                // other way back.
                let _ = unsafe { LocalFree(block.0) };
            }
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
/// clone, and the handler keeps the slot locked while it stops the signal, so
/// the event cannot close while the handler uses it. A handler that comes after
/// the guard finds the slot empty.
#[cfg(windows)]
static ACTIVE_STOP: Mutex<Option<StopSignal>> = Mutex::new(None);

/// The console handler that [`install_console_stop`] registers. Windows runs it
/// on a thread of its own for each console event that reaches the process. Not
/// every one does: [`install_console_stop`] names two cases.
///
/// On each Ctrl-C, Ctrl-Break, console close or shutdown event that reaches it,
/// it stops the signal in [`ACTIVE_STOP`] and returns 1, which tells Windows
/// the event is handled. With no signal in the slot, for a signal that cannot
/// be stopped and for any other event it returns 0, so that the next handler,
/// and in the end the default one, acts.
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

/// While it lives, each Ctrl-C, Ctrl-Break, console close or shutdown event
/// that reaches the console handler stops the [`StopSignal`] given to
/// [`install_console_stop`], which names two cases in which one does not.
/// Dropping it unregisters the handler and then lets go of the signal.
#[derive(Debug)]
pub struct ConsoleStopGuard {
    /// The teardown that runs when the guard is dropped, held for that alone.
    #[cfg(windows)]
    _release: Release,
}

/// Registers a console handler that stops `signal` on each Ctrl-C, Ctrl-Break,
/// console close or shutdown event that reaches it, as `SIGINT` and `SIGTERM`
/// stop the Unix server, until the guard this call returns is dropped. One
/// guard can live in a process at a time.
///
/// In two cases such an event does not reach the handler. Windows sends the
/// shutdown event to services alone, because it has ended interactive programs
/// before it sends it. And a process that ignores Ctrl-C, which it can inherit
/// from the one that started it, gets no Ctrl-C event.
///
/// After a close or a shutdown event Windows may end the process soon after the
/// handler returns, whatever the server is doing then. Anything that must
/// survive the stop has to be on disk before then. That holds for the two cases
/// above too, in which the process can end with the signal never stopped.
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

/// The access-list entry type of a plain access-allowed entry,
/// `ACCESS_ALLOWED_ACE_TYPE`.
#[cfg(windows)]
const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;

/// The access-list entry type of a plain access-denied entry,
/// `ACCESS_DENIED_ACE_TYPE`.
#[cfg(windows)]
const ACCESS_DENIED_ACE_TYPE: u8 = 1;

/// The access-list entry type of a mandatory integrity label, which stands in
/// the system access list, `SYSTEM_MANDATORY_LABEL_ACE_TYPE`.
#[cfg(windows)]
const SYSTEM_MANDATORY_LABEL_ACE_TYPE: u8 = 0x11;

/// The UTF-16 code units of the first buffer for a final path: `MAX_PATH`,
/// which holds most paths at the first call.
#[cfg(windows)]
const FINAL_PATH_FIRST_UNITS: usize = 260;

/// The most UTF-16 code units of identifier text read back from
/// `ConvertSidToStringSidW` before its NUL. The longest text an identifier has
/// is under 200 units, so a longer one is refused rather than read further.
#[cfg(windows)]
const MAX_SID_TEXT_UNITS: usize = 256;

/// The token of this process, opened to query.
#[cfg(windows)]
fn process_token() -> Result<OwnedHandle, PipeError> {
    // SAFETY: `GetCurrentProcess` takes no argument and returns a pseudo handle
    // for this process, which needs no closing.
    let process = unsafe { GetCurrentProcess() };
    let mut raw = std::ptr::null_mut();
    // SAFETY: `process` is this process's pseudo handle, valid for the whole
    // process, and `raw` is a local that outlives the call.
    let opened = unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut raw) };
    if opened == 0 {
        return Err(last_error("OpenProcessToken"));
    }
    // SAFETY: `OpenProcessToken` succeeded, so `raw` is a valid token handle
    // that nothing else owns, and it is wrapped exactly once, here.
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}

/// What `GetTokenInformation` wrote for one information class of a token, in a
/// buffer of `u64` words, so that the record at its start is aligned.
#[cfg(windows)]
struct TokenInformation {
    /// The buffer Windows wrote into.
    words: Vec<u64>,
    /// How many of its bytes Windows wrote.
    length: usize,
}

#[cfg(windows)]
impl TokenInformation {
    /// Reads `class` of `token`: asks for the size, then reads into a buffer of
    /// that size, and of at least `record` bytes, the size of the record the
    /// class begins with.
    ///
    /// The size asked for is the length given to the read, so a class whose
    /// record has a fixed size gets exactly that length.
    fn read(
        token: &OwnedHandle,
        class: TOKEN_INFORMATION_CLASS,
        record: usize,
    ) -> Result<Self, PipeError> {
        const OPERATION: &str = "GetTokenInformation";
        let mut needed = 0;
        // SAFETY: `token` owns a valid token handle for the call. A null buffer
        // of length 0 asks only for the size, which Windows writes to `needed`,
        // a local that outlives the call.
        let sized = unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                class,
                std::ptr::null_mut(),
                0,
                &mut needed,
            )
        };
        if sized == 0 {
            // SAFETY: `GetLastError` takes no argument and only reads the
            // calling thread's last-error value, directly after the call that
            // failed.
            let code = unsafe { GetLastError() };
            // A class of a fixed size may refuse the empty buffer as the wrong
            // length rather than as too small; the record's size stands in then.
            if code != ERROR_INSUFFICIENT_BUFFER && code != ERROR_BAD_LENGTH {
                return Err(os_error(OPERATION, code));
            }
        }
        let size = widen(OPERATION, needed)?.max(record);
        let capacity = narrow(OPERATION, size)?;
        let mut words = vec![0_u64; size.div_ceil(size_of::<u64>())];
        let mut written = 0;
        // SAFETY: `token` owns a valid token handle for the call, and `words` is
        // a writable buffer of at least `capacity` bytes that outlives it.
        // Windows writes at most `capacity` bytes and their number to
        // `written`, a local that outlives the call.
        let read = unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                class,
                words.as_mut_ptr().cast(),
                capacity,
                &mut written,
            )
        };
        if read == 0 {
            return Err(last_error(OPERATION));
        }
        let length = widen(OPERATION, written)?;
        if length > size {
            return Err(os_error(OPERATION, ERROR_INSUFFICIENT_BUFFER));
        }
        Ok(Self { words, length })
    }

    /// The record at the start of the buffer, once the length Windows returned
    /// is shown to hold it.
    ///
    /// # Safety
    ///
    /// `T` is the record that the information class the buffer was read for
    /// begins with, made of integers and raw pointers alone, so that any bytes
    /// are a valid value of it.
    unsafe fn record<T>(&self) -> Result<&T, PipeError> {
        if self.length < size_of::<T>() || align_of::<T>() > align_of::<u64>() {
            return Err(os_error("GetTokenInformation", ERROR_INSUFFICIENT_BUFFER));
        }
        // SAFETY: Windows wrote at least `size_of::<T>()` bytes at the start of
        // the buffer, which is aligned for `u64` and so for `T`, and the caller
        // vouches that those bytes are a `T`. The reference borrows `self`, so
        // the buffer outlives it.
        Ok(unsafe { &*self.words.as_ptr().cast::<T>() })
    }
}

/// A copy of the security identifier at `sid`: `IsValidSid` checks it, and its
/// `GetLengthSid` bytes are copied.
///
/// # Safety
///
/// `sid` is null or points to an identifier whose whole length, as its own
/// sub-authority count gives it, is readable while the call runs.
#[cfg(windows)]
unsafe fn copy_sid(sid: *mut c_void) -> Result<Vec<u8>, PipeError> {
    // `IsValidSid` sets no last error, so each refusal carries the code that
    // says what it found.
    if sid.is_null() {
        return Err(os_error("IsValidSid", ERROR_INVALID_SID));
    }
    // SAFETY: `sid` is not null, and the caller vouches that it points to a
    // readable identifier.
    let valid = unsafe { IsValidSid(sid) };
    if valid == 0 {
        return Err(os_error("IsValidSid", ERROR_INVALID_SID));
    }
    // SAFETY: `IsValidSid` accepted the identifier, which is what
    // `GetLengthSid` needs to report its length.
    let length = unsafe { GetLengthSid(sid) };
    let length = widen("GetLengthSid", length)?;
    // SAFETY: `length` is the identifier's whole length, which the caller
    // vouches is readable at `sid` while the call runs; the bytes are copied
    // before it returns, and a byte has no alignment.
    let bytes = unsafe { std::slice::from_raw_parts(sid.cast::<u8>(), length) };
    Ok(bytes.to_vec())
}

/// The identifiers of the user this process runs as.
#[cfg(windows)]
struct CurrentUser {
    /// The user's own identifier, from `TokenUser`: the whole of one that
    /// `IsValidSid` accepted, as [`copy_sid`] copied it.
    sid: Vec<u8>,
    /// The default owner of what the process creates, from `TokenOwner`, when
    /// the token is elevated: an elevated administrator's objects are owned by
    /// the Administrators group rather than by the user.
    elevated_owner: Option<Vec<u8>>,
}

/// The user this process runs as, read from the token of this process.
#[cfg(windows)]
fn current_user() -> Result<CurrentUser, PipeError> {
    let token = process_token()?;
    let user = TokenInformation::read(&token, TokenUser, size_of::<TOKEN_USER>())?;
    // SAFETY: the buffer was read for `TokenUser`, which begins with a
    // `TOKEN_USER`, a raw pointer and an integer.
    let user_record = unsafe { user.record::<TOKEN_USER>() }?;
    // SAFETY: Windows wrote the identifier the record points to into the same
    // buffer, which `user` keeps until after the copy.
    let sid = unsafe { copy_sid(user_record.User.Sid) }?;
    let elevation = TokenInformation::read(&token, TokenElevation, size_of::<TOKEN_ELEVATION>())?;
    // SAFETY: the buffer was read for `TokenElevation`, which is a
    // `TOKEN_ELEVATION`, one integer.
    let elevated = unsafe { elevation.record::<TOKEN_ELEVATION>() }?.TokenIsElevated != 0;
    let elevated_owner = if elevated {
        let owner = TokenInformation::read(&token, TokenOwner, size_of::<TOKEN_OWNER>())?;
        // SAFETY: the buffer was read for `TokenOwner`, which begins with a
        // `TOKEN_OWNER`, one raw pointer.
        let owner_record = unsafe { owner.record::<TOKEN_OWNER>() }?;
        // SAFETY: Windows wrote the identifier the record points to into the
        // same buffer, which `owner` keeps until after the copy.
        Some(unsafe { copy_sid(owner_record.Owner) }?)
    } else {
        None
    };
    Ok(CurrentUser {
        sid,
        elevated_owner,
    })
}

/// The text of `user`'s own identifier, from `ConvertSidToStringSidW`, once
/// [`SidString::parse`] accepts it.
///
/// At most [`MAX_SID_TEXT_UNITS`] units are read back before the NUL. Text that
/// is longer, is not UTF-16 or does not parse is refused, so it never reaches a
/// descriptor.
#[cfg(windows)]
fn sid_text(user: &CurrentUser) -> Result<SidString, PipeError> {
    const OPERATION: &str = "ConvertSidToStringSidW";
    // The identifier's bytes in `u32` words, so that its sub-authorities are
    // aligned as Windows reads them; the padding of the last word is not read.
    let words: Vec<u32> = user
        .sid
        .chunks(size_of::<u32>())
        .map(|chunk| {
            let mut bytes = [0_u8; size_of::<u32>()];
            for (slot, byte) in bytes.iter_mut().zip(chunk) {
                *slot = *byte;
            }
            u32::from_ne_bytes(bytes)
        })
        .collect();
    let mut text = std::ptr::null_mut();
    // SAFETY: `words` holds, from its start, the whole identifier that
    // `IsValidSid` accepted when `copy_sid` copied it, aligned for its `u32`
    // sub-authorities, and outlives the call, which only reads it. Windows
    // writes the address of the text it allocates to `text`, a local that
    // outlives the call.
    let converted = unsafe { ConvertSidToStringSidW(words.as_ptr().cast_mut().cast(), &mut text) };
    if converted == 0 {
        return Err(last_error(OPERATION));
    }
    // Held before anything else can return, so the text is freed on every path
    // from here.
    let _text = Release::LocalFree(LocalBlock(text.cast()));
    if text.is_null() {
        return Err(os_error(OPERATION, ERROR_INVALID_SID));
    }
    let mut units = Vec::new();
    for index in 0..=MAX_SID_TEXT_UNITS {
        // SAFETY: Windows wrote text that ends with a NUL at `text`, which
        // `_text` keeps until this function returns. No unit before `index` was
        // the NUL, so the NUL is at `index` or later and the unit at `index` is
        // inside the text; a `u16` from `LocalAlloc` is aligned.
        let unit = unsafe { text.add(index).read() };
        if unit == 0 {
            return String::from_utf16(&units)
                .ok()
                .and_then(|string| SidString::parse(&string))
                .ok_or_else(|| os_error(OPERATION, ERROR_INVALID_SID));
        }
        units.push(unit);
    }
    Err(os_error(OPERATION, ERROR_INVALID_SID))
}

/// A security descriptor made from descriptor text, and attributes that point
/// at it for a call that creates an object.
///
/// The descriptor lives as long as the value, so the value must outlive every
/// call that gets the pointer [`OwnerOnly::attributes`] lends.
#[cfg(windows)]
struct OwnerOnly {
    /// The descriptor Windows allocated, freed when the value is dropped.
    _descriptor: Release,
    /// The attributes, which point at the descriptor and ask for a handle no
    /// child inherits.
    attributes: SECURITY_ATTRIBUTES,
}

#[cfg(windows)]
impl OwnerOnly {
    /// The descriptor that `text`, in the security descriptor definition
    /// language, describes, from
    /// `ConvertStringSecurityDescriptorToSecurityDescriptorW`. Text that holds a
    /// NUL is refused, because Windows would read only the part before it.
    fn from_sddl(text: &str) -> Result<Self, PipeError> {
        const OPERATION: &str = "ConvertStringSecurityDescriptorToSecurityDescriptorW";
        if text.contains('\0') {
            return Err(os_error(OPERATION, ERROR_INVALID_SECURITY_DESCR));
        }
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let length = narrow(OPERATION, size_of::<SECURITY_ATTRIBUTES>())?;
        let mut descriptor = std::ptr::null_mut();
        // SAFETY: `wide` is the text in UTF-16 with one trailing NUL and none
        // before it, and outlives the call. Windows writes the address of the
        // descriptor it allocates to `descriptor`, a local that outlives the
        // call, and the size is not asked for, so its out pointer is null.
        let converted = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        };
        if converted == 0 {
            return Err(last_error(OPERATION));
        }
        // Held before anything else can return, so the descriptor is freed on
        // every path from here.
        let release = Release::LocalFree(LocalBlock(descriptor));
        if descriptor.is_null() {
            return Err(os_error(OPERATION, ERROR_INVALID_SECURITY_DESCR));
        }
        Ok(Self {
            _descriptor: release,
            attributes: SECURITY_ATTRIBUTES {
                nLength: length,
                lpSecurityDescriptor: descriptor,
                bInheritHandle: 0,
            },
        })
    }

    /// The attributes, for a call that creates an object. The pointer is valid
    /// while the value lives and stays where it is.
    fn attributes(&self) -> *const SECURITY_ATTRIBUTES {
        &self.attributes
    }
}

/// The kind and the identifier of the access-list entry at `ace`: an entry that
/// allows or denies, an integrity label with its policy, or any other, whose
/// identifier is not read.
///
/// The policy is the mask of the label, read from the field `Mask` of
/// `SYSTEM_MANDATORY_LABEL_ACE` only after the size of the entry has been
/// checked, with a read that needs no alignment. Nothing is read from the mask
/// of an entry that allows or denies.
///
/// # Safety
///
/// `ace` points to an entry of a valid access list, which begins with an
/// `ACE_HEADER` and is readable for the `AceSize` bytes it gives while the call
/// runs.
#[cfg(windows)]
unsafe fn ace_view(ace: *const c_void) -> Result<AceView, PipeError> {
    // SAFETY: the caller vouches that `ace` points to an entry, which begins
    // with its header; the read copies it and needs no alignment.
    let header = unsafe { ace.cast::<ACE_HEADER>().read_unaligned() };
    let size = usize::from(header.AceSize);
    let (kind, sid_start) = match header.AceType {
        ACCESS_ALLOWED_ACE_TYPE => (AceKind::Allow, offset_of!(ACCESS_ALLOWED_ACE, SidStart)),
        ACCESS_DENIED_ACE_TYPE => (AceKind::Deny, offset_of!(ACCESS_DENIED_ACE, SidStart)),
        SYSTEM_MANDATORY_LABEL_ACE_TYPE => {
            // The mask ends where the identifier starts.
            let sid_start = offset_of!(SYSTEM_MANDATORY_LABEL_ACE, SidStart);
            if size < sid_start {
                return Err(os_error("GetAce", ERROR_INVALID_ACL));
            }
            let mask = ace.wrapping_byte_add(offset_of!(SYSTEM_MANDATORY_LABEL_ACE, Mask));
            // SAFETY: the entry is a label of at least `sid_start` bytes, which
            // is checked just above, so its field `Mask`, a `u32` that ends
            // there, is inside it, and the caller vouches that the entry is
            // readable while the call runs; the read copies the field and needs
            // no alignment.
            let policy = unsafe { mask.cast::<u32>().read_unaligned() };
            (AceKind::Label { policy }, sid_start)
        }
        _ => {
            return Ok(AceView {
                kind: AceKind::Other,
                sid: Vec::new(),
            });
        }
    };
    // The revision, the sub-authority count and the identifier authority,
    // which every identifier has before its sub-authorities.
    let fixed = offset_of!(SID, SubAuthority);
    if size < sid_start + fixed {
        return Err(os_error("GetAce", ERROR_INVALID_ACL));
    }
    let sid = ace.wrapping_byte_add(sid_start);
    // SAFETY: the entry is at least `sid_start + fixed` bytes long, so the
    // identifier's sub-authority count, inside its fixed part, is readable; a
    // byte has no alignment.
    let count = unsafe {
        sid.cast::<u8>()
            .wrapping_add(offset_of!(SID, SubAuthorityCount))
            .read()
    };
    if size < sid_start + fixed + usize::from(count) * size_of::<u32>() {
        return Err(os_error("GetAce", ERROR_INVALID_ACL));
    }
    // SAFETY: the entry holds the whole identifier at `sid`, as its own count
    // gives its length, which is checked just above, and the caller vouches
    // that the entry is readable while the call runs.
    let sid = unsafe { copy_sid(sid.cast_mut()) }?;
    Ok(AceView { kind, sid })
}

/// The entries of the access list at `acl`, in order; none when `acl` is null.
///
/// An entry that cannot be read is an error and is never left out, so the
/// object the list belongs to is refused.
///
/// # Safety
///
/// `acl` is null or points to a valid access list that is readable, with every
/// entry it holds, while the call runs.
#[cfg(windows)]
unsafe fn acl_entries(acl: *mut ACL) -> Result<Vec<AceView>, PipeError> {
    let mut entries = Vec::new();
    if acl.is_null() {
        return Ok(entries);
    }
    let mut size = ACL_SIZE_INFORMATION::default();
    let size_bytes = narrow("GetAclInformation", size_of::<ACL_SIZE_INFORMATION>())?;
    // SAFETY: `acl` is not null, so the caller vouches that it points to a
    // valid access list, readable while the call runs, and `size` is a writable
    // local of exactly `size_bytes` bytes, the record `AclSizeInformation`
    // fills.
    let read = unsafe {
        GetAclInformation(
            acl,
            std::ptr::from_mut(&mut size).cast(),
            size_bytes,
            AclSizeInformation,
        )
    };
    if read == 0 {
        return Err(last_error("GetAclInformation"));
    }
    for index in 0..size.AceCount {
        let mut ace = std::ptr::null_mut();
        // SAFETY: `acl` is not null, so the caller vouches that it points to a
        // valid access list, readable while the call runs. `index` is below the
        // count of entries Windows gave for it, and `ace` is a local that
        // outlives the call.
        let found = unsafe { GetAce(acl, index, &mut ace) };
        if found == 0 {
            return Err(last_error("GetAce"));
        }
        // SAFETY: `GetAce` succeeded, so `ace` points to an entry of the access
        // list at `acl`, which the caller vouches is readable with every entry
        // it holds while the call runs.
        entries.push(unsafe { ace_view(ace) }?);
    }
    Ok(entries)
}

/// The integrity labels of a descriptor, from what `GetSecurityDescriptorSacl`
/// answered about its system access list.
///
/// `returned` is what the call returned, 0 when it failed. `present` is what it
/// wrote for whether the descriptor has that list, 0 when it has none, and
/// `list` is the list it wrote. `error` gives the error of the call, and
/// `entries` reads the entries of a list.
///
/// A call that failed is its error, whatever `present` says. A list that is not
/// present gives no label. A list that is present gives what `entries` answers,
/// an error too. `entries` gets the list only then, because Windows gives the
/// pointer a value only then.
#[cfg(any(windows, test))]
fn labels_in<L>(
    returned: i32,
    present: i32,
    list: L,
    error: impl FnOnce() -> PipeError,
    entries: impl FnOnce(L) -> Result<Vec<AceView>, PipeError>,
) -> Result<Vec<AceView>, PipeError> {
    if returned == 0 {
        return Err(error());
    }
    if present == 0 {
        return Ok(Vec::new());
    }
    entries(list)
}

/// The owner, the access list and the integrity labels of the object `handle`
/// refers to, from the descriptor that `GetSecurityInfo` reads through that
/// handle.
///
/// A null access list grants everyone everything, and is reported as not
/// present, as a descriptor without one is.
///
/// The labels are the entries of the descriptor's system access list, which
/// `GetSecurityDescriptorSacl` takes out of the descriptor. `GetSecurityInfo`
/// is not asked for a pointer to that list: Windows promises one only to a
/// caller that asks for the whole list, which needs a privilege the transport
/// does not have. The integrity label is the only part of the list asked for,
/// so the list holds nothing else. A list that is not present means that the
/// object has no label, and a list that is present and null has no entry, so
/// either gives none.
#[cfg(windows)]
fn read_security(
    handle: &OwnedHandle,
    object_type: SE_OBJECT_TYPE,
) -> Result<SecurityView, PipeError> {
    let mut owner = std::ptr::null_mut();
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut descriptor = std::ptr::null_mut();
    // SAFETY: `handle` owns a valid handle for the call, and every out pointer
    // that is not null is a local that outlives it. The group is not asked for,
    // and the system access list is taken out of the descriptor below, so the
    // out pointers of both are null. Windows allocates the descriptor that
    // `owner` and `dacl` point into, which `_descriptor` frees.
    let code = unsafe {
        GetSecurityInfo(
            handle.as_raw_handle(),
            object_type,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION | LABEL_SECURITY_INFORMATION,
            &mut owner,
            std::ptr::null_mut(),
            &mut dacl,
            std::ptr::null_mut(),
            &mut descriptor,
        )
    };
    // `GetSecurityInfo` returns its error and does not set the last error.
    // Windows promises nothing about the pointers of a call that failed, so
    // none of them is read or freed then.
    if code != ERROR_SUCCESS {
        return Err(os_error("GetSecurityInfo", code));
    }
    if descriptor.is_null() {
        return Err(os_error("GetSecurityInfo", ERROR_INVALID_SECURITY_DESCR));
    }
    // Held before anything else can return, so the descriptor is freed on
    // every path from here.
    let _descriptor = Release::LocalFree(LocalBlock(descriptor));

    let mut control = 0;
    let mut revision = 0;
    // SAFETY: `descriptor` is the descriptor `GetSecurityInfo` returned, which
    // `_descriptor` keeps until this function returns, and both out pointers
    // are locals that outlive the call.
    let read = unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) };
    if read == 0 {
        return Err(last_error("GetSecurityDescriptorControl"));
    }

    let owner = if owner.is_null() {
        None
    } else {
        // SAFETY: `owner` points to the owner's identifier inside the
        // descriptor `_descriptor` keeps, which Windows wrote whole.
        Some(unsafe { copy_sid(owner) }?)
    };

    // SAFETY: `dacl` is null or points to the access list inside the descriptor
    // `_descriptor` keeps, which Windows wrote whole.
    let aces = unsafe { acl_entries(dacl) }?;

    let mut present = 0;
    let mut sacl: *mut ACL = std::ptr::null_mut();
    let mut defaulted = 0;
    // SAFETY: `descriptor` is the descriptor `GetSecurityInfo` returned, which
    // `_descriptor` keeps until this function returns, and the three out
    // pointers are locals that outlive the call. Windows writes to `present`
    // whether the descriptor has a system access list, and gives `sacl` a value
    // only when it has one. Not present means that the object has no label.
    let returned =
        unsafe { GetSecurityDescriptorSacl(descriptor, &mut present, &mut sacl, &mut defaulted) };
    let labels = labels_in(
        returned,
        present,
        sacl,
        || last_error("GetSecurityDescriptorSacl"),
        // SAFETY: `labels_in` hands the list over only when the call succeeded
        // and the list is present. It is then null or points to the system
        // access list inside the descriptor `_descriptor` keeps, which Windows
        // wrote whole.
        |list| unsafe { acl_entries(list) },
    )?;

    Ok(SecurityView {
        owner,
        dacl_present: !dacl.is_null(),
        dacl_protected: control & SE_DACL_PROTECTED != 0,
        aces,
        labels,
    })
}

/// Whether `path` holds a colon other than the one of its drive letter.
///
/// Only the prefix of a drive, `C:` or `\\?\C:`, is left out of the search. A
/// colon in the name of a network share, a device or a volume is therefore found
/// too. So is the one in the verbatim form of a drive's path that is written
/// with forward slashes, which the standard library reads as a network share.
#[cfg(windows)]
fn has_colon_beside_its_drive(path: &Path) -> bool {
    let drive = match path.components().next() {
        Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) =>
        {
            prefix.as_os_str().encode_wide().count()
        }
        _ => 0,
    };
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    has_colon_after_prefix(&wide, drive)
}

/// The path of a serve directory, or of the folder that holds it, in UTF-16 with
/// one trailing NUL and no NUL before it, made only from an absolute path none
/// of whose parts ends in a dot or a space and whose only colon, if it has one,
/// is the one of its drive letter. It ends in a separator only when it is a
/// root.
#[cfg(windows)]
struct WidePath(Vec<u16>);

#[cfg(windows)]
impl WidePath {
    /// `path` in UTF-16 with one trailing NUL and without the separators at its
    /// end, or the refusal of a path that cannot name a serve directory safely:
    /// one that is not absolute, holds a NUL, has a part that ends in a dot or a
    /// space, or holds a colon other than the one of its drive letter.
    ///
    /// Windows resolves or drops a part that ends in a dot or a space, so the
    /// parent of the path may not be the parent of the directory, and the
    /// directory could be made as one of its own ancestors, without its
    /// descriptor. The device form, which begins with `\\.\`, is refused by the
    /// same rule, because its dot is such a part. The verbatim form, which
    /// begins with `\\?\`, is not.
    ///
    /// A part that holds a colon names a stream of a file or a directory, and
    /// `::$INDEX_ALLOCATION` behind a directory's name is the directory once
    /// more. With that, or with a separator at the end of the path, the last
    /// part is no longer a link itself, and Windows may open what the link leads
    /// to. So the colon is refused and the separators are left out. A root has
    /// no last name and is kept as it is, because its separator is what makes it
    /// the root.
    fn checked(path: &Path) -> Result<Self, PipeError> {
        if !path.is_absolute() {
            return Err(insecure("the serve directory's path is not absolute"));
        }
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        if wide.contains(&0) {
            return Err(insecure("the serve directory's path holds a NUL"));
        }
        if has_part_ending_in_dot_or_space(&wide) {
            return Err(insecure(
                "a part of the serve directory's path ends in a dot or a space",
            ));
        }
        if has_colon_beside_its_drive(path) {
            return Err(insecure(
                "a part of the serve directory's path holds a colon",
            ));
        }
        if path.file_name().is_some() {
            let kept = without_trailing_separators(&wide).len();
            wide.truncate(kept);
        }
        wide.push(0);
        Ok(Self(wide))
    }

    /// The first unit of the path, which its NUL ends. The pointer is valid
    /// while the value lives.
    fn as_ptr(&self) -> *const u16 {
        self.0.as_ptr()
    }
}

/// Creates the directory at `path` with the descriptor `descriptor` holds, so
/// that, on a volume that keeps access lists, it has that descriptor from the
/// moment it exists. A directory, or anything else, already at `path` is left as
/// it is and is not an error: the checks of the open that follows decide whether
/// it may serve.
///
/// A volume that keeps no access lists drops the descriptor and reports no
/// error. So [`create_serve_dir`], the one caller, first asks the volume of the
/// folder that will hold the directory, and does not make the directory where
/// that volume keeps none. It makes the missing ancestors before that question,
/// with ordinary inherited rights, so a refusal can leave some of them behind.
#[cfg(windows)]
fn create_directory(path: &WidePath, descriptor: &OwnerOnly) -> Result<(), PipeError> {
    // SAFETY: `path` is a path in UTF-16 that its NUL ends, and `descriptor`
    // lends attributes that point at its descriptor; both outlive the call,
    // which only reads them.
    let created = unsafe { CreateDirectoryW(path.as_ptr(), descriptor.attributes()) };
    if created == 0 {
        // SAFETY: `GetLastError` takes no argument and only reads the calling
        // thread's last-error value, directly after the call that failed.
        let code = unsafe { GetLastError() };
        if code != ERROR_ALREADY_EXISTS {
            return Err(name_error("CreateDirectoryW", code));
        }
    }
    Ok(())
}

/// Creates the serve directory at `path` unless something is there already, and
/// only after the volume of the folder that will hold it has said that it keeps
/// access lists.
///
/// The ancestors the path is missing are made first, with
/// `std::fs::create_dir_all` and ordinary inherited rights. Then the volume of
/// the folder that will hold the directory is asked, through
/// [`make_where_acls_persist`], whether it keeps access lists. Where it does,
/// the directory is made with a descriptor that names `user` as its owner, whose
/// protected access list admits `user` alone and whose integrity label is medium
/// with no write up, no read up and no execute up. Where it does not, or where
/// it cannot be asked, the directory is not made, and the ancestors made on the
/// way are left behind.
///
/// That the directory has that access list and that label from the moment it
/// exists needs the folder to stay in its place between the question and the
/// creation, and nothing proves that it did: the folder is asked through a
/// handle, the directory is made by its path, and nothing compares the two
/// folders. If another folder has taken the place, the directory is made in that
/// one. On a volume that keeps access lists it has the descriptor and is
/// accepted like any other. On a volume without access lists it has none, and
/// the checks that follow refuse it, but it stays behind.
///
/// A path without a parent is the root of a volume, and no folder can hold it.
/// Nothing is asked or made for it: the open that follows decides.
#[cfg(windows)]
fn create_serve_dir(path: &Path, wide: &WidePath, user: &CurrentUser) -> Result<(), PipeError> {
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    // The parent of a path that was accepted is accepted too: it is absolute,
    // and its parts are parts of that path.
    let wide_parent = WidePath::checked(parent)?;
    let descriptor = OwnerOnly::from_sddl(&owner_only_dir_sddl(&sid_text(user)?))?;
    std::fs::create_dir_all(parent).map_err(|error| {
        // An error that carries no Win32 code is still a failure to create.
        let code = error
            .raw_os_error()
            .and_then(|code| u32::try_from(code).ok())
            .unwrap_or(ERROR_CANNOT_MAKE);
        name_error("create_dir_all", code)
    })?;
    // A link at the end of the parent's path is followed, because it leads to
    // the volume that will hold the directory.
    let folder = open_existing(
        &wide_parent,
        FILE_READ_ATTRIBUTES,
        FILE_FLAG_BACKUP_SEMANTICS,
    )?;
    make_where_acls_persist(
        || volume_flags(&folder),
        || create_directory(wide, &descriptor),
    )
    .map_err(|end| match end {
        MakeEnd::NoAccessLists => {
            insecure("the volume of the serve directory keeps no access lists")
        }
        MakeEnd::Failed(error) => error,
    })
}

/// The flags of the volume that holds what `folder` refers to, asked through
/// that handle.
#[cfg(windows)]
fn volume_flags(folder: &OwnedHandle) -> Result<u32, PipeError> {
    let mut flags = 0;
    // SAFETY: `folder` owns a valid handle for the call, and `flags` is a
    // writable local that outlives it. Nothing else is asked for, so every
    // other out pointer is null, and the lengths of the two buffers are 0.
    let read = unsafe {
        GetVolumeInformationByHandleW(
            folder.as_raw_handle(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut flags,
            std::ptr::null_mut(),
            0,
        )
    };
    if read == 0 {
        return Err(last_error("GetVolumeInformationByHandleW"));
    }
    Ok(flags)
}

/// Opens what is at `path` with the rights `access` and the flags `flags`, and
/// shares it for reading, writing and deleting. It creates nothing.
#[cfg(windows)]
fn open_existing(path: &WidePath, access: u32, flags: u32) -> Result<OwnedHandle, PipeError> {
    // SAFETY: `path` is a path in UTF-16 that its NUL ends, and outlives the
    // call. No security attributes and no template are given, so their
    // pointers are null, and `OPEN_EXISTING` creates nothing.
    let raw = unsafe {
        CreateFileW(
            path.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            flags,
            std::ptr::null_mut(),
        )
    };
    if raw == INVALID_HANDLE_VALUE {
        // SAFETY: `GetLastError` takes no argument and only reads the calling
        // thread's last-error value, directly after the call that failed.
        let code = unsafe { GetLastError() };
        return Err(name_error("CreateFileW", code));
    }
    // SAFETY: `CreateFileW` succeeded, so `raw` is a valid handle that nothing
    // else owns, and it is wrapped exactly once, here.
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}

/// Opens the existing directory at `path` for the checks that follow, without
/// following a link at its end.
#[cfg(windows)]
fn open_directory(path: &WidePath) -> Result<OwnedHandle, PipeError> {
    open_existing(
        path,
        FILE_READ_ATTRIBUTES | READ_CONTROL,
        FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
    )
}

/// Refuses what `directory` refers to unless it is a directory and not a
/// reparse point: a link, a junction or a mount point.
#[cfg(windows)]
fn check_plain_directory(directory: &OwnedHandle) -> Result<(), PipeError> {
    let mut information = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `directory` owns a valid handle for the call, and `information`
    // is a writable local of the record the call fills.
    let read = unsafe { GetFileInformationByHandle(directory.as_raw_handle(), &mut information) };
    if read == 0 {
        return Err(last_error("GetFileInformationByHandle"));
    }
    if information.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(insecure(
            "the serve directory is a link, a junction or a mount point",
        ));
    }
    if information.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
        return Err(insecure("the serve directory is not a directory"));
    }
    Ok(())
}

/// The final path of what `directory` refers to, normalised and with its drive
/// letter, in UTF-16 without a trailing NUL.
///
/// Where Windows has no drive letter for the volume, the error of the call is
/// the answer, and no other form of the path is asked for: the directory would
/// get another pipe name from it than from the path with the letter, once its
/// volume gets one.
#[cfg(windows)]
fn final_path(directory: &OwnedHandle) -> Result<Vec<u16>, PipeError> {
    const OPERATION: &str = "GetFinalPathNameByHandleW";
    let mut buffer = vec![0_u16; FINAL_PATH_FIRST_UNITS];
    // The first call, and one more with the buffer it asks for if it is short.
    for _ in 0..2 {
        let capacity = narrow(OPERATION, buffer.len())?;
        // SAFETY: `directory` owns a valid handle for the call, and `buffer` is
        // a writable buffer of exactly `capacity` UTF-16 units that outlives
        // it.
        let reported = unsafe {
            GetFinalPathNameByHandleW(
                directory.as_raw_handle(),
                buffer.as_mut_ptr(),
                capacity,
                FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
            )
        };
        if reported == 0 {
            return Err(last_error(OPERATION));
        }
        let units = widen(OPERATION, reported)?;
        if reported < capacity {
            // The path's length, without the NUL Windows wrote after it.
            buffer.truncate(units);
            return Ok(buffer);
        }
        // The size the path needs, with its NUL.
        buffer.resize(units, 0);
    }
    Err(os_error(OPERATION, ERROR_INSUFFICIENT_BUFFER))
}

/// A serve directory, opened once and checked through that handle, and the
/// pipe its final path names.
#[derive(Debug)]
pub struct ServeDir {
    /// The path the directory was opened by, as the caller gave it.
    path: PathBuf,
    /// The pipe named from the directory's final path.
    endpoint: PipeEndpoint,
    /// The handle every check read, held open for as long as the value lives.
    #[cfg(windows)]
    _directory: OwnedHandle,
}

impl ServeDir {
    /// The path the directory was opened by, as the caller gave it.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The pipe that serves the directory, named from its final path.
    pub fn endpoint(&self) -> &PipeEndpoint {
        &self.endpoint
    }
}

/// Opens the serve directory at `path`, creating it first when `make_missing`
/// is true, checks it, and names its pipe.
///
/// With `make_missing`, the ancestors the path is missing are created first,
/// with ordinary inherited rights. Then the volume of the folder that will hold
/// the directory is asked whether it keeps access lists, and where it keeps none
/// the directory is not made and the call is refused, which can leave some of
/// those ancestors behind. Where it does, the directory itself is created, owned
/// by the current user, with a protected access list that admits the user alone
/// and with an integrity label of its own: medium, with no write up, no read up
/// and no execute up. That it has this list and this label from the moment it
/// exists needs the folder to stay in its place between the question and the
/// creation, and nothing proves that it did. If another folder has taken the
/// place, the directory is made in that one. On a volume that keeps access lists
/// it has this list and this label and is accepted like any other. On a volume
/// without access lists it is refused by the checks below, but it stays behind.
/// Whatever is already at the path is left as it is, its access list too. A path
/// that is the root of a volume has no folder above it, so nothing is asked or
/// made for it.
///
/// A directory that was there already keeps the label it has, or none. The
/// checks below accept it without a label, with one that lacks no read up or no
/// execute up, and with one that the files made inside do not inherit. A program
/// of the same user below medium integrity can then read what is in it, as
/// Windows allows for the user's other files.
///
/// Windows is given the path without the separators at its end, unless the path
/// is a root: behind the name of a link, a separator can make Windows open what
/// the link leads to. The value keeps the path as it was given.
///
/// Created or not, the directory is then opened once, without following a link
/// at its end, and every check reads that handle and not the path again: it
/// must be a directory and not a reparse point, the current user must own it
/// (or, from an elevated token, the token's default owner), its access list
/// must admit only the user, the system and the administrators, and its
/// integrity label, when it has one, must be at medium or above and must keep
/// programs below it from writing. A directory that was there already is trusted
/// no more than one made here. The pipe is named from the final path Windows
/// gives for the same handle, which stays open as long as the value lives.
///
/// So the checks prove that what was opened is a directory, that it is the
/// user's and that it admits no one but those named here. Nothing proves that
/// its parent is the folder whose volume was asked: the directory that was
/// opened and checked is the one that is trusted, wherever it stands.
///
/// The checks judge the directory itself and none of its ancestors. So the
/// caller has to choose a path on which every folder stays in its place and
/// none, not only the last parent, can be written to by a program below medium
/// integrity. Otherwise such a program can make the directory first, or put a
/// link in the place of a folder further up and so change where the path leads.
/// And a folder that was missing is made with the label its own parent passes
/// on.
///
/// # Errors
///
/// [`PipeError::Unsupported`] off Windows. On Windows,
/// [`PipeError::Insecure`] for a path that is not absolute, holds a NUL, has a
/// part that ends in a dot or a space, such as `.` or `..`, or holds a colon
/// other than the one of its drive letter, which is refused before anything is
/// made; with `make_missing`, for a volume that was asked and keeps no access
/// lists, which is refused before the directory is made but after its missing
/// ancestors are; for a link, a junction, a mount point or anything that is not
/// a directory; and for a directory whose owner, access list or integrity label
/// the check refuses, which stays behind even when this call made it, in a
/// folder that had taken the place of the one that was asked, on a volume
/// without access lists;
/// [`PipeError::NotFound`] when a part of the path is missing that the call does
/// not make: without `make_missing` the directory or any folder above it, and
/// with `make_missing` a drive that is not there; or the error a Win32 call, or
/// the creation of an ancestor, failed with.
///
/// A process below medium integrity cannot make the directory, because Windows
/// lets a process give a label only up to its own level. With `make_missing` the
/// call then ends in [`PipeError::AccessDenied`] or in the error the Win32 call
/// failed with, and the ancestors that were missing may be left behind, as in
/// the other cases above.
///
/// The pipe takes its name from the path with the drive letter. So a directory
/// on a volume for which Windows has no drive letter can end in the error of
/// `GetFinalPathNameByHandleW`, although it was opened and checked.
pub fn open_serve_dir(path: &Path, make_missing: bool) -> Result<ServeDir, PipeError> {
    #[cfg(windows)]
    {
        let wide = WidePath::checked(path)?;
        let user = current_user()?;
        if make_missing {
            create_serve_dir(path, &wide, &user)?;
        }
        let directory = open_directory(&wide)?;
        check_plain_directory(&directory)?;
        let view = read_security(&directory, SE_FILE_OBJECT)?;
        verify_dir_security(&view, &user.sid, user.elevated_owner.as_deref())
            .map_err(|reason| PipeError::Insecure { reason })?;
        let endpoint = PipeEndpoint::for_canonical_dir(&final_path(&directory)?);
        Ok(ServeDir {
            path: path.to_path_buf(),
            endpoint,
            _directory: directory,
        })
    }
    #[cfg(not(windows))]
    {
        // Off Windows there is no directory to create or handle to check the
        // path through.
        let _ = (path, make_missing);
        Err(PipeError::Unsupported)
    }
}

/// A limit on how long a call may take, counted from when it began.
///
/// It keeps the moment the call began and the limit, and compares the time
/// elapsed since that moment with the limit. It never adds the limit to that
/// moment, because a long enough limit makes that `Instant` overflow.
#[cfg(windows)]
struct Deadline {
    /// When the call began.
    began: Instant,
    /// How long the call may take.
    limit: std::time::Duration,
}

#[cfg(windows)]
impl Deadline {
    /// A deadline `limit` from now.
    fn from_now(limit: std::time::Duration) -> Self {
        Self {
            began: Instant::now(),
            limit,
        }
    }

    /// The milliseconds left before the deadline, rounded up, so that it is 0
    /// only once the deadline has passed.
    fn remaining_ms(&self) -> u128 {
        const NANOS_PER_MS: u128 = 1_000_000;
        self.limit
            .saturating_sub(self.began.elapsed())
            .as_nanos()
            .div_ceil(NANOS_PER_MS)
    }
}

/// One overlapped operation on a pipe, with the buffer it moves bytes through
/// when it moves any.
#[cfg(windows)]
enum Transfer<'a> {
    /// A read of at most as many bytes as the buffer holds, into it.
    Read(&'a mut [u8]),
    /// A write of at most the whole buffer, from it.
    Write(&'a [u8]),
    /// A wait, with `ConnectNamedPipe`, for a client on a server instance,
    /// which moves no bytes. `ERROR_PIPE_CONNECTED` and `ERROR_NO_DATA` are
    /// failures here like any other code; [`accept_next`] gives them their
    /// meaning.
    Connect,
}

/// Runs `transfer` on `handle`, a pipe opened for overlapped I/O, through
/// [`drive`], and returns the bytes it moved, 0 for a connect.
///
/// The wait ends early when `deadline` passes, if there is one, or when `stop`
/// is stopped, if there is one; work that finished wins over a stop. The event
/// the operation signals and its `OVERLAPPED` record belong to this call's
/// frame, and `drive` does not return while the operation is pending, so
/// neither they nor the buffer go away while Windows may still write to them.
///
/// The wait for the operation to end, when its result is collected, has no
/// limit, after a cancel as well, and that is deliberate. A cancel only asks
/// Windows to end the operation, and until it has ended Windows may still write
/// to the buffer and the record, which belong to the caller and to this call,
/// so a limit there would free memory that is still in use. `deadline` ends the
/// wait for the peer, and not this one.
///
/// An event that cannot be created ends the call before anything is issued, as
/// [`IoEnd::EventFailed`] with the code `CreateEventW` failed with. So that code
/// is never read as one of the operation, which could say that the stream has
/// ended or that a client is connected.
#[cfg(windows)]
fn run_overlapped(
    handle: &OwnedHandle,
    transfer: Transfer<'_>,
    deadline: Option<&Deadline>,
    stop: Option<&StopSignal>,
) -> Result<u32, IoEnd> {
    // What `WaitForMultipleObjects` returns when the stop event, the second
    // object, is the first one signalled.
    const STOP_OBJECT: u32 = WAIT_OBJECT_0 + 1;

    let event = manual_reset_event().map_err(IoEnd::EventFailed)?;
    let pipe = handle.as_raw_handle();
    let mut record = OVERLAPPED {
        hEvent: event.as_raw_handle(),
        ..OVERLAPPED::default()
    };
    // Windows writes to the record while the operation is pending, so from here
    // on it is reached through this one pointer alone, never by a reference.
    let overlapped = &raw mut record;
    // The operation's event comes first, so that when both are signalled the
    // wait reports the finished work and not the stop.
    let objects = [
        event.as_raw_handle(),
        stop.map_or(std::ptr::null_mut(), |signal| signal.event.as_raw_handle()),
    ];
    let count: u32 = if stop.is_some() { 2 } else { 1 };

    let issue = move || {
        let started = match transfer {
            Transfer::Read(buffer) => {
                let length = u32::try_from(buffer.len()).unwrap_or(u32::MAX);
                let start = buffer.as_mut_ptr();
                // SAFETY: `pipe` is the handle `handle` owns for the whole call.
                // The buffer is borrowed for the whole call and holds at least
                // `length` bytes from `start`. `overlapped` points to this
                // frame's record, whose event is set, and `drive` collects a
                // pending operation before this function returns, so the buffer
                // and the record outlive it. The count pointer is null, as an
                // overlapped call allows.
                unsafe { ReadFile(pipe, start, length, std::ptr::null_mut(), overlapped) }
            }
            Transfer::Write(buffer) => {
                let length = u32::try_from(buffer.len()).unwrap_or(u32::MAX);
                let start = buffer.as_ptr();
                // SAFETY: `pipe` is the handle `handle` owns for the whole call.
                // The buffer is borrowed for the whole call and holds at least
                // `length` bytes from `start`, which Windows only reads.
                // `overlapped` points to this frame's record, whose event is
                // set, and `drive` collects a pending operation before this
                // function returns, so the buffer and the record outlive it.
                // The count pointer is null, as an overlapped call allows.
                unsafe { WriteFile(pipe, start, length, std::ptr::null_mut(), overlapped) }
            }
            Transfer::Connect => {
                // SAFETY: `pipe` is the handle `handle` owns for the whole call,
                // a server instance of a pipe. `overlapped` points to this
                // frame's record, whose event is a manual-reset one, and `drive`
                // collects a pending operation before this function returns, so
                // the record outlives it.
                unsafe { ConnectNamedPipe(pipe, overlapped) }
            }
        };
        if started != 0 {
            return Issued::Done;
        }
        // SAFETY: `GetLastError` takes no argument and only reads the calling
        // thread's last-error value, directly after the call that failed.
        let code = unsafe { GetLastError() };
        if code == ERROR_IO_PENDING {
            Issued::Pending
        } else {
            Issued::Failed(code)
        }
    };
    let remaining_ms = move || deadline.map(Deadline::remaining_ms);
    let wait = move |slice: u32| {
        let first = objects.as_ptr();
        // SAFETY: `first` is the start of `objects`, whose first `count`
        // entries are valid handles for the whole call: the event this frame
        // owns and, when there is a stop signal, its event, which `stop` keeps
        // open. The call only waits on them.
        let waited = unsafe { WaitForMultipleObjects(count, first, 0, slice) };
        match waited {
            WAIT_OBJECT_0 => Waited::Done,
            STOP_OBJECT => Waited::Stopped,
            WAIT_TIMEOUT => Waited::Elapsed,
            _ => {
                // SAFETY: `GetLastError` takes no argument and only reads the
                // calling thread's last-error value, directly after the call
                // that failed.
                Waited::Failed(unsafe { GetLastError() })
            }
        }
    };
    let cancel = move || {
        // SAFETY: `pipe` is the handle `handle` owns for the whole call, and
        // `overlapped` points to this frame's record, which names the one
        // operation to cancel; Windows does not keep the pointer. The result is
        // ignored: when the call fails, the operation has ended already, and
        // `collect` reports how.
        let _ = unsafe { CancelIoEx(pipe, overlapped) };
    };
    let collect = move || {
        let mut moved = 0;
        // SAFETY: `pipe` and `overlapped` are the handle and the record the
        // operation was issued with, and both are valid for the whole call. A
        // wait of 1 returns only once the operation has ended, so Windows has
        // let go of the record and the buffer. `moved` is a local that outlives
        // the call.
        let finished = unsafe { GetOverlappedResult(pipe, overlapped, &mut moved, 1) };
        if finished == 0 {
            // SAFETY: `GetLastError` takes no argument and only reads the
            // calling thread's last-error value, directly after the call that
            // failed.
            return Err(unsafe { GetLastError() });
        }
        Ok(moved)
    };
    drive(issue, remaining_ms, wait, cancel, collect)
}

/// The error for `end`, the way an overlapped run of the Win32 call
/// `operation` ended without moving bytes.
///
/// A failed wait and a failed event are [`PipeError::Os`] with the call that
/// failed, `WaitForMultipleObjects` or `CreateEventW`, and its code. When the
/// operation itself failed, the codes of a closed peer are
/// [`PipeError::BrokenPipe`], because the pipe was open and had another end, and
/// every other code goes to [`os_error`] with `operation`.
#[cfg(any(windows, test))]
fn io_end_error(operation: &'static str, end: IoEnd) -> PipeError {
    match end {
        IoEnd::TimedOut => PipeError::TimedOut,
        IoEnd::Stopped => PipeError::Stopped,
        IoEnd::WaitFailed(code) => os_error("WaitForMultipleObjects", code),
        IoEnd::EventFailed(code) => os_error("CreateEventW", code),
        IoEnd::Win32(code) => match classify_win32(code) {
            Win32Class::PeerClosed => PipeError::BrokenPipe,
            Win32Class::Missing
            | Win32Class::AccessDenied
            | Win32Class::Busy
            | Win32Class::Other(_) => os_error(operation, code),
        },
    }
}

/// The answer a reader gives for `frame`, which the line accumulator reported,
/// or `None` when the accumulator needs the next bytes.
#[cfg(windows)]
fn found(frame: Frame) -> Option<ReadLine> {
    match frame {
        Frame::Line(line) => Some(ReadLine::Line(line)),
        Frame::TooLong => Some(ReadLine::TooLong),
        Frame::NeedMore => None,
    }
}

/// What [`PipeConnection::receive_line`] read.
#[derive(Debug, PartialEq, Eq)]
pub enum ReadLine {
    /// One line, without the line feed that ended it.
    Line(Vec<u8>),
    /// The bound was reached with no line feed: the line is too long, and
    /// every later call answers the same.
    TooLong,
    /// The other end closed the pipe.
    Eof {
        /// Whether bytes that end no line were held when it closed, so that it
        /// closed inside a line rather than between two.
        partial: bool,
    },
}

/// One end of a connected pipe, which reads and writes lines under a deadline
/// and a stop signal.
///
/// On Windows it owns the pipe's handle, opened for overlapped I/O, and the
/// bytes read past the last line it gave out, bounded by
/// [`MAX_FRAME_BYTES`](super::pipe_model::MAX_FRAME_BYTES) for each line.
///
/// Dropping it closes the handle and does nothing else. It does not call
/// `FlushFileBuffers`, which waits until the other end has read everything and
/// so can block for ever, nor `DisconnectNamedPipe`, which throws away the
/// bytes the other end has not read yet.
#[derive(Debug)]
pub struct PipeConnection {
    /// The pipe's handle, opened for overlapped I/O, which only this value
    /// owns and its drop closes.
    #[cfg(windows)]
    handle: OwnedHandle,
    /// The bytes read and not yet given out in a line, each frame bounded by
    /// [`MAX_FRAME_BYTES`](super::pipe_model::MAX_FRAME_BYTES).
    #[cfg(windows)]
    lines: LineAccumulator,
}

impl PipeConnection {
    /// Reads the next line, and gives it out without its line feed.
    ///
    /// A line already held from an earlier read is given out first, without a
    /// read. Otherwise it reads chunks of at most
    /// [`PIPE_BUFFER_BYTES`](super::pipe_model::PIPE_BUFFER_BYTES) until a line
    /// ends, the bound is reached or the other end closes the pipe. A read of 0
    /// bytes is the other end's write of 0 bytes and not the end of the stream,
    /// so the reading goes on. Before each chunk it checks `stop` and then the
    /// deadline, which counts from the call.
    ///
    /// The bytes read past the line are held for the next call, and so are the
    /// bytes read before a [`PipeError::TimedOut`] or a [`PipeError::Stopped`],
    /// so a later call goes on from there.
    ///
    /// # Errors
    ///
    /// [`PipeError::Unsupported`] off Windows. On Windows,
    /// [`PipeError::Stopped`] once `stop` is stopped, [`PipeError::TimedOut`]
    /// once `deadline` has passed, or the error a Win32 call failed with.
    pub fn receive_line(
        &mut self,
        deadline: std::time::Duration,
        stop: Option<&StopSignal>,
    ) -> Result<ReadLine, PipeError> {
        #[cfg(windows)]
        {
            const OPERATION: &str = "ReadFile";
            let deadline = Deadline::from_now(deadline);
            if let Some(held) = found(self.lines.push(&[])) {
                return Ok(held);
            }
            let mut chunk = vec![0_u8; widen(OPERATION, PIPE_BUFFER_BYTES)?];
            loop {
                if stop.is_some_and(StopSignal::is_stopped) {
                    return Err(PipeError::Stopped);
                }
                if deadline.remaining_ms() == 0 {
                    return Err(PipeError::TimedOut);
                }
                let transfer = Transfer::Read(chunk.as_mut_slice());
                let read = match run_overlapped(&self.handle, transfer, Some(&deadline), stop) {
                    Ok(read) => widen(OPERATION, read)?,
                    Err(IoEnd::Win32(code)) if classify_win32(code) == Win32Class::PeerClosed => {
                        return Ok(ReadLine::Eof {
                            partial: self.lines.has_partial(),
                        });
                    }
                    Err(end) => return Err(io_end_error(OPERATION, end)),
                };
                let bytes = chunk
                    .get(..read)
                    .ok_or_else(|| os_error(OPERATION, ERROR_INSUFFICIENT_BUFFER))?;
                if let Some(line) = found(self.lines.push(bytes)) {
                    return Ok(line);
                }
            }
        }
        #[cfg(not(windows))]
        {
            // Off Windows there is no pipe to read from.
            let _ = (deadline, stop);
            Err(PipeError::Unsupported)
        }
    }

    /// Writes exactly `bytes`, in chunks of at most
    /// [`PIPE_BUFFER_BYTES`](super::pipe_model::PIPE_BUFFER_BYTES). The caller
    /// ends the line with its line feed; nothing is added.
    ///
    /// Before each chunk it checks `stop` and then the deadline, which counts
    /// from the call.
    ///
    /// After an error the other end may have received part of the line, which
    /// nothing can take back, so the caller drops the connection rather than
    /// write to it again.
    ///
    /// # Errors
    ///
    /// [`PipeError::Unsupported`] off Windows. On Windows,
    /// [`PipeError::Stopped`] once `stop` is stopped, [`PipeError::TimedOut`]
    /// once `deadline` has passed, [`PipeError::BrokenPipe`] when the other end
    /// has closed the pipe, or the error a Win32 call failed with.
    pub fn send_line(
        &mut self,
        bytes: &[u8],
        deadline: std::time::Duration,
        stop: Option<&StopSignal>,
    ) -> Result<(), PipeError> {
        #[cfg(windows)]
        {
            const OPERATION: &str = "WriteFile";
            let deadline = Deadline::from_now(deadline);
            let most = widen(OPERATION, PIPE_BUFFER_BYTES)?;
            let mut rest = bytes;
            while !rest.is_empty() {
                if stop.is_some_and(StopSignal::is_stopped) {
                    return Err(PipeError::Stopped);
                }
                if deadline.remaining_ms() == 0 {
                    return Err(PipeError::TimedOut);
                }
                let length = rest.len().min(most);
                let transfer = Transfer::Write(rest.get(..length).unwrap_or_default());
                let written = run_overlapped(&self.handle, transfer, Some(&deadline), stop)
                    .map_err(|end| io_end_error(OPERATION, end))?;
                let written = widen(OPERATION, written)?;
                if written > length {
                    return Err(os_error(OPERATION, ERROR_INSUFFICIENT_BUFFER));
                }
                rest = rest.get(written..).unwrap_or_default();
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            // Off Windows there is no pipe to write to.
            let _ = (bytes, deadline, stop);
            Err(PipeError::Unsupported)
        }
    }
}

/// The flags [`open_pipe`] gives to `CreateFileW`. They ask for overlapped I/O
/// and for a server that may identify this user and never act as them:
/// `SECURITY_IDENTIFICATION` is that level, and `SECURITY_SQOS_PRESENT` makes
/// Windows heed it.
#[cfg(windows)]
const CLIENT_OPEN_FLAGS: u32 =
    FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION;

/// Why the `CreateFileW` in [`open_pipe`], which opens a pipe by its name,
/// failed with the Win32 error `code`.
///
/// No free instance is [`OpenEnd::Busy`]. Every other end is an
/// [`OpenEnd::Failed`]: a missing pipe with [`PipeError::NotFound`], a refused
/// access with [`PipeError::Insecure`], and any other code with what
/// [`os_error`] gives. The codes of a closed peer are among those others,
/// because nothing was open, so there is no other end that could have closed.
#[cfg(any(windows, test))]
fn open_error(code: u32) -> OpenEnd<PipeError> {
    match classify_win32(code) {
        Win32Class::Busy => OpenEnd::Busy,
        Win32Class::Missing => OpenEnd::Failed(PipeError::NotFound),
        // The code does not say who serves the pipe. It can be another user's
        // server, or this user's own server when this process has fewer rights
        // than the user, as one below medium integrity or one with a restricted
        // token has.
        Win32Class::AccessDenied => {
            OpenEnd::Failed(insecure("the pipe refused access to this process"))
        }
        Win32Class::PeerClosed | Win32Class::Other(_) => {
            OpenEnd::Failed(os_error("CreateFileW", code))
        }
    }
}

/// What a `WaitNamedPipeW` that failed with the Win32 error `code` means for the
/// wait in [`open_pipe`].
///
/// A time-out and a missing pipe are `Ok`, because the next open decides. Every
/// other code goes to [`os_error`], a refused access too.
#[cfg(any(windows, test))]
fn wait_end(code: u32) -> Result<(), PipeError> {
    if code == ERROR_SEM_TIMEOUT || classify_win32(code) == Win32Class::Missing {
        return Ok(());
    }
    Err(os_error("WaitNamedPipeW", code))
}

/// Opens the pipe `endpoint` names as a client, for overlapped reads and
/// writes, and shares it with no one, through [`open_before_deadline`].
///
/// [`CLIENT_OPEN_FLAGS`] lets the server identify this user and never act as
/// them, so a hostile server cannot borrow this user's rights.
///
/// While every instance is busy, it waits with `WaitNamedPipeW` for at most
/// [`BUSY_WAIT_CAP_MS`](super::pipe_model::BUSY_WAIT_CAP_MS), or the time left
/// before `deadline` when that is less, and opens again if time is left after
/// the wait. A wait that times out or finds no pipe goes back to the open too,
/// which then decides. The first open is made whatever time is left, and no
/// other is tried once the deadline has passed: the answer is then
/// [`PipeError::Busy`]. The slice is never 0, which would tell `WaitNamedPipeW`
/// to wait for the server's default time.
#[cfg(windows)]
fn open_pipe(endpoint: &PipeEndpoint, deadline: &Deadline) -> Result<OwnedHandle, PipeError> {
    let name = endpoint.to_wide_nul();
    let open = || {
        // SAFETY: `name` is the pipe's name in UTF-16 with one trailing NUL,
        // and outlives the call, which only reads it. No security attributes
        // and no template are given, so their pointers are null, and
        // `OPEN_EXISTING` creates nothing.
        let raw = unsafe {
            CreateFileW(
                name.as_ptr(),
                FILE_GENERIC_READ | FILE_WRITE_DATA,
                FILE_SHARE_NONE,
                std::ptr::null(),
                OPEN_EXISTING,
                CLIENT_OPEN_FLAGS,
                std::ptr::null_mut(),
            )
        };
        if raw != INVALID_HANDLE_VALUE {
            // SAFETY: `CreateFileW` succeeded, so `raw` is a valid handle that
            // nothing else owns, and it is wrapped exactly once, here.
            return Ok(unsafe { OwnedHandle::from_raw_handle(raw) });
        }
        // SAFETY: `GetLastError` takes no argument and only reads the calling
        // thread's last-error value, directly after the call that failed.
        let code = unsafe { GetLastError() };
        Err(open_error(code))
    };
    let remaining_ms = || deadline.remaining_ms();
    let wait = |slice: u32| {
        // SAFETY: `name` is the pipe's name in UTF-16 with one trailing NUL,
        // and outlives the call, which only reads it. `open_before_deadline`
        // never gives a slice of 0, so the wait is bounded by the slice and not
        // by the server's default.
        let waited = unsafe { WaitNamedPipeW(name.as_ptr(), slice) };
        if waited == 0 {
            // SAFETY: `GetLastError` takes no argument and only reads the
            // calling thread's last-error value, directly after the call that
            // failed.
            let code = unsafe { GetLastError() };
            return wait_end(code);
        }
        Ok(())
    };
    open_before_deadline(open, remaining_ms, wait).map_err(|end| match end {
        OpenEnd::Busy => PipeError::Busy,
        OpenEnd::Failed(error) => error,
    })
}

/// Refuses what `handle` opened unless it is a pipe that `user` owns, whose
/// protected access list admits `user` alone and whose integrity label, when it
/// has one, is at medium or above and keeps programs below it from writing, all
/// read through that handle.
///
/// A refusal is [`PipeError::PeerAuthFailed`] with the reason.
#[cfg(windows)]
fn check_pipe(handle: &OwnedHandle, user: &CurrentUser) -> Result<(), PipeError> {
    // SAFETY: `handle` owns a valid handle for the call, which only reads the
    // type of what it refers to.
    let kind = unsafe { GetFileType(handle.as_raw_handle()) };
    if kind == FILE_TYPE_UNKNOWN {
        // SAFETY: `GetLastError` takes no argument and only reads the calling
        // thread's last-error value, directly after the call, which sets it to
        // `ERROR_SUCCESS` when the type is merely unknown.
        let code = unsafe { GetLastError() };
        if code != ERROR_SUCCESS {
            return Err(os_error("GetFileType", code));
        }
    }
    if kind != FILE_TYPE_PIPE {
        return Err(PipeError::PeerAuthFailed {
            reason: "the name does not open a pipe".to_owned(),
        });
    }
    let view = read_security(handle, SE_KERNEL_OBJECT)?;
    verify_pipe_security(&view, &user.sid).map_err(|reason| PipeError::PeerAuthFailed { reason })
}

/// Connects to the pipe `endpoint` names, and returns the connection only
/// when the pipe belongs to the current user.
///
/// The current user is read first. The pipe is then opened as a client for
/// overlapped reads and writes, shared with no one, with a quality of service
/// that lets the server identify this user and never act as them. While every
/// instance is busy it waits, in slices of at most 200 ms, until `deadline`,
/// which counts from the call.
///
/// Before anything is written, the open handle must refer to a pipe, and the
/// owner and the access list read through it must be the user's alone: the
/// user owns it and its protected access list holds only entries that allow
/// the user. The integrity label read with them, when the pipe has one, must be
/// at medium or above and must keep programs below it from writing. That holds
/// off only a program of the same user that runs below medium integrity: the
/// user of an elevated server has programs at medium, and they can pass for the
/// server. A refusal closes the handle.
///
/// # Errors
///
/// [`PipeError::Unsupported`] off Windows. On Windows,
/// [`PipeError::NotFound`] when no pipe of that name exists,
/// [`PipeError::Insecure`] when the pipe refuses access to this process,
/// [`PipeError::Busy`] when the deadline passes and no open found an instance
/// free,
/// [`PipeError::PeerAuthFailed`] when what opened is not a pipe or its owner,
/// access list or integrity label is refused, or the error a Win32 call failed
/// with. A refused wait for a free instance ends in such an error, that of
/// `WaitNamedPipeW`.
pub fn connect(
    endpoint: &PipeEndpoint,
    deadline: std::time::Duration,
) -> Result<PipeConnection, PipeError> {
    #[cfg(windows)]
    {
        let deadline = Deadline::from_now(deadline);
        let user = current_user()?;
        let handle = open_pipe(endpoint, &deadline)?;
        // On a refusal `handle` is dropped here, which closes it, and nothing
        // has been written to it.
        check_pipe(&handle, &user)?;
        Ok(PipeConnection {
            handle,
            lines: LineAccumulator::new(MAX_FRAME_BYTES),
        })
    }
    #[cfg(not(windows))]
    {
        // Off Windows there is no pipe to connect to.
        let _ = (endpoint, deadline);
        Err(PipeError::Unsupported)
    }
}

/// The pipe mode [`create_instance`] gives to `CreateNamedPipeW`. It asks for a
/// pipe that is written and read as bytes, for handles that block, and for the
/// refusal of clients on other machines.
#[cfg(windows)]
const INSTANCE_MODE: u32 =
    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;

/// The error for `code`, the Win32 error `CreateNamedPipeW` failed with.
///
/// That call alone takes this function, because it makes a name and looks none
/// up, so none of its codes says that a pipe is missing. A refused access is
/// [`PipeError::AccessDenied`], no free instance is [`PipeError::Busy`], and
/// every other code goes to [`os_error`].
#[cfg(any(windows, test))]
fn instance_error(code: u32) -> PipeError {
    match classify_win32(code) {
        Win32Class::AccessDenied => PipeError::AccessDenied,
        Win32Class::Busy => PipeError::Busy,
        Win32Class::Missing | Win32Class::PeerClosed | Win32Class::Other(_) => {
            os_error("CreateNamedPipeW", code)
        }
    }
}

/// Creates one server instance of the pipe `name` names, in UTF-16 with one
/// trailing NUL, with the descriptor that `sddl` describes, so that the
/// instance has it from the moment it exists.
///
/// The instance is duplex, for overlapped I/O, in byte mode with blocking
/// handles, and refuses clients on other machines. Every instance asks for the
/// same limit of [`MAX_PIPE_INSTANCES`], buffers of [`PIPE_BUFFER_BYTES`] each
/// way and the default time-out [`PIPE_DEFAULT_TIMEOUT_MS`].
///
/// With `first`, the call fails unless it creates the name's first instance,
/// so a name that another server or a squatter holds is refused with
/// [`PipeError::AccessDenied`]. A later instance that Windows refuses is
/// [`PipeError::AccessDenied`] too. Once the limit is reached the call fails
/// with [`PipeError::Busy`].
#[cfg(windows)]
fn create_instance(name: &[u16], sddl: &str, first: bool) -> Result<OwnedHandle, PipeError> {
    if name.last() != Some(&0) {
        return Err(os_error("CreateNamedPipeW", ERROR_INVALID_NAME));
    }
    let descriptor = OwnerOnly::from_sddl(sddl)?;
    let first_instance = if first {
        FILE_FLAG_FIRST_PIPE_INSTANCE
    } else {
        0
    };
    // SAFETY: `name` ends with a NUL, checked above, so Windows reads it only
    // up to that unit, and `descriptor` lends attributes that point at its
    // descriptor; both outlive the call, which only reads them.
    let raw = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | first_instance,
            INSTANCE_MODE,
            MAX_PIPE_INSTANCES,
            PIPE_BUFFER_BYTES,
            PIPE_BUFFER_BYTES,
            PIPE_DEFAULT_TIMEOUT_MS,
            descriptor.attributes(),
        )
    };
    if raw == INVALID_HANDLE_VALUE {
        // SAFETY: `GetLastError` takes no argument and only reads the calling
        // thread's last-error value, directly after the call that failed.
        let code = unsafe { GetLastError() };
        return Err(instance_error(code));
    }
    // SAFETY: `CreateNamedPipeW` succeeded, so `raw` is a valid handle that
    // nothing else owns, and it is wrapped exactly once, here.
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}

/// The server end of the pipe a serve directory names, which hands out one
/// [`PipeConnection`] for each client.
///
/// It always keeps one instance, the anchor, that no connection has been
/// handed out from, so the pipe's name exists from [`listen`] until the
/// listener is dropped. Every instance it creates has the descriptor that
/// admits the current user alone and the same instance limit.
///
/// When [`MAX_ACTIVE_CONNECTIONS`](super::pipe_model::MAX_ACTIVE_CONNECTIONS)
/// (64) connections are open, [`PipeListener::accept`] returns
/// [`PipeError::Busy`], and the caller tries again once one of them has closed
/// on both sides. Until then new clients find the pipe busy, not missing.
///
/// On Windows it holds the pipe's name and its descriptor as text, not as a
/// descriptor, so it can move to another thread as it is.
#[derive(Debug)]
pub struct PipeListener {
    /// The pipe's name in UTF-16 with one trailing NUL.
    #[cfg(windows)]
    name: Vec<u16>,
    /// The descriptor every instance is created with, in the security
    /// descriptor definition language.
    #[cfg(windows)]
    sddl: String,
    /// The anchor: the instance that waits for the next client.
    #[cfg(windows)]
    anchor: OwnedHandle,
    /// Whether a client is connected to the anchor yet.
    #[cfg(windows)]
    state: Anchor,
    /// The signal that ends a wait for a client.
    #[cfg(windows)]
    stop: StopSignal,
}

/// Listens on the pipe `endpoint` names, and returns the listener once the
/// pipe's first instance exists.
///
/// The instance is owned by the current user, has a protected access list that
/// admits the user alone and has an integrity label, medium with no write up, no
/// read up and no execute up, all from the moment it exists. The pipe's name
/// exists from here until the listener is dropped. `stop` ends a wait in
/// [`PipeListener::accept`].
///
/// A program of the same user below medium integrity can make a pipe of this
/// name before the server does. The call then ends as it does for any name that
/// is taken, and a client refuses that pipe for its label.
///
/// # Errors
///
/// [`PipeError::Unsupported`] off Windows. On Windows,
/// [`PipeError::AccessDenied`] when the name is taken, by another server or by
/// a squatter, or the error a Win32 call failed with.
///
/// A process below medium integrity cannot make the pipe, because Windows lets a
/// process give a label only up to its own level. The call then ends in
/// [`PipeError::AccessDenied`] or in the error the Win32 call failed with.
pub fn listen(endpoint: &PipeEndpoint, stop: &StopSignal) -> Result<PipeListener, PipeError> {
    #[cfg(windows)]
    {
        let user = current_user()?;
        let sddl = owner_only_pipe_sddl(&sid_text(&user)?);
        let name = endpoint.to_wide_nul();
        let anchor = create_instance(&name, &sddl, true)?;
        Ok(PipeListener {
            name,
            sddl,
            anchor,
            state: Anchor::Listening,
            stop: stop.clone(),
        })
    }
    #[cfg(not(windows))]
    {
        // Off Windows there is no pipe to listen on.
        let _ = (endpoint, stop);
        Err(PipeError::Unsupported)
    }
}

impl PipeListener {
    /// Waits for the next client and returns its connection.
    ///
    /// It waits on the anchor with no deadline, until a client connects or the
    /// stop signal is stopped. A client that connected before the call, and
    /// one that connected and has left already, count as connected; the
    /// reader of the latter sees the end of the stream. It then creates the
    /// next instance, which takes the anchor's place, before it returns the
    /// old one as the connection, so the name never lacks an instance. The
    /// anchor listens until a client connects to it. From then until the next
    /// instance is made no instance listens, and none can be made while
    /// [`MAX_ACTIVE_CONNECTIONS`](super::pipe_model::MAX_ACTIVE_CONNECTIONS)
    /// connections are open.
    ///
    /// After an error the listener stays usable. A client that has connected
    /// keeps its place, and the next call creates the instance to take the
    /// anchor's place without waiting for another.
    ///
    /// # Errors
    ///
    /// [`PipeError::Unsupported`] off Windows. On Windows,
    /// [`PipeError::Stopped`] once the stop signal is stopped,
    /// [`PipeError::Busy`] when the instance limit leaves no room for the next
    /// instance because
    /// [`MAX_ACTIVE_CONNECTIONS`](super::pipe_model::MAX_ACTIVE_CONNECTIONS)
    /// connections are open,
    /// [`PipeError::AccessDenied`] when Windows refuses the next instance,
    /// [`PipeError::BrokenPipe`] when the wait for a client ends with one of the
    /// codes of a closed peer, apart from `ERROR_NO_DATA`, which is that of a
    /// client that has left already, or the error a Win32 call failed with.
    pub fn accept(&mut self) -> Result<PipeConnection, PipeError> {
        #[cfg(windows)]
        {
            if self.stop.is_stopped() {
                return Err(PipeError::Stopped);
            }
            // Each closure borrows only the fields it reads, apart from the
            // state that `accept_next` changes.
            let wait_for_client = || {
                run_overlapped(&self.anchor, Transfer::Connect, None, Some(&self.stop))
                    .map(|_moved| ())
            };
            let create_next = || create_instance(&self.name, &self.sddl, false);
            let accepted = accept_next(&mut self.state, wait_for_client, create_next);
            let next = accepted.map_err(|end| match end {
                AcceptEnd::Connect(end) => io_end_error("ConnectNamedPipe", end),
                AcceptEnd::Create(error) => error,
            })?;
            // The new instance listens in the anchor's place before the old
            // one, with its client, is handed out.
            let connected = std::mem::replace(&mut self.anchor, next);
            Ok(PipeConnection {
                handle: connected,
                lines: LineAccumulator::new(MAX_FRAME_BYTES),
            })
        }
        #[cfg(not(windows))]
        {
            // Off Windows there is no pipe to accept a client on.
            Err(PipeError::Unsupported)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    use std::convert::Infallible;
    #[cfg(windows)]
    use std::ffi::OsString;
    #[cfg(windows)]
    use std::os::windows::ffi::OsStringExt as _;
    #[cfg(windows)]
    use std::sync::mpsc;
    #[cfg(windows)]
    use std::thread;
    use std::time::Duration;

    #[cfg(windows)]
    use windows_sys::Win32::Foundation::{GetHandleInformation, HANDLE_FLAG_INHERIT};
    #[cfg(windows)]
    use windows_sys::Win32::Storage::FileSystem::SECURITY_DELEGATION;
    #[cfg(windows)]
    use windows_sys::Win32::System::Threading::GetThreadIOPendingFlag;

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
        for make_missing in [false, true] {
            assert!(
                matches!(
                    open_serve_dir(Path::new("/"), make_missing),
                    Err(PipeError::Unsupported)
                ),
                "a serve directory is refused off Windows, with make_missing {make_missing}"
            );
        }
        let endpoint = PipeEndpoint::parse_local(r"\\.\pipe\upstroke-capacity-serve-test")
            .expect("the name is a local pipe name");
        assert!(
            matches!(
                connect(&endpoint, Duration::from_secs(1)),
                Err(PipeError::Unsupported)
            ),
            "a connect is refused off Windows"
        );
        assert!(
            matches!(listen(&endpoint, &signal), Err(PipeError::Unsupported)),
            "a listen is refused off Windows"
        );
        // Off Windows a listener has no field, so a literal makes one.
        let mut listener = PipeListener {};
        assert!(
            matches!(listener.accept(), Err(PipeError::Unsupported)),
            "an accept is refused off Windows"
        );
    }

    #[test]
    fn a_listener_may_move_to_another_thread() {
        // Compiles only for a type that may move to another thread, which the
        // listener is with no `unsafe impl`.
        fn movable<T: Send>() {}
        movable::<PipeListener>();
    }

    #[test]
    fn a_label_is_read_only_from_a_list_that_is_there() {
        // Stands for the list. `labels_in` only hands it on, so it need not be
        // a pointer.
        const LIST: u32 = 0x5AC1;

        // The label of low integrity, `S-1-16-4096`.
        let low = || {
            vec![AceView {
                kind: AceKind::Label { policy: 0x1 },
                sid: vec![1, 1, 0, 0, 0, 0, 0, 16, 0, 0x10, 0, 0],
            }]
        };
        let call_failed = || PipeError::Os {
            operation: "GetSecurityDescriptorSacl",
            code: 1338,
        };
        let reader_failed = || PipeError::Os {
            operation: "GetAce",
            code: 1336,
        };

        // What the row is, what the call returned, what it wrote for "present",
        // what the reader answers, whether the reader is called, and the whole
        // answer.
        let rows = [
            (
                "the call failed and says present",
                0,
                1,
                Ok(low()),
                false,
                Err(call_failed()),
            ),
            (
                "the call failed and says not present",
                0,
                0,
                Ok(low()),
                false,
                Err(call_failed()),
            ),
            (
                "the list is not present",
                1,
                0,
                Ok(low()),
                false,
                Ok(Vec::new()),
            ),
            (
                "the list is present and has the low label",
                1,
                1,
                Ok(low()),
                true,
                Ok(low()),
            ),
            (
                "the list is present and cannot be read",
                1,
                1,
                Err(reader_failed()),
                true,
                Err(reader_failed()),
            ),
        ];
        for (what, returned, present, reads, reader_called, expected) in rows {
            let mut called = false;
            let answer = labels_in(returned, present, LIST, call_failed, |list| {
                called = true;
                assert_eq!(list, LIST, "the reader gets the list itself: {what}");
                reads
            });
            assert_eq!(
                called, reader_called,
                "whether the list is handed to the reader: {what}"
            );
            // `PipeError` has no equality, so the text of the answers is
            // compared.
            assert_eq!(
                format!("{answer:?}"),
                format!("{expected:?}"),
                "the labels, or the error: {what}"
            );
        }
    }

    /// Checks that `answer`, which `what` gave, is the whole of `expected`.
    ///
    /// `PipeError` has no equality, so the text of the two is compared.
    #[track_caller]
    fn assert_whole_answer<T: std::fmt::Debug>(what: &str, answer: &T, expected: &T) {
        assert_eq!(format!("{answer:?}"), format!("{expected:?}"), "{what}");
    }

    #[test]
    fn only_a_name_that_was_looked_up_can_be_not_found() {
        // A call on an open handle, and a call that looks up a name.
        const ON_A_HANDLE: &str = "GetFinalPathNameByHandleW";
        const ON_A_NAME: &str = "CreateDirectoryW";

        let os = |operation: &'static str, code: u32| PipeError::Os { operation, code };
        let not_made = |code: u32| os("CreateNamedPipeW", code);
        let not_opened = |code: u32| OpenEnd::Failed(os("CreateFileW", code));
        let not_waited = |code: u32| Err(os("WaitNamedPipeW", code));

        // Each code, and the whole answer of `os_error`, `name_error`,
        // `instance_error`, `open_error` and `wait_end` for it.
        let rows = [
            (
                pipe_model::ERROR_FILE_NOT_FOUND,
                os(ON_A_HANDLE, pipe_model::ERROR_FILE_NOT_FOUND),
                PipeError::NotFound,
                not_made(pipe_model::ERROR_FILE_NOT_FOUND),
                OpenEnd::Failed(PipeError::NotFound),
                Ok(()),
            ),
            (
                pipe_model::ERROR_PATH_NOT_FOUND,
                os(ON_A_HANDLE, pipe_model::ERROR_PATH_NOT_FOUND),
                PipeError::NotFound,
                not_made(pipe_model::ERROR_PATH_NOT_FOUND),
                OpenEnd::Failed(PipeError::NotFound),
                Ok(()),
            ),
            (
                pipe_model::ERROR_ACCESS_DENIED,
                os(ON_A_HANDLE, pipe_model::ERROR_ACCESS_DENIED),
                PipeError::AccessDenied,
                PipeError::AccessDenied,
                OpenEnd::Failed(PipeError::Insecure {
                    reason: "the pipe refused access to this process".to_owned(),
                }),
                not_waited(pipe_model::ERROR_ACCESS_DENIED),
            ),
            (
                pipe_model::ERROR_BROKEN_PIPE,
                os(ON_A_HANDLE, pipe_model::ERROR_BROKEN_PIPE),
                os(ON_A_NAME, pipe_model::ERROR_BROKEN_PIPE),
                not_made(pipe_model::ERROR_BROKEN_PIPE),
                not_opened(pipe_model::ERROR_BROKEN_PIPE),
                not_waited(pipe_model::ERROR_BROKEN_PIPE),
            ),
            (
                pipe_model::ERROR_SEM_TIMEOUT,
                os(ON_A_HANDLE, pipe_model::ERROR_SEM_TIMEOUT),
                os(ON_A_NAME, pipe_model::ERROR_SEM_TIMEOUT),
                not_made(pipe_model::ERROR_SEM_TIMEOUT),
                not_opened(pipe_model::ERROR_SEM_TIMEOUT),
                Ok(()),
            ),
            (
                pipe_model::ERROR_PIPE_BUSY,
                os(ON_A_HANDLE, pipe_model::ERROR_PIPE_BUSY),
                os(ON_A_NAME, pipe_model::ERROR_PIPE_BUSY),
                PipeError::Busy,
                OpenEnd::Busy,
                not_waited(pipe_model::ERROR_PIPE_BUSY),
            ),
            (
                pipe_model::ERROR_NO_DATA,
                os(ON_A_HANDLE, pipe_model::ERROR_NO_DATA),
                os(ON_A_NAME, pipe_model::ERROR_NO_DATA),
                not_made(pipe_model::ERROR_NO_DATA),
                not_opened(pipe_model::ERROR_NO_DATA),
                not_waited(pipe_model::ERROR_NO_DATA),
            ),
            (
                pipe_model::ERROR_PIPE_NOT_CONNECTED,
                os(ON_A_HANDLE, pipe_model::ERROR_PIPE_NOT_CONNECTED),
                os(ON_A_NAME, pipe_model::ERROR_PIPE_NOT_CONNECTED),
                not_made(pipe_model::ERROR_PIPE_NOT_CONNECTED),
                not_opened(pipe_model::ERROR_PIPE_NOT_CONNECTED),
                not_waited(pipe_model::ERROR_PIPE_NOT_CONNECTED),
            ),
        ];
        for (code, on_a_handle, on_a_name, instance, open, wait) in rows {
            assert_whole_answer(
                &format!("a call on an open handle that fails with {code}"),
                &os_error(ON_A_HANDLE, code),
                &on_a_handle,
            );
            assert_whole_answer(
                &format!("a call that looks up a name and fails with {code}"),
                &name_error(ON_A_NAME, code),
                &on_a_name,
            );
            assert_whole_answer(
                &format!("the making of a pipe instance that fails with {code}"),
                &instance_error(code),
                &instance,
            );
            assert_whole_answer(
                &format!("the open of a pipe that fails with {code}"),
                &open_error(code),
                &open,
            );
            assert_whole_answer(
                &format!("the wait for a free instance that fails with {code}"),
                &wait_end(code),
                &wait,
            );
        }
    }

    #[test]
    fn an_operation_that_ended_keeps_its_call_and_its_code() {
        const OPERATION: &str = "ReadFile";

        let os = |operation: &'static str, code: u32| PipeError::Os { operation, code };

        // Each way an overlapped read ends without bytes, and the whole answer
        // for it.
        let rows = [
            (
                IoEnd::Win32(pipe_model::ERROR_FILE_NOT_FOUND),
                os(OPERATION, pipe_model::ERROR_FILE_NOT_FOUND),
            ),
            (
                IoEnd::Win32(pipe_model::ERROR_PATH_NOT_FOUND),
                os(OPERATION, pipe_model::ERROR_PATH_NOT_FOUND),
            ),
            (
                IoEnd::Win32(pipe_model::ERROR_ACCESS_DENIED),
                os(OPERATION, pipe_model::ERROR_ACCESS_DENIED),
            ),
            (
                IoEnd::Win32(pipe_model::ERROR_BROKEN_PIPE),
                PipeError::BrokenPipe,
            ),
            (
                IoEnd::Win32(pipe_model::ERROR_SEM_TIMEOUT),
                os(OPERATION, pipe_model::ERROR_SEM_TIMEOUT),
            ),
            (
                IoEnd::Win32(pipe_model::ERROR_PIPE_BUSY),
                os(OPERATION, pipe_model::ERROR_PIPE_BUSY),
            ),
            (
                IoEnd::Win32(pipe_model::ERROR_NO_DATA),
                PipeError::BrokenPipe,
            ),
            (
                IoEnd::Win32(pipe_model::ERROR_PIPE_NOT_CONNECTED),
                PipeError::BrokenPipe,
            ),
            (IoEnd::TimedOut, PipeError::TimedOut),
            (IoEnd::Stopped, PipeError::Stopped),
            (
                IoEnd::WaitFailed(pipe_model::ERROR_ACCESS_DENIED),
                os("WaitForMultipleObjects", pipe_model::ERROR_ACCESS_DENIED),
            ),
            (
                IoEnd::EventFailed(pipe_model::ERROR_ACCESS_DENIED),
                os("CreateEventW", pipe_model::ERROR_ACCESS_DENIED),
            ),
        ];
        for (end, expected) in rows {
            assert_whole_answer(
                &format!("a read that ended as {end:?}"),
                &io_end_error(OPERATION, end),
                &expected,
            );
        }
    }

    #[test]
    fn a_refusal_names_what_was_refused() {
        assert_eq!(
            insecure("the volume of the serve directory keeps no access lists").to_string(),
            "refused, because it may not be private to this user: the volume of the serve \
             directory keeps no access lists",
            "the refusal of a volume names the volume and no pipe"
        );
        assert_eq!(
            PipeError::NotFound.to_string(),
            "nothing of that name exists",
            "a missing name can be a pipe's or a directory's"
        );
        let OpenEnd::Failed(refused) = open_error(pipe_model::ERROR_ACCESS_DENIED) else {
            panic!("a refused access ends the open of a pipe");
        };
        assert_eq!(
            refused.to_string(),
            "refused, because it may not be private to this user: the pipe refused access to \
             this process",
            "a refused access does not say who serves the pipe"
        );
    }

    /// The production source files under `src`, by repository-relative path,
    /// read as the parent module's census reads its sources: every `.rs` file,
    /// walked in sorted order. A whole-file test module is left out, because
    /// all of it is test code; [`reaches_win_pipe`] removes the rest of the
    /// test code.
    fn production_sources() -> Vec<(String, String)> {
        fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
            let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
                .expect("a source directory lists")
                .map(|entry| entry.expect("a directory entry").path())
                .collect();
            entries.sort();
            for path in entries {
                if path.is_dir() {
                    walk(&path, out);
                } else if path.extension().is_some_and(|extension| extension == "rs") {
                    out.push(path);
                }
            }
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let source_root = root.join("src");
        let mut files = Vec::new();
        walk(&source_root, &mut files);
        let test_modules =
            crate::effects::census_domain::whole_file_test_modules(&source_root, &files, 13);
        files
            .iter()
            .filter(|path| !test_modules.contains(*path))
            .map(|path| {
                let relative = path
                    .strip_prefix(root)
                    .expect("a file under the root")
                    .to_string_lossy()
                    .replace('\\', "/");
                let source = std::fs::read_to_string(path).expect("a source file reads");
                (relative, source)
            })
            .collect()
    }

    /// The files, apart from this one, whose code names the `win_pipe` module
    /// once [`crate::effects::production_code`] has blanked their comments,
    /// their strings and their test-only items.
    fn reaches_win_pipe(sources: &[(String, String)]) -> Vec<&str> {
        const MODULE: &str = "win_pipe";
        sources
            .iter()
            .filter(|(path, _)| path != "src/capacity_serve/win_pipe.rs")
            .filter(|(_, source)| {
                let code = crate::effects::production_code(source);
                code.match_indices(MODULE).any(|(at, _)| {
                    let before = code.get(..at).and_then(|s| s.chars().next_back());
                    let after = code.get(at + MODULE.len()..).and_then(|s| s.chars().next());
                    let bounded =
                        |c: Option<char>| c.is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
                    bounded(before) && bounded(after)
                })
            })
            .map(|(path, _)| path.as_str())
            .collect()
    }

    #[test]
    fn only_capacity_serve_reaches_win_pipe() {
        let sources = production_sources();
        assert!(
            sources.len() > 150,
            "only {} production source files were read; the census is measuring nothing",
            sources.len()
        );
        for required in [
            "src/lib.rs",
            "src/main.rs",
            "src/capacity_serve.rs",
            "src/capacity_serve/win_pipe.rs",
        ] {
            assert!(
                sources.iter().any(|(path, _)| path == required),
                "`{required}` is not in the census's domain"
            );
        }
        assert_eq!(
            reaches_win_pipe(&sources),
            vec!["src/capacity_serve.rs"],
            "the Win32 half of the pipe transport is reached through its parent module alone, \
             which declares it; nothing else in production code may name `win_pipe`"
        );

        // The search itself, on texts small enough to read at a glance.
        let named = [(
            "src/engine/coordinator.rs".to_owned(),
            "fn f() { let _ = crate::capacity_serve::win_pipe::connect; }\n".to_owned(),
        )];
        assert_eq!(
            reaches_win_pipe(&named),
            vec!["src/engine/coordinator.rs"],
            "a text that names the module is found"
        );
        let in_a_comment = [(
            "src/engine/coordinator.rs".to_owned(),
            "// win_pipe is the Windows half of the transport\nfn f() {}\n".to_owned(),
        )];
        assert!(
            reaches_win_pipe(&in_a_comment).is_empty(),
            "a text that names the module only in a comment is not found"
        );
        let elsewhere = [
            (
                "src/engine/resume.rs".to_owned(),
                "const S: &str = \"src/capacity_serve/win_pipe.rs\";\n".to_owned(),
            ),
            (
                "src/engine/prose.rs".to_owned(),
                "#[cfg(test)]\nmod tests {\n    use crate::capacity_serve::win_pipe;\n}\n"
                    .to_owned(),
            ),
            (
                "src/engine/helper.rs".to_owned(),
                "fn win_pipe_helper() {}\n".to_owned(),
            ),
            (
                "src/capacity_serve/win_pipe.rs".to_owned(),
                "fn f() { let _ = super::win_pipe::connect; }\n".to_owned(),
            ),
        ];
        assert!(
            reaches_win_pipe(&elsewhere).is_empty(),
            "a string, test code, a longer identifier and this file itself are not found"
        );
    }

    /// How long one read, write or connect of a test may take, and how long a
    /// test waits for the work of a thread to be over.
    #[cfg(windows)]
    const TEST_DEADLINE: Duration = Duration::from_secs(10);

    /// A thread that runs work for a test, and the one owner of that thread.
    ///
    /// [`TestThread::answer`] uses the owner up and gives what the work
    /// returned. An owner dropped before that, as when its test unwinds, stops
    /// the signal and joins the thread. So no thread outlives its owner, and a
    /// panic of the thread fails the test.
    ///
    /// A join while the work still runs relies on this: every wait of the work
    /// ends at a deadline of its own or when `stop` stops. Such a join can hang
    /// only when a stop does not end a wait, which is a defect in the cancelling
    /// itself, and then the time limit of the job that runs the tests ends it.
    #[cfg(windows)]
    struct TestThread<T> {
        /// The signal that ends the waits of the work.
        stop: StopSignal,
        /// The thread, which returns the work's answer. `None` once it is
        /// joined.
        worker: Option<thread::JoinHandle<T>>,
        /// The receiving end of a channel that nothing is sent on. The thread
        /// holds the sending end until the work has returned or panicked, and
        /// a receive ends then.
        over: mpsc::Receiver<Infallible>,
    }

    #[cfg(windows)]
    impl<T> TestThread<T> {
        /// Runs `work` on a new thread. `stop` is the signal that ends the waits
        /// of `work`.
        fn new<F>(stop: &StopSignal, work: F) -> Self
        where
            T: Send + 'static,
            F: FnOnce() -> T + Send + 'static,
        {
            let (working, over) = mpsc::channel();
            let worker = thread::spawn(move || {
                // Dropped once the work is over, whether it returned or
                // panicked.
                let _working = working;
                work()
            });
            Self {
                stop: stop.clone(),
                worker: Some(worker),
                over,
            }
        }

        /// Waits until [`TEST_DEADLINE`] for the work to be over, joins the
        /// thread and gives the work's answer.
        ///
        /// Work that is over in time leaves the signal alone, because the test
        /// goes on with it. When the work is late, the signal is stopped before
        /// the join, and the test fails for the lateness, whatever the thread
        /// does after the stop. When work that was in time panicked, the test
        /// fails with that panic.
        #[track_caller]
        fn answer(mut self) -> T {
            let late =
                self.over.recv_timeout(TEST_DEADLINE) == Err(mpsc::RecvTimeoutError::Timeout);
            if late {
                // The owner still holds the thread here, so when the stop fails,
                // the owner's drop joins it.
                self.stop
                    .stop()
                    .expect("the signal of a thread that did not answer in time is stopped");
            }
            let worker = self.worker.take().expect("the thread is not joined yet");
            let joined = worker.join();
            assert!(!late, "the thread did not answer in time");
            match joined {
                Ok(answer) => answer,
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }

        /// Waits until Windows says that the thread has an operation pending
        /// that it issued. The test fails when the thread has finished instead,
        /// or when [`TEST_DEADLINE`] passes first.
        fn wait_until_pending(&self) {
            // How long to wait before Windows is asked again.
            const PAUSE: Duration = Duration::from_millis(5);

            let worker = self.worker.as_ref().expect("the thread is not joined yet");
            let deadline = Deadline::from_now(TEST_DEADLINE);
            loop {
                assert!(
                    !worker.is_finished(),
                    "the thread finished before it was seen with an operation pending"
                );
                let mut pending = 0;
                // SAFETY: `worker` is borrowed from `self`, which owns the
                // thread's handle and keeps it open for the whole call even if
                // the thread ends, and `pending` is a writable local that
                // outlives the call, which writes only to it.
                let asked = unsafe { GetThreadIOPendingFlag(worker.as_raw_handle(), &mut pending) };
                assert_ne!(
                    asked,
                    0,
                    "Windows says whether the thread has an operation pending: {}",
                    last_error("GetThreadIOPendingFlag")
                );
                if pending != 0 {
                    break;
                }
                assert_ne!(
                    deadline.remaining_ms(),
                    0,
                    "the thread has an operation pending before the deadline"
                );
                thread::sleep(PAUSE);
            }
        }
    }

    #[cfg(windows)]
    impl<T> Drop for TestThread<T> {
        fn drop(&mut self) {
            let Some(worker) = self.worker.take() else {
                return;
            };
            let stopped = self.stop.stop();
            let joined = worker.join();
            // A test that unwinds is failing already, and a second panic would
            // abort the process.
            if thread::panicking() {
                return;
            }
            if let Err(panic) = joined {
                std::panic::resume_unwind(panic);
            }
            stopped.expect("the thread's signal is stopped");
        }
    }

    /// A serve directory created in a scratch tree tagged `tag`, and the tree
    /// it lives in, which must outlive it.
    #[cfg(windows)]
    fn fresh_serve_dir(tag: &str) -> (crate::rundir::scratch_tree::ScratchTree, ServeDir) {
        let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), tag)
            .expect("a scratch tree is acquired");
        let served = open_serve_dir(&tree.path().join("serve"), true)
            .expect("the directory is created and opened");
        (tree, served)
    }

    /// A listener on `served`'s pipe, a client connected to it and the server's
    /// end of that connection.
    ///
    /// The client connects before the accept, so the accept finds it waiting
    /// and returns at once, with no thread.
    #[cfg(windows)]
    fn connected_pair(
        served: &ServeDir,
        stop: &StopSignal,
    ) -> (PipeListener, PipeConnection, PipeConnection) {
        let mut listener = listen(served.endpoint(), stop).expect("the pipe is listened on");
        let client = connect(served.endpoint(), TEST_DEADLINE).expect("the client connects");
        let server = listener.accept().expect("the listener accepts the client");
        (listener, client, server)
    }

    #[cfg(windows)]
    #[test]
    fn a_line_goes_each_way_over_the_pipe() {
        let (_tree, served) = fresh_serve_dir("pipe-line-each-way");
        let stop = StopSignal::create().expect("a stop signal is created");
        let (_listener, mut client, mut server) = connected_pair(&served, &stop);

        client
            .send_line(b"ping\n", TEST_DEADLINE, None)
            .expect("the client writes a line");
        assert_eq!(
            server
                .receive_line(TEST_DEADLINE, Some(&stop))
                .expect("the server reads"),
            ReadLine::Line(b"ping".to_vec()),
            "the server reads the client's line"
        );
        server
            .send_line(b"pong\n", TEST_DEADLINE, Some(&stop))
            .expect("the server writes a line");
        assert_eq!(
            client
                .receive_line(TEST_DEADLINE, None)
                .expect("the client reads"),
            ReadLine::Line(b"pong".to_vec()),
            "the client reads the server's line"
        );

        drop(client);
        assert_eq!(
            server
                .receive_line(TEST_DEADLINE, Some(&stop))
                .expect("the server reads"),
            ReadLine::Eof { partial: false },
            "the server sees the client close between two lines"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_second_listener_on_the_same_name_is_refused() {
        let (_tree, served) = fresh_serve_dir("pipe-listen-twice");
        let stop = StopSignal::create().expect("a stop signal is created");
        let first = listen(served.endpoint(), &stop).expect("the first listener is made");
        assert!(
            matches!(
                listen(served.endpoint(), &stop),
                Err(PipeError::AccessDenied)
            ),
            "a second listener on the same name is refused"
        );

        drop(first);
        let _again = listen(served.endpoint(), &stop)
            .expect("once the first listener is dropped, a new one is made");
    }

    #[cfg(windows)]
    #[test]
    fn two_lines_in_one_write_are_read_one_by_one() {
        let (_tree, served) = fresh_serve_dir("pipe-two-lines");
        let stop = StopSignal::create().expect("a stop signal is created");
        let (_listener, mut client, mut server) = connected_pair(&served, &stop);

        client
            .send_line(b"first\nsecond\n", TEST_DEADLINE, None)
            .expect("the client writes two lines at once");
        for expected in [&b"first"[..], &b"second"[..]] {
            assert_eq!(
                server
                    .receive_line(TEST_DEADLINE, Some(&stop))
                    .expect("the server reads"),
                ReadLine::Line(expected.to_vec()),
                "the server reads the lines in order, one at a time"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn connecting_to_a_name_nobody_serves_is_not_found() {
        let tree =
            crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "pipe-connect-missing")
                .expect("a scratch tree is acquired");
        let served = open_serve_dir(&tree.path().join("serve"), true)
            .expect("the directory is created and opened");
        assert!(
            matches!(
                connect(served.endpoint(), Duration::from_secs(5)),
                Err(PipeError::NotFound)
            ),
            "a pipe nobody serves is not found"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_missing_directory_is_not_found() {
        let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "serve-dir-missing")
            .expect("a scratch tree is acquired");

        let leaf = tree.path().join("absent");
        assert!(
            matches!(open_serve_dir(&leaf, false), Err(PipeError::NotFound)),
            "a missing directory is not found"
        );

        let below = tree.path().join("absent").join("serve");
        assert!(
            matches!(open_serve_dir(&below, false), Err(PipeError::NotFound)),
            "a directory whose parent is missing is not found"
        );

        assert!(
            matches!(
                open_serve_dir(Path::new("serve"), false),
                Err(PipeError::Insecure { .. })
            ),
            "a relative path is refused"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_file_and_a_directory_link_are_refused() {
        let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "serve-dir-refused")
            .expect("a scratch tree is acquired");

        let file = tree.path().join("file");
        std::fs::write(&file, b"not a directory").expect("the file is written");
        let refusal = open_serve_dir(&file, false).expect_err("a file is refused");
        assert!(
            matches!(
                &refusal,
                PipeError::Insecure { reason }
                    if reason == "the serve directory is not a directory"
            ),
            "a file is refused because it is not a directory: {refusal:?}"
        );

        let target = tree.path().join("target");
        std::fs::create_dir(&target).expect("the link's target is created");
        // The link is a junction, which any account may make.
        let link = tree.path().join("link");
        crate::workspace_manager::fixture::link_directory(&target, &link);
        let refusal = open_serve_dir(&link, false).expect_err("a link to a directory is refused");
        crate::workspace_manager::fixture::unlink_directory(&link);
        assert!(
            matches!(
                &refusal,
                PipeError::Insecure { reason }
                    if reason == "the serve directory is a link, a junction or a mount point"
            ),
            "a link to a directory is refused because it is a link: {refusal:?}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_directory_link_is_refused_however_its_path_ends() {
        let tree =
            crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "serve-dir-link-ends")
                .expect("a scratch tree is acquired");
        let present = tree.path().join("present");
        let missing = tree.path().join("missing");
        let to_present = tree.path().join("to-present");
        let to_missing = tree.path().join("to-missing");
        for (target, link) in [(&present, &to_present), (&missing, &to_missing)] {
            std::fs::create_dir(target).expect("the link's target is created");
            crate::workspace_manager::fixture::link_directory(target, link);
        }
        std::fs::remove_dir(&missing).expect("the second link's target is removed");

        // Every answer is kept until both links are gone, so that a check that
        // fails leaves no link in the tree.
        let mut answers = Vec::new();
        for (target, link) in [
            ("a target that is there", &to_present),
            ("a missing target", &to_missing),
        ] {
            for ending in ["", r"\", "/", r"\\"] {
                // Plain text, because `Path::join` can rewrite a path.
                let mut path = link.as_os_str().to_os_string();
                path.push(ending);
                for make_missing in [false, true] {
                    let answer = open_serve_dir(Path::new(&path), make_missing);
                    answers.push((target, ending, make_missing, answer));
                }
            }
        }
        crate::workspace_manager::fixture::unlink_directory(&to_present);
        crate::workspace_manager::fixture::unlink_directory(&to_missing);

        for (target, ending, make_missing, answer) in answers {
            assert!(
                matches!(
                    &answer,
                    Err(PipeError::Insecure { reason })
                        if reason == "the serve directory is a link, a junction or a mount point"
                ),
                "a link to {target}, spelled with {ending:?} after its path, is refused because \
                 it is a link, with make_missing {make_missing}: {answer:?}"
            );
        }
        assert!(
            crate::rundir::scratch_tree::proves_absent(&missing),
            "the missing target is still missing"
        );
        assert_eq!(
            std::fs::read_dir(&present)
                .expect("the other target is still a directory")
                .count(),
            0,
            "the other target is still empty"
        );
    }

    /// The binary form of `S-1-16-4096`, low integrity, which `LW` names.
    #[cfg(windows)]
    const LOW_INTEGRITY_SID: [u8; 12] = [1, 1, 0, 0, 0, 0, 0, 16, 0x00, 0x10, 0, 0];

    /// The binary form of `S-1-16-8192`, medium integrity, which `ME` names.
    #[cfg(windows)]
    const MEDIUM_INTEGRITY_SID: [u8; 12] = [1, 1, 0, 0, 0, 0, 0, 16, 0x00, 0x20, 0, 0];

    /// The integrity label of the level `level_sid` with the bits `policy` in
    /// its mask.
    #[cfg(windows)]
    fn integrity_label(level_sid: &[u8], policy: u32) -> AceView {
        AceView {
            kind: AceKind::Label { policy },
            sid: level_sid.to_vec(),
        }
    }

    /// `sddl`, the text of a descriptor, without the integrity label at its end,
    /// so that an entry of the access list or another label can be put behind
    /// it. The test fails when the text has no label to take off.
    #[cfg(windows)]
    #[track_caller]
    fn without_label(sddl: &str) -> &str {
        let (rest, _label) = sddl
            .split_once("S:(ML;")
            .expect("the text has an integrity label to take off");
        rest
    }

    /// The owner, the access list and the integrity labels of the directory or
    /// the file at `path`, read through a handle of its own.
    #[cfg(windows)]
    fn security_of(path: &Path) -> SecurityView {
        let wide = WidePath::checked(path).expect("the path is absolute and holds no NUL");
        let opened = open_directory(&wide).expect("the directory or the file is opened");
        read_security(&opened, SE_FILE_OBJECT).expect("its security is read")
    }

    /// Makes the directory at `path` with the descriptor that `sddl` describes.
    #[cfg(windows)]
    fn make_directory_with(path: &Path, sddl: &str) {
        let open = OwnerOnly::from_sddl(sddl).expect("the descriptor is made");
        let wide = WidePath::checked(path).expect("the path is absolute and holds no NUL");
        // SAFETY: `wide` is a path in UTF-16 that its NUL ends, and `open` lends
        // attributes that point at its descriptor; both outlive the call, which
        // only reads them.
        let created = unsafe { CreateDirectoryW(wide.as_ptr(), open.attributes()) };
        assert_ne!(created, 0, "the directory is created");
    }

    #[cfg(windows)]
    #[test]
    fn a_created_directory_admits_only_the_user() {
        let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "serve-dir-created")
            .expect("a scratch tree is acquired");
        // The parent is missing too, so it is created on the way.
        let dir = tree.path().join("parent").join("serve");

        let served = open_serve_dir(&dir, true).expect("the directory is created and opened");
        let user = current_user().expect("the current user is read");
        let view = security_of(&dir);
        assert_eq!(
            view.owner.as_deref(),
            Some(user.sid.as_slice()),
            "the user owns the directory"
        );
        assert!(view.dacl_present, "the directory has an access list");
        assert!(
            view.dacl_protected,
            "its access list is protected from inherited entries"
        );
        assert_eq!(
            view.aces,
            vec![AceView {
                kind: AceKind::Allow,
                sid: user.sid.clone(),
            }],
            "its access list has one entry, which allows the user"
        );
        let own_label = vec![integrity_label(&MEDIUM_INTEGRITY_SID, 0x7)];
        assert_eq!(
            view.labels, own_label,
            "it has one label: medium, with no write up, no read up and no execute up"
        );

        // Of what is made inside, the label alone is judged: the owner and the
        // protected flag of the access list depend on who runs the test.
        let inner_dir = dir.join("inner");
        std::fs::create_dir(&inner_dir).expect("a directory is made inside");
        let inner_file = dir.join("file");
        std::fs::write(&inner_file, b"inside").expect("a file is made inside");
        for (what, inner) in [("directory", &inner_dir), ("file", &inner_file)] {
            assert_eq!(
                security_of(inner).labels,
                own_label,
                "a {what} made inside inherits that one label"
            );
        }

        let reopened =
            open_serve_dir(&dir, false).expect("the directory opens without make_missing");
        let recreated = open_serve_dir(&dir, true).expect("the directory opens with make_missing");
        assert_eq!(
            reopened.endpoint(),
            served.endpoint(),
            "an open without make_missing names the same pipe"
        );
        assert_eq!(
            recreated.endpoint(),
            served.endpoint(),
            "an open with make_missing names the same pipe"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_new_directory_has_its_own_label_and_not_its_parents() {
        let tree =
            crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "serve-dir-parent-label")
                .expect("a scratch tree is acquired");
        let user = current_user().expect("the current user is read");
        let sid = sid_text(&user).expect("the user's identifier has text");
        let own_text = pipe_model::owner_only_dir_sddl(&sid);
        let owner_only = without_label(&own_text);

        // The name of each parent, the text of its label, which its children
        // inherit, and that label as a child has it. The second text is the
        // first one and asks for the mark of automatic inheritance too.
        let parents = [
            (
                "medium",
                "S:(ML;OICI;NR;;;ME)",
                integrity_label(&MEDIUM_INTEGRITY_SID, 0x2),
            ),
            (
                "medium-auto",
                "S:AI(ML;OICI;NR;;;ME)",
                integrity_label(&MEDIUM_INTEGRITY_SID, 0x2),
            ),
            (
                "low",
                "S:(ML;OICI;NW;;;LW)",
                integrity_label(&LOW_INTEGRITY_SID, 0x1),
            ),
        ];
        for (name, label_text, parents_label) in parents {
            let parent = tree.path().join(name);
            make_directory_with(&parent, &format!("{owner_only}{label_text}"));

            let plain = parent.join("plain");
            let made = std::fs::create_dir(&plain);
            assert!(
                made.is_ok(),
                "the standard library makes a directory in a parent whose text asks for \
                 {label_text}: {made:?}"
            );
            assert_eq!(
                security_of(&plain).labels,
                vec![parents_label],
                "a parent whose text asks for {label_text} passes exactly that label on"
            );

            let serve = parent.join("serve");
            let opened = open_serve_dir(&serve, true);
            assert!(
                opened.is_ok(),
                "a serve directory made in a parent whose text asks for {label_text} is \
                 accepted: {opened:?}"
            );
            assert_eq!(
                security_of(&serve).labels,
                vec![integrity_label(&MEDIUM_INTEGRITY_SID, 0x7)],
                "a serve directory made in a parent whose text asks for {label_text} has its own \
                 label alone"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_directory_open_to_others_is_refused_and_left_alone() {
        // The binary form of `S-1-1-0`, Everyone, which `WD` names.
        const EVERYONE_SID: [u8; 12] = [1, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0];

        let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "serve-dir-open")
            .expect("a scratch tree is acquired");
        let dir = tree.path().join("serve");
        let user = current_user().expect("the current user is read");
        let sid = sid_text(&user).expect("the user's identifier has text");
        make_directory_with(
            &dir,
            &format!(
                "{}(A;OICI;FR;;;WD)",
                without_label(&pipe_model::owner_only_dir_sddl(&sid))
            ),
        );

        let expected = vec![
            AceView {
                kind: AceKind::Allow,
                sid: user.sid.clone(),
            },
            AceView {
                kind: AceKind::Allow,
                sid: EVERYONE_SID.to_vec(),
            },
        ];
        assert_eq!(
            security_of(&dir).aces,
            expected,
            "the directory admits the user and everyone"
        );
        for make_missing in [true, false] {
            assert!(
                matches!(
                    open_serve_dir(&dir, make_missing),
                    Err(PipeError::Insecure { .. })
                ),
                "a directory open to everyone is refused, with make_missing {make_missing}"
            );
        }
        assert_eq!(
            security_of(&dir).aces,
            expected,
            "the refusals leave both entries of its access list in place"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_directory_below_medium_integrity_is_refused() {
        let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "serve-dir-low")
            .expect("a scratch tree is acquired");
        let dir = tree.path().join("serve");
        let user = current_user().expect("the current user is read");
        let sid = sid_text(&user).expect("the user's identifier has text");
        make_directory_with(
            &dir,
            &format!(
                "{}S:(ML;;NW;;;LW)",
                without_label(&pipe_model::owner_only_dir_sddl(&sid))
            ),
        );

        for make_missing in [true, false] {
            let refusal = open_serve_dir(&dir, make_missing)
                .expect_err("a directory of low integrity is refused");
            assert!(
                matches!(
                    &refusal,
                    PipeError::Insecure { reason }
                        if reason == "the directory's integrity label is below medium"
                ),
                "a directory of low integrity is refused for its label, with make_missing \
                 {make_missing}: {refusal:?}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_directory_whose_label_lets_programs_below_it_write_is_refused() {
        const REASON: &str =
            "the directory's integrity label does not keep programs below it from writing";

        let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "serve-dir-no-nw")
            .expect("a scratch tree is acquired");
        let dir = tree.path().join("serve");
        let user = current_user().expect("the current user is read");
        let sid = sid_text(&user).expect("the user's identifier has text");
        make_directory_with(
            &dir,
            &format!(
                "{}S:(ML;;NR;;;ME)",
                without_label(&pipe_model::owner_only_dir_sddl(&sid))
            ),
        );

        for make_missing in [true, false] {
            let refusal = open_serve_dir(&dir, make_missing)
                .expect_err("a directory whose label lacks no write up is refused");
            assert!(
                matches!(
                    &refusal,
                    PipeError::Insecure { reason } if reason == REASON
                ),
                "a directory of medium integrity without no write up is refused for its label, \
                 with make_missing {make_missing}: {refusal:?}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn one_directory_has_one_endpoint_however_it_is_spelled() {
        let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "serve-dir-spelled")
            .expect("a scratch tree is acquired");
        let dir = tree.path().join("serve");
        let served = open_serve_dir(&dir, true).expect("the directory is created and opened");

        // Two spellings with other case: `upper` has every ASCII letter of the path
        // in upper case, and `upper_last` those of the last name alone. NTFS
        // compares names without case, but a folder can be set to compare them with
        // case. Where only a folder further up does, `upper` need not name the
        // directory, and `upper_last` still does. Where the folder of the directory
        // itself does, neither names it.
        let upper_last = tree.path().join("SERVE");
        let upper: Vec<u16> = dir
            .as_os_str()
            .encode_wide()
            .map(|unit| {
                u8::try_from(unit).map_or(unit, |byte| u16::from(byte.to_ascii_uppercase()))
            })
            .collect();
        let upper = PathBuf::from(OsString::from_wide(&upper));
        // The path with `ending` after it as plain text.
        let ending_in = |ending: &str| {
            let mut path = dir.as_os_str().to_os_string();
            path.push(ending);
            PathBuf::from(path)
        };
        // A forward slash in place of every backslash.
        let slashed: Vec<u16> = dir
            .as_os_str()
            .encode_wide()
            .map(|unit| {
                if unit == u16::from(b'\\') {
                    u16::from(b'/')
                } else {
                    unit
                }
            })
            .collect();
        let slashed = PathBuf::from(OsString::from_wide(&slashed));

        let names_the_same_pipe = |spelling: &Path| {
            let opened = open_serve_dir(spelling, false).expect("another spelling opens it");
            assert_eq!(
                opened.endpoint(),
                served.endpoint(),
                "{} names the same pipe",
                spelling.display()
            );
        };
        for spelling in [ending_in(r"\"), ending_in("/"), ending_in(r"\\"), slashed] {
            names_the_same_pipe(&spelling);
        }
        // Whether a spelling with other case names anything is asked of the file
        // system, for each of the two, and not of the call under test.
        for spelling in [upper, upper_last] {
            match std::fs::metadata(&spelling) {
                Ok(_) => names_the_same_pipe(&spelling),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    let answer = open_serve_dir(&spelling, false);
                    assert!(
                        matches!(answer, Err(PipeError::NotFound)),
                        "{} names nothing and is not found: {answer:?}",
                        spelling.display()
                    );
                }
                Err(error) => panic!("{} cannot be looked up: {error}", spelling.display()),
            }
        }

        let other = open_serve_dir(&tree.path().join("other"), true)
            .expect("another directory is created and opened");
        assert_ne!(
            other.endpoint(),
            served.endpoint(),
            "another directory names another pipe"
        );
    }

    /// The whole reason a path is refused for when a part of it ends in a dot or
    /// a space.
    #[cfg(windows)]
    const DOT_OR_SPACE_REASON: &str =
        "a part of the serve directory's path ends in a dot or a space";

    /// The whole reason a path is refused for when it holds a colon other than
    /// the one of its drive letter.
    #[cfg(windows)]
    const COLON_REASON: &str = "a part of the serve directory's path holds a colon";

    /// Asks [`open_serve_dir`] to make the directory whose path is a scratch
    /// tree tagged `tag` with `rest` after it, and checks that it refuses the
    /// path as insecure, for exactly the reason `expected`, and has made
    /// nothing.
    ///
    /// `rest` is put after the tree's path as plain text, because `Path::join`
    /// can rewrite a path. It begins with a separator and `work`, so any
    /// directory that is made shows as `work` in the tree.
    #[cfg(windows)]
    fn refused_before_anything_is_made(tag: &str, rest: &str, expected: &str) {
        let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), tag)
            .expect("a scratch tree is acquired");
        let mut path = tree.path().as_os_str().to_os_string();
        path.push(rest);

        let refusal = open_serve_dir(Path::new(&path), true)
            .expect_err("a path that cannot name a serve directory safely is refused");
        assert!(
            matches!(
                &refusal,
                PipeError::Insecure { reason } if reason == expected
            ),
            "{rest:?} is refused because {expected}: {refusal:?}"
        );
        assert!(
            crate::rundir::scratch_tree::proves_absent(&tree.path().join("work")),
            "the refusal of {rest:?} leaves no directory `work` behind"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_parent_part_is_refused_before_anything_is_made() {
        refused_before_anything_is_made(
            "serve-dir-parent",
            r"\work\serve\scratch\..",
            DOT_OR_SPACE_REASON,
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_parent_part_after_forward_slashes_is_refused_before_anything_is_made() {
        refused_before_anything_is_made(
            "serve-dir-parent-slash",
            "/work/serve/scratch/..",
            DOT_OR_SPACE_REASON,
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_current_directory_part_is_refused_before_anything_is_made() {
        refused_before_anything_is_made(
            "serve-dir-dot-last",
            r"\work\serve\.",
            DOT_OR_SPACE_REASON,
        );
        refused_before_anything_is_made(
            "serve-dir-dot-middle",
            r"\work\.\serve",
            DOT_OR_SPACE_REASON,
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_last_part_of_dots_is_refused_before_anything_is_made() {
        refused_before_anything_is_made("serve-dir-dots", r"\work\serve\...", DOT_OR_SPACE_REASON);
    }

    #[cfg(windows)]
    #[test]
    fn a_last_part_of_spaces_is_refused_before_anything_is_made() {
        refused_before_anything_is_made("serve-dir-spaces", r"\work\serve\ ", DOT_OR_SPACE_REASON);
    }

    #[cfg(windows)]
    #[test]
    fn a_trailing_dot_is_refused_before_anything_is_made() {
        refused_before_anything_is_made(
            "serve-dir-trailing-dot",
            r"\work\serve.",
            DOT_OR_SPACE_REASON,
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_trailing_space_is_refused_before_anything_is_made() {
        refused_before_anything_is_made(
            "serve-dir-trailing-space",
            r"\work\serve ",
            DOT_OR_SPACE_REASON,
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_part_with_a_colon_is_refused_before_anything_is_made() {
        refused_before_anything_is_made("serve-dir-stream", r"\work\serve:stream", COLON_REASON);
        refused_before_anything_is_made(
            "serve-dir-index",
            r"\work\serve::$INDEX_ALLOCATION",
            COLON_REASON,
        );
        refused_before_anything_is_made(
            "serve-dir-stream-middle",
            r"\work\mid:stream\serve",
            COLON_REASON,
        );
    }

    /// Checks that [`WidePath::checked`] accepts `path` and holds exactly the
    /// UTF-16 text `expected` before its one NUL. No file is opened.
    ///
    /// The text is compared and never two `Path` values, whose comparison does
    /// not see the separator of a network share's root.
    #[cfg(windows)]
    #[track_caller]
    fn assert_held_as(path: &Path, expected: &str) {
        let held = WidePath::checked(path).expect("the path is accepted").0;
        let ended: Vec<u16> = expected.encode_utf16().chain(std::iter::once(0)).collect();
        assert_eq!(
            held,
            ended,
            "{} is held as {expected:?} and a NUL, not as {:?}",
            path.display(),
            String::from_utf16_lossy(&held)
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_separator_of_a_root_is_kept() {
        let held = [
            (r"C:\", r"C:\"),
            (r"\\host\share\", r"\\host\share\"),
            (r"\\?\C:\", r"\\?\C:\"),
            (
                r"\\?\Volume{00000000-0000-0000-0000-000000000000}\",
                r"\\?\Volume{00000000-0000-0000-0000-000000000000}\",
            ),
            (r"C:\work\", r"C:\work"),
            (r"\\host\share\work\", r"\\host\share\work"),
            (r"\\?\C:\work\", r"\\?\C:\work"),
            (
                r"\\?\Volume{00000000-0000-0000-0000-000000000000}\work\",
                r"\\?\Volume{00000000-0000-0000-0000-000000000000}\work",
            ),
        ];
        for (path, expected) in held {
            assert_held_as(Path::new(path), expected);
        }

        let parents = [
            (r"C:\work\", r"C:\"),
            (r"\\host\share\work\", r"\\host\share\"),
            (r"\\?\C:\work\", r"\\?\C:\"),
            (
                r"\\?\Volume{00000000-0000-0000-0000-000000000000}\work\",
                r"\\?\Volume{00000000-0000-0000-0000-000000000000}\",
            ),
        ];
        for (folder, root) in parents {
            let parent = Path::new(folder)
                .parent()
                .expect("a folder below a root has a parent");
            assert_held_as(parent, root);
        }
    }

    #[cfg(windows)]
    #[test]
    fn the_colon_of_a_drive_is_the_only_one_a_path_may_have() {
        // Each path, whether it holds a colon beside its drive letter's, and the
        // reason `WidePath::checked` refuses it for, if it does.
        let paths = [
            (r"C:\dir", false, None),
            (r"\\?\C:\dir", false, None),
            (
                r"\\?\Volume{00000000-0000-0000-0000-000000000000}\dir",
                false,
                None,
            ),
            (r"\\host\share:stream\dir", true, Some(COLON_REASON)),
            (r"\\?\UNC\host\share:stream\dir", true, Some(COLON_REASON)),
            // The dot of the device form is found before the colon.
            (r"\\.\pipe:x\dir", true, Some(DOT_OR_SPACE_REASON)),
            (r"C:\dir\name:stream", true, Some(COLON_REASON)),
            // `\\?\C:\dir` with a forward slash for each backslash.
            ("//?/C:/dir", true, Some(COLON_REASON)),
        ];
        for (path, another_colon, expected) in paths {
            let path = Path::new(path);
            assert_eq!(
                has_colon_beside_its_drive(path),
                another_colon,
                "whether {} holds a colon beside its drive letter's",
                path.display()
            );
            let refusal = match WidePath::checked(path) {
                Ok(_) => None,
                Err(PipeError::Insecure { reason }) => Some(reason),
                Err(error) => panic!("{} is refused as insecure: {error:?}", path.display()),
            };
            assert_eq!(
                refusal.as_deref(),
                expected,
                "the reason {} is refused for, if it is",
                path.display()
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn the_current_user_has_a_valid_identifier() {
        // The revision, the sub-authority count and the six bytes of the
        // identifier authority, then four bytes for each sub-authority.
        const FIXED_BYTES: usize = 8;
        const SUB_AUTHORITY_BYTES: usize = 4;

        let user = current_user().expect("the current user is read");
        assert_eq!(user.sid.first(), Some(&1), "the identifier has revision 1");
        let count = user
            .sid
            .get(1)
            .copied()
            .expect("the identifier has a sub-authority count");
        assert_eq!(
            user.sid.len(),
            FIXED_BYTES + usize::from(count) * SUB_AUTHORITY_BYTES,
            "the identifier's length matches its sub-authority count"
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

        let elsewhere = signal.clone();
        let seen = TestThread::new(&signal, move || elsewhere.is_stopped()).answer();
        assert!(seen, "a clone on another thread sees the stop");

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
        // name in `windows_sys::Win32::Foundation`, which is written with its
        // full path so that the effect policy's reader sees which item it is.
        macro_rules! same_names {
            ($($name:ident => $sdk:path),+ $(,)?) => {
                [$((stringify!($name), pipe_model::$name, $sdk)),+]
            };
        }
        let codes = same_names![
            ERROR_FILE_NOT_FOUND => windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND,
            ERROR_PATH_NOT_FOUND => windows_sys::Win32::Foundation::ERROR_PATH_NOT_FOUND,
            ERROR_ACCESS_DENIED => windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED,
            ERROR_BROKEN_PIPE => windows_sys::Win32::Foundation::ERROR_BROKEN_PIPE,
            ERROR_SEM_TIMEOUT => windows_sys::Win32::Foundation::ERROR_SEM_TIMEOUT,
            ERROR_PIPE_BUSY => windows_sys::Win32::Foundation::ERROR_PIPE_BUSY,
            ERROR_NO_DATA => windows_sys::Win32::Foundation::ERROR_NO_DATA,
            ERROR_PIPE_NOT_CONNECTED => windows_sys::Win32::Foundation::ERROR_PIPE_NOT_CONNECTED,
            ERROR_PIPE_CONNECTED => windows_sys::Win32::Foundation::ERROR_PIPE_CONNECTED,
            ERROR_OPERATION_ABORTED => windows_sys::Win32::Foundation::ERROR_OPERATION_ABORTED,
            ERROR_IO_PENDING => windows_sys::Win32::Foundation::ERROR_IO_PENDING,
        ];
        for (name, model, sdk) in codes {
            assert_eq!(model, sdk, "{name} is the code the Windows SDK gives it");
        }
    }

    #[cfg(windows)]
    #[test]
    fn every_instance_refuses_clients_on_other_machines() {
        assert_eq!(
            INSTANCE_MODE & PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_REJECT_REMOTE_CLIENTS,
            "the mode of every instance refuses clients on other machines"
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_client_lets_the_server_identify_it_and_no_more() {
        assert_eq!(
            CLIENT_OPEN_FLAGS & SECURITY_SQOS_PRESENT,
            SECURITY_SQOS_PRESENT,
            "the client's flags say that they hold a level, which Windows ignores otherwise"
        );
        // `SECURITY_DELEGATION`, the highest level, has every bit a level can
        // have, so it is the mask of them all.
        assert_eq!(
            CLIENT_OPEN_FLAGS & SECURITY_DELEGATION,
            SECURITY_IDENTIFICATION,
            "the level lets the server identify the client and never act as it"
        );
    }

    /// Checks that no child process inherits `handle`, which `what` names.
    #[cfg(windows)]
    #[track_caller]
    fn assert_not_inherited(what: &str, handle: &OwnedHandle) {
        let mut flags = 0;
        // SAFETY: `handle` owns a valid handle for the call, and `flags` is a
        // writable local that outlives the call, which writes only to it.
        let read = unsafe { GetHandleInformation(handle.as_raw_handle(), &mut flags) };
        assert_ne!(
            read,
            0,
            "Windows gives the flags of {what}: {}",
            last_error("GetHandleInformation")
        );
        assert_eq!(
            flags & HANDLE_FLAG_INHERIT,
            0,
            "no child process inherits {what}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn no_child_process_inherits_a_handle_of_the_transport() {
        let (_tree, served) = fresh_serve_dir("pipe-not-inherited");
        let stop = StopSignal::create().expect("a stop signal is created");
        let (listener, client, server) = connected_pair(&served, &stop);
        let event = manual_reset_event().expect("an event is created");

        for (what, handle) in [
            ("the serve directory's handle", &served._directory),
            ("the stop signal's event", &*stop.event),
            ("the listener's anchor", &listener.anchor),
            ("the client's handle", &client.handle),
            ("the server's handle", &server.handle),
            ("a manual-reset event", &event),
        ] {
            assert_not_inherited(what, handle);
        }
    }

    /// Five descriptors that a pipe the user must not trust may have, each with
    /// a name that says what is wrong with it and names a directory: the
    /// owner-only text with one more entry, which lets everyone read; the
    /// owner-only text without its protected flag `P`; the owner with no access
    /// list at all, which admits everyone to everything; the owner-only text
    /// with the integrity label of low, as a pipe has when it was made by a
    /// program of the same user that runs at low integrity; and the owner-only
    /// text with a label of medium that has no read up alone, so that the label
    /// does not keep programs below it from writing.
    ///
    /// The owner-only text is here that of the pipe without its label, so none
    /// of the five holds the pipe's own label.
    #[cfg(windows)]
    fn untrusted_pipe_descriptors(sid: &SidString) -> [(&'static str, String); 5] {
        let own_text = owner_only_pipe_sddl(sid);
        let owner_only = without_label(&own_text);
        let unprotected = owner_only.replacen("D:P(", "D:(", 1);
        assert_ne!(
            unprotected, owner_only,
            "the owner-only text has a protected flag to take away"
        );
        [
            ("readable-by-everyone", format!("{owner_only}(A;;GR;;;WD)")),
            ("unprotected", unprotected),
            (
                "no-access-control",
                format!("O:{}D:NO_ACCESS_CONTROL", sid.as_str()),
            ),
            ("low-integrity", format!("{owner_only}S:(ML;;NW;;;LW)")),
            (
                "medium-without-no-write-up",
                format!("{owner_only}S:(ML;;NR;;;ME)"),
            ),
        ]
    }

    /// Runs `listener.accept()` on a thread of its own and gives its answer,
    /// which must come before [`TEST_DEADLINE`]. `stop` is the listener's
    /// signal, so when the answer is late, stopping it ends the wait for a
    /// client. The listener comes back with the answer, so the instance it
    /// keeps lives on.
    #[cfg(windows)]
    #[track_caller]
    fn accept_by_deadline(
        mut listener: PipeListener,
        stop: &StopSignal,
    ) -> (PipeListener, Result<PipeConnection, PipeError>) {
        let acceptor = TestThread::new(stop, move || {
            let accepted = listener.accept();
            (listener, accepted)
        });
        acceptor.answer()
    }

    #[cfg(windows)]
    #[test]
    fn a_served_pipe_belongs_to_the_user_and_admits_nobody_else() {
        let (_tree, served) = fresh_serve_dir("pipe-owner-only");
        let stop = StopSignal::create().expect("a stop signal is created");
        let _listener = listen(served.endpoint(), &stop).expect("the pipe is listened on");
        let client = open_pipe(served.endpoint(), &Deadline::from_now(TEST_DEADLINE))
            .expect("the client end opens");
        let view = read_security(&client, SE_KERNEL_OBJECT)
            .expect("the pipe's security is read through the client end");
        let user = current_user().expect("the current user is read");

        assert_eq!(
            view.owner.as_deref(),
            Some(user.sid.as_slice()),
            "the user owns the pipe"
        );
        assert!(view.dacl_present, "the pipe has an access list");
        assert!(
            view.dacl_protected,
            "its access list is protected from inherited entries"
        );
        assert_eq!(view.aces.len(), 1, "its access list has one entry");
        let entry = view.aces.first().expect("the access list has an entry");
        assert_eq!(entry.kind, AceKind::Allow, "the entry allows");
        assert_eq!(entry.sid, user.sid, "the entry names the user");
        assert_eq!(
            view.labels,
            vec![integrity_label(&MEDIUM_INTEGRITY_SID, 0x7)],
            "the pipe has one label: medium, with no write up, no read up and no execute up"
        );
        assert_eq!(
            verify_pipe_security(&view, &user.sid),
            Ok(()),
            "the verdict accepts the pipe the listener serves"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_pipe_is_judged_by_its_integrity_label() {
        let tree =
            crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "pipe-integrity-label")
                .expect("a scratch tree is acquired");
        let user = current_user().expect("the current user is read");
        let sid = sid_text(&user).expect("the user's identifier has text");

        let own_text = owner_only_pipe_sddl(&sid);
        let owner_only = without_label(&own_text);

        // The name of each case's serve directory, the text of the pipe's
        // label, that label as it is read back, and the verdict on the pipe.
        let judged = [
            (
                "low",
                "S:(ML;;NW;;;LW)",
                integrity_label(&LOW_INTEGRITY_SID, 0x1),
                Err("the pipe's integrity label is below medium".to_owned()),
            ),
            (
                "medium",
                "S:(ML;;NW;;;ME)",
                integrity_label(&MEDIUM_INTEGRITY_SID, 0x1),
                Ok(()),
            ),
            (
                "medium-without-no-write-up",
                "S:(ML;;NR;;;ME)",
                integrity_label(&MEDIUM_INTEGRITY_SID, 0x2),
                Err(
                    "the pipe's integrity label does not keep programs below it from writing"
                        .to_owned(),
                ),
            ),
        ];
        for (name, label_text, label, verdict) in judged {
            let served = open_serve_dir(&tree.path().join(name), true)
                .expect("the directory is created and opened");
            let sddl = format!("{owner_only}{label_text}");
            let _server = create_instance(&served.endpoint().to_wide_nul(), &sddl, true)
                .expect("the pipe's first instance is created");
            let client = open_pipe(served.endpoint(), &Deadline::from_now(TEST_DEADLINE))
                .expect("the client end opens");
            let view = read_security(&client, SE_KERNEL_OBJECT)
                .expect("the pipe's security is read through the client end");
            assert_eq!(
                view.labels,
                vec![label],
                "the pipe made with the label {label_text} has that one label"
            );
            assert_eq!(
                verify_pipe_security(&view, &user.sid),
                verdict,
                "the verdict on the pipe made with the label {label_text}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_squatted_name_stops_the_listener() {
        let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "pipe-squatted")
            .expect("a scratch tree is acquired");
        let user = current_user().expect("the current user is read");
        let sid = sid_text(&user).expect("the user's identifier has text");
        let stop = StopSignal::create().expect("a stop signal is created");

        for (what, sddl) in untrusted_pipe_descriptors(&sid) {
            let served = open_serve_dir(&tree.path().join(what), true)
                .expect("the directory is created and opened");
            let squatter = create_instance(&served.endpoint().to_wide_nul(), &sddl, true)
                .expect("the squatter's instance is created");
            let listened = listen(served.endpoint(), &stop);
            assert!(
                matches!(listened, Err(PipeError::AccessDenied)),
                "a name a squatter holds with the {what} descriptor is refused: {listened:?}"
            );

            // With the squatter gone, the name is gone too: the refused listen
            // left no instance of its own that listens.
            drop(squatter);
            let connected = connect(served.endpoint(), Duration::from_secs(5));
            assert!(
                matches!(connected, Err(PipeError::NotFound)),
                "nothing listens on the name the {what} squatter held: {connected:?}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_client_says_nothing_to_a_pipe_it_does_not_trust() {
        let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "pipe-untrusted")
            .expect("a scratch tree is acquired");
        let user = current_user().expect("the current user is read");
        let sid = sid_text(&user).expect("the user's identifier has text");
        let stop = StopSignal::create().expect("a stop signal is created");

        for (what, sddl) in untrusted_pipe_descriptors(&sid) {
            let served = open_serve_dir(&tree.path().join(what), true)
                .expect("the directory is created and opened");
            let name = served.endpoint().to_wide_nul();
            let anchor = create_instance(&name, &sddl, true)
                .expect("the untrusted pipe's first instance is created");
            let listener = PipeListener {
                name,
                sddl,
                anchor,
                state: Anchor::Listening,
                stop: stop.clone(),
            };

            let connected = connect(served.endpoint(), TEST_DEADLINE);
            assert!(
                matches!(connected, Err(PipeError::PeerAuthFailed { .. })),
                "a client refuses the pipe with the {what} descriptor: {connected:?}"
            );

            let (_listener, accepted) = accept_by_deadline(listener, &stop);
            let mut server = accepted.expect("the listener accepts the client that left");
            assert_eq!(
                server
                    .receive_line(TEST_DEADLINE, Some(&stop))
                    .expect("the server reads"),
                ReadLine::Eof { partial: false },
                "the client left the pipe with the {what} descriptor without sending a byte"
            );
        }
    }

    /// How long a read or a connect that must expire is given.
    #[cfg(windows)]
    const SHORT_DEADLINE: Duration = Duration::from_millis(100);

    /// The line that client `index` of a test writes, without its line feed.
    #[cfg(windows)]
    fn client_line(index: usize) -> Vec<u8> {
        format!("client {index}").into_bytes()
    }

    /// Writes `line` and a line feed on `client`, and reads the answer. When
    /// there is a `stop`, it ends both waits.
    #[cfg(windows)]
    fn exchange(
        client: &mut PipeConnection,
        line: &[u8],
        stop: Option<&StopSignal>,
    ) -> Result<ReadLine, PipeError> {
        let mut bytes = line.to_vec();
        bytes.push(b'\n');
        client.send_line(&bytes, TEST_DEADLINE, stop)?;
        client.receive_line(TEST_DEADLINE, stop)
    }

    /// Serves one client on `connection`: reads its line, writes the line back
    /// and then reads on until the client leaves. Returns what the two reads
    /// gave.
    #[cfg(windows)]
    fn echo_until_left(
        connection: &mut PipeConnection,
        stop: &StopSignal,
    ) -> Result<(ReadLine, ReadLine), PipeError> {
        let read = connection.receive_line(TEST_DEADLINE, Some(stop))?;
        if let ReadLine::Line(line) = &read {
            let mut reply = line.clone();
            reply.push(b'\n');
            connection.send_line(&reply, TEST_DEADLINE, Some(stop))?;
        }
        let left = connection.receive_line(TEST_DEADLINE, Some(stop))?;
        Ok((read, left))
    }

    #[cfg(windows)]
    #[test]
    fn reconnecting_never_finds_the_name_missing() {
        // As many clients as the server may hold at once, one after another.
        const CLIENTS: usize = 64;

        let (_tree, served) = fresh_serve_dir("pipe-reconnect");
        let stop = StopSignal::create().expect("a stop signal is created");
        let mut listener = listen(served.endpoint(), &stop).expect("the pipe is listened on");
        let server_stop = stop.clone();
        let server = TestThread::new(
            &stop,
            move || -> Result<Vec<(ReadLine, ReadLine)>, PipeError> {
                let mut exchanges = Vec::new();
                for _ in 0..CLIENTS {
                    let mut connection = listener.accept()?;
                    exchanges.push(echo_until_left(&mut connection, &server_stop)?);
                }
                Ok(exchanges)
            },
        );

        for index in 0..CLIENTS {
            let connected = connect(served.endpoint(), TEST_DEADLINE);
            assert!(
                !matches!(connected, Err(PipeError::NotFound)),
                "client {index} finds the pipe's name missing"
            );
            let mut client = connected.expect("each client connects");
            let line = client_line(index);
            assert_eq!(
                exchange(&mut client, &line, None).expect("each client is answered"),
                ReadLine::Line(line),
                "client {index} hears its own line back"
            );
            // The client leaves before the next one comes.
            drop(client);
        }

        let exchanges = server.answer().expect("the server serves every client");
        assert_eq!(
            exchanges.len(),
            CLIENTS,
            "the server serves each client once"
        );
        for (index, (read, left)) in exchanges.into_iter().enumerate() {
            assert_eq!(
                read,
                ReadLine::Line(client_line(index)),
                "the server reads client {index}'s line"
            );
            assert_eq!(
                left,
                ReadLine::Eof { partial: false },
                "client {index} leaves between two lines"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn eight_clients_at_once_are_all_served() {
        const CLIENTS: usize = 8;

        let (_tree, served) = fresh_serve_dir("pipe-eight-at-once");
        let stop = StopSignal::create().expect("a stop signal is created");
        let mut listener = listen(served.endpoint(), &stop).expect("the pipe is listened on");
        let server_stop = stop.clone();
        // The server accepts every client before it answers any, so all eight
        // are connected at once.
        let server = TestThread::new(
            &stop,
            move || -> Result<Vec<(ReadLine, ReadLine)>, PipeError> {
                let mut connections = Vec::new();
                for _ in 0..CLIENTS {
                    connections.push(listener.accept()?);
                }
                let mut exchanges = Vec::new();
                for connection in &mut connections {
                    exchanges.push(echo_until_left(connection, &server_stop)?);
                }
                Ok(exchanges)
            },
        );

        // Every client sets out before any answer is awaited, because the
        // server answers none until all of them have connected.
        let mut clients = Vec::new();
        for index in 0..CLIENTS {
            let endpoint = served.endpoint().clone();
            let client_stop = stop.clone();
            clients.push(TestThread::new(
                &stop,
                move || -> Result<ReadLine, PipeError> {
                    let mut client = connect(&endpoint, TEST_DEADLINE)?;
                    exchange(&mut client, &client_line(index), Some(&client_stop))
                },
            ));
        }
        for (index, client) in clients.into_iter().enumerate() {
            assert_eq!(
                client.answer().expect("each client is answered"),
                ReadLine::Line(client_line(index)),
                "client {index} hears its own line back"
            );
        }

        let exchanges = server.answer().expect("the server serves every client");
        assert_eq!(
            exchanges.len(),
            CLIENTS,
            "the server serves each client once"
        );
        for (read, left) in exchanges {
            assert!(
                matches!(read, ReadLine::Line(_)),
                "the server reads a line from each client: {read:?}"
            );
            assert_eq!(
                left,
                ReadLine::Eof { partial: false },
                "each client leaves between two lines"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn an_overlong_line_is_refused_and_can_still_be_answered() {
        let (_tree, served) = fresh_serve_dir("pipe-overlong");
        let stop = StopSignal::create().expect("a stop signal is created");
        let mut listener = listen(served.endpoint(), &stop).expect("the pipe is listened on");
        let server_stop = stop.clone();
        // The server hands its listener and its end of the connection back with
        // its report, so the answer it wrote is not left on a pipe it closed.
        let server = TestThread::new(&stop, move || {
            let mut connection = listener.accept()?;
            let read = connection.receive_line(TEST_DEADLINE, Some(&server_stop))?;
            connection.send_line(b"refused\n", TEST_DEADLINE, Some(&server_stop))?;
            Ok::<_, PipeError>((listener, connection, read))
        });

        let mut client = connect(served.endpoint(), TEST_DEADLINE).expect("the client connects");
        // The bound counts the line feed that ends a line, so a whole frame of
        // bytes without one is a byte too many.
        let overlong = vec![b'x'; MAX_FRAME_BYTES];
        client
            .send_line(&overlong, TEST_DEADLINE, None)
            .expect("the client writes a whole frame with no line feed");
        assert_eq!(
            client
                .receive_line(TEST_DEADLINE, None)
                .expect("the client reads"),
            ReadLine::Line(b"refused".to_vec()),
            "the client reads the answer to its overlong line"
        );
        let (_listener, _connection, read) = server.answer().expect("the server answers");
        assert_eq!(
            read,
            ReadLine::TooLong,
            "the server reads the line as too long"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_silent_peer_times_out_and_its_partial_line_is_kept() {
        let (_tree, served) = fresh_serve_dir("pipe-silent-peer");
        let stop = StopSignal::create().expect("a stop signal is created");
        let listener = listen(served.endpoint(), &stop).expect("the pipe is listened on");
        let mut client = connect(served.endpoint(), TEST_DEADLINE).expect("the client connects");
        let (_listener, accepted) = accept_by_deadline(listener, &stop);
        let mut server = accepted.expect("the listener accepts the client");

        let silent = server.receive_line(SHORT_DEADLINE, Some(&stop));
        assert!(
            matches!(silent, Err(PipeError::TimedOut)),
            "a read from a silent peer times out: {silent:?}"
        );

        client
            .send_line(b"abc", TEST_DEADLINE, None)
            .expect("the client writes part of a line");
        let partial = server.receive_line(SHORT_DEADLINE, Some(&stop));
        assert!(
            matches!(partial, Err(PipeError::TimedOut)),
            "a read of part of a line times out: {partial:?}"
        );

        client
            .send_line(b"def\n", TEST_DEADLINE, None)
            .expect("the client ends the line");
        assert_eq!(
            server
                .receive_line(TEST_DEADLINE, Some(&stop))
                .expect("the server reads"),
            ReadLine::Line(b"abcdef".to_vec()),
            "the bytes read before the time-out begin the line"
        );

        client
            .send_line(b"gh", TEST_DEADLINE, None)
            .expect("the client writes part of another line");
        drop(client);
        assert_eq!(
            server
                .receive_line(TEST_DEADLINE, Some(&stop))
                .expect("the server reads"),
            ReadLine::Eof { partial: true },
            "the server sees the client leave inside a line"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_stop_ends_a_pending_accept_and_a_pending_read() {
        let (_tree, served) = fresh_serve_dir("pipe-stop-pending");
        let stop = StopSignal::create().expect("a stop signal is created");
        let listener = listen(served.endpoint(), &stop).expect("the pipe is listened on");
        // The client stays connected and says nothing, so a read waits for it.
        let client = connect(served.endpoint(), TEST_DEADLINE).expect("the client connects");
        let (mut listener, accepted) = accept_by_deadline(listener, &stop);
        let mut server = accepted.expect("the listener accepts the client");

        // No other client comes, so the accept waits too.
        let acceptor = TestThread::new(&stop, move || listener.accept());
        let reader_stop = stop.clone();
        let reader = TestThread::new(&stop, move || {
            server.receive_line(TEST_DEADLINE, Some(&reader_stop))
        });
        // Each thread makes one call and does no other I/O, so what it has
        // pending is the accept or the read.
        acceptor.wait_until_pending();
        reader.wait_until_pending();

        stop.stop().expect("the stop signal is stopped");
        let accepted = acceptor.answer();
        assert!(
            matches!(accepted, Err(PipeError::Stopped)),
            "the stop ends the pending accept: {accepted:?}"
        );
        let read = reader.answer();
        assert!(
            matches!(read, Err(PipeError::Stopped)),
            "the stop ends the pending read: {read:?}"
        );
        drop(client);
    }

    /// How long a write that must expire is given. It is not
    /// [`SHORT_DEADLINE`], because the write must still be waiting when the test
    /// looks for it, and a busy machine may take longer than that to let the
    /// test look.
    #[cfg(windows)]
    const WRITE_DEADLINE: Duration = Duration::from_secs(2);

    /// Writes on `server`, on a thread of its own, a message of four times the
    /// size of the pipe's buffer, so that the write waits when the client reads
    /// nothing. `deadline` or `stop` ends the write. The thread answers with
    /// what the write gave and how long the call took.
    ///
    /// The thread makes that one call and does no other I/O, so what it has
    /// pending is the write.
    #[cfg(windows)]
    fn write_unread(
        mut server: PipeConnection,
        deadline: Duration,
        stop: &StopSignal,
    ) -> TestThread<(Result<(), PipeError>, Duration)> {
        let buffer = usize::try_from(PIPE_BUFFER_BYTES).expect("the buffer size fits a usize");
        let message = vec![b'x'; 4 * buffer];
        let writer_stop = stop.clone();
        TestThread::new(stop, move || {
            let began = Instant::now();
            let written = server.send_line(&message, deadline, Some(&writer_stop));
            (written, began.elapsed())
        })
    }

    #[cfg(windows)]
    #[test]
    fn a_stop_ends_a_pending_write() {
        let (_tree, served) = fresh_serve_dir("pipe-stop-write");
        let stop = StopSignal::create().expect("a stop signal is created");
        // The client stays connected and never reads.
        let (_listener, client, server) = connected_pair(&served, &stop);

        let writer = write_unread(server, TEST_DEADLINE, &stop);
        writer.wait_until_pending();

        stop.stop().expect("the stop signal is stopped");
        let (written, _took) = writer.answer();
        assert!(
            matches!(written, Err(PipeError::Stopped)),
            "the stop ends the pending write: {written:?}"
        );
        // Dropped only once the answer is in, because a peer that leaves ends
        // the write with another error.
        drop(client);
    }

    #[cfg(windows)]
    #[test]
    fn a_deadline_ends_a_pending_write() {
        let (_tree, served) = fresh_serve_dir("pipe-deadline-write");
        // Nothing stops the signal while the write waits.
        let stop = StopSignal::create().expect("a stop signal is created");
        // The client stays connected and never reads.
        let (_listener, client, server) = connected_pair(&served, &stop);

        let writer = write_unread(server, WRITE_DEADLINE, &stop);
        writer.wait_until_pending();

        let (written, took) = writer.answer();
        assert!(
            matches!(written, Err(PipeError::TimedOut)),
            "the deadline ends the pending write: {written:?}"
        );
        assert!(
            took >= WRITE_DEADLINE,
            "the write waits for its whole deadline: it took {took:?}"
        );
        // Dropped only once the answer is in, because a peer that leaves ends
        // the write with another error.
        drop(client);
    }

    #[cfg(windows)]
    #[test]
    fn a_full_server_is_busy_and_recovers() {
        let (_tree, served) = fresh_serve_dir("pipe-full");
        let stop = StopSignal::create().expect("a stop signal is created");
        let mut listener = listen(served.endpoint(), &stop).expect("the pipe is listened on");
        let mut held = Vec::new();
        for _ in 0..pipe_model::MAX_ACTIVE_CONNECTIONS {
            let client = connect(served.endpoint(), TEST_DEADLINE).expect("a client connects");
            let (back, accepted) = accept_by_deadline(listener, &stop);
            listener = back;
            let server = accepted.expect("the listener accepts while it has room");
            held.push((client, server));
        }

        // The anchor is the last instance the limit allows: it still takes a
        // client, but no instance can be created to take its place.
        let mut waiting =
            connect(served.endpoint(), TEST_DEADLINE).expect("one more client connects");
        let (back, accepted) = accept_by_deadline(listener, &stop);
        listener = back;
        assert!(
            matches!(accepted, Err(PipeError::Busy)),
            "with every connection held, the accept is busy: {accepted:?}"
        );
        let further = connect(served.endpoint(), SHORT_DEADLINE);
        assert!(
            matches!(further, Err(PipeError::Busy)),
            "a further client finds the pipe busy, not missing: {further:?}"
        );

        let (client, server) = held.pop().expect("a connection is held");
        drop(server);
        drop(client);
        let (_listener, accepted) = accept_by_deadline(listener, &stop);
        let mut server = accepted.expect("the accept succeeds once a connection has closed");
        waiting
            .send_line(b"waited\n", TEST_DEADLINE, None)
            .expect("the waiting client writes a line");
        assert_eq!(
            server
                .receive_line(TEST_DEADLINE, Some(&stop))
                .expect("the server reads"),
            ReadLine::Line(b"waited".to_vec()),
            "the connection the accept hands out is the waiting client's"
        );
        server
            .send_line(b"served\n", TEST_DEADLINE, Some(&stop))
            .expect("the server answers");
        assert_eq!(
            waiting
                .receive_line(TEST_DEADLINE, None)
                .expect("the waiting client reads"),
            ReadLine::Line(b"served".to_vec()),
            "the client that waited is served"
        );
    }
}
