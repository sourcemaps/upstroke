//! Local capacity handler (`upstroke capacity serve`, DESIGN.md §13, §18, §20, §27).
//!
//! Owns startup serve-directory permission verification, single-instance advisory
//! locking, the durable `log_version: 1` JSONL replay log, the `0600` Unix domain
//! socket listener with bounded framing and serialized write-before-send
//! persistence, and clean `SIGINT`/`SIGTERM` self-pipe shutdown. Spawns no child
//! processes and exports no writable handles.

// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]
#![forbid(clippy::disallowed_macros)]

#[cfg(any(unix, test))]
mod log_codec;

use std::path::PathBuf;

use crate::error::UpstrokeError;
use crate::util;

#[cfg(any(unix, test))]
use crate::capacity::Pool;
#[cfg(any(unix, test))]
use crate::capacity::handler::Listed;
#[cfg(any(unix, test))]
use crate::capacity::protocol::{self, Binding, Name, Profile, Token};
#[cfg(any(unix, test))]
use crate::util::terminal::one_line;

#[cfg(unix)]
use std::collections::BTreeSet;
#[cfg(unix)]
use std::fs::{File, OpenOptions, Permissions};
#[cfg(unix)]
use std::io::{Read as _, Write as _};
#[cfg(unix)]
use std::net::Shutdown;
#[cfg(unix)]
use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt as _;
#[cfg(unix)]
use std::os::unix::fs::{
    DirBuilderExt as _, FileTypeExt as _, MetadataExt as _, OpenOptionsExt as _,
    PermissionsExt as _,
};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
#[cfg(unix)]
use std::path::Path;
#[cfg(unix)]
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
#[cfg(unix)]
use std::sync::{Arc, Mutex, OnceLock};
#[cfg(unix)]
use std::thread;
#[cfg(unix)]
use std::time::{Duration, Instant};

#[cfg(unix)]
use crate::capacity::handler::{Ledger, Record};
#[cfg(unix)]
use crate::capacity::protocol::Time;
#[cfg(unix)]
use crate::config;

/// Canonical socket filename inside the capacity serve directory.
pub const SOCKET_FILE_NAME: &str = "serve.sock";

#[cfg(unix)]
const LOCK_FILE_NAME: &str = "serve.lock";

#[cfg(unix)]
const LOG_FILE_NAME: &str = "serve.log";

#[cfg(unix)]
const MAX_CONCURRENT_CONNECTIONS: usize = 64;

#[cfg(unix)]
const MAX_FRAME_BYTES: usize = protocol::MAX_LINE_BYTES + 1;

#[cfg(unix)]
const DEFAULT_READ_LINE_TIMEOUT: Duration = Duration::from_secs(5);

#[cfg(unix)]
const DEFAULT_WRITE_TIMEOUT: Duration = Duration::from_secs(5);

#[cfg(unix)]
const DEFAULT_IDLE_POLL_SLICE: Duration = Duration::from_millis(200);

#[cfg(unix)]
const ACCEPT_ERROR_BACKOFF_MS: libc::c_int = 50;

#[cfg(unix)]
static WAKE_WRITE_FD: AtomicI32 = AtomicI32::new(-1);

#[cfg(unix)]
const fn max_sun_path_bytes() -> usize {
    if cfg!(target_os = "macos") { 103 } else { 107 }
}

/// Options for running `upstroke capacity serve`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServeOptions {
    /// Explicit pools file path (overrides `~/.upstroke/pools.toml`).
    pub pools_path: Option<PathBuf>,
    /// Explicit serve state directory (overrides `~/.upstroke/capacity/serve`).
    pub dir: Option<PathBuf>,
}

/// Returns the default capacity serve state directory (`~/.upstroke/capacity/serve`).
///
/// # Errors
///
/// Returns [`UpstrokeError::Refused`] if no user home directory can be resolved
/// from the environment.
pub fn default_serve_dir() -> Result<PathBuf, UpstrokeError> {
    let base = util::user_upstroke_dir().ok_or_else(|| UpstrokeError::Refused {
        message: "cannot determine default capacity serve directory: neither HOME nor \
                  USERPROFILE is set; pass --dir explicitly. Nothing was started"
            .to_owned(),
    })?;
    Ok(base.join("capacity").join("serve"))
}

/// Returns the default Unix domain socket path (`~/.upstroke/capacity/serve/serve.sock`).
///
/// # Errors
///
/// Returns [`UpstrokeError::Refused`] if [`default_serve_dir`] cannot resolve the
/// user home directory.
pub fn default_socket_path() -> Result<PathBuf, UpstrokeError> {
    Ok(default_serve_dir()?.join(SOCKET_FILE_NAME))
}

/// Runs the local capacity handler using `options`, streaming startup and
/// runtime warnings (such as pool config notices, torn-tail log recovery, and
/// throttled transient `accept` or worker thread-spawn errors) to `on_warning`
/// as soon as they are produced.
///
/// # Errors
///
/// Returns [`UpstrokeError`] if pool loading fails, the serve directory or its
/// parent fails safety verification, another instance holds the serve lock, the
/// replay log is corrupt or inconsistent, or the platform is unsupported.
pub fn serve(
    options: &ServeOptions,
    mut on_warning: impl FnMut(&str),
) -> Result<(), UpstrokeError> {
    #[cfg(unix)]
    {
        serve_unix(options, &mut on_warning)
    }
    #[cfg(not(unix))]
    {
        serve_non_unix(options, &mut on_warning)
    }
}

#[cfg(any(unix, test))]
fn pools_to_listed(pools: &[Pool]) -> Result<Vec<Listed>, UpstrokeError> {
    let mut listed = Vec::with_capacity(pools.len());
    for pool in pools {
        let agent = Token::new(&pool.agent).ok_or_else(|| UpstrokeError::Refused {
            message: format!(
                "pool `{}` names agent `{}` which cannot be represented as a capacity protocol \
                 token. Nothing was started",
                one_line(pool.name.clone()),
                one_line(pool.agent.clone()),
            ),
        })?;
        let profile = match pool.profile.as_deref() {
            Some(text) => Some(Profile::new(text).ok_or_else(|| UpstrokeError::Refused {
                message: format!(
                    "pool `{}` has a profile path that cannot be represented by the capacity \
                     protocol (empty or exceeds {} bytes). Nothing was started",
                    one_line(pool.name.clone()),
                    protocol::MAX_PROFILE_BYTES,
                ),
            })?),
            None => None,
        };
        listed.push(Listed {
            agent,
            binding: Binding {
                pool: Name::of(&pool.name),
                profile,
            },
        });
    }
    Ok(listed)
}

#[cfg(unix)]
type WriteFaultHook = Box<dyn FnMut(&Record) -> std::io::Result<()> + Send>;

#[cfg(unix)]
type ReadyHook<'a> = Box<dyn FnOnce(&Path, Arc<WakePipe>) + 'a>;

#[cfg(unix)]
struct ServeHooks<'a> {
    install_signals: bool,
    read_line_timeout: Duration,
    idle_poll_slice: Duration,
    write_timeout: Duration,
    on_ready: Option<ReadyHook<'a>>,
    write_fault: Option<WriteFaultHook>,
}

#[cfg(unix)]
impl ServeHooks<'_> {
    fn production() -> Self {
        Self {
            install_signals: true,
            read_line_timeout: DEFAULT_READ_LINE_TIMEOUT,
            idle_poll_slice: DEFAULT_IDLE_POLL_SLICE,
            write_timeout: DEFAULT_WRITE_TIMEOUT,
            on_ready: None,
            write_fault: None,
        }
    }
}

#[cfg(unix)]
fn serve_unix(
    options: &ServeOptions,
    on_warning: &mut dyn FnMut(&str),
) -> Result<(), UpstrokeError> {
    serve_unix_with_hooks(options, on_warning, ServeHooks::production())
}

#[cfg(unix)]
fn serve_unix_with_hooks(
    options: &ServeOptions,
    on_warning: &mut dyn FnMut(&str),
    hooks: ServeHooks<'_>,
) -> Result<(), UpstrokeError> {
    let mut pool_warnings = Vec::new();
    let pools = config::load_pools(options.pools_path.as_deref(), &mut pool_warnings)?;
    for warning in &pool_warnings {
        on_warning(warning);
    }
    let listed = pools_to_listed(&pools)?;
    let raw_serve_dir = match &options.dir {
        Some(dir) => dir.clone(),
        None => default_serve_dir()?,
    };
    let serve_dir = normalize_serve_dir(&raw_serve_dir)?;
    let socket_path = serve_dir.join(SOCKET_FILE_NAME);
    verify_sun_path(&socket_path)?;
    let serve_dir = verify_serve_dir(&serve_dir)?;

    // Declared first so reverse-declaration unwind order restores signal
    // handlers and closes the self-pipe strictly after `lock_guard` drops.
    // Remains inert until armed after lock, log replay, and socket bind succeed.
    let mut signal_guard = CleanupGuard::SignalHandlers(Box::new(SignalHandlerState {
        prev_sigint: None,
        prev_sigterm: None,
        wake_pipe: None,
        wake_read: None,
        claimed_global: false,
    }));

    let lock_guard = acquire_serve_lock(&serve_dir)?;
    let log_path = serve_dir.join(LOG_FILE_NAME);
    let (ledger, mut log) = open_and_replay_log(&serve_dir, &log_path, on_warning)?;
    log.write_fault = hooks.write_fault;

    let (listener, socket_guard) = bind_serve_socket(&socket_path)?;
    let (wake_read, wake_write) = create_self_pipe(&serve_dir)?;
    let wake_read_raw = wake_read.as_raw_fd();
    // Shared between the accept loop's signal/cleanup guard, connection worker
    // threads (for fatal write-before-send wakeups), and any test trigger hook
    // so the write descriptor stays valid for every holder's lifetime.
    let wake_pipe = Arc::new(WakePipe {
        write_fd: wake_write,
    });
    if hooks.install_signals {
        install_signal_handlers(
            &serve_dir,
            wake_read,
            Arc::clone(&wake_pipe),
            &mut signal_guard,
        )?;
    } else {
        signal_guard = CleanupGuard::SignalHandlers(Box::new(SignalHandlerState {
            prev_sigint: None,
            prev_sigterm: None,
            wake_pipe: Some(Arc::clone(&wake_pipe)),
            wake_read: Some(wake_read),
            claimed_global: false,
        }));
    }

    // Shared between the accept loop and its bounded worker threads so every
    // connection observes shutdown promptly.
    let shutting_down = Arc::new(AtomicBool::new(false));
    // Shared between the accept loop and worker `ConnectionSlot` guards to
    // enforce the `MAX_CONCURRENT_CONNECTIONS` ceiling.
    let active_connections = Arc::new(AtomicUsize::new(0));
    // Shared between the accept loop and bounded connection worker threads.
    let shared = Arc::new(ServeShared {
        pools: listed,
        state: Mutex::new(HandlerState {
            ledger,
            log,
            poisoned: false,
            fatal_error: None,
        }),
        shutting_down: Arc::clone(&shutting_down),
        wake_pipe: Arc::clone(&wake_pipe),
        read_line_timeout: hooks.read_line_timeout,
        idle_poll_slice: hooks.idle_poll_slice,
        write_timeout: hooks.write_timeout,
    });

    // Declared last so unwind sets `shutting_down` and joins all workers before
    // `listener`, `socket_guard`, `shared` (`ServeLog`), `lock_guard`, and
    // `signal_guard` drop.
    let mut worker_pool = CleanupGuard::WorkerPool {
        shutting_down: Arc::clone(&shutting_down),
        workers: Vec::new(),
    };

    if let Some(on_ready) = hooks.on_ready {
        on_ready(&socket_path, Arc::clone(&wake_pipe));
    }

    let mut poll_fds = [
        libc::pollfd {
            fd: listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: wake_read_raw,
            events: libc::POLLIN,
            revents: 0,
        },
    ];

    let mut poll_error: Option<UpstrokeError> = None;
    let mut worker_panicked = false;
    let mut accept_error_warned = false;
    let mut spawn_error_warned = false;
    loop {
        if shutting_down.load(Ordering::Acquire) {
            break;
        }
        for entry in &mut poll_fds {
            entry.revents = 0;
        }
        // SAFETY: `poll_fds` points to 2 initialized `libc::pollfd` entries
        // referencing live `listener` and `wake_read` descriptors owned by this frame.
        let ready = unsafe { libc::poll(poll_fds.as_mut_ptr(), 2, -1) };
        if ready < 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            poll_error = Some(UpstrokeError::Filesystem {
                operation: "poll capacity serve listener",
                path: socket_path.clone(),
                source: err,
            });
            break;
        }
        if ready == 0 {
            continue;
        }

        let [listener_pfd, wake_pfd] = poll_fds;
        if wake_pfd.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
            drain_wake_pipe(wake_read_raw);
            shutting_down.store(true, Ordering::Release);
            break;
        }
        if listener_pfd.revents & (libc::POLLERR | libc::POLLNVAL) != 0 {
            poll_error = Some(UpstrokeError::Filesystem {
                operation: "poll capacity serve listener",
                path: socket_path.clone(),
                source: std::io::Error::other(
                    "capacity serve listening socket reported poll error",
                ),
            });
            break;
        }
        if listener_pfd.revents & libc::POLLIN != 0 {
            if let CleanupGuard::WorkerPool { workers, .. } = &mut worker_pool {
                let mut accept_ctx = AcceptLoopContext {
                    shared: &shared,
                    active_connections: &active_connections,
                    workers,
                    worker_panicked: &mut worker_panicked,
                    accept_error_warned: &mut accept_error_warned,
                    spawn_error_warned: &mut spawn_error_warned,
                };
                match accept_pending_connections(&listener, &mut accept_ctx, on_warning) {
                    AcceptOutcome::Drained => {}
                    AcceptOutcome::TransientError => {
                        if wait_accept_backoff(wake_read_raw, ACCEPT_ERROR_BACKOFF_MS) {
                            drain_wake_pipe(wake_read_raw);
                            shutting_down.store(true, Ordering::Release);
                            break;
                        }
                    }
                }
            }
        }
    }

    shutting_down.store(true, Ordering::Release);
    drop(listener);

    if let CleanupGuard::WorkerPool { workers, .. } = &mut worker_pool {
        for handle in workers.drain(..) {
            if handle.join().is_err() {
                worker_panicked = true;
            }
        }
    }
    drop(worker_pool);

    // Unlink `serve.sock` strictly while `lock_guard` is still held.
    drop(socket_guard);

    let fatal_error = match shared.state.lock() {
        Ok(mut state) => state.fatal_error.take(),
        Err(_) => Some(UpstrokeError::EventLog {
            path: log_path.clone(),
            message: "capacity serve handler state was poisoned".to_owned(),
        }),
    };
    // Drop `ServeLog` strictly while `lock_guard` is still held.
    drop(shared);
    drop(wake_pipe);
    // Release `serve.lock` last among serve-directory resources.
    drop(lock_guard);
    // Restore signal handlers and close the self-pipe.
    drop(signal_guard);

    if let Some(err) = fatal_error {
        return Err(err);
    }
    if let Some(err) = poll_error {
        return Err(err);
    }
    if worker_panicked {
        return Err(UpstrokeError::EventLog {
            path: log_path,
            message: "a capacity serve connection worker panicked".to_owned(),
        });
    }
    Ok(())
}

#[cfg(not(unix))]
fn serve_non_unix(
    _options: &ServeOptions,
    _on_warning: &mut dyn FnMut(&str),
) -> Result<(), UpstrokeError> {
    Err(UpstrokeError::Refused {
        message: "capacity serve is supported on Unix (Linux and macOS) only; Windows named-pipe \
                  support is not built. Nothing was started"
            .to_owned(),
    })
}

#[cfg(unix)]
fn verify_sun_path(socket_path: &Path) -> Result<(), UpstrokeError> {
    let bytes = socket_path.as_os_str().as_bytes();
    if bytes.is_empty() || bytes.contains(&0) {
        return Err(UpstrokeError::Refused {
            message: format!(
                "capacity serve socket path `{}` is empty or contains an interior NUL byte. \
                 Nothing was started",
                one_line(socket_path.display().to_string()),
            ),
        });
    }
    let max_bytes = max_sun_path_bytes();
    if bytes.len() > max_bytes {
        return Err(UpstrokeError::Refused {
            message: format!(
                "capacity serve socket path `{}` is {} bytes, exceeding the {}-byte Unix domain \
                 socket path limit; choose a shorter --dir. Nothing was started",
                one_line(socket_path.display().to_string()),
                bytes.len(),
                max_bytes,
            ),
        });
    }
    Ok(())
}

/// Checks whether the immediate parent directory of `<serve_dir>` has safe
/// ownership and permissions against symlink/rename substitution by other users.
///
/// The immediate parent must be owned by either the effective user or `root`
/// (`parent_uid == euid || parent_uid == 0`), refusing foreign-owned parents
/// even at `0755` or sticky `1777` (because POSIX allows a directory's own
/// owner to rename entries regardless of the sticky bit). Unconditionally
/// refuses world-writable non-sticky parents, and refuses group-writable
/// non-sticky parents when owned by a different user or group than the
/// effective process credentials (permitting Linux UPG `umask 0002` `0775`
/// directories owned by the operator). Accepting a group-writable `0775`
/// non-sticky parent owned by `(euid, egid)` assumes `egid` is a private user
/// group (on hosts with a shared primary group such as macOS `staff` and
/// `umask 0002`, other members of `egid` who can traverse to `<parent>` could
/// rename `<serve_dir>`, so operators on shared-group hosts should keep
/// `<parent>` mode `0755`/`0700` or sticky). Stage 1 checks only the immediate
/// parent directory (not higher ancestors).
#[cfg(unix)]
fn parent_mode_is_safe(
    parent_mode: u32,
    parent_uid: u32,
    parent_gid: u32,
    euid: u32,
    egid: u32,
) -> bool {
    if parent_uid != euid && parent_uid != 0 {
        return false;
    }
    let sticky = parent_mode & 0o1000 != 0;
    let world_writable = parent_mode & 0o002 != 0;
    if world_writable && !sticky {
        return false;
    }
    let group_writable = parent_mode & 0o020 != 0;
    !(group_writable && !sticky && (parent_uid != euid || parent_gid != egid))
}

#[cfg(unix)]
fn create_private_serve_dir(serve_dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.mode(0o700);
    builder.create(serve_dir)
}

#[cfg(unix)]
fn normalize_serve_dir(serve_dir: &Path) -> Result<PathBuf, UpstrokeError> {
    let raw = serve_dir.as_os_str().as_bytes();
    if raw.is_empty() || raw.contains(&0) {
        return Err(UpstrokeError::Refused {
            message: format!(
                "capacity serve directory `{}` is empty or contains an interior NUL byte. Nothing \
                 was started",
                one_line(serve_dir.display().to_string()),
            ),
        });
    }
    let mut trimmed = raw;
    while let Some(prefix) = trimmed.strip_suffix(b"/") {
        trimmed = prefix;
    }
    if trimmed.is_empty() {
        return Err(UpstrokeError::Refused {
            message: format!(
                "capacity serve directory `{}` has no parent directory. Nothing was started",
                one_line(serve_dir.display().to_string()),
            ),
        });
    }
    if trimmed
        .split(|&b| b == b'/')
        .any(|segment| segment == b"." || segment == b"..")
    {
        return Err(UpstrokeError::Refused {
            message: format!(
                "capacity serve directory `{}` contains a `.` or `..` path component; pass a \
                 normalized path instead. Nothing was started",
                one_line(serve_dir.display().to_string()),
            ),
        });
    }
    Ok(PathBuf::from(std::ffi::OsStr::from_bytes(trimmed)))
}

#[cfg(unix)]
fn verify_serve_dir(serve_dir: &Path) -> Result<PathBuf, UpstrokeError> {
    let serve_dir = normalize_serve_dir(serve_dir)?;
    let parent = match serve_dir.parent() {
        Some(path) if path.as_os_str().is_empty() => Path::new("."),
        Some(path) => path,
        None => {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "capacity serve directory `{}` has no parent directory. Nothing was started",
                    one_line(serve_dir.display().to_string()),
                ),
            });
        }
    };

    if parent != Path::new(".") {
        std::fs::create_dir_all(parent).map_err(|source| UpstrokeError::Filesystem {
            operation: "create parent directory for capacity serve",
            path: parent.to_path_buf(),
            source,
        })?;
    }

    // SAFETY: `geteuid` and `getegid` are thread-safe read-only process queries
    // with no preconditions and cannot fail.
    let (euid, egid) = unsafe { (libc::geteuid(), libc::getegid()) };

    let parent_file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC)
        .open(parent)
        .map_err(|source| UpstrokeError::Filesystem {
            operation: "open parent of capacity serve directory",
            path: parent.to_path_buf(),
            source,
        })?;
    let parent_meta = parent_file
        .metadata()
        .map_err(|source| UpstrokeError::Filesystem {
            operation: "stat parent of capacity serve directory",
            path: parent.to_path_buf(),
            source,
        })?;
    let parent_mode = parent_meta.mode() & 0o7777;
    if !parent_mode_is_safe(
        parent_mode,
        parent_meta.uid(),
        parent_meta.gid(),
        euid,
        egid,
    ) {
        return Err(UpstrokeError::Refused {
            message: format!(
                "parent directory `{}` of capacity serve directory `{}` has unsafe permissions or \
                 owner (mode {:04o}, uid {}, expected uid {} or 0); tighten its permissions or \
                 ownership, or choose another --dir. Nothing was started",
                one_line(parent.display().to_string()),
                one_line(serve_dir.display().to_string()),
                parent_mode,
                parent_meta.uid(),
                euid,
            ),
        });
    }

    let made_dir = match create_private_serve_dir(&serve_dir) {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => false,
        Err(source) => {
            return Err(UpstrokeError::Filesystem {
                operation: "create private capacity serve directory",
                path: serve_dir.clone(),
                source,
            });
        }
    };
    if made_dir {
        util::fsync_dir(parent).map_err(|source| UpstrokeError::Filesystem {
            operation: "sync parent directory after creating capacity serve directory",
            path: parent.to_path_buf(),
            source,
        })?;
    }

    let dir_file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&serve_dir)
        .map_err(|source| UpstrokeError::Refused {
            message: format!(
                "capacity serve directory `{}` could not be opened as a real non-symlink \
                 directory: {source}. Nothing was started",
                one_line(serve_dir.display().to_string()),
            ),
        })?;
    let dir_meta = dir_file
        .metadata()
        .map_err(|source| UpstrokeError::Filesystem {
            operation: "stat capacity serve directory",
            path: serve_dir.clone(),
            source,
        })?;
    if !dir_meta.file_type().is_dir() {
        return Err(UpstrokeError::Refused {
            message: format!(
                "capacity serve path `{}` is not a directory. Nothing was started",
                one_line(serve_dir.display().to_string()),
            ),
        });
    }
    if dir_meta.uid() != euid {
        return Err(UpstrokeError::Refused {
            message: format!(
                "capacity serve directory `{}` is owned by uid {}, not effective uid {}. Nothing \
                 was started",
                one_line(serve_dir.display().to_string()),
                dir_meta.uid(),
                euid,
            ),
        });
    }
    let dir_mode = dir_meta.mode() & 0o7777;
    if dir_mode & 0o077 != 0 {
        return Err(UpstrokeError::Refused {
            message: format!(
                "capacity serve directory `{}` has mode {:04o}, granting group or other access; \
                 refusing to start and will not chmod an existing directory. Run `chmod 0700` on \
                 it or choose another --dir. Nothing was started",
                one_line(serve_dir.display().to_string()),
                dir_mode,
            ),
        });
    }
    if dir_mode & 0o7000 != 0 {
        return Err(UpstrokeError::Refused {
            message: format!(
                "capacity serve directory `{}` has special mode bits set ({:04o}); capacity \
                 serve requires exact mode 0700. Nothing was started",
                one_line(serve_dir.display().to_string()),
                dir_mode,
            ),
        });
    }
    if dir_mode & 0o700 != 0o700 {
        return Err(UpstrokeError::Refused {
            message: format!(
                "capacity serve directory `{}` has mode {:04o} (owner lacks rwx); capacity serve \
                 requires exact mode 0700. Nothing was started",
                one_line(serve_dir.display().to_string()),
                dir_mode,
            ),
        });
    }

    // SAFETY: `dir_file` owns a live directory descriptor (`O_DIRECTORY`), and
    // `c".."` is a valid NUL-terminated static C string.
    let real_parent_fd = unsafe {
        libc::openat(
            dir_file.as_raw_fd(),
            c"..".as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    };
    if real_parent_fd < 0 {
        return Err(UpstrokeError::Filesystem {
            operation: "open kernel parent of capacity serve directory",
            path: serve_dir.clone(),
            source: std::io::Error::last_os_error(),
        });
    }
    // SAFETY: `libc::openat` returned a non-negative owned file descriptor;
    // wrapping it immediately in `OwnedFd` -> `File` guarantees it closes on
    // every exit path without calling raw `libc::close`.
    let real_parent_file = File::from(unsafe { OwnedFd::from_raw_fd(real_parent_fd) });
    let real_parent_meta =
        real_parent_file
            .metadata()
            .map_err(|source| UpstrokeError::Filesystem {
                operation: "stat kernel parent of capacity serve directory",
                path: serve_dir.clone(),
                source,
            })?;
    if (real_parent_meta.dev(), real_parent_meta.ino()) != (parent_meta.dev(), parent_meta.ino()) {
        return Err(UpstrokeError::Refused {
            message: format!(
                "capacity serve directory `{}` resolved to a different parent directory than \
                 verified `{}`. Nothing was started",
                one_line(serve_dir.display().to_string()),
                one_line(parent.display().to_string()),
            ),
        });
    }
    let real_parent_mode = real_parent_meta.mode() & 0o7777;
    if !parent_mode_is_safe(
        real_parent_mode,
        real_parent_meta.uid(),
        real_parent_meta.gid(),
        euid,
        egid,
    ) {
        return Err(UpstrokeError::Refused {
            message: format!(
                "kernel parent directory of capacity serve directory `{}` has unsafe permissions \
                 or owner (mode {:04o}, uid {}, expected uid {} or 0); tighten its permissions or \
                 ownership, or choose another --dir. Nothing was started",
                one_line(serve_dir.display().to_string()),
                real_parent_mode,
                real_parent_meta.uid(),
                euid,
            ),
        });
    }

    Ok(serve_dir)
}

#[cfg(unix)]
fn serve_lock_claims() -> &'static Mutex<BTreeSet<(u64, u64)>> {
    static CLAIMS: OnceLock<Mutex<BTreeSet<(u64, u64)>>> = OnceLock::new();
    CLAIMS.get_or_init(|| Mutex::new(BTreeSet::new()))
}

/// Write end of the per-instance shutdown self-pipe.
#[cfg(unix)]
struct WakePipe {
    write_fd: OwnedFd,
}

#[cfg(unix)]
impl WakePipe {
    fn wake(&self) {
        let byte: u8 = 1;
        let fd = self.write_fd.as_raw_fd();
        loop {
            // SAFETY: `self.write_fd` owns a live non-blocking pipe write
            // descriptor and `&byte` points to 1 valid readable stack byte.
            let written =
                unsafe { libc::write(fd, std::ptr::from_ref(&byte).cast::<libc::c_void>(), 1) };
            if written >= 0 {
                break;
            }
            if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            // `EAGAIN`/`EWOULDBLOCK` means a wake byte is already buffered; any
            // other failure cannot be recovered on a wakeup path.
            break;
        }
    }
}

/// Boxed state for [`CleanupGuard::SignalHandlers`] so the consolidated guard
/// enum stays compact across all variants.
#[cfg(unix)]
struct SignalHandlerState {
    prev_sigint: Option<libc::sigaction>,
    prev_sigterm: Option<libc::sigaction>,
    wake_pipe: Option<Arc<WakePipe>>,
    wake_read: Option<OwnedFd>,
    claimed_global: bool,
}

/// Consolidated RAII cleanup guard for all `capacity serve` resources so the
/// module carries a single `Drop` implementation covering normal exit and
/// panic unwinding.
#[cfg(unix)]
enum CleanupGuard {
    LockClaim {
        file: Option<File>,
        key: (u64, u64),
    },
    SocketFile {
        path: Option<PathBuf>,
        dev_ino: Option<(u64, u64)>,
    },
    SignalHandlers(Box<SignalHandlerState>),
    ConnectionSlot {
        active: Arc<AtomicUsize>,
    },
    WorkerPool {
        shutting_down: Arc<AtomicBool>,
        workers: Vec<thread::JoinHandle<()>>,
    },
}

#[cfg(unix)]
impl Drop for CleanupGuard {
    fn drop(&mut self) {
        match self {
            Self::LockClaim { file, key } => {
                let mut claims = serve_lock_claims()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                // Close the descriptor before removing the in-process claim so no sibling
                // thread can open and re-lock the same inode while our close releases the
                // process-scoped fcntl lock.
                drop(file.take());
                claims.remove(key);
            }
            Self::SocketFile { path, dev_ino } => {
                if let (Some(sock_path), Some(expected)) = (path.take(), dev_ino.take()) {
                    let matches_bound = std::fs::symlink_metadata(&sock_path).is_ok_and(|meta| {
                        meta.file_type().is_socket() && (meta.dev(), meta.ino()) == expected
                    });
                    if matches_bound {
                        let _ = std::fs::remove_file(&sock_path);
                    }
                }
            }
            Self::SignalHandlers(state) => {
                if let Some(prev) = state.prev_sigterm.take() {
                    // SAFETY: `prev` is the prior `SIGTERM` action captured by
                    // `install_signal_handlers`; restoring it while `wake_pipe`
                    // remains open guarantees no signal writes to a closed fd.
                    let _ = unsafe { libc::sigaction(libc::SIGTERM, &prev, std::ptr::null_mut()) };
                }
                if let Some(prev) = state.prev_sigint.take() {
                    // SAFETY: `prev` is the prior `SIGINT` action captured by
                    // `install_signal_handlers`; restoring it while `wake_pipe`
                    // remains open guarantees no signal writes to a closed fd.
                    let _ = unsafe { libc::sigaction(libc::SIGINT, &prev, std::ptr::null_mut()) };
                }
                if state.claimed_global {
                    WAKE_WRITE_FD.store(-1, Ordering::SeqCst);
                    state.claimed_global = false;
                }
                drop(state.wake_pipe.take());
                drop(state.wake_read.take());
            }
            Self::ConnectionSlot { active } => {
                active.fetch_sub(1, Ordering::AcqRel);
            }
            Self::WorkerPool {
                shutting_down,
                workers,
            } => {
                shutting_down.store(true, Ordering::Release);
                for handle in workers.drain(..) {
                    let _ = handle.join();
                }
            }
        }
    }
}

#[cfg(unix)]
unsafe fn save_errno() -> libc::c_int {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: `__errno_location` returns a valid pointer to this thread's
        // `errno` storage and is async-signal-safe.
        unsafe { *libc::__errno_location() }
    }
    #[cfg(target_os = "macos")]
    {
        // SAFETY: `__error` returns a valid pointer to this thread's `errno`
        // storage and is async-signal-safe.
        unsafe { *libc::__error() }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
    }
}

#[cfg(unix)]
unsafe fn restore_errno(saved: libc::c_int) {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: `__errno_location` returns a valid writable pointer to this
        // thread's `errno` storage and is async-signal-safe.
        unsafe {
            *libc::__errno_location() = saved;
        }
    }
    #[cfg(target_os = "macos")]
    {
        // SAFETY: `__error` returns a valid writable pointer to this thread's
        // `errno` storage and is async-signal-safe.
        unsafe {
            *libc::__error() = saved;
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = saved;
    }
}

#[cfg(unix)]
unsafe fn write_signal_wake_preserving_errno(fd: libc::c_int) {
    // SAFETY: reading and restoring thread-local `errno` is async-signal-safe.
    let saved_errno = unsafe { save_errno() };
    let byte: u8 = 1;
    // SAFETY: `libc::write` is async-signal-safe (POSIX.1-2008). Caller
    // guarantees `fd` is an open non-blocking self-pipe write descriptor and
    // `&byte` is 1 valid stack byte.
    let _ = unsafe { libc::write(fd, std::ptr::from_ref(&byte).cast::<libc::c_void>(), 1) };
    // SAFETY: restoring the thread-local `errno` captured on entry keeps
    // interrupted code from observing a clobbered `errno`.
    unsafe { restore_errno(saved_errno) };
}

/// Async-signal-safe `SIGINT`/`SIGTERM` handler: writes one byte to the
/// non-blocking self-pipe while preserving thread-local `errno`.
#[cfg(unix)]
unsafe extern "C" fn handle_shutdown_signal(_signum: libc::c_int) {
    let fd = WAKE_WRITE_FD.load(Ordering::Acquire);
    if fd >= 0 {
        // SAFETY: `fd` is the open non-blocking self-pipe write descriptor
        // registered before `sigaction` installed this handler and cleared to
        // `-1` strictly before the pipe descriptor is closed.
        unsafe { write_signal_wake_preserving_errno(fd) };
    }
}

#[cfg(unix)]
fn create_self_pipe(serve_dir: &Path) -> Result<(OwnedFd, OwnedFd), UpstrokeError> {
    let mut fds: [libc::c_int; 2] = [-1, -1];
    // SAFETY: `fds` is a valid writable 2-element `c_int` array for `libc::pipe`.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(UpstrokeError::Filesystem {
            operation: "create capacity serve signal self-pipe",
            path: serve_dir.to_path_buf(),
            source: std::io::Error::last_os_error(),
        });
    }
    let [raw_read, raw_write] = fds;
    // SAFETY: `libc::pipe` returned 0, so `raw_read` and `raw_write` are two
    // distinct, open, owned descriptors. Wrapping both in `OwnedFd` right away
    // guarantees neither leaks on a subsequent `fcntl` failure.
    let read_fd = unsafe { OwnedFd::from_raw_fd(raw_read) };
    // SAFETY: see above (`raw_write` is the distinct write end of the pipe).
    let write_fd = unsafe { OwnedFd::from_raw_fd(raw_write) };
    configure_cloexec_nonblock(&read_fd, serve_dir)?;
    configure_cloexec_nonblock(&write_fd, serve_dir)?;
    Ok((read_fd, write_fd))
}

#[cfg(unix)]
fn configure_cloexec_nonblock(fd: &OwnedFd, serve_dir: &Path) -> Result<(), UpstrokeError> {
    let raw = fd.as_raw_fd();
    // SAFETY: `fd` owns a live Unix file descriptor; `F_GETFD` takes no third argument.
    let fd_flags = unsafe { libc::fcntl(raw, libc::F_GETFD) };
    if fd_flags < 0 {
        return Err(UpstrokeError::Filesystem {
            operation: "read descriptor flags on capacity serve self-pipe",
            path: serve_dir.to_path_buf(),
            source: std::io::Error::last_os_error(),
        });
    }
    // SAFETY: `fd` owns a live Unix file descriptor; `F_SETFD` takes an integer flag mask.
    if unsafe { libc::fcntl(raw, libc::F_SETFD, fd_flags | libc::FD_CLOEXEC) } < 0 {
        return Err(UpstrokeError::Filesystem {
            operation: "set FD_CLOEXEC on capacity serve self-pipe",
            path: serve_dir.to_path_buf(),
            source: std::io::Error::last_os_error(),
        });
    }
    // SAFETY: `fd` owns a live Unix file descriptor; `F_GETFL` takes no third argument.
    let status_flags = unsafe { libc::fcntl(raw, libc::F_GETFL) };
    if status_flags < 0 {
        return Err(UpstrokeError::Filesystem {
            operation: "read status flags on capacity serve self-pipe",
            path: serve_dir.to_path_buf(),
            source: std::io::Error::last_os_error(),
        });
    }
    // SAFETY: `fd` owns a live Unix file descriptor; `F_SETFL` takes an integer status mask.
    if unsafe { libc::fcntl(raw, libc::F_SETFL, status_flags | libc::O_NONBLOCK) } < 0 {
        return Err(UpstrokeError::Filesystem {
            operation: "set O_NONBLOCK on capacity serve self-pipe",
            path: serve_dir.to_path_buf(),
            source: std::io::Error::last_os_error(),
        });
    }
    Ok(())
}

#[cfg(unix)]
fn install_signal_handlers(
    serve_dir: &Path,
    wake_read: OwnedFd,
    wake_pipe: Arc<WakePipe>,
    guard: &mut CleanupGuard,
) -> Result<(), UpstrokeError> {
    let write_raw = wake_pipe.write_fd.as_raw_fd();
    if WAKE_WRITE_FD
        .compare_exchange(-1, write_raw, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err(UpstrokeError::Refused {
            message: "capacity serve signal handlers are already active in this process. Nothing \
                      was started"
                .to_owned(),
        });
    }
    *guard = CleanupGuard::SignalHandlers(Box::new(SignalHandlerState {
        prev_sigint: None,
        prev_sigterm: None,
        wake_pipe: Some(wake_pipe),
        wake_read: Some(wake_read),
        claimed_global: true,
    }));

    // SAFETY: `libc::sigaction` is a C POD struct; zero-initialization is valid
    // before setting `sa_sigaction`, `sa_mask`, and `sa_flags`.
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction =
        (handle_shutdown_signal as unsafe extern "C" fn(libc::c_int) as *const ()).addr();
    // SAFETY: `action.sa_mask` is a valid aligned stack-owned `libc::sigset_t`.
    if unsafe { libc::sigemptyset(std::ptr::from_mut(&mut action.sa_mask)) } != 0 {
        return Err(UpstrokeError::Filesystem {
            operation: "initialize capacity serve signal mask",
            path: serve_dir.to_path_buf(),
            source: std::io::Error::last_os_error(),
        });
    }
    action.sa_flags = libc::SA_RESTART;

    // SAFETY: `libc::sigaction` is a C POD struct; zeroed storage receives the prior handler.
    let mut prev_int: libc::sigaction = unsafe { std::mem::zeroed() };
    // SAFETY: `action` carries an async-signal-safe handler with an initialized
    // mask and `prev_int` is valid writable storage for the prior `SIGINT` action.
    if unsafe { libc::sigaction(libc::SIGINT, &action, &mut prev_int) } != 0 {
        return Err(UpstrokeError::Filesystem {
            operation: "install SIGINT handler for capacity serve",
            path: serve_dir.to_path_buf(),
            source: std::io::Error::last_os_error(),
        });
    }
    if let CleanupGuard::SignalHandlers(state) = guard {
        state.prev_sigint = Some(prev_int);
    }

    // SAFETY: `libc::sigaction` is a C POD struct; zeroed storage receives the prior handler.
    let mut prev_term: libc::sigaction = unsafe { std::mem::zeroed() };
    // SAFETY: `action` carries an async-signal-safe handler with an initialized
    // mask and `prev_term` is valid writable storage for the prior `SIGTERM` action.
    if unsafe { libc::sigaction(libc::SIGTERM, &action, &mut prev_term) } != 0 {
        return Err(UpstrokeError::Filesystem {
            operation: "install SIGTERM handler for capacity serve",
            path: serve_dir.to_path_buf(),
            source: std::io::Error::last_os_error(),
        });
    }
    if let CleanupGuard::SignalHandlers(state) = guard {
        state.prev_sigterm = Some(prev_term);
    }

    Ok(())
}

#[cfg(unix)]
fn drain_wake_pipe(fd: libc::c_int) {
    let mut buf = [0_u8; 64];
    loop {
        // SAFETY: `fd` is our live non-blocking self-pipe read descriptor and
        // `buf` is a writable 64-byte stack buffer for the duration of the call.
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast::<libc::c_void>(), buf.len()) };
        if n > 0 {
            continue;
        }
        if n < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        break;
    }
}

#[cfg(unix)]
fn bind_serve_socket(socket_path: &Path) -> Result<(UnixListener, CleanupGuard), UpstrokeError> {
    match std::fs::symlink_metadata(socket_path) {
        Ok(meta) => {
            if !meta.file_type().is_socket() {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "capacity serve socket path `{}` already exists and is not a Unix domain \
                         socket; refusing to unlink or overwrite it. Nothing was started",
                        one_line(socket_path.display().to_string()),
                    ),
                });
            }
            // Safe because `serve.lock` is exclusively held by this process.
            std::fs::remove_file(socket_path).map_err(|source| UpstrokeError::Filesystem {
                operation: "remove stale capacity serve socket",
                path: socket_path.to_path_buf(),
                source,
            })?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(source) => {
            return Err(UpstrokeError::Filesystem {
                operation: "inspect capacity serve socket path",
                path: socket_path.to_path_buf(),
                source,
            });
        }
    }

    let listener = UnixListener::bind(socket_path).map_err(|source| UpstrokeError::Filesystem {
        operation: "bind capacity serve Unix socket",
        path: socket_path.to_path_buf(),
        source,
    })?;
    let bound_meta =
        std::fs::symlink_metadata(socket_path).map_err(|source| UpstrokeError::Filesystem {
            operation: "stat bound capacity serve Unix socket",
            path: socket_path.to_path_buf(),
            source,
        })?;
    if !bound_meta.file_type().is_socket() {
        return Err(UpstrokeError::Refused {
            message: format!(
                "bound capacity serve socket path `{}` is not a Unix domain socket. Nothing was \
                 started",
                one_line(socket_path.display().to_string()),
            ),
        });
    }
    let socket_guard = CleanupGuard::SocketFile {
        path: Some(socket_path.to_path_buf()),
        dev_ino: Some((bound_meta.dev(), bound_meta.ino())),
    };

    std::fs::set_permissions(socket_path, Permissions::from_mode(0o600)).map_err(|source| {
        UpstrokeError::Filesystem {
            operation: "set permissions on capacity serve Unix socket",
            path: socket_path.to_path_buf(),
            source,
        }
    })?;
    listener
        .set_nonblocking(true)
        .map_err(|source| UpstrokeError::Filesystem {
            operation: "set nonblocking mode on capacity serve Unix listener",
            path: socket_path.to_path_buf(),
            source,
        })?;

    Ok((listener, socket_guard))
}

#[cfg(unix)]
struct HandlerState {
    ledger: Ledger,
    log: ServeLog,
    poisoned: bool,
    fatal_error: Option<UpstrokeError>,
}

/// Shared runtime state jointly owned by the accept loop and its bounded
/// connection worker threads (`<= MAX_CONCURRENT_CONNECTIONS`).
#[cfg(unix)]
struct ServeShared {
    pools: Vec<Listed>,
    /// Serializes one protocol line at a time through `decide` -> `apply` ->
    /// durable `append_and_sync` (write-before-send, DESIGN.md §27). Never held
    /// across socket reads or writes; no other lock is acquired under it.
    state: Mutex<HandlerState>,
    shutting_down: Arc<AtomicBool>,
    wake_pipe: Arc<WakePipe>,
    read_line_timeout: Duration,
    idle_poll_slice: Duration,
    write_timeout: Duration,
}

#[cfg(unix)]
fn reap_finished_workers(workers: &mut Vec<thread::JoinHandle<()>>) -> bool {
    let mut panicked = false;
    let mut i = 0;
    while i < workers.len() {
        if workers.get(i).is_some_and(thread::JoinHandle::is_finished) {
            let handle = workers.swap_remove(i);
            if handle.join().is_err() {
                panicked = true;
            }
        } else {
            i += 1;
        }
    }
    panicked
}

#[cfg(unix)]
fn try_reserve_connection_slot(active: &Arc<AtomicUsize>) -> Option<CleanupGuard> {
    let mut current = active.load(Ordering::Acquire);
    loop {
        if current >= MAX_CONCURRENT_CONNECTIONS {
            return None;
        }
        match active.compare_exchange_weak(
            current,
            current + 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => {
                return Some(CleanupGuard::ConnectionSlot {
                    active: Arc::clone(active),
                });
            }
            Err(observed) => current = observed,
        }
    }
}

#[cfg(unix)]
enum AcceptOutcome {
    Drained,
    TransientError,
}

#[cfg(unix)]
fn record_accept_error(err: &std::io::Error, warned: &mut bool, on_warning: &mut dyn FnMut(&str)) {
    if !*warned {
        *warned = true;
        on_warning(&one_line(format!(
            "capacity serve accept failed ({err}); backing off {ACCEPT_ERROR_BACKOFF_MS}ms before \
             retrying"
        )));
    }
}

#[cfg(unix)]
fn record_spawn_error(err: &std::io::Error, warned: &mut bool, on_warning: &mut dyn FnMut(&str)) {
    if !*warned {
        *warned = true;
        on_warning(&one_line(format!(
            "capacity serve worker thread spawn failed ({err}); closing accepted connection"
        )));
    }
}

#[cfg(unix)]
struct AcceptLoopContext<'a> {
    shared: &'a Arc<ServeShared>,
    active_connections: &'a Arc<AtomicUsize>,
    workers: &'a mut Vec<thread::JoinHandle<()>>,
    worker_panicked: &'a mut bool,
    accept_error_warned: &'a mut bool,
    spawn_error_warned: &'a mut bool,
}

#[cfg(unix)]
fn wait_accept_backoff(wake_read_raw: libc::c_int, backoff_ms: libc::c_int) -> bool {
    let mut wake_only = [libc::pollfd {
        fd: wake_read_raw,
        events: libc::POLLIN,
        revents: 0,
    }];
    // SAFETY: `wake_only` points to 1 initialized `libc::pollfd` entry
    // referencing the live `wake_read_raw` self-pipe descriptor owned by the
    // caller's frame.
    let ready = unsafe { libc::poll(wake_only.as_mut_ptr(), 1, backoff_ms) };
    let [wake_pfd] = wake_only;
    ready > 0
        && wake_pfd.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0
}

#[cfg(unix)]
fn accept_pending_connections_with(
    mut accept_next: impl FnMut() -> std::io::Result<UnixStream>,
    mut spawn_worker: impl FnMut(Box<dyn FnOnce() + Send>) -> std::io::Result<thread::JoinHandle<()>>,
    ctx: &mut AcceptLoopContext<'_>,
    on_warning: &mut dyn FnMut(&str),
) -> AcceptOutcome {
    loop {
        if ctx.shared.shutting_down.load(Ordering::Acquire) {
            return AcceptOutcome::Drained;
        }
        match accept_next() {
            Ok(stream) => {
                *ctx.accept_error_warned = false;
                *ctx.worker_panicked |= reap_finished_workers(ctx.workers);
                if let Some(slot_guard) = try_reserve_connection_slot(ctx.active_connections) {
                    let conn_shared = Arc::clone(ctx.shared);
                    let spawned = spawn_worker(Box::new(move || {
                        let _slot = slot_guard;
                        handle_connection(stream, &conn_shared);
                    }));
                    match spawned {
                        Ok(handle) => {
                            *ctx.spawn_error_warned = false;
                            ctx.workers.push(handle);
                        }
                        Err(err) => {
                            record_spawn_error(&err, ctx.spawn_error_warned, on_warning);
                        }
                    }
                } else {
                    drop(stream);
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                return AcceptOutcome::Drained;
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => {
                record_accept_error(&err, ctx.accept_error_warned, on_warning);
                return AcceptOutcome::TransientError;
            }
        }
    }
}

#[cfg(unix)]
fn accept_pending_connections(
    listener: &UnixListener,
    ctx: &mut AcceptLoopContext<'_>,
    on_warning: &mut dyn FnMut(&str),
) -> AcceptOutcome {
    accept_pending_connections_with(
        || listener.accept().map(|(stream, _addr)| stream),
        |task| {
            thread::Builder::new()
                .name("capacity-serve-conn".to_owned())
                .spawn(task)
        },
        ctx,
        on_warning,
    )
}

#[cfg(unix)]
enum LineRead {
    Line(Vec<u8>),
    Overlong(Vec<u8>),
    CloseSilently,
}

#[cfg(unix)]
enum ConsumeState {
    NeedMore,
    Complete,
    Overlong,
}

#[cfg(unix)]
fn consume_into_line(src: &[u8], buf: &mut Vec<u8>, leftover: &mut Vec<u8>) -> ConsumeState {
    let remaining = MAX_FRAME_BYTES.saturating_sub(buf.len());
    if remaining == 0 {
        return ConsumeState::Overlong;
    }
    let take_max = src.len().min(remaining);
    let window = src.get(..take_max).unwrap_or_default();
    if let Some(lf_pos) = window.iter().position(|&byte| byte == b'\n') {
        let upto_lf = window.get(..=lf_pos).unwrap_or_default();
        buf.extend_from_slice(upto_lf);
        if let Some(rest) = src.get(lf_pos + 1..) {
            leftover.extend_from_slice(rest);
        }
        return ConsumeState::Complete;
    }
    buf.extend_from_slice(window);
    if buf.len() >= MAX_FRAME_BYTES {
        return ConsumeState::Overlong;
    }
    ConsumeState::NeedMore
}

#[cfg(unix)]
fn read_bounded_line(
    stream: &mut UnixStream,
    pending: &mut Vec<u8>,
    shutting_down: &AtomicBool,
    read_line_timeout: Duration,
    idle_poll_slice: Duration,
) -> LineRead {
    let mut buf = Vec::new();
    if !pending.is_empty() {
        let carried = std::mem::take(pending);
        match consume_into_line(&carried, &mut buf, pending) {
            ConsumeState::Complete => {
                buf.pop();
                return LineRead::Line(buf);
            }
            ConsumeState::Overlong => return LineRead::Overlong(buf),
            ConsumeState::NeedMore => {}
        }
    }

    let mut deadline = if buf.is_empty() {
        None
    } else {
        Some(Instant::now() + read_line_timeout)
    };
    let mut chunk = [0_u8; 8_192];
    let mut applied_timeout: Option<Duration> = None;

    loop {
        let desired_timeout = match deadline {
            None => {
                if shutting_down.load(Ordering::Acquire) {
                    return LineRead::CloseSilently;
                }
                idle_poll_slice
            }
            Some(end) => {
                let now = Instant::now();
                if now >= end {
                    return LineRead::CloseSilently;
                }
                let remaining = end.saturating_duration_since(now);
                remaining.min(idle_poll_slice).max(Duration::from_millis(1))
            }
        };
        if applied_timeout != Some(desired_timeout) {
            if stream.set_read_timeout(Some(desired_timeout)).is_err() {
                return LineRead::CloseSilently;
            }
            applied_timeout = Some(desired_timeout);
        }

        match stream.read(&mut chunk) {
            Ok(0) => {
                // Clean EOF (`buf.is_empty()`) or EOF without LF (`buf.len() <= MAX_LINE_BYTES`):
                // close silently, log nothing, send nothing (DESIGN.md §27).
                return LineRead::CloseSilently;
            }
            Ok(n) => {
                if deadline.is_none() {
                    deadline = Some(Instant::now() + read_line_timeout);
                }
                let received = chunk.get(..n).unwrap_or_default();
                match consume_into_line(received, &mut buf, pending) {
                    ConsumeState::Complete => {
                        buf.pop();
                        return LineRead::Line(buf);
                    }
                    ConsumeState::Overlong => return LineRead::Overlong(buf),
                    ConsumeState::NeedMore => {
                        if deadline.is_some_and(|end| Instant::now() >= end) {
                            return LineRead::CloseSilently;
                        }
                    }
                }
            }
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::Interrupted
                ) =>
            {
                if deadline.is_some_and(|end| Instant::now() >= end) {
                    return LineRead::CloseSilently;
                }
                if shutting_down.load(Ordering::Acquire) {
                    return LineRead::CloseSilently;
                }
            }
            Err(_) => return LineRead::CloseSilently,
        }
    }
}

#[cfg(unix)]
fn process_line(line: &[u8], shared: &ServeShared) -> Option<String> {
    let reply = {
        let Ok(mut state) = shared.state.lock() else {
            shared.shutting_down.store(true, Ordering::Release);
            shared.wake_pipe.wake();
            return None;
        };
        if state.poisoned {
            return None;
        }
        let Some(now) = Time::from_unix(util::unix_seconds_now()) else {
            state.poisoned = true;
            if state.fatal_error.is_none() {
                state.fatal_error = Some(UpstrokeError::Refused {
                    message: "system clock is outside the capacity protocol representable range \
                              (1970-01-01T00:00:00Z..=9999-12-31T23:59:59Z)"
                        .to_owned(),
                });
            }
            drop(state);
            shared.shutting_down.store(true, Ordering::Release);
            shared.wake_pipe.wake();
            return None;
        };
        let record = state.ledger.decide(line, now, &shared.pools);
        if state.ledger.apply(&record).is_err() {
            state.poisoned = true;
            if state.fatal_error.is_none() {
                state.fatal_error = Some(UpstrokeError::EventLog {
                    path: state.log.path.clone(),
                    message: "capacity serve ledger refused to apply its own decision".to_owned(),
                });
            }
            drop(state);
            shared.shutting_down.store(true, Ordering::Release);
            shared.wake_pipe.wake();
            return None;
        }
        if let Err(err) = state.log.append_and_sync(&record) {
            state.poisoned = true;
            if state.fatal_error.is_none() {
                state.fatal_error = Some(err);
            }
            drop(state);
            shared.shutting_down.store(true, Ordering::Release);
            shared.wake_pipe.wake();
            return None;
        }
        record.line()
    };
    Some(reply)
}

#[cfg(unix)]
fn handle_connection(mut stream: UnixStream, shared: &ServeShared) {
    // BSD/macOS inherits `O_NONBLOCK` from a non-blocking listener onto
    // accepted sockets; restore blocking mode before applying bounded timeouts.
    if stream.set_nonblocking(false).is_err() {
        return;
    }
    if stream
        .set_write_timeout(Some(shared.write_timeout))
        .is_err()
    {
        return;
    }

    let mut pending = Vec::new();
    loop {
        if shared.shutting_down.load(Ordering::Acquire) {
            break;
        }
        let (line, close_after) = match read_bounded_line(
            &mut stream,
            &mut pending,
            &shared.shutting_down,
            shared.read_line_timeout,
            shared.idle_poll_slice,
        ) {
            LineRead::Line(line) => (line, false),
            LineRead::Overlong(line) => (line, true),
            LineRead::CloseSilently => break,
        };

        let Some(reply) = process_line(&line, shared) else {
            break;
        };

        let mut wire = reply;
        wire.push('\n');
        if stream.write_all(wire.as_bytes()).is_err() || stream.flush().is_err() {
            break;
        }
        if close_after {
            let _ = stream.shutdown(Shutdown::Write);
            break;
        }
    }
}

#[cfg(unix)]
fn lock_type(kind: impl Into<libc::c_int>) -> libc::c_short {
    kind.into() as libc::c_short
}

#[cfg(unix)]
fn flock_struct(kind: libc::c_short) -> libc::flock {
    libc::flock {
        l_type: kind,
        l_whence: libc::SEEK_SET as libc::c_short,
        l_start: 0,
        l_len: 0,
        l_pid: 0,
    }
}

#[cfg(unix)]
fn query_lock_holder_pid(file: &File) -> Option<u32> {
    let mut request = flock_struct(lock_type(libc::F_WRLCK));
    // SAFETY: `file` owns a live Unix file descriptor and `request` is a valid,
    // initialized `libc::flock` structure passed by mutable pointer for `F_GETLK`.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLK, &mut request) } != 0 {
        return None;
    }
    if request.l_type == lock_type(libc::F_UNLCK) {
        return None;
    }
    u32::try_from(request.l_pid).ok()
}

#[cfg(unix)]
fn verify_private_regular_file(
    path: &Path,
    meta: &std::fs::Metadata,
    euid: u32,
    label: &str,
) -> Result<(), UpstrokeError> {
    if !meta.file_type().is_file() {
        return Err(UpstrokeError::Refused {
            message: format!(
                "{label} `{}` is not a regular file. Nothing was started",
                one_line(path.display().to_string()),
            ),
        });
    }
    if meta.uid() != euid {
        return Err(UpstrokeError::Refused {
            message: format!(
                "{label} `{}` is owned by uid {}, not effective uid {}. Nothing was started",
                one_line(path.display().to_string()),
                meta.uid(),
                euid,
            ),
        });
    }
    let mode = meta.mode() & 0o7777;
    if mode & 0o077 != 0 {
        return Err(UpstrokeError::Refused {
            message: format!(
                "{label} `{}` has mode {:04o} (group or other permissions are set); expected 0600. \
                 Nothing was started",
                one_line(path.display().to_string()),
                mode,
            ),
        });
    }
    Ok(())
}

#[cfg(unix)]
fn acquire_serve_lock(serve_dir: &Path) -> Result<CleanupGuard, UpstrokeError> {
    let lock_path = serve_dir.join(LOCK_FILE_NAME);
    // SAFETY: `geteuid` is a thread-safe read-only process query that cannot fail.
    let euid = unsafe { libc::geteuid() };

    let mut claims = serve_lock_claims()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    // Check the in-process claim table via `lstat` before opening any descriptor:
    // closing a second descriptor on an inode locked with POSIX `fcntl(F_SETLK)`
    // releases every lock this process holds on that inode.
    match std::fs::symlink_metadata(&lock_path) {
        Ok(lstat_meta) => {
            if !lstat_meta.file_type().is_file() {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "capacity serve lock `{}` is not a regular file. Nothing was started",
                        one_line(lock_path.display().to_string()),
                    ),
                });
            }
            let key = (lstat_meta.dev(), lstat_meta.ino());
            if claims.contains(&key) {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "capacity serve is already running in this process (pid {}) for `{}`. \
                         Nothing was started",
                        std::process::id(),
                        one_line(serve_dir.display().to_string()),
                    ),
                });
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(source) => {
            return Err(UpstrokeError::Filesystem {
                operation: "inspect capacity serve lock file",
                path: lock_path,
                source,
            });
        }
    }

    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&lock_path)
        .map_err(|source| UpstrokeError::Refused {
            message: format!(
                "capacity serve lock `{}` could not be opened safely: {source}. Nothing was \
                 started",
                one_line(lock_path.display().to_string()),
            ),
        })?;
    let meta = file
        .metadata()
        .map_err(|source| UpstrokeError::Filesystem {
            operation: "stat capacity serve lock file",
            path: lock_path.clone(),
            source,
        })?;
    verify_private_regular_file(&lock_path, &meta, euid, "capacity serve lock")?;

    let key = (meta.dev(), meta.ino());
    if claims.contains(&key) {
        return Err(UpstrokeError::Refused {
            message: format!(
                "capacity serve is already running in this process (pid {}) for `{}`. Nothing was \
                 started",
                std::process::id(),
                one_line(serve_dir.display().to_string()),
            ),
        });
    }

    let request = flock_struct(lock_type(libc::F_WRLCK));
    // SAFETY: `file` owns a live Unix file descriptor and `request` is a valid,
    // initialized `libc::flock` structure passed by pointer for non-blocking `F_SETLK`.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLK, &request) } != 0 {
        let error = std::io::Error::last_os_error();
        let would_block = matches!(
            error.raw_os_error(),
            Some(code) if code == libc::EACCES || code == libc::EAGAIN
        );
        if would_block {
            let holder = match query_lock_holder_pid(&file) {
                Some(pid) => format!(" (held by pid {pid})"),
                None => String::new(),
            };
            return Err(UpstrokeError::Refused {
                message: format!(
                    "capacity serve is already running for `{}`{holder}. Nothing was started",
                    one_line(serve_dir.display().to_string()),
                ),
            });
        }
        return Err(UpstrokeError::Filesystem {
            operation: "lock capacity serve lock file",
            path: lock_path,
            source: error,
        });
    }

    claims.insert(key);
    Ok(CleanupGuard::LockClaim {
        file: Some(file),
        key,
    })
}

/// Append-only durable handle to the `capacity serve` JSONL decision log.
#[cfg(unix)]
struct ServeLog {
    path: PathBuf,
    file: File,
    write_fault: Option<WriteFaultHook>,
}

#[cfg(unix)]
impl ServeLog {
    fn append_and_sync(&mut self, record: &Record) -> Result<(), UpstrokeError> {
        if let Some(hook) = self.write_fault.as_mut() {
            hook(record).map_err(|source| UpstrokeError::Filesystem {
                operation: "append to capacity serve log",
                path: self.path.clone(),
                source,
            })?;
        }
        let mut line = log_codec::encode_record(record);
        line.push('\n');
        self.file
            .write_all(line.as_bytes())
            .map_err(|source| UpstrokeError::Filesystem {
                operation: "append to capacity serve log",
                path: self.path.clone(),
                source,
            })?;
        self.file
            .flush()
            .map_err(|source| UpstrokeError::Filesystem {
                operation: "flush capacity serve log",
                path: self.path.clone(),
                source,
            })?;
        self.file
            .sync_data()
            .map_err(|source| UpstrokeError::Filesystem {
                operation: "sync capacity serve log",
                path: self.path.clone(),
                source,
            })?;
        Ok(())
    }
}

#[cfg(unix)]
fn open_and_replay_log(
    serve_dir: &Path,
    log_path: &Path,
    on_warning: &mut dyn FnMut(&str),
) -> Result<(Ledger, ServeLog), UpstrokeError> {
    // SAFETY: `geteuid` is a thread-safe read-only process query that cannot fail.
    let euid = unsafe { libc::geteuid() };

    let (mut file, freshly_made) = match OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(log_path)
    {
        Ok(file) => (file, true),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
                .open(log_path)
                .map_err(|source| UpstrokeError::Refused {
                    message: format!(
                        "capacity serve log `{}` could not be opened safely: {source}. Nothing \
                         was started",
                        one_line(log_path.display().to_string()),
                    ),
                })?;
            (file, false)
        }
        Err(source) => {
            return Err(UpstrokeError::Filesystem {
                operation: "create capacity serve log",
                path: log_path.to_path_buf(),
                source,
            });
        }
    };

    let initial_meta = file
        .metadata()
        .map_err(|source| UpstrokeError::Filesystem {
            operation: "stat capacity serve log",
            path: log_path.to_path_buf(),
            source,
        })?;
    verify_private_regular_file(log_path, &initial_meta, euid, "capacity serve log")?;

    if freshly_made {
        util::fsync_file(&file).map_err(|source| UpstrokeError::Filesystem {
            operation: "sync new capacity serve log",
            path: log_path.to_path_buf(),
            source,
        })?;
        util::fsync_dir(serve_dir).map_err(|source| UpstrokeError::Filesystem {
            operation: "sync capacity serve directory after creating log",
            path: serve_dir.to_path_buf(),
            source,
        })?;
    }

    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|source| UpstrokeError::Io {
            path: log_path.to_path_buf(),
            source,
        })?;

    let torn_keep = if !bytes.is_empty() && bytes.last() != Some(&b'\n') {
        let keep = bytes
            .iter()
            .rposition(|&byte| byte == b'\n')
            .map_or(0, |index| index + 1);
        Some(keep)
    } else {
        None
    };

    let complete_prefix = match torn_keep {
        Some(keep) => bytes.get(..keep).unwrap_or_default(),
        None => bytes.as_slice(),
    };
    let records =
        log_codec::decode_log_lines(complete_prefix).map_err(|error| UpstrokeError::EventLog {
            path: log_path.to_path_buf(),
            message: format!("corrupt capacity serve log: {error}"),
        })?;
    let ledger = Ledger::replay(&records).map_err(|error| UpstrokeError::EventLog {
        path: log_path.to_path_buf(),
        message: format!("capacity serve log replay refused: {error}"),
    })?;

    if let Some(keep) = torn_keep {
        let discarded = bytes.len().saturating_sub(keep);
        let keep_u64 = u64::try_from(keep).map_err(|_| UpstrokeError::EventLog {
            path: log_path.to_path_buf(),
            message: "capacity serve log length overflows u64".to_owned(),
        })?;
        file.set_len(keep_u64)
            .map_err(|source| UpstrokeError::Filesystem {
                operation: "truncate torn trailing line from capacity serve log",
                path: log_path.to_path_buf(),
                source,
            })?;
        util::fsync_file(&file).map_err(|source| UpstrokeError::Filesystem {
            operation: "sync truncated capacity serve log",
            path: log_path.to_path_buf(),
            source,
        })?;
        util::fsync_dir(serve_dir).map_err(|source| UpstrokeError::Filesystem {
            operation: "sync capacity serve directory after torn-tail truncation",
            path: serve_dir.to_path_buf(),
            source,
        })?;
        on_warning(&one_line(format!(
            "truncated torn trailing line ({discarded} byte(s)) from capacity serve log {}",
            log_path.display(),
        )));
    }

    let append_file = OpenOptions::new()
        .append(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(log_path)
        .map_err(|source| UpstrokeError::Refused {
            message: format!(
                "capacity serve log `{}` could not be reopened for append safely: {source}. \
                 Nothing was started",
                one_line(log_path.display().to_string()),
            ),
        })?;
    let append_meta = append_file
        .metadata()
        .map_err(|source| UpstrokeError::Filesystem {
            operation: "stat capacity serve append handle",
            path: log_path.to_path_buf(),
            source,
        })?;
    verify_private_regular_file(log_path, &append_meta, euid, "capacity serve log")?;
    if append_meta.dev() != initial_meta.dev() || append_meta.ino() != initial_meta.ino() {
        return Err(UpstrokeError::Refused {
            message: format!(
                "capacity serve log `{}` was replaced between replay and append open. Nothing was \
                 started",
                one_line(log_path.display().to_string()),
            ),
        });
    }

    Ok((
        ledger,
        ServeLog {
            path: log_path.to_path_buf(),
            file: append_file,
            write_fault: None,
        },
    ))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[cfg(unix)]
    const MAX_TEST_REL_SOCK_BYTES: usize = 45;

    fn assert_refused_contains(err: &UpstrokeError, expected: &str) {
        match err {
            UpstrokeError::Refused { message } => {
                assert!(
                    message.contains(expected),
                    "expected UpstrokeError::Refused containing `{expected}`, got: {message}",
                );
            }
            other => {
                panic!("expected UpstrokeError::Refused containing `{expected}`, got: {other:?}")
            }
        }
    }

    #[test]
    fn default_socket_path_joins_serve_dir_and_canonical_filename() {
        assert_eq!(SOCKET_FILE_NAME, "serve.sock");
        match (default_serve_dir(), default_socket_path()) {
            (Ok(dir), Ok(socket)) => {
                assert!(
                    dir.ends_with(PathBuf::from(".upstroke").join("capacity").join("serve")),
                    "unexpected default serve dir: {}",
                    dir.display()
                );
                assert_eq!(socket, dir.join(SOCKET_FILE_NAME));
            }
            (Err(dir_err), Err(sock_err)) => {
                assert_refused_contains(&dir_err, "HOME");
                assert_refused_contains(&sock_err, "HOME");
            }
            (dir, socket) => panic!("unexpected default path mismatch: {dir:?} vs {socket:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn parent_mode_predicate_allows_own_upg_0775_and_sticky_1777_and_refuses_0777_or_foreign_0775()
    {
        // Own-user/own-group 0700, 0755, and 0775 non-sticky (Linux UPG umask 0002) pass.
        assert!(parent_mode_is_safe(0o700, 1000, 1000, 1000, 1000));
        assert!(parent_mode_is_safe(0o755, 1000, 1000, 1000, 1000));
        assert!(parent_mode_is_safe(0o775, 1000, 1000, 1000, 1000));
        // Root-owned 0755 and sticky 1777 (e.g. /tmp) pass.
        assert!(parent_mode_is_safe(0o755, 0, 0, 1000, 1000));
        assert!(parent_mode_is_safe(0o1777, 0, 0, 1000, 1000));
        // Foreign-owned parents are refused even at 0755, sticky 1777, or 0700.
        assert!(!parent_mode_is_safe(0o755, 2000, 2000, 1000, 1000));
        assert!(!parent_mode_is_safe(0o755, 2000, 1000, 1000, 1000));
        assert!(!parent_mode_is_safe(0o1777, 2000, 2000, 1000, 1000));
        assert!(!parent_mode_is_safe(0o700, 2000, 2000, 1000, 1000));
        // World-writable non-sticky 0777 is refused unconditionally (even if own uid/gid).
        assert!(!parent_mode_is_safe(0o777, 1000, 1000, 1000, 1000));
        assert!(!parent_mode_is_safe(0o777, 0, 0, 1000, 1000));
        // Group-writable non-sticky 0775 owned by foreign uid or gid is refused.
        assert!(!parent_mode_is_safe(0o775, 0, 1000, 1000, 1000));
        assert!(!parent_mode_is_safe(0o775, 1000, 2000, 1000, 1000));
        assert!(!parent_mode_is_safe(0o775, 2000, 2000, 1000, 1000));
    }

    #[test]
    fn pools_to_listed_preserves_order_keeps_unusable_and_validates_fields() {
        use crate::capacity::{Allowance, PoolKind};

        let make_pool = |name: &str, agent: &str, profile: Option<&str>, usable: bool| Pool {
            name: name.to_owned(),
            kind: PoolKind::SubscriptionWindow,
            agent: agent.to_owned(),
            window: None,
            weekly: false,
            sources: Vec::new(),
            safety_margin: 0.0,
            reserve: 0.0,
            monthly_allowance: Allowance::Auto,
            endpoint: None,
            profile: profile.map(str::to_owned),
            usage: None,
            usable,
        };

        let pools = vec![
            make_pool("zeta", "claude-code", Some("/profiles/z"), true),
            make_pool("alpha", "custom-agent", None, false),
        ];
        let listed = pools_to_listed(&pools).expect("valid pools convert");
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].agent.as_str(), "claude-code");
        assert!(listed[0].binding.pool.names("zeta"));
        assert_eq!(
            listed[0].binding.profile.as_ref().map(Profile::as_str),
            Some("/profiles/z")
        );
        assert_eq!(listed[1].agent.as_str(), "custom-agent");
        assert!(listed[1].binding.pool.names("alpha"));
        assert!(listed[1].binding.profile.is_none());

        let bad_agent = vec![make_pool("bad", "bad agent!", None, true)];
        let bad_agent_err = pools_to_listed(&bad_agent).expect_err("invalid agent token refused");
        assert_refused_contains(
            &bad_agent_err,
            "cannot be represented as a capacity protocol token",
        );

        let empty_profile = vec![make_pool("bad", "claude-code", Some(""), true)];
        let empty_profile_err = pools_to_listed(&empty_profile).expect_err("empty profile refused");
        assert_refused_contains(
            &empty_profile_err,
            "profile path that cannot be represented",
        );
    }

    #[cfg(unix)]
    fn scratch(tag: &str) -> crate::rundir::scratch_tree::ScratchTree {
        assert!(
            tag.len() <= 6,
            "scratch tag `{tag}` exceeds 6 bytes and risks macOS 103-byte sun_path limit"
        );
        let parent = std::env::temp_dir();
        crate::rundir::scratch_tree::acquire(&parent, tag).expect("acquire scratch tree")
    }

    #[cfg(unix)]
    fn assert_short_socket_path(sock_path: &Path) {
        let temp = std::env::temp_dir();
        let rel = sock_path
            .strip_prefix(&temp)
            .expect("non-overlong test socket path must live under std::env::temp_dir()");
        let rel_bytes = rel.as_os_str().as_bytes().len();
        assert!(
            rel_bytes <= MAX_TEST_REL_SOCK_BYTES,
            "test socket relative path `{}` is {rel_bytes} bytes (> {MAX_TEST_REL_SOCK_BYTES}); \
             macOS sun_path limit is 103 bytes",
            rel.display(),
        );
    }

    #[cfg(unix)]
    fn checked_serve_dir(tree: &crate::rundir::scratch_tree::ScratchTree, rel: &str) -> PathBuf {
        let dir = tree.path().join(rel);
        assert_short_socket_path(&dir.join(SOCKET_FILE_NAME));
        dir
    }

    #[cfg(unix)]
    struct RunningServer {
        socket_path: PathBuf,
        wake: Arc<WakePipe>,
        warning_rx: std::sync::mpsc::Receiver<String>,
        handle: thread::JoinHandle<Result<(), UpstrokeError>>,
    }

    #[cfg(unix)]
    impl RunningServer {
        fn drain_live_warnings(&self) -> Vec<String> {
            let mut drained = Vec::new();
            while let Ok(warning) = self.warning_rx.try_recv() {
                drained.push(warning);
            }
            drained
        }

        fn stop_and_join(self) -> (Result<(), UpstrokeError>, Vec<String>) {
            let Self {
                wake,
                warning_rx,
                handle,
                ..
            } = self;
            wake.wake();
            let result = handle.join().expect("server thread must not panic");
            let mut warnings = Vec::new();
            while let Ok(warning) = warning_rx.try_recv() {
                warnings.push(warning);
            }
            (result, warnings)
        }
    }

    #[cfg(unix)]
    fn spawn_server_with_timeouts(
        options: ServeOptions,
        read_line_timeout: Duration,
        idle_poll_slice: Duration,
        write_timeout: Duration,
        write_fault: Option<WriteFaultHook>,
    ) -> RunningServer {
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<(PathBuf, Arc<WakePipe>)>(1);
        let (warning_tx, warning_rx) = std::sync::mpsc::channel::<String>();
        let handle = thread::Builder::new()
            .name("capacity-serve-test".to_owned())
            .spawn(move || {
                let mut on_warning = |warning: &str| {
                    let _ = warning_tx.send(warning.to_owned());
                };
                let hooks = ServeHooks {
                    install_signals: false,
                    read_line_timeout,
                    idle_poll_slice,
                    write_timeout,
                    on_ready: Some(Box::new(move |sock, wake| {
                        let _ = ready_tx.send((sock.to_path_buf(), wake));
                    })),
                    write_fault,
                };
                serve_unix_with_hooks(&options, &mut on_warning, hooks)
            })
            .expect("spawn server test thread");
        let (socket_path, wake) = ready_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("server must signal readiness promptly");
        assert_short_socket_path(&socket_path);
        RunningServer {
            socket_path,
            wake,
            warning_rx,
            handle,
        }
    }

    #[cfg(unix)]
    fn spawn_server_with(
        options: ServeOptions,
        read_line_timeout: Duration,
        idle_poll_slice: Duration,
        write_fault: Option<WriteFaultHook>,
    ) -> RunningServer {
        spawn_server_with_timeouts(
            options,
            read_line_timeout,
            idle_poll_slice,
            DEFAULT_WRITE_TIMEOUT,
            write_fault,
        )
    }

    #[cfg(unix)]
    fn spawn_server(options: ServeOptions) -> RunningServer {
        spawn_server_with(
            options,
            DEFAULT_READ_LINE_TIMEOUT,
            DEFAULT_IDLE_POLL_SLICE,
            None,
        )
    }

    #[cfg(unix)]
    fn connect_client(socket_path: &Path) -> UnixStream {
        let stream = UnixStream::connect(socket_path).expect("connect to capacity serve socket");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("set client read timeout");
        stream
            .set_write_timeout(Some(Duration::from_secs(5)))
            .expect("set client write timeout");
        stream
    }

    #[cfg(unix)]
    fn read_until_closed(stream: &mut UnixStream) -> Vec<u8> {
        let mut out = Vec::new();
        let mut buf = [0_u8; 4_096];
        loop {
            match stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => out.extend_from_slice(buf.get(..n).unwrap_or_default()),
                // On Linux AF_UNIX SOCK_STREAM, closing a server socket while
                // unread client bytes remain in the receive queue reports
                // ECONNRESET after any queued reply bytes have been drained.
                Err(err) if err.kind() == std::io::ErrorKind::ConnectionReset => break,
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err) => panic!("unexpected read error while waiting for socket close: {err}"),
            }
        }
        out
    }

    #[cfg(unix)]
    fn send_and_read_line(stream: &mut UnixStream, line: &str) -> String {
        let mut wire = String::with_capacity(line.len() + 1);
        wire.push_str(line);
        wire.push('\n');
        stream
            .write_all(wire.as_bytes())
            .expect("write protocol line");
        stream.flush().expect("flush protocol line");

        let mut raw = Vec::new();
        let mut byte = [0_u8; 1];
        loop {
            let n = stream.read(&mut byte).expect("read reply byte");
            assert_ne!(n, 0, "unexpected EOF while waiting for reply line");
            if byte[0] == b'\n' {
                break;
            }
            raw.push(byte[0]);
        }
        String::from_utf8(raw).expect("reply line is valid UTF-8")
    }

    #[cfg(unix)]
    fn make_request(
        work: &str,
        candidates: &[(&str, &str)],
        expected_usd_micros: Option<u64>,
        session: Option<&str>,
    ) -> protocol::Request {
        let list = protocol::Candidates::new(
            candidates
                .iter()
                .map(|&(agent, model)| protocol::Candidate {
                    agent: Token::new(agent).expect("valid agent token"),
                    model: Name::of(model),
                })
                .collect(),
        )
        .expect("valid candidates");
        protocol::Request::new(
            Token::new(work).expect("valid work token"),
            Token::new("implement").expect("valid class token"),
            list,
            expected_usd_micros.map(|m| protocol::UsdMicros::new(m).expect("valid usd")),
            session.map(Name::of),
        )
        .expect("valid request")
    }

    #[cfg(unix)]
    #[test]
    fn verify_sun_path_enforces_platform_byte_limit() {
        let max_bytes = max_sun_path_bytes();
        let ok_path = PathBuf::from("/".to_owned() + &"a".repeat(max_bytes - 1));
        verify_sun_path(&ok_path).expect("exact limit passes");

        let too_long = PathBuf::from("/".to_owned() + &"a".repeat(max_bytes));
        let err = verify_sun_path(&too_long).expect_err("overlong sun_path must be refused");
        assert_refused_contains(&err, "Unix domain socket path limit");

        // Verify the worst-case non-overlong test socket path shape stays <= 45 bytes
        // relative to `std::env::temp_dir()` (keeping macOS `sun_path` safely < 100 bytes).
        let tree = scratch("cs-ok");
        assert_short_socket_path(&tree.path().join("p").join("s").join(SOCKET_FILE_NAME));
        assert_short_socket_path(&tree.path().join("o.sock"));
    }

    #[cfg(unix)]
    #[test]
    fn startup_rejects_missing_explicit_pools_and_invalid_pool_tokens_before_touching_dir() {
        let tree = scratch("cs-arg");
        let serve_dir = checked_serve_dir(&tree, "s");

        // Missing explicit pools.toml fails before creating serve_dir.
        let missing_pools = tree.path().join("missing.toml");
        let missing_err = serve(
            &ServeOptions {
                pools_path: Some(missing_pools),
                dir: Some(serve_dir.clone()),
            },
            |_| {},
        )
        .expect_err("missing explicit pools.toml must fail");
        match &missing_err {
            UpstrokeError::Config { message, .. } => {
                assert!(
                    message.contains("pools file not found"),
                    "unexpected missing pools message: {message}"
                );
            }
            other => panic!("expected UpstrokeError::Config, got: {other:?}"),
        }
        assert!(
            !serve_dir.exists(),
            "serve_dir must not be created when explicit pools.toml is missing"
        );

        // Invalid agent token fails before creating serve_dir.
        let bad_agent_pools = tree.path().join("bad-agent.toml");
        std::fs::write(
            &bad_agent_pools,
            "[pools.p1]\nkind = \"subscription-window\"\nagent = \"bad agent!\"\n",
        )
        .expect("write bad-agent pools");
        let agent_err = serve(
            &ServeOptions {
                pools_path: Some(bad_agent_pools),
                dir: Some(serve_dir.clone()),
            },
            |_| {},
        )
        .expect_err("invalid agent token must be refused");
        assert_refused_contains(
            &agent_err,
            "cannot be represented as a capacity protocol token",
        );
        assert!(
            !serve_dir.exists(),
            "serve_dir must not be created when pool agent token is invalid"
        );

        // Empty profile fails before creating serve_dir.
        let bad_profile_pools = tree.path().join("bad-prof.toml");
        std::fs::write(
            &bad_profile_pools,
            "[pools.p1]\nkind = \"subscription-window\"\nagent = \"claude-code\"\nprofile = \"\"\n",
        )
        .expect("write bad-profile pools");
        let prof_err = serve(
            &ServeOptions {
                pools_path: Some(bad_profile_pools),
                dir: Some(serve_dir.clone()),
            },
            |_| {},
        )
        .expect_err("empty pool profile must be refused");
        assert_refused_contains(&prof_err, "profile path that cannot be represented");
        assert!(
            !serve_dir.exists(),
            "serve_dir must not be created when pool profile is invalid"
        );
    }

    #[cfg(unix)]
    #[test]
    fn serve_dir_rejects_open_permissions_setgid_symlink_and_non_sticky_parent_without_chmod() {
        let tree = scratch("cs-dir");
        let pools_path = tree.path().join("p.toml");
        std::fs::write(&pools_path, "").expect("empty pools file");

        // Own-user/own-group 0775 non-sticky parent (Linux UPG umask 0002) passes.
        let upg_parent = tree.path().join("u");
        std::fs::create_dir(&upg_parent).expect("create UPG parent");
        std::fs::set_permissions(&upg_parent, Permissions::from_mode(0o775)).expect("chmod 0775");
        let good_dir = upg_parent.join("s");
        assert_short_socket_path(&good_dir.join(SOCKET_FILE_NAME));
        verify_serve_dir(&good_dir).expect("fresh serve dir under own 0775 parent passes");
        assert_eq!(
            std::fs::metadata(&good_dir).expect("stat good_dir").mode() & 0o7777,
            0o700
        );

        // Existing 0755 serve_dir is refused without chmod.
        let dir_755 = checked_serve_dir(&tree, "a");
        std::fs::create_dir(&dir_755).expect("create 0755 dir");
        std::fs::set_permissions(&dir_755, Permissions::from_mode(0o755)).expect("chmod 0755");
        let err_755 = serve(
            &ServeOptions {
                pools_path: Some(pools_path.clone()),
                dir: Some(dir_755.clone()),
            },
            |_| {},
        )
        .expect_err("0755 serve_dir must be refused");
        assert_refused_contains(&err_755, "0755");
        assert_refused_contains(&err_755, "group or other access");
        assert_eq!(
            std::fs::metadata(&dir_755).expect("stat 0755 dir").mode() & 0o7777,
            0o755,
            "serve must never chmod an existing 0755 serve_dir"
        );

        // Existing 0770 serve_dir is refused without chmod.
        let dir_770 = checked_serve_dir(&tree, "b");
        std::fs::create_dir(&dir_770).expect("create 0770 dir");
        std::fs::set_permissions(&dir_770, Permissions::from_mode(0o770)).expect("chmod 0770");
        let err_770 = serve(
            &ServeOptions {
                pools_path: Some(pools_path.clone()),
                dir: Some(dir_770.clone()),
            },
            |_| {},
        )
        .expect_err("0770 serve_dir must be refused");
        assert_refused_contains(&err_770, "0770");
        assert_refused_contains(&err_770, "group or other access");
        assert_eq!(
            std::fs::metadata(&dir_770).expect("stat 0770 dir").mode() & 0o7777,
            0o770,
            "serve must never chmod an existing 0770 serve_dir"
        );

        // Existing setgid 02700 serve_dir is refused without chmod.
        let dir_sgid = checked_serve_dir(&tree, "c");
        std::fs::create_dir(&dir_sgid).expect("create setgid dir");
        std::fs::set_permissions(&dir_sgid, Permissions::from_mode(0o2700)).expect("chmod 02700");
        assert_eq!(
            std::fs::metadata(&dir_sgid).expect("stat sgid").mode() & 0o7777,
            0o2700,
            "setgid bit must be active before refusal check"
        );
        let err_sgid = serve(
            &ServeOptions {
                pools_path: Some(pools_path.clone()),
                dir: Some(dir_sgid.clone()),
            },
            |_| {},
        )
        .expect_err("setgid serve_dir must be refused");
        assert_refused_contains(&err_sgid, "special mode bits");
        assert_refused_contains(&err_sgid, "2700");
        assert_eq!(
            std::fs::metadata(&dir_sgid)
                .expect("stat sgid after")
                .mode()
                & 0o7777,
            0o2700,
            "serve must never chmod an existing setgid serve_dir"
        );

        // Symlink at serve_dir is refused.
        let link_dir = checked_serve_dir(&tree, "l");
        std::os::unix::fs::symlink(&good_dir, &link_dir).expect("create serve_dir symlink");
        let err_link = serve(
            &ServeOptions {
                pools_path: Some(pools_path.clone()),
                dir: Some(link_dir),
            },
            |_| {},
        )
        .expect_err("symlink serve_dir must be refused");
        assert_refused_contains(&err_link, "non-symlink directory");

        // World-writable non-sticky 0777 parent is refused.
        let world_parent = tree.path().join("w");
        std::fs::create_dir(&world_parent).expect("create world parent");
        std::fs::set_permissions(&world_parent, Permissions::from_mode(0o777)).expect("chmod 0777");
        let under_world = world_parent.join("s");
        assert_short_socket_path(&under_world.join(SOCKET_FILE_NAME));
        let err_world = serve(
            &ServeOptions {
                pools_path: Some(pools_path),
                dir: Some(under_world.clone()),
            },
            |_| {},
        )
        .expect_err("0777 non-sticky parent must be refused");
        assert_refused_contains(&err_world, "unsafe permissions");
        assert_refused_contains(&err_world, "0777");
        assert!(!under_world.exists());

        // Pure predicate checks for foreign-uid/gid 0775 non-sticky parents.
        assert!(parent_mode_is_safe(0o775, 1000, 1000, 1000, 1000));
        assert!(!parent_mode_is_safe(0o777, 1000, 1000, 1000, 1000));
        assert!(!parent_mode_is_safe(0o775, 0, 1000, 1000, 1000));
        assert!(!parent_mode_is_safe(0o775, 1000, 2000, 1000, 1000));
        assert!(!parent_mode_is_safe(0o775, 2000, 2000, 1000, 1000));
    }

    #[cfg(unix)]
    #[test]
    fn serve_dir_allows_sticky_parent_and_rejects_overlong_sun_path() {
        let tree = scratch("cs-sun");
        let pools_path = tree.path().join("p.toml");
        std::fs::write(&pools_path, "").expect("empty pools");

        let sticky_parent = tree.path().join("p");
        std::fs::create_dir(&sticky_parent).expect("create sticky parent");
        std::fs::set_permissions(&sticky_parent, Permissions::from_mode(0o1777))
            .expect("chmod 1777");
        let serve_dir = sticky_parent.join("s");
        assert_short_socket_path(&serve_dir.join(SOCKET_FILE_NAME));
        verify_serve_dir(&serve_dir).expect("sticky 1777 parent allows serve_dir creation");
        assert_eq!(
            std::fs::metadata(&serve_dir).expect("stat").mode() & 0o7777,
            0o700
        );
        assert!(parent_mode_is_safe(0o1777, 0, 0, 1000, 1000));

        // Overlong sun_path is refused before touching the directory.
        let overlong_dir = tree.path().join("x".repeat(max_sun_path_bytes()));
        let err = serve(
            &ServeOptions {
                pools_path: Some(pools_path),
                dir: Some(overlong_dir.clone()),
            },
            |_| {},
        )
        .expect_err("overlong sun_path must be refused");
        assert_refused_contains(&err, "Unix domain socket path limit");
        assert!(!overlong_dir.exists());
    }

    #[cfg(unix)]
    #[test]
    fn second_serve_instance_fails_closed_on_lock_without_touching_socket_or_log() {
        let tree = scratch("cs-lck");
        let pools_path = tree.path().join("p.toml");
        std::fs::write(
            &pools_path,
            "[pools.main]\nkind = \"subscription-window\"\nagent = \"claude-code\"\n",
        )
        .expect("write pools");
        let serve_dir = checked_serve_dir(&tree, "s");
        let options = ServeOptions {
            pools_path: Some(pools_path),
            dir: Some(serve_dir.clone()),
        };

        let server = spawn_server(options.clone());
        let mut client = connect_client(&server.socket_path);
        let req = make_request("w-1", &[("claude-code", "claude-opus-5-5")], None, None);
        let reply = send_and_read_line(&mut client, &req.render());
        let answer = protocol::parse_answer(reply.as_bytes()).expect("parse grant");
        let grant_id = match answer {
            protocol::Answer::Grant(grant) => grant.grant,
            other => panic!("expected Grant, got {other:?}"),
        };

        let sock_meta_before =
            std::fs::symlink_metadata(&server.socket_path).expect("stat live socket");
        let log_path = serve_dir.join(LOG_FILE_NAME);
        let log_before = std::fs::read(&log_path).expect("read log before");
        assert!(!log_before.is_empty());

        // Second instance must fail closed on lock without touching socket or log.
        let err = serve(&options, |_| {}).expect_err("second serve instance must fail");
        assert_refused_contains(&err, "already running");

        let sock_meta_after =
            std::fs::symlink_metadata(&server.socket_path).expect("stat live socket after");
        assert_eq!(sock_meta_before.dev(), sock_meta_after.dev());
        assert_eq!(sock_meta_before.ino(), sock_meta_after.ino());
        assert_eq!(sock_meta_after.mode() & 0o7777, 0o600);
        assert_eq!(
            std::fs::read(&log_path).expect("read log after"),
            log_before
        );

        // First server still serves normally.
        let close =
            protocol::Close::new(grant_id, protocol::Outcome::Held, None, None, None).expect("c");
        let close_reply = send_and_read_line(&mut client, &close.render());
        assert!(matches!(
            protocol::parse_close_answer(close_reply.as_bytes()),
            Ok(protocol::CloseAnswer::Closed(_))
        ));
        drop(client);

        let (result, warnings) = server.stop_and_join();
        result.expect("first server shuts down cleanly");
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[cfg(unix)]
    #[test]
    fn symlink_or_open_mode_lock_file_is_refused() {
        let tree = scratch("cs-lkf");
        let pools_path = tree.path().join("p.toml");
        std::fs::write(&pools_path, "").expect("empty pools");

        // Case A: symlink at serve.lock is refused.
        let dir_a = checked_serve_dir(&tree, "a");
        verify_serve_dir(&dir_a).expect("create dir_a");
        let target = tree.path().join("t");
        std::fs::write(&target, b"").expect("create target");
        std::os::unix::fs::symlink(&target, dir_a.join(LOCK_FILE_NAME))
            .expect("create lock symlink");
        let err_a = serve(
            &ServeOptions {
                pools_path: Some(pools_path.clone()),
                dir: Some(dir_a.clone()),
            },
            |_| {},
        )
        .expect_err("symlink lock file must be refused");
        assert_refused_contains(&err_a, "capacity serve lock");
        assert_refused_contains(&err_a, "not a regular file");
        assert!(!dir_a.join(SOCKET_FILE_NAME).exists());
        assert!(!dir_a.join(LOG_FILE_NAME).exists());

        // Case B: open-mode 0644 serve.lock is refused without chmod.
        let dir_b = checked_serve_dir(&tree, "b");
        verify_serve_dir(&dir_b).expect("create dir_b");
        let lock_b = dir_b.join(LOCK_FILE_NAME);
        std::fs::write(&lock_b, b"").expect("create lock file");
        std::fs::set_permissions(&lock_b, Permissions::from_mode(0o644)).expect("chmod 0644");
        let err_b = serve(
            &ServeOptions {
                pools_path: Some(pools_path),
                dir: Some(dir_b.clone()),
            },
            |_| {},
        )
        .expect_err("0644 lock file must be refused");
        assert_refused_contains(&err_b, "capacity serve lock");
        assert_refused_contains(&err_b, "0644");
        assert_refused_contains(&err_b, "expected 0600");
        assert_eq!(
            std::fs::metadata(&lock_b).expect("stat lock_b").mode() & 0o7777,
            0o644,
            "serve must not chmod an existing open-mode lock file"
        );
        assert!(!dir_b.join(SOCKET_FILE_NAME).exists());
    }

    #[cfg(unix)]
    #[test]
    fn stale_socket_is_replaced_while_regular_file_or_symlink_at_socket_path_is_refused() {
        let tree = scratch("cs-stl");
        let pools_path = tree.path().join("p.toml");
        std::fs::write(&pools_path, "").expect("empty pools");

        // Regular file at serve.sock is refused and NEVER unlinked.
        let dir_f = checked_serve_dir(&tree, "f");
        verify_serve_dir(&dir_f).expect("create dir_f");
        let sock_f = dir_f.join(SOCKET_FILE_NAME);
        std::fs::write(&sock_f, b"sentinel").expect("write regular file at serve.sock");
        let err_f = serve(
            &ServeOptions {
                pools_path: Some(pools_path.clone()),
                dir: Some(dir_f),
            },
            |_| {},
        )
        .expect_err("regular file at serve.sock must be refused");
        assert_refused_contains(&err_f, "not a Unix domain socket");
        assert_eq!(
            std::fs::read(&sock_f).expect("regular file survives"),
            b"sentinel"
        );

        // Symlink pointing to a real Unix socket at serve.sock is refused via symlink_metadata
        // and NEVER unlinked.
        let other_sock = tree.path().join("o.sock");
        assert_short_socket_path(&other_sock);
        let dummy_listener = UnixListener::bind(&other_sock).expect("bind sibling socket");
        drop(dummy_listener);
        let dir_l = checked_serve_dir(&tree, "l");
        verify_serve_dir(&dir_l).expect("create dir_l");
        let sock_l = dir_l.join(SOCKET_FILE_NAME);
        std::os::unix::fs::symlink(&other_sock, &sock_l).expect("symlink serve.sock -> o.sock");
        let err_l = serve(
            &ServeOptions {
                pools_path: Some(pools_path.clone()),
                dir: Some(dir_l),
            },
            |_| {},
        )
        .expect_err("symlink at serve.sock must be refused");
        assert_refused_contains(&err_l, "not a Unix domain socket");
        assert!(
            std::fs::symlink_metadata(&sock_l)
                .expect("symlink survives")
                .file_type()
                .is_symlink()
        );
        assert!(
            std::fs::symlink_metadata(&other_sock)
                .expect("target socket survives")
                .file_type()
                .is_socket()
        );

        // Directory at serve.sock is refused and NEVER removed.
        let dir_d = checked_serve_dir(&tree, "d");
        verify_serve_dir(&dir_d).expect("create dir_d");
        let sock_d = dir_d.join(SOCKET_FILE_NAME);
        std::fs::create_dir(&sock_d).expect("create dir at serve.sock");
        let err_d = serve(
            &ServeOptions {
                pools_path: Some(pools_path.clone()),
                dir: Some(dir_d),
            },
            |_| {},
        )
        .expect_err("directory at serve.sock must be refused");
        assert_refused_contains(&err_d, "not a Unix domain socket");
        assert!(sock_d.is_dir());

        // Real stale Unix socket at serve.sock IS replaced under serve.lock and chmodded 0600.
        let dir_s = checked_serve_dir(&tree, "s");
        verify_serve_dir(&dir_s).expect("create dir_s");
        let sock_s = dir_s.join(SOCKET_FILE_NAME);
        let stale = UnixListener::bind(&sock_s).expect("create stale socket");
        drop(stale);
        assert!(
            std::fs::symlink_metadata(&sock_s)
                .expect("stale socket present")
                .file_type()
                .is_socket()
        );

        let server = spawn_server(ServeOptions {
            pools_path: Some(pools_path),
            dir: Some(dir_s),
        });
        assert_eq!(
            std::fs::symlink_metadata(&sock_s)
                .expect("stat replaced socket")
                .mode()
                & 0o7777,
            0o600
        );
        let mut client = connect_client(&server.socket_path);
        let req = make_request("w-stale", &[("claude-code", "claude-opus-5-5")], None, None);
        let reply = send_and_read_line(&mut client, &req.render());
        assert!(matches!(
            protocol::parse_answer(reply.as_bytes()),
            Ok(protocol::Answer::Grant(_))
        ));
        drop(client);

        let (res, warnings) = server.stop_and_join();
        res.expect("server replaces stale socket and exits cleanly");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(!sock_s.exists());
    }

    #[cfg(unix)]
    #[test]
    fn end_to_end_path_b_multi_candidate_ask_close_tokens_and_session_agent_mismatch() {
        let tree = scratch("cs-pb");
        let pools_path = tree.path().join("p.toml");
        std::fs::write(
            &pools_path,
            concat!(
                "[pools.pool-c]\n",
                "kind = \"subscription-window\"\n",
                "agent = \"claude-code\"\n",
                "profile = \"/p/c\"\n\n",
                "[pools.pool-x]\n",
                "kind = \"subscription-window\"\n",
                "agent = \"codex\"\n",
                "profile = \"/p/x\"\n",
            ),
        )
        .expect("write pools");
        let serve_dir = checked_serve_dir(&tree, "s");
        let server = spawn_server(ServeOptions {
            pools_path: Some(pools_path),
            dir: Some(serve_dir.clone()),
        });

        let mut client = connect_client(&server.socket_path);

        // 1. Multi-candidate ask: antigravity has no listed pool, so claude-code's pool-c wins.
        let req1 = make_request(
            "w-1",
            &[
                ("antigravity", "claude-opus-5-5"),
                ("claude-code", "claude-opus-5-5"),
                ("codex", "gpt-5-codex"),
            ],
            Some(2_500_000),
            None,
        );
        let ans1 =
            protocol::parse_answer(send_and_read_line(&mut client, &req1.render()).as_bytes())
                .expect("parse ans1");
        let grant1 = match ans1 {
            protocol::Answer::Grant(g) => g,
            other => panic!("expected Grant for req1, got {other:?}"),
        };
        assert_eq!(grant1.grant.as_str(), "g-0001");
        assert_eq!(grant1.agent.as_str(), "claude-code");
        let bind1 = grant1.binding.as_ref().expect("bound to pool-c");
        assert!(bind1.pool.names("pool-c"));
        assert_eq!(bind1.profile.as_ref().map(Profile::as_str), Some("/p/c"));

        // 2. Close g-0001 with Limited + resets_at + TokenUsage + close.session.
        let future_reset = Time::from_unix(util::unix_seconds_now() + 3_600).expect("future time");
        let tokens = protocol::TokenUsage::new(
            protocol::TokenCount::new(42_000),
            protocol::TokenCount::new(8_500),
            protocol::TokenCount::new(12_000),
            protocol::TokenCount::new(310_000),
            protocol::TokenCount::new(1_200),
        )
        .expect("valid tokens");
        let close1 = protocol::Close::new(
            grant1.grant.clone(),
            protocol::Outcome::Limited {
                resets_at: Some(future_reset),
            },
            protocol::UsdMicros::new(1_500_000),
            Some(tokens),
            Some(Name::of("sess-path-b")),
        )
        .expect("valid close1");
        let c_ans1 = protocol::parse_close_answer(
            send_and_read_line(&mut client, &close1.render()).as_bytes(),
        )
        .expect("parse close1 answer");
        match c_ans1 {
            protocol::CloseAnswer::Closed(closed) => assert_eq!(closed.grant.as_str(), "g-0001"),
            other => panic!("expected Closed for g-0001, got {other:?}"),
        }

        // 3. Multi-candidate ask while claude-code's pool-c is held -> grants codex/pool-x.
        let req2 = make_request(
            "w-2",
            &[("claude-code", "claude-opus-5-5"), ("codex", "gpt-5-codex")],
            None,
            None,
        );
        let ans2 =
            protocol::parse_answer(send_and_read_line(&mut client, &req2.render()).as_bytes())
                .expect("parse ans2");
        let grant2 = match ans2 {
            protocol::Answer::Grant(g) => g,
            other => panic!("expected Grant on codex, got {other:?}"),
        };
        assert_eq!(grant2.grant.as_str(), "g-0002");
        assert_eq!(grant2.agent.as_str(), "codex");
        assert!(
            grant2
                .binding
                .as_ref()
                .is_some_and(|b| b.pool.names("pool-x"))
        );

        // 4. Cross-work resume via close.session for claude-code -> session-pool-busy.
        let req3 = make_request(
            "w-3",
            &[("claude-code", "claude-opus-5-5")],
            None,
            Some("sess-path-b"),
        );
        let ans3 =
            protocol::parse_answer(send_and_read_line(&mut client, &req3.render()).as_bytes())
                .expect("parse ans3");
        match ans3 {
            protocol::Answer::Wait(wait) => {
                assert_eq!(wait.reason.as_str(), "session-pool-busy");
                assert_eq!(wait.until, future_reset);
            }
            other => panic!("expected session-pool-busy Wait, got {other:?}"),
        }

        // 5. Cross-agent session mismatch via close.session -> session-agent-mismatch.
        let req4 = make_request(
            "w-4",
            &[("codex", "gpt-5-codex")],
            None,
            Some("sess-path-b"),
        );
        let ans4 =
            protocol::parse_answer(send_and_read_line(&mut client, &req4.render()).as_bytes())
                .expect("parse ans4");
        match ans4 {
            protocol::Answer::Deny(deny) => {
                assert_eq!(deny.reason.as_str(), "session-agent-mismatch");
            }
            other => panic!("expected session-agent-mismatch Deny, got {other:?}"),
        }

        // 6. Close g-0002 with Held + close.session and resume across a new work id on codex.
        let close2 = protocol::Close::new(
            grant2.grant,
            protocol::Outcome::Held,
            protocol::UsdMicros::new(0),
            None,
            Some(Name::of("sess-codex-2")),
        )
        .expect("valid close2");
        let c_ans2 = protocol::parse_close_answer(
            send_and_read_line(&mut client, &close2.render()).as_bytes(),
        )
        .expect("parse close2");
        assert!(matches!(c_ans2, protocol::CloseAnswer::Closed(_)));

        let req5 = make_request(
            "w-5",
            &[("codex", "gpt-5-codex")],
            None,
            Some("sess-codex-2"),
        );
        let ans5 =
            protocol::parse_answer(send_and_read_line(&mut client, &req5.render()).as_bytes())
                .expect("parse ans5");
        match ans5 {
            protocol::Answer::Grant(g) => {
                assert_eq!(g.grant.as_str(), "g-0003");
                assert_eq!(g.agent.as_str(), "codex");
                assert!(g.binding.as_ref().is_some_and(|b| b.pool.names("pool-x")));
            }
            other => panic!("expected resumed Grant g-0003 on codex, got {other:?}"),
        }

        drop(client);
        let (res, warnings) = server.stop_and_join();
        res.expect("server stops cleanly");
        assert!(warnings.is_empty(), "{warnings:?}");

        let raw_log = std::fs::read(serve_dir.join(LOG_FILE_NAME)).expect("read serve.log");
        let records = log_codec::decode_log_lines(&raw_log).expect("decode log");
        assert_eq!(records.len(), 7);
        Ledger::replay(&records).expect("replayed log is valid");
    }

    #[cfg(unix)]
    #[test]
    fn framing_handles_eof_without_lf_exact_max_line_and_closes_after_line_too_long() {
        let tree = scratch("cs-frm");
        let pools_path = tree.path().join("p.toml");
        std::fs::write(&pools_path, "").expect("empty pools");
        let serve_dir = checked_serve_dir(&tree, "s");
        let server = spawn_server(ServeOptions {
            pools_path: Some(pools_path.clone()),
            dir: Some(serve_dir.clone()),
        });

        // A. Clean EOF sends nothing and logs nothing.
        {
            let mut client = connect_client(&server.socket_path);
            client.shutdown(Shutdown::Write).expect("shutdown write");
            let mut resp = Vec::new();
            client.read_to_end(&mut resp).expect("read eof");
            assert!(resp.is_empty());
        }

        // B. EOF without trailing LF sends nothing and logs nothing (design/27:7).
        {
            let mut client = connect_client(&server.socket_path);
            let req = make_request("w-nolf", &[("claude-code", "claude-opus-5-5")], None, None);
            client
                .write_all(req.render().as_bytes())
                .expect("write without lf");
            client.flush().expect("flush");
            client.shutdown(Shutdown::Write).expect("shutdown write");
            let mut resp = Vec::new();
            client.read_to_end(&mut resp).expect("read eof");
            assert!(resp.is_empty(), "EOF without LF must answer nothing");
        }

        // C. Exact MAX_LINE_BYTES payload + '\n' succeeds and keeps connection open.
        {
            let mut client = connect_client(&server.socket_path);
            let req = make_request("w-max", &[("claude-code", "claude-opus-5-5")], None, None);
            let rendered = req.render();
            let pad = protocol::MAX_LINE_BYTES - rendered.len();
            let mut exact = vec![b' '; pad];
            exact.extend_from_slice(rendered.as_bytes());
            assert_eq!(exact.len(), protocol::MAX_LINE_BYTES);
            exact.push(b'\n');
            client.write_all(&exact).expect("write exact max line");
            client.flush().expect("flush");

            let mut reply_bytes = Vec::new();
            let mut byte = [0_u8; 1];
            loop {
                let n = client.read(&mut byte).expect("read reply");
                assert_ne!(n, 0);
                if byte[0] == b'\n' {
                    break;
                }
                reply_bytes.push(byte[0]);
            }
            let ans = protocol::parse_answer(&reply_bytes).expect("parse exact-max grant");
            let grant_id = match ans {
                protocol::Answer::Grant(g) => {
                    assert_eq!(g.grant.as_str(), "g-0001");
                    g.grant
                }
                other => panic!("expected Grant g-0001, got {other:?}"),
            };

            // Persistent connection still accepts next line.
            let close = protocol::Close::new(grant_id, protocol::Outcome::Held, None, None, None)
                .expect("close");
            let close_reply = send_and_read_line(&mut client, &close.render());
            assert!(matches!(
                protocol::parse_close_answer(close_reply.as_bytes()),
                Ok(protocol::CloseAnswer::Closed(_))
            ));
        }

        // D. Overlong line (MAX_LINE_BYTES + 1 bytes without LF) answers line-too-long once
        // and closes connection immediately without processing a following line.
        {
            let mut client = connect_client(&server.socket_path);
            let overlong = vec![b'a'; protocol::MAX_LINE_BYTES + 1];
            client.write_all(&overlong).expect("write overlong prefix");
            let ignored = make_request(
                "w-ignored",
                &[("claude-code", "claude-opus-5-5")],
                None,
                None,
            );
            let mut trailer = ignored.render().into_bytes();
            trailer.push(b'\n');
            // Server may already close after byte MAX_LINE_BYTES + 1; tolerate EPIPE here.
            let _ = client.write_all(&trailer);
            let _ = client.flush();

            let all_resp = read_until_closed(&mut client);
            let reply_text = String::from_utf8(all_resp).expect("utf-8 reply");
            let lines: Vec<&str> = reply_text.lines().collect();
            assert_eq!(lines.len(), 1, "expected exactly 1 reply line: {lines:?}");
            assert!(reply_text.ends_with('\n'));
            match protocol::parse_answer(lines[0].as_bytes()).expect("parse deny") {
                protocol::Answer::Deny(deny) => {
                    assert!(deny.work.is_none());
                    assert_eq!(deny.reason.as_str(), "line-too-long");
                }
                other => panic!("expected line-too-long Deny, got {other:?}"),
            }
        }

        // Confirm `w-ignored` was NOT processed: next grant on a fresh connection is g-0002.
        {
            let mut client = connect_client(&server.socket_path);
            let req = make_request("w-after", &[("claude-code", "claude-opus-5-5")], None, None);
            let reply = send_and_read_line(&mut client, &req.render());
            match protocol::parse_answer(reply.as_bytes()).expect("parse g-0002") {
                protocol::Answer::Grant(g) => assert_eq!(g.grant.as_str(), "g-0002"),
                other => panic!("expected Grant g-0002, got {other:?}"),
            }
        }

        let (res, warnings) = server.stop_and_join();
        res.expect("framing server shuts down cleanly");
        assert!(warnings.is_empty(), "{warnings:?}");

        // E. Slowloris client dripping 1 byte every 60ms (well below the 250ms per-line
        // deadline) is still closed by the overall monotonic per-line deadline with 0 bytes.
        let slow_server = spawn_server_with(
            ServeOptions {
                pools_path: Some(pools_path),
                dir: Some(serve_dir.clone()),
            },
            Duration::from_millis(250),
            Duration::from_millis(40),
            None,
        );
        {
            let mut reader_stream = connect_client(&slow_server.socket_path);
            let mut writer_stream = reader_stream.try_clone().expect("clone stream");
            let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
            let dripper = thread::spawn(move || {
                let mut sent = 0usize;
                for &b in b"{\"protocol\":1,\"type\":\"request\",\"work\":\"slow\"}" {
                    if writer_stream.write_all(&[b]).is_err() || writer_stream.flush().is_err() {
                        break;
                    }
                    sent += 1;
                    if stop_rx.recv_timeout(Duration::from_millis(60)).is_ok() {
                        break;
                    }
                }
                sent
            });

            let resp = read_until_closed(&mut reader_stream);
            let _ = stop_tx.send(());
            let bytes_sent = dripper.join().expect("dripper thread joins");
            assert!(
                resp.is_empty(),
                "timed-out slowloris line must receive 0 bytes, got: {:?}",
                String::from_utf8_lossy(&resp)
            );
            assert!(
                bytes_sent >= 2,
                "expected slowloris dripper to deliver >= 2 partial reads before deadline, sent {bytes_sent}"
            );
        }

        let (slow_res, slow_warnings) = slow_server.stop_and_join();
        slow_res.expect("slowloris framing server shuts down cleanly");
        assert!(slow_warnings.is_empty(), "{slow_warnings:?}");

        // Only the 4 real records (g-0001, close g-0001, line-too-long, g-0002) were persisted;
        // EOF, EOF-without-LF, ignored post-overlong line, and slowloris timeout logged nothing.
        let records = log_codec::decode_log_lines(
            &std::fs::read(serve_dir.join(LOG_FILE_NAME)).expect("read log"),
        )
        .expect("decode framing log");
        assert_eq!(records.len(), 4);
    }

    #[cfg(unix)]
    #[test]
    fn torn_trailing_log_line_is_truncated_with_warning_and_prefix_replayed() {
        let tree = scratch("cs-trn");
        let pools_path = tree.path().join("p.toml");
        std::fs::write(&pools_path, "").expect("empty pools");
        let serve_dir = checked_serve_dir(&tree, "s");
        let options = ServeOptions {
            pools_path: Some(pools_path.clone()),
            dir: Some(serve_dir.clone()),
        };

        let req1 = make_request("w-1", &[("claude-code", "claude-opus-5-5")], None, None);
        let server1 = spawn_server(options.clone());
        {
            let mut client = connect_client(&server1.socket_path);
            let reply = send_and_read_line(&mut client, &req1.render());
            match protocol::parse_answer(reply.as_bytes()).expect("parse g-0001") {
                protocol::Answer::Grant(g) => assert_eq!(g.grant.as_str(), "g-0001"),
                other => panic!("expected Grant g-0001, got {other:?}"),
            }
        }
        let (res1, warn1) = server1.stop_and_join();
        res1.expect("server1 shuts down cleanly");
        assert!(warn1.is_empty(), "{warn1:?}");

        // Add an unknown key in pools.toml (config warning) and append torn trailing bytes
        // without LF (log replay warning) before restarting.
        std::fs::write(
            &pools_path,
            "[pools.extra]\nkind = \"subscription-window\"\nagent = \"codex\"\nprofiel = \"typo\"\n",
        )
        .expect("write pools with unknown key");
        let log_path = serve_dir.join(LOG_FILE_NAME);
        let mut raw = OpenOptions::new()
            .append(true)
            .open(&log_path)
            .expect("open log for torn tail");
        raw.write_all(br#"{"log_version":1,"kind":"asked","torn"#)
            .expect("append torn tail");
        drop(raw);

        // Restart streams both startup warnings immediately BEFORE serving / stop_and_join,
        // truncates the torn tail, and replays the clean prefix.
        let server2 = spawn_server(options);
        let live_warnings = server2.drain_live_warnings();
        assert_eq!(
            live_warnings.len(),
            2,
            "expected config and torn-tail startup warnings while server is live: {live_warnings:?}"
        );
        assert!(
            live_warnings[0].contains("unknown key") && live_warnings[0].contains("profiel"),
            "expected config warning first: {live_warnings:?}"
        );
        assert!(
            live_warnings[1].contains("truncated torn trailing line"),
            "expected torn-tail warning second: {live_warnings:?}"
        );
        {
            let mut client = connect_client(&server2.socket_path);
            // Repeating w-1 returns exact replayed g-0001.
            let repeat_reply = send_and_read_line(&mut client, &req1.render());
            match protocol::parse_answer(repeat_reply.as_bytes()).expect("parse repeat g-0001") {
                protocol::Answer::Grant(g) => assert_eq!(g.grant.as_str(), "g-0001"),
                other => panic!("expected replayed g-0001, got {other:?}"),
            }
            // New work gets g-0002.
            let req2 = make_request("w-2", &[("claude-code", "claude-opus-5-5")], None, None);
            let reply2 = send_and_read_line(&mut client, &req2.render());
            match protocol::parse_answer(reply2.as_bytes()).expect("parse g-0002") {
                protocol::Answer::Grant(g) => assert_eq!(g.grant.as_str(), "g-0002"),
                other => panic!("expected Grant g-0002, got {other:?}"),
            }
        }
        let (res2, warn2) = server2.stop_and_join();
        res2.expect("server2 shuts down cleanly");
        assert!(
            warn2.is_empty(),
            "all startup warnings must have been drained while server2 was live: {warn2:?}"
        );

        let records = log_codec::decode_log_lines(&std::fs::read(&log_path).expect("read log"))
            .expect("truncated log decodes cleanly");
        Ledger::replay(&records).expect("replays cleanly");
    }

    #[cfg(unix)]
    #[test]
    fn corrupt_complete_log_line_or_unfollowed_replay_refuses_to_start_without_binding_socket() {
        let tree = scratch("cs-log");
        let pools_path = tree.path().join("p.toml");
        std::fs::write(&pools_path, "").expect("empty pools");

        // Case A: corrupt complete line (unsupported log_version).
        let dir_a = checked_serve_dir(&tree, "a");
        verify_serve_dir(&dir_a).expect("create dir_a");
        let log_a = dir_a.join(LOG_FILE_NAME);
        std::fs::write(&log_a, b"{\"log_version\":99}\n").expect("write corrupt log");
        std::fs::set_permissions(&log_a, Permissions::from_mode(0o600)).expect("chmod 0600");
        let err_a = serve(
            &ServeOptions {
                pools_path: Some(pools_path.clone()),
                dir: Some(dir_a.clone()),
            },
            |_| {},
        )
        .expect_err("corrupt complete line must refuse startup");
        match &err_a {
            UpstrokeError::EventLog { message, .. } => {
                assert!(
                    message.contains("corrupt capacity serve log"),
                    "unexpected corrupt log message: {message}"
                );
            }
            other => panic!("expected UpstrokeError::EventLog, got: {other:?}"),
        }
        assert!(!dir_a.join(SOCKET_FILE_NAME).exists());

        // Case B: valid log_version: 1 line that Ledger::replay cannot follow (skips g-0001).
        let dir_b = checked_serve_dir(&tree, "b");
        verify_serve_dir(&dir_b).expect("create dir_b");
        let log_b = dir_b.join(LOG_FILE_NAME);
        let req = make_request("w-skip", &[("claude-code", "claude-opus-5-5")], None, None);
        let bad_record = Record::Asked {
            request: req,
            answer: protocol::Answer::Grant(protocol::Grant {
                work: Token::new("w-skip").expect("work"),
                grant: Token::new("g-0002").expect("g-0002 skips g-0001"),
                agent: Token::new("claude-code").expect("agent"),
                binding: None,
                at: Time::from_unix(1_796_704_200).expect("time"),
                as_of: None,
            }),
        };
        let mut line = log_codec::encode_record(&bad_record);
        line.push('\n');
        std::fs::write(&log_b, line.as_bytes()).expect("write unfollowed log");
        std::fs::set_permissions(&log_b, Permissions::from_mode(0o600)).expect("chmod 0600");
        let err_b = serve(
            &ServeOptions {
                pools_path: Some(pools_path),
                dir: Some(dir_b.clone()),
            },
            |_| {},
        )
        .expect_err("unfollowed replay record must refuse startup");
        match &err_b {
            UpstrokeError::EventLog { message, .. } => {
                assert!(
                    message.contains("replay refused"),
                    "unexpected replay error message: {message}"
                );
            }
            other => panic!("expected UpstrokeError::EventLog, got: {other:?}"),
        }
        assert!(!dir_b.join(SOCKET_FILE_NAME).exists());
    }

    #[cfg(unix)]
    #[test]
    fn restart_replay_succeeds_after_pools_toml_changes_and_preserves_open_grants_and_active_holds()
    {
        let tree = scratch("cs-rst");
        let pools_path = tree.path().join("p.toml");
        std::fs::write(
            &pools_path,
            concat!(
                "[pools.pool-gone]\n",
                "kind = \"subscription-window\"\n",
                "agent = \"claude-code\"\n",
                "profile = \"/p/gone\"\n\n",
                "[pools.pool-held]\n",
                "kind = \"subscription-window\"\n",
                "agent = \"codex\"\n",
                "profile = \"/p/held\"\n",
            ),
        )
        .expect("write initial pools");
        let serve_dir = checked_serve_dir(&tree, "s");
        let options = ServeOptions {
            pools_path: Some(pools_path.clone()),
            dir: Some(serve_dir),
        };

        let future_reset = Time::from_unix(util::unix_seconds_now() + 3_600).expect("future");
        let req_open = make_request("w-open", &[("claude-code", "claude-opus-5-5")], None, None);

        // Server 1: establish a closed session on pool-gone, an active hold on pool-held,
        // and an open grant on pool-gone.
        let server1 = spawn_server(options.clone());
        let open_grant = {
            let mut client = connect_client(&server1.socket_path);
            // g-0001 on pool-gone, closed Held with session "sess-gone".
            let req1 = make_request("w-1", &[("claude-code", "claude-opus-5-5")], None, None);
            let g1 = match protocol::parse_answer(
                send_and_read_line(&mut client, &req1.render()).as_bytes(),
            )
            .expect("parse g1")
            {
                protocol::Answer::Grant(g) => g,
                other => panic!("expected g1, got {other:?}"),
            };
            let c1 = protocol::Close::new(
                g1.grant,
                protocol::Outcome::Held,
                None,
                None,
                Some(Name::of("sess-gone")),
            )
            .expect("c1");
            assert!(matches!(
                protocol::parse_close_answer(
                    send_and_read_line(&mut client, &c1.render()).as_bytes()
                ),
                Ok(protocol::CloseAnswer::Closed(_))
            ));

            // g-0002 on pool-held, closed Limited with future reset.
            let req2 = make_request("w-2", &[("codex", "gpt-5-codex")], None, None);
            let g2 = match protocol::parse_answer(
                send_and_read_line(&mut client, &req2.render()).as_bytes(),
            )
            .expect("parse g2")
            {
                protocol::Answer::Grant(g) => g,
                other => panic!("expected g2, got {other:?}"),
            };
            let c2 = protocol::Close::new(
                g2.grant,
                protocol::Outcome::Limited {
                    resets_at: Some(future_reset),
                },
                None,
                None,
                None,
            )
            .expect("c2");
            assert!(matches!(
                protocol::parse_close_answer(
                    send_and_read_line(&mut client, &c2.render()).as_bytes()
                ),
                Ok(protocol::CloseAnswer::Closed(_))
            ));

            // g-0003 on pool-gone, left OPEN across restart.
            match protocol::parse_answer(
                send_and_read_line(&mut client, &req_open.render()).as_bytes(),
            )
            .expect("parse g3")
            {
                protocol::Answer::Grant(g) => g,
                other => panic!("expected g3, got {other:?}"),
            }
        };
        let (res1, warn1) = server1.stop_and_join();
        res1.expect("server1 shuts down cleanly");
        assert!(warn1.is_empty(), "{warn1:?}");

        // Change pools.toml: remove pool-gone completely, keep only pool-held.
        std::fs::write(
            &pools_path,
            concat!(
                "[pools.pool-held]\n",
                "kind = \"subscription-window\"\n",
                "agent = \"codex\"\n",
                "profile = \"/p/held\"\n",
            ),
        )
        .expect("rewrite pools without pool-gone");

        // Server 2: replay succeeds despite removed pool; open grant and active hold survive;
        // resuming sess-gone returns session-pool-gone.
        let server2 = spawn_server(options);
        {
            let mut client = connect_client(&server2.socket_path);
            let repeated = protocol::parse_answer(
                send_and_read_line(&mut client, &req_open.render()).as_bytes(),
            )
            .expect("parse repeated open grant");
            assert_eq!(repeated, protocol::Answer::Grant(open_grant));

            let resume_gone = make_request(
                "w-res",
                &[("claude-code", "claude-opus-5-5")],
                None,
                Some("sess-gone"),
            );
            match protocol::parse_answer(
                send_and_read_line(&mut client, &resume_gone.render()).as_bytes(),
            )
            .expect("parse resume_gone")
            {
                protocol::Answer::Deny(deny) => {
                    assert_eq!(deny.reason.as_str(), "session-pool-gone");
                }
                other => panic!("expected session-pool-gone Deny, got {other:?}"),
            }

            let ask_codex = make_request("w-codex", &[("codex", "gpt-5-codex")], None, None);
            match protocol::parse_answer(
                send_and_read_line(&mut client, &ask_codex.render()).as_bytes(),
            )
            .expect("parse ask_codex")
            {
                protocol::Answer::Wait(wait) => {
                    assert_eq!(wait.reason.as_str(), "pools-busy");
                    assert_eq!(wait.until, future_reset);
                }
                other => panic!("expected surviving pools-busy Wait, got {other:?}"),
            }
        }
        let (res2, warn2) = server2.stop_and_join();
        res2.expect("server2 shuts down cleanly");
        assert!(warn2.is_empty(), "{warn2:?}");
    }

    #[cfg(unix)]
    #[test]
    fn write_before_send_failure_poisons_state_sends_zero_bytes_and_exits_nonzero() {
        let tree = scratch("cs-flt");
        let pools_path = tree.path().join("p.toml");
        std::fs::write(&pools_path, "").expect("empty pools");
        let serve_dir = checked_serve_dir(&tree, "s");
        let options = ServeOptions {
            pools_path: Some(pools_path),
            dir: Some(serve_dir.clone()),
        };

        let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel::<()>(1);
        let (proceed_tx, proceed_rx) = std::sync::mpsc::sync_channel::<()>(1);
        let mut persist_count = 0usize;
        let fault: WriteFaultHook = Box::new(move |_record| {
            persist_count += 1;
            if persist_count == 2 {
                let _ = entered_tx.send(());
                let _ = proceed_rx.recv_timeout(Duration::from_secs(5));
                return Err(std::io::Error::other("injected persist failure"));
            }
            Ok(())
        });

        let server1 = spawn_server_with(
            options.clone(),
            DEFAULT_READ_LINE_TIMEOUT,
            DEFAULT_IDLE_POLL_SLICE,
            Some(fault),
        );

        let mut conn_a = connect_client(&server1.socket_path);
        let mut conn_b = connect_client(&server1.socket_path);

        // 1st request persists cleanly and gets g-0001.
        let req1 = make_request("w-1", &[("claude-code", "claude-opus-5-5")], None, None);
        let ans1 =
            protocol::parse_answer(send_and_read_line(&mut conn_a, &req1.render()).as_bytes())
                .expect("parse g-0001");
        assert!(matches!(
            ans1,
            protocol::Answer::Grant(ref g) if g.grant.as_str() == "g-0001"
        ));

        // 2nd request triggers write-before-send failure while holding HandlerState mutex.
        let req2 = make_request("w-2", &[("claude-code", "claude-opus-5-5")], None, None);
        let reader_a = thread::spawn(move || {
            let mut wire = req2.render().into_bytes();
            wire.push(b'\n');
            conn_a.write_all(&wire).expect("write req2");
            conn_a.flush().expect("flush req2");
            read_until_closed(&mut conn_a)
        });

        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("fault hook entered on 2nd persist");

        // Enqueue a subsequent request on conn_b while conn_a holds the mutex;
        // once conn_a poisons state, conn_b must also receive 0 bytes.
        let req3 = make_request("w-3", &[("claude-code", "claude-opus-5-5")], None, None);
        let mut wire3 = req3.render().into_bytes();
        wire3.push(b'\n');
        conn_b.write_all(&wire3).expect("write req3 on conn_b");
        conn_b.flush().expect("flush req3");

        proceed_tx.send(()).expect("release fault hook");

        let resp_a = reader_a.join().expect("conn_a reader joins");
        assert!(
            resp_a.is_empty(),
            "failed persist must send 0 bytes to client, got: {:?}",
            String::from_utf8_lossy(&resp_a)
        );
        let resp_b = read_until_closed(&mut conn_b);
        assert!(
            resp_b.is_empty(),
            "subsequent request after poison must receive 0 bytes, got: {:?}",
            String::from_utf8_lossy(&resp_b)
        );

        let res1 = server1.handle.join().expect("server1 joins");
        let err = res1.expect_err("persist failure must exit nonzero");
        match &err {
            UpstrokeError::Filesystem {
                operation, source, ..
            } => {
                assert_eq!(*operation, "append to capacity serve log");
                assert!(
                    source.to_string().contains("injected persist failure"),
                    "unexpected source: {source}"
                );
            }
            other => panic!("expected UpstrokeError::Filesystem, got: {other:?}"),
        }
        assert!(
            !serve_dir.join(SOCKET_FILE_NAME).exists(),
            "socket must be unlinked on fatal shutdown"
        );

        // On-disk log retains only the clean 1-record prefix (g-0001).
        let records = log_codec::decode_log_lines(
            &std::fs::read(serve_dir.join(LOG_FILE_NAME)).expect("read log"),
        )
        .expect("clean prefix decodes");
        assert_eq!(records.len(), 1);

        // Fresh restart replays the clean prefix and issues g-0002 for w-2.
        let server2 = spawn_server(options);
        {
            let mut client = connect_client(&server2.socket_path);
            let repeat1 =
                protocol::parse_answer(send_and_read_line(&mut client, &req1.render()).as_bytes())
                    .expect("parse repeat g-0001");
            assert!(matches!(
                repeat1,
                protocol::Answer::Grant(ref g) if g.grant.as_str() == "g-0001"
            ));
            let req2_retry = make_request("w-2", &[("claude-code", "claude-opus-5-5")], None, None);
            let ans2 = protocol::parse_answer(
                send_and_read_line(&mut client, &req2_retry.render()).as_bytes(),
            )
            .expect("parse fresh g-0002");
            assert!(matches!(
                ans2,
                protocol::Answer::Grant(ref g) if g.grant.as_str() == "g-0002"
            ));
        }
        let (res2, warn2) = server2.stop_and_join();
        res2.expect("restarted server exits cleanly");
        assert!(warn2.is_empty(), "{warn2:?}");
    }

    #[cfg(unix)]
    #[test]
    fn concurrent_clients_are_serialized_one_line_at_a_time_with_unique_grants() {
        const CLIENTS: usize = 16;
        const PER_CLIENT: usize = 4;

        let tree = scratch("cs-con");
        let pools_path = tree.path().join("p.toml");
        std::fs::write(&pools_path, "").expect("empty pools");
        let serve_dir = checked_serve_dir(&tree, "s");
        let server = spawn_server(ServeOptions {
            pools_path: Some(pools_path),
            dir: Some(serve_dir.clone()),
        });

        let barrier = Arc::new(std::sync::Barrier::new(CLIENTS));
        let mut handles = Vec::with_capacity(CLIENTS);
        for client_idx in 0..CLIENTS {
            let sock = server.socket_path.clone();
            let start = Arc::clone(&barrier);
            handles.push(thread::spawn(move || {
                let mut stream = connect_client(&sock);
                start.wait();
                let mut ids = Vec::with_capacity(PER_CLIENT);
                for req_idx in 0..PER_CLIENT {
                    let req = make_request(
                        &format!("w-{client_idx}-{req_idx}"),
                        &[("claude-code", "claude-opus-5-5")],
                        None,
                        None,
                    );
                    let reply = send_and_read_line(&mut stream, &req.render());
                    let grant = match protocol::parse_answer(reply.as_bytes()).expect("parse grant")
                    {
                        protocol::Answer::Grant(g) => g,
                        other => panic!("expected Grant, got {other:?}"),
                    };
                    ids.push(grant.grant.as_str().to_owned());
                    let close = protocol::Close::new(
                        grant.grant,
                        protocol::Outcome::Held,
                        None,
                        None,
                        None,
                    )
                    .expect("close");
                    let close_reply = send_and_read_line(&mut stream, &close.render());
                    assert!(matches!(
                        protocol::parse_close_answer(close_reply.as_bytes()),
                        Ok(protocol::CloseAnswer::Closed(_))
                    ));
                }
                ids
            }));
        }

        let mut all_ids = BTreeSet::new();
        for handle in handles {
            for id in handle.join().expect("client thread joins") {
                assert!(all_ids.insert(id.clone()), "duplicate grant id: {id}");
            }
        }
        let expected: BTreeSet<String> = (1..=(CLIENTS * PER_CLIENT))
            .map(|n| format!("g-{n:04}"))
            .collect();
        assert_eq!(all_ids, expected);

        let (res, warnings) = server.stop_and_join();
        res.expect("concurrent server shuts down cleanly");
        assert!(warnings.is_empty(), "{warnings:?}");

        let records = log_codec::decode_log_lines(
            &std::fs::read(serve_dir.join(LOG_FILE_NAME)).expect("read log"),
        )
        .expect("decode concurrent log");
        assert_eq!(records.len(), CLIENTS * PER_CLIENT * 2);
        Ledger::replay(&records).expect("concurrent log replays cleanly");
    }

    #[cfg(unix)]
    #[test]
    fn clean_shutdown_drains_connections_unlinks_socket_under_lock_and_returns_ok() {
        let tree = scratch("cs-end");
        let pools_path = tree.path().join("p.toml");
        std::fs::write(&pools_path, "").expect("empty pools");
        let serve_dir = checked_serve_dir(&tree, "s");
        let server = spawn_server(ServeOptions {
            pools_path: Some(pools_path),
            dir: Some(serve_dir.clone()),
        });

        // Establish a persistent connection, complete one exchange, and leave it open & idle.
        let mut idle_conn = connect_client(&server.socket_path);
        let req = make_request("w-idle", &[("claude-code", "claude-opus-5-5")], None, None);
        let reply = send_and_read_line(&mut idle_conn, &req.render());
        assert!(matches!(
            protocol::parse_answer(reply.as_bytes()),
            Ok(protocol::Answer::Grant(_))
        ));

        // While running, socket is 0600 and lock is held exclusively.
        assert_eq!(
            std::fs::symlink_metadata(&server.socket_path)
                .expect("stat running socket")
                .mode()
                & 0o7777,
            0o600
        );
        let lock_err = match acquire_serve_lock(&serve_dir) {
            Ok(_) => panic!("lock must be held while server runs"),
            Err(err) => err,
        };
        assert_refused_contains(&lock_err, "already running");

        // Trigger clean shutdown while idle persistent connection is still open.
        let sock_path = server.socket_path.clone();
        let shutdown_started = Instant::now();
        let (result, warnings) = server.stop_and_join();
        let elapsed = shutdown_started.elapsed();
        result.expect("clean shutdown must return Ok(())");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(
            elapsed < Duration::from_secs(2),
            "idle persistent connection blocked shutdown for {elapsed:?} (expected prompt drain << 5s)"
        );

        // Idle persistent connection observes clean EOF with 0 extra bytes.
        let mut trailing = Vec::new();
        idle_conn
            .read_to_end(&mut trailing)
            .expect("idle connection sees clean EOF");
        assert!(trailing.is_empty());

        // Socket was unlinked on shutdown and lock is now free to re-acquire.
        assert!(!sock_path.exists());
        let reacquired = acquire_serve_lock(&serve_dir).expect("lock released after shutdown");
        drop(reacquired);
    }

    #[cfg(unix)]
    #[test]
    fn verify_serve_dir_refuses_trailing_slash_dot_and_dotdot_bypasses_and_allows_real_trailing_slash()
     {
        let with_suffix = |base: &Path, suffix: &str| -> PathBuf {
            let mut raw = base.as_os_str().to_os_string();
            raw.push(suffix);
            PathBuf::from(raw)
        };

        let tree = scratch("cs-nrm");
        let pools_path = tree.path().join("p.toml");
        std::fs::write(&pools_path, "").expect("empty pools");

        // Unsafe 0777 non-sticky parent containing a 0700 target dir and 0700 sub dir.
        let world_parent = tree.path().join("w");
        std::fs::create_dir(&world_parent).expect("create world parent");
        std::fs::set_permissions(&world_parent, Permissions::from_mode(0o777)).expect("chmod 0777");
        let target_dir = world_parent.join("t");
        std::fs::create_dir(&target_dir).expect("create target dir");
        std::fs::set_permissions(&target_dir, Permissions::from_mode(0o700)).expect("chmod 0700");
        let sub_dir = target_dir.join("c");
        std::fs::create_dir(&sub_dir).expect("create sub dir");
        std::fs::set_permissions(&sub_dir, Permissions::from_mode(0o700)).expect("chmod 0700");

        // Safe 0700 parent containing a symlink to `target_dir` and a real 0700 serve dir.
        let safe_parent = tree.path().join("p");
        std::fs::create_dir(&safe_parent).expect("create safe parent");
        std::fs::set_permissions(&safe_parent, Permissions::from_mode(0o700)).expect("chmod 0700");
        let symlink_path = safe_parent.join("l");
        std::os::unix::fs::symlink(&target_dir, &symlink_path).expect("create symlink");
        let real_dir = safe_parent.join("r");
        std::fs::create_dir(&real_dir).expect("create real dir");
        std::fs::set_permissions(&real_dir, Permissions::from_mode(0o700)).expect("chmod 0700");
        assert_short_socket_path(&real_dir.join(SOCKET_FILE_NAME));

        // 1. `--dir <safe>/<symlink>/` (trailing slash on symlink) is refused.
        let symlink_slash = with_suffix(&symlink_path, "/");
        let err = serve(
            &ServeOptions {
                pools_path: Some(pools_path.clone()),
                dir: Some(symlink_slash.clone()),
            },
            |_| {},
        )
        .expect_err("trailing slash on symlink must be refused");
        assert_refused_contains(&err, "non-symlink directory");
        let direct_err = verify_serve_dir(&symlink_slash)
            .expect_err("verify_serve_dir must refuse trailing slash on symlink");
        assert_refused_contains(&direct_err, "non-symlink directory");

        // 2. `--dir <safe>/<symlink>/.` and `<safe>/<symlink>/./` are refused.
        for suffix in ["/.", "/./"] {
            let candidate = with_suffix(&symlink_path, suffix);
            let err = serve(
                &ServeOptions {
                    pools_path: Some(pools_path.clone()),
                    dir: Some(candidate.clone()),
                },
                |_| {},
            )
            .expect_err("trailing dot segment on symlink must be refused");
            assert_refused_contains(&err, "`.` or `..`");
            let direct_err = verify_serve_dir(&candidate)
                .expect_err("verify_serve_dir must refuse trailing dot segment on symlink");
            assert_refused_contains(&direct_err, "`.` or `..`");
        }

        // 3. Raw `.` / `..` / `./s` / root-only / empty / NUL paths are refused without touching CWD.
        for raw in [".", "..", "./s"] {
            let candidate = PathBuf::from(raw);
            let err = serve(
                &ServeOptions {
                    pools_path: Some(pools_path.clone()),
                    dir: Some(candidate.clone()),
                },
                |_| {},
            )
            .expect_err("dot/dotdot serve_dir must be refused");
            assert_refused_contains(&err, "`.` or `..`");
            let direct_err = verify_serve_dir(&candidate)
                .expect_err("verify_serve_dir must refuse dot/dotdot path");
            assert_refused_contains(&direct_err, "`.` or `..`");
        }
        for root_only in ["/", "///"] {
            let err = verify_serve_dir(Path::new(root_only))
                .expect_err("root-only path has no parent directory");
            assert_refused_contains(&err, "has no parent directory. Nothing was started");
        }
        let empty_err =
            normalize_serve_dir(Path::new("")).expect_err("empty serve_dir must be refused");
        assert_refused_contains(&empty_err, "empty or contains an interior NUL");
        let nul_path = Path::new(std::ffi::OsStr::from_bytes(b"/tmp/a\0b"));
        let nul_err = normalize_serve_dir(nul_path).expect_err("NUL serve_dir must be refused");
        assert_refused_contains(&nul_err, "empty or contains an interior NUL");

        // 4. `--dir <0777>/serve/sub/..` and `<0777>/serve/sub/../` are refused.
        for suffix in ["/..", "/../"] {
            let candidate = with_suffix(&sub_dir, suffix);
            let err = serve(
                &ServeOptions {
                    pools_path: Some(pools_path.clone()),
                    dir: Some(candidate.clone()),
                },
                |_| {},
            )
            .expect_err("dotdot traversal out of 0777 parent must be refused");
            assert_refused_contains(&err, "`.` or `..`");
            let direct_err = verify_serve_dir(&candidate)
                .expect_err("verify_serve_dir must refuse dotdot traversal");
            assert_refused_contains(&direct_err, "`.` or `..`");
        }
        assert!(!target_dir.join(LOCK_FILE_NAME).exists());
        assert!(!target_dir.join(SOCKET_FILE_NAME).exists());

        // 5. Positive check: a real 0700 serve directory passed with a trailing slash succeeds.
        let real_slash = with_suffix(&real_dir, "/");
        let normalized = verify_serve_dir(&real_slash)
            .expect("real 0700 serve directory with trailing slash must succeed");
        assert_eq!(normalized, real_dir);

        let server = spawn_server(ServeOptions {
            pools_path: Some(pools_path),
            dir: Some(real_slash),
        });
        assert_eq!(server.socket_path, real_dir.join(SOCKET_FILE_NAME));
        {
            let mut client = connect_client(&server.socket_path);
            let req = make_request("w-slash", &[("claude-code", "claude-opus-5-5")], None, None);
            let reply = send_and_read_line(&mut client, &req.render());
            assert!(matches!(
                protocol::parse_answer(reply.as_bytes()),
                Ok(protocol::Answer::Grant(_))
            ));
        }
        let (res, warnings) = server.stop_and_join();
        res.expect("server started with trailing-slash real dir must stop cleanly");
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[cfg(unix)]
    #[test]
    fn reap_finished_workers_latches_panicked_worker_handles() {
        fn wait_finished(handle: &thread::JoinHandle<()>) {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !handle.is_finished() {
                assert!(
                    Instant::now() < deadline,
                    "worker thread did not finish before deadline"
                );
                thread::yield_now();
            }
        }

        let normal = thread::spawn(|| {});
        wait_finished(&normal);
        let mut workers = vec![normal];
        assert!(
            !reap_finished_workers(&mut workers),
            "finished normal worker must not latch panic"
        );
        assert!(workers.is_empty(), "normal worker handle must be reaped");

        let panicked = thread::spawn(|| {
            panic!("intentional worker panic for reap_finished_workers test");
        });
        let normal_after = thread::spawn(|| {});
        wait_finished(&panicked);
        wait_finished(&normal_after);
        workers.push(panicked);
        workers.push(normal_after);
        assert!(
            reap_finished_workers(&mut workers),
            "finished panicked worker must return true even with another normal worker"
        );
        assert!(
            workers.is_empty(),
            "all finished worker handles must be reaped"
        );
    }

    #[cfg(unix)]
    #[test]
    fn signal_wake_helper_preserves_thread_errno_when_pipe_is_full() {
        let tree = scratch("cs-err");
        let (_read_fd, write_fd) = create_self_pipe(tree.path()).expect("create self-pipe");
        let raw_write = write_fd.as_raw_fd();

        // Fill the non-blocking pipe buffer in chunks, then 1 byte at a time so
        // a 1-byte write is guaranteed to fail with EAGAIN/EWOULDBLOCK.
        let chunk = [b'x'; 4_096];
        let mut chunk_blocked = false;
        for _ in 0..8_192 {
            // SAFETY: `raw_write` is a live non-blocking pipe write fd and
            // `chunk` is a valid 4096-byte buffer.
            let written = unsafe {
                libc::write(
                    raw_write,
                    chunk.as_ptr().cast::<libc::c_void>(),
                    chunk.len(),
                )
            };
            if written < 0 {
                let err = std::io::Error::last_os_error().raw_os_error();
                if err == Some(libc::EINTR) {
                    continue;
                }
                assert!(
                    err == Some(libc::EAGAIN) || err == Some(libc::EWOULDBLOCK),
                    "expected EAGAIN/EWOULDBLOCK while filling pipe chunks, got {err:?}"
                );
                chunk_blocked = true;
                break;
            }
        }
        assert!(chunk_blocked, "pipe buffer did not fill with chunks");

        let byte: u8 = 1;
        let mut single_blocked = false;
        for _ in 0..8_192 {
            // SAFETY: `raw_write` is a live non-blocking pipe write fd and
            // `&byte` is 1 valid stack byte.
            let written = unsafe {
                libc::write(
                    raw_write,
                    std::ptr::from_ref(&byte).cast::<libc::c_void>(),
                    1,
                )
            };
            if written < 0 {
                let err = std::io::Error::last_os_error().raw_os_error();
                if err == Some(libc::EINTR) {
                    continue;
                }
                assert!(
                    err == Some(libc::EAGAIN) || err == Some(libc::EWOULDBLOCK),
                    "expected EAGAIN/EWOULDBLOCK on 1-byte pipe write, got {err:?}"
                );
                single_blocked = true;
                break;
            }
        }
        assert!(single_blocked, "1-byte write to full pipe did not block");

        // Control: verify a raw 1-byte write actually clobbers ENOENT to EAGAIN/EWOULDBLOCK.
        // SAFETY: sets and reads thread-local `errno` on this test thread; `raw_write` is live.
        unsafe {
            restore_errno(libc::ENOENT);
            let res = libc::write(
                raw_write,
                std::ptr::from_ref(&byte).cast::<libc::c_void>(),
                1,
            );
            assert!(res < 0, "control 1-byte write to full pipe must fail");
            let clobbered = save_errno();
            assert!(
                clobbered == libc::EAGAIN || clobbered == libc::EWOULDBLOCK,
                "control write must clobber errno to EAGAIN/EWOULDBLOCK, got {clobbered}"
            );
        }

        // Verify `write_signal_wake_preserving_errno` leaves `ENOENT` intact.
        // SAFETY: sets, preserves across the wake write, and reads thread-local `errno`.
        unsafe {
            restore_errno(libc::ENOENT);
            write_signal_wake_preserving_errno(raw_write);
            assert_eq!(
                save_errno(),
                libc::ENOENT,
                "signal wake helper must preserve thread errno when pipe write fails with EAGAIN"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn socket_guard_unlinks_own_socket_and_leaves_replaced_inode_untouched() {
        let tree = scratch("cs-ino");

        // Part 1: dropping the listener and guard for our own bound socket unlinks it.
        let sock_path = tree.path().join(SOCKET_FILE_NAME);
        assert_short_socket_path(&sock_path);
        let (listener, guard) = bind_serve_socket(&sock_path).expect("bind serve socket");
        assert!(sock_path.exists(), "bound socket path must exist");
        drop((listener, guard));
        assert!(
            !sock_path.exists(),
            "dropping socket guard must unlink its own bound socket"
        );

        // Part 2: when the original socket inode is moved aside and replaced at the
        // same path by a different socket inode, dropping the original guard leaves
        // the replacement socket intact and connectable.
        let dir_a = tree.path().join("d");
        let dir_old = tree.path().join("o");
        std::fs::create_dir(&dir_a).expect("create dir_a");
        let sock_a = dir_a.join(SOCKET_FILE_NAME);
        assert_short_socket_path(&sock_a);

        let (listener_a, guard_a) = bind_serve_socket(&sock_a).expect("bind initial socket");
        let meta_a = std::fs::symlink_metadata(&sock_a).expect("stat initial socket");
        let id_a = (meta_a.dev(), meta_a.ino());

        // Move `dir_a` aside so the original socket inode stays occupied and cannot be recycled.
        std::fs::rename(&dir_a, &dir_old).expect("rename dir_a to dir_old");
        std::fs::create_dir(&dir_a).expect("recreate dir_a");
        let listener_b = UnixListener::bind(&sock_a).expect("bind replacement socket");
        let meta_b = std::fs::symlink_metadata(&sock_a).expect("stat replacement socket");
        let id_b = (meta_b.dev(), meta_b.ino());
        assert_ne!(
            id_b, id_a,
            "replacement socket must occupy a distinct (dev, ino)"
        );

        drop(listener_a);
        drop(guard_a);

        assert!(
            sock_a.exists(),
            "dropping stale socket guard must not unlink replacement socket"
        );
        let meta_after =
            std::fs::symlink_metadata(&sock_a).expect("stat surviving replacement socket");
        assert!(meta_after.file_type().is_socket());
        assert_eq!((meta_after.dev(), meta_after.ino()), id_b);

        let _client = UnixStream::connect(&sock_a).expect("connect to replacement socket");
        let _accepted = listener_b
            .accept()
            .expect("replacement listener accepts connection");
    }

    #[cfg(unix)]
    #[test]
    fn accept_loop_throttles_warnings_resets_after_success_and_backs_off_interruptibly() {
        let tree = scratch("cs-acc");
        let serve_dir = tree.path().join("s");
        create_private_serve_dir(&serve_dir).expect("create private serve dir");
        let log_path = serve_dir.join(LOG_FILE_NAME);
        let mut replay_warnings = Vec::new();
        let (ledger, log) = open_and_replay_log(&serve_dir, &log_path, &mut |msg| {
            replay_warnings.push(msg.to_owned());
        })
        .expect("open and replay fresh serve log");
        assert!(replay_warnings.is_empty(), "{replay_warnings:?}");

        let (wake_read, wake_write) = create_self_pipe(&serve_dir).expect("create self-pipe");
        // Shared between `ServeShared` and this test's backoff wakeup check.
        let wake_pipe = Arc::new(WakePipe {
            write_fd: wake_write,
        });
        // Shared between the test driver and the worker spawned by `accept_pending_connections_with`.
        let shutting_down = Arc::new(AtomicBool::new(false));
        // Shared between the test driver and the worker's `ConnectionSlot` guard.
        let active_connections = Arc::new(AtomicUsize::new(0));
        // Shared between `accept_pending_connections_with` and its spawned connection worker.
        let shared = Arc::new(ServeShared {
            pools: Vec::new(),
            state: Mutex::new(HandlerState {
                ledger,
                log,
                poisoned: false,
                fatal_error: None,
            }),
            shutting_down: Arc::clone(&shutting_down),
            wake_pipe: Arc::clone(&wake_pipe),
            read_line_timeout: DEFAULT_READ_LINE_TIMEOUT,
            idle_poll_slice: DEFAULT_IDLE_POLL_SLICE,
            write_timeout: DEFAULT_WRITE_TIMEOUT,
        });

        let mut workers = Vec::new();
        let mut worker_panicked = false;
        let mut accept_error_warned = false;
        let mut spawn_error_warned = false;
        let mut warnings = Vec::new();
        let spawn_real = |task: Box<dyn FnOnce() + Send>| {
            thread::Builder::new()
                .name("capacity-serve-conn".to_owned())
                .spawn(task)
        };

        // 1. First EMFILE emits one warning and latches `accept_error_warned`.
        let mut accept_ctx = AcceptLoopContext {
            shared: &shared,
            active_connections: &active_connections,
            workers: &mut workers,
            worker_panicked: &mut worker_panicked,
            accept_error_warned: &mut accept_error_warned,
            spawn_error_warned: &mut spawn_error_warned,
        };
        let outcome = accept_pending_connections_with(
            || Err(std::io::Error::from_raw_os_error(libc::EMFILE)),
            spawn_real,
            &mut accept_ctx,
            &mut |msg| warnings.push(msg.to_owned()),
        );
        assert!(
            matches!(outcome, AcceptOutcome::TransientError),
            "first EMFILE must return TransientError"
        );
        assert!(
            accept_error_warned,
            "first accept error must latch accept_error_warned = true"
        );
        assert_eq!(
            warnings.len(),
            1,
            "first accept error must emit one warning: {warnings:?}"
        );
        let first_warning = warnings.first().expect("first accept error warning");
        assert!(
            first_warning.contains("capacity serve accept failed")
                && first_warning.contains(&format!("{ACCEPT_ERROR_BACKOFF_MS}ms")),
            "unexpected accept error warning: {first_warning:?}"
        );

        // 2. Second EMFILE within the same episode stays throttled.
        let mut accept_ctx = AcceptLoopContext {
            shared: &shared,
            active_connections: &active_connections,
            workers: &mut workers,
            worker_panicked: &mut worker_panicked,
            accept_error_warned: &mut accept_error_warned,
            spawn_error_warned: &mut spawn_error_warned,
        };
        let outcome = accept_pending_connections_with(
            || Err(std::io::Error::from_raw_os_error(libc::EMFILE)),
            spawn_real,
            &mut accept_ctx,
            &mut |msg| warnings.push(msg.to_owned()),
        );
        assert!(
            matches!(outcome, AcceptOutcome::TransientError),
            "second EMFILE must return TransientError"
        );
        assert!(
            accept_error_warned,
            "consecutive accept error must keep accept_error_warned = true"
        );
        assert_eq!(
            warnings.len(),
            1,
            "consecutive accept errors must emit only one warning: {warnings:?}"
        );

        // 3. A real accepted connection resets `accept_error_warned` in production code
        //    and spawns a working connection handler.
        let (mut client_stream, server_stream) = UnixStream::pair().expect("unix stream pair");
        client_stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("set client read timeout");
        client_stream
            .set_write_timeout(Some(Duration::from_secs(5)))
            .expect("set client write timeout");
        let mut pending_stream = Some(server_stream);
        let mut accept_ctx = AcceptLoopContext {
            shared: &shared,
            active_connections: &active_connections,
            workers: &mut workers,
            worker_panicked: &mut worker_panicked,
            accept_error_warned: &mut accept_error_warned,
            spawn_error_warned: &mut spawn_error_warned,
        };
        let outcome = accept_pending_connections_with(
            || {
                pending_stream
                    .take()
                    .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::WouldBlock))
            },
            spawn_real,
            &mut accept_ctx,
            &mut |msg| warnings.push(msg.to_owned()),
        );
        assert!(
            matches!(outcome, AcceptOutcome::Drained),
            "accepted stream followed by WouldBlock must return Drained"
        );
        assert!(
            !accept_error_warned,
            "successful accept in accept_pending_connections_with must clear accept_error_warned"
        );
        assert_eq!(
            workers.len(),
            1,
            "successful accept must spawn one worker thread"
        );
        let req = make_request("w-acc-1", &[("claude-code", "claude-opus-5-5")], None, None);
        let reply = send_and_read_line(&mut client_stream, &req.render());
        match protocol::parse_answer(reply.as_bytes()).expect("parse accept-loop grant reply") {
            protocol::Answer::Grant(grant) => assert_eq!(grant.work.as_str(), "w-acc-1"),
            other => panic!("expected Grant reply from spawned worker, got {other:?}"),
        }
        drop(client_stream);

        // 4. A subsequent EMFILE starts a new episode and emits a second warning.
        let mut accept_ctx = AcceptLoopContext {
            shared: &shared,
            active_connections: &active_connections,
            workers: &mut workers,
            worker_panicked: &mut worker_panicked,
            accept_error_warned: &mut accept_error_warned,
            spawn_error_warned: &mut spawn_error_warned,
        };
        let outcome = accept_pending_connections_with(
            || Err(std::io::Error::from_raw_os_error(libc::EMFILE)),
            spawn_real,
            &mut accept_ctx,
            &mut |msg| warnings.push(msg.to_owned()),
        );
        assert!(
            matches!(outcome, AcceptOutcome::TransientError),
            "post-recovery EMFILE must return TransientError"
        );
        assert!(
            accept_error_warned,
            "new accept error episode must re-latch accept_error_warned = true"
        );
        assert_eq!(
            warnings.len(),
            2,
            "a new error episode after successful accept must emit a second warning: {warnings:?}"
        );

        // Idle self-pipe backs off for the configured timeout and returns false.
        let idle_start = Instant::now();
        let woken_idle = wait_accept_backoff(wake_read.as_raw_fd(), ACCEPT_ERROR_BACKOFF_MS);
        let idle_elapsed = idle_start.elapsed();
        assert!(
            !woken_idle,
            "idle self-pipe must not report a shutdown wakeup"
        );
        assert!(
            idle_elapsed >= Duration::from_millis(30),
            "50ms backoff returned too early: {idle_elapsed:?}"
        );

        // Signalling the self-pipe interrupts a long backoff immediately.
        wake_pipe.wake();
        let wake_start = Instant::now();
        let woken = wait_accept_backoff(wake_read.as_raw_fd(), 5_000);
        let wake_elapsed = wake_start.elapsed();
        assert!(woken, "woken self-pipe must report shutdown wakeup");
        assert!(
            wake_elapsed < Duration::from_millis(500),
            "woken backoff took too long to return: {wake_elapsed:?}"
        );
        drain_wake_pipe(wake_read.as_raw_fd());

        // Shut down cleanly and confirm every worker joined and released its slot.
        shared.shutting_down.store(true, Ordering::Release);
        for handle in workers.drain(..) {
            if handle.join().is_err() {
                worker_panicked = true;
            }
        }
        assert!(!worker_panicked, "accept-loop worker thread must not panic");
        assert!(
            !spawn_error_warned,
            "healthy worker spawn must leave spawn_error_warned = false"
        );
        assert_eq!(
            active_connections.load(Ordering::Acquire),
            0,
            "all connection slots must be released after workers join"
        );
    }

    #[cfg(unix)]
    #[test]
    fn spawn_error_throttles_warnings_closes_client_releases_slot_and_resets_after_success() {
        let tree = scratch("cs-spn");
        let serve_dir = tree.path().join("s");
        create_private_serve_dir(&serve_dir).expect("create private serve dir");
        let log_path = serve_dir.join(LOG_FILE_NAME);
        let mut replay_warnings = Vec::new();
        let (ledger, log) = open_and_replay_log(&serve_dir, &log_path, &mut |msg| {
            replay_warnings.push(msg.to_owned());
        })
        .expect("open and replay fresh serve log");
        assert!(replay_warnings.is_empty(), "{replay_warnings:?}");

        let (_wake_read, wake_write) = create_self_pipe(&serve_dir).expect("create self-pipe");
        // Shared between `ServeShared` and the worker spawned on recovery.
        let wake_pipe = Arc::new(WakePipe {
            write_fd: wake_write,
        });
        // Shared between the test driver and the worker spawned by `accept_pending_connections_with`.
        let shutting_down = Arc::new(AtomicBool::new(false));
        // Shared between the test driver and connection slot guards.
        let active_connections = Arc::new(AtomicUsize::new(0));
        // Shared between `accept_pending_connections_with` and its spawned connection worker.
        let shared = Arc::new(ServeShared {
            pools: Vec::new(),
            state: Mutex::new(HandlerState {
                ledger,
                log,
                poisoned: false,
                fatal_error: None,
            }),
            shutting_down: Arc::clone(&shutting_down),
            wake_pipe: Arc::clone(&wake_pipe),
            read_line_timeout: DEFAULT_READ_LINE_TIMEOUT,
            idle_poll_slice: DEFAULT_IDLE_POLL_SLICE,
            write_timeout: DEFAULT_WRITE_TIMEOUT,
        });

        let mut workers = Vec::new();
        let mut worker_panicked = false;
        let mut accept_error_warned = false;
        let mut spawn_error_warned = false;
        let mut warnings = Vec::new();

        // 1. First spawn error (EAGAIN): warns once, closes client silently, releases slot.
        let (mut client1, server1) = UnixStream::pair().expect("unix stream pair 1");
        client1
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("set client1 read timeout");
        let mut pending1 = Some(server1);
        let mut accept_ctx = AcceptLoopContext {
            shared: &shared,
            active_connections: &active_connections,
            workers: &mut workers,
            worker_panicked: &mut worker_panicked,
            accept_error_warned: &mut accept_error_warned,
            spawn_error_warned: &mut spawn_error_warned,
        };
        let outcome = accept_pending_connections_with(
            || {
                pending1
                    .take()
                    .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::WouldBlock))
            },
            |_task| Err(std::io::Error::from_raw_os_error(libc::EAGAIN)),
            &mut accept_ctx,
            &mut |msg| warnings.push(msg.to_owned()),
        );
        assert!(
            matches!(outcome, AcceptOutcome::Drained),
            "spawn error followed by WouldBlock must return Drained"
        );
        assert!(
            spawn_error_warned,
            "first spawn error must latch spawn_error_warned = true"
        );
        assert!(
            !accept_error_warned,
            "spawn error must not latch accept_error_warned"
        );
        assert_eq!(
            warnings.len(),
            1,
            "first spawn error must emit one warning: {warnings:?}"
        );
        let first_warning = warnings.first().expect("first spawn error warning");
        assert!(
            first_warning.contains("capacity serve worker thread spawn failed"),
            "unexpected spawn error warning: {first_warning:?}"
        );
        assert!(workers.is_empty(), "failed spawn must not push a worker");
        assert_eq!(
            active_connections.load(Ordering::Acquire),
            0,
            "failed spawn must release its connection slot immediately"
        );
        assert!(
            read_until_closed(&mut client1).is_empty(),
            "client1 must observe silent EOF with 0 bytes on spawn failure"
        );

        // 2. Second spawn error (EAGAIN): throttled warning, closes client silently, releases slot.
        let (mut client2, server2) = UnixStream::pair().expect("unix stream pair 2");
        client2
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("set client2 read timeout");
        let mut pending2 = Some(server2);
        let mut accept_ctx = AcceptLoopContext {
            shared: &shared,
            active_connections: &active_connections,
            workers: &mut workers,
            worker_panicked: &mut worker_panicked,
            accept_error_warned: &mut accept_error_warned,
            spawn_error_warned: &mut spawn_error_warned,
        };
        let outcome = accept_pending_connections_with(
            || {
                pending2
                    .take()
                    .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::WouldBlock))
            },
            |_task| Err(std::io::Error::from_raw_os_error(libc::EAGAIN)),
            &mut accept_ctx,
            &mut |msg| warnings.push(msg.to_owned()),
        );
        assert!(
            matches!(outcome, AcceptOutcome::Drained),
            "second spawn error followed by WouldBlock must return Drained"
        );
        assert!(
            spawn_error_warned,
            "consecutive spawn error must keep spawn_error_warned = true"
        );
        assert_eq!(
            warnings.len(),
            1,
            "consecutive spawn errors must emit only one warning: {warnings:?}"
        );
        assert!(
            workers.is_empty(),
            "second failed spawn must not push worker"
        );
        assert_eq!(
            active_connections.load(Ordering::Acquire),
            0,
            "second failed spawn must release its connection slot immediately"
        );
        assert!(
            read_until_closed(&mut client2).is_empty(),
            "client2 must observe silent EOF with 0 bytes on spawn failure"
        );

        // 3. Recovery: a successful worker spawn resets `spawn_error_warned` in production code.
        let (mut client3, server3) = UnixStream::pair().expect("unix stream pair 3");
        client3
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("set client3 read timeout");
        client3
            .set_write_timeout(Some(Duration::from_secs(5)))
            .expect("set client3 write timeout");
        let mut pending3 = Some(server3);
        let mut accept_ctx = AcceptLoopContext {
            shared: &shared,
            active_connections: &active_connections,
            workers: &mut workers,
            worker_panicked: &mut worker_panicked,
            accept_error_warned: &mut accept_error_warned,
            spawn_error_warned: &mut spawn_error_warned,
        };
        let outcome = accept_pending_connections_with(
            || {
                pending3
                    .take()
                    .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::WouldBlock))
            },
            |task| {
                thread::Builder::new()
                    .name("capacity-serve-conn".to_owned())
                    .spawn(task)
            },
            &mut accept_ctx,
            &mut |msg| warnings.push(msg.to_owned()),
        );
        assert!(
            matches!(outcome, AcceptOutcome::Drained),
            "successful spawn followed by WouldBlock must return Drained"
        );
        assert!(
            !spawn_error_warned,
            "successful worker spawn in accept_pending_connections_with must clear spawn_error_warned"
        );
        assert_eq!(
            workers.len(),
            1,
            "successful recovery must spawn one worker thread"
        );
        let req = make_request(
            "w-spn-ok",
            &[("claude-code", "claude-opus-5-5")],
            None,
            None,
        );
        let reply = send_and_read_line(&mut client3, &req.render());
        match protocol::parse_answer(reply.as_bytes()).expect("parse spawn-recovery grant reply") {
            protocol::Answer::Grant(g) => assert_eq!(g.work.as_str(), "w-spn-ok"),
            other => panic!("expected Grant reply from recovered worker, got {other:?}"),
        }
        drop(client3);

        // 4. Third spawn error (EAGAIN) after recovery starts a new episode and emits a 2nd warning.
        let (mut client4, server4) = UnixStream::pair().expect("unix stream pair 4");
        client4
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("set client4 read timeout");
        let mut pending4 = Some(server4);
        let mut accept_ctx = AcceptLoopContext {
            shared: &shared,
            active_connections: &active_connections,
            workers: &mut workers,
            worker_panicked: &mut worker_panicked,
            accept_error_warned: &mut accept_error_warned,
            spawn_error_warned: &mut spawn_error_warned,
        };
        let outcome = accept_pending_connections_with(
            || {
                pending4
                    .take()
                    .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::WouldBlock))
            },
            |_task| Err(std::io::Error::from_raw_os_error(libc::EAGAIN)),
            &mut accept_ctx,
            &mut |msg| warnings.push(msg.to_owned()),
        );
        assert!(
            matches!(outcome, AcceptOutcome::Drained),
            "post-recovery spawn error followed by WouldBlock must return Drained"
        );
        assert!(
            spawn_error_warned,
            "new spawn error episode must re-latch spawn_error_warned = true"
        );
        assert_eq!(
            warnings.len(),
            2,
            "a new spawn error episode after recovery must emit a second warning: {warnings:?}"
        );
        assert!(
            read_until_closed(&mut client4).is_empty(),
            "client4 must observe silent EOF with 0 bytes on post-recovery spawn failure"
        );

        // Shut down cleanly and confirm every worker joined and released its slot.
        shared.shutting_down.store(true, Ordering::Release);
        for handle in workers.drain(..) {
            if handle.join().is_err() {
                worker_panicked = true;
            }
        }
        assert!(
            !worker_panicked,
            "spawn-recovery worker thread must not panic"
        );
        assert_eq!(
            active_connections.load(Ordering::Acquire),
            0,
            "all connection slots must be released after workers join"
        );
    }

    #[cfg(unix)]
    #[test]
    fn connection_ceiling_closes_excess_silently_and_releases_slots_on_close() {
        let tree = scratch("cs-lim");
        let pools_path = tree.path().join("p.toml");
        std::fs::write(&pools_path, "").expect("write empty pools file");
        let serve_dir = checked_serve_dir(&tree, "s");
        let server = spawn_server(ServeOptions {
            pools_path: Some(pools_path),
            dir: Some(serve_dir),
        });

        let mut live_clients = Vec::with_capacity(MAX_CONCURRENT_CONNECTIONS);
        for i in 0..MAX_CONCURRENT_CONNECTIONS {
            let mut client = connect_client(&server.socket_path);
            let req = make_request(
                &format!("w-ceil-{i}"),
                &[("claude-code", "claude-opus-5-5")],
                None,
                None,
            );
            let reply = send_and_read_line(&mut client, &req.render());
            assert!(
                matches!(
                    protocol::parse_answer(reply.as_bytes()).expect("parse live ceiling grant"),
                    protocol::Answer::Grant(_)
                ),
                "expected Grant on live connection {i}, got: {reply}"
            );
            live_clients.push(client);
        }
        assert_eq!(live_clients.len(), MAX_CONCURRENT_CONNECTIONS);

        // 65th connection arriving while all 64 slots are occupied is closed silently.
        let mut excess = connect_client(&server.socket_path);
        let excess_bytes = read_until_closed(&mut excess);
        assert!(
            excess_bytes.is_empty(),
            "65th excess connection must be closed silently with 0 bytes, got {} bytes",
            excess_bytes.len()
        );
        drop(excess);

        // Dropping 1 live connection releases its `ConnectionSlot` for a 66th client.
        drop(live_clients.pop().expect("64 live clients"));

        let req_66 = make_request(
            "w-ceil-66",
            &[("claude-code", "claude-opus-5-5")],
            None,
            None,
        );
        let wire_66 = format!("{}\n", req_66.render());
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut granted_66: Option<(UnixStream, protocol::Grant)> = None;
        while Instant::now() < deadline {
            let mut client = match UnixStream::connect(&server.socket_path) {
                Ok(stream) => stream,
                Err(err)
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::ConnectionRefused
                            | std::io::ErrorKind::ConnectionReset
                            | std::io::ErrorKind::BrokenPipe
                            | std::io::ErrorKind::Interrupted
                    ) =>
                {
                    std::thread::sleep(Duration::from_millis(20));
                    continue;
                }
                Err(err) => panic!("unexpected connect error on 66th connection: {err}"),
            };
            client
                .set_read_timeout(Some(Duration::from_secs(2)))
                .expect("set 66th client read timeout");
            client
                .set_write_timeout(Some(Duration::from_secs(2)))
                .expect("set 66th client write timeout");
            match client
                .write_all(wire_66.as_bytes())
                .and_then(|()| client.flush())
            {
                Ok(()) => {}
                Err(err)
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
                    ) =>
                {
                    std::thread::sleep(Duration::from_millis(20));
                    continue;
                }
                Err(err) => panic!("unexpected write error on 66th connection: {err}"),
            }

            let mut raw = Vec::new();
            let mut byte = [0_u8; 1];
            let mut retry = false;
            loop {
                match client.read(&mut byte) {
                    Ok(0) => {
                        assert!(
                            raw.is_empty(),
                            "unexpected partial reply before EOF on 66th connection: {raw:?}"
                        );
                        retry = true;
                        break;
                    }
                    Ok(_) => {
                        let [b] = byte;
                        if b == b'\n' {
                            break;
                        }
                        raw.push(b);
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(err)
                        if matches!(
                            err.kind(),
                            std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
                        ) =>
                    {
                        assert!(
                            raw.is_empty(),
                            "unexpected partial reply before reset on 66th connection: {raw:?}"
                        );
                        retry = true;
                        break;
                    }
                    Err(err) => panic!("unexpected read error on 66th connection: {err}"),
                }
            }
            if retry {
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
            let reply = String::from_utf8(raw).expect("66th reply is valid UTF-8");
            match protocol::parse_answer(reply.as_bytes()).expect("parse 66th reply") {
                protocol::Answer::Grant(grant) => {
                    assert_eq!(grant.work.as_str(), "w-ceil-66");
                    granted_66 = Some((client, grant));
                    break;
                }
                other => panic!("expected Grant on 66th connection, got {other:?}"),
            }
        }

        drop(live_clients);
        let (client_66, _grant_66) = granted_66.expect(
            "66th connection must receive a Grant after dropping one of the 64 live connections",
        );
        drop(client_66);

        let (result, warnings) = server.stop_and_join();
        result.expect("server shuts down cleanly after connection ceiling test");
        assert!(
            warnings.is_empty(),
            "connection ceiling test must emit no warnings: {warnings:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn stalled_client_write_timeout_closes_silently_without_blocking_other_clients() {
        let tree = scratch("cs-wto");
        let pools_path = tree.path().join("p.toml");
        let big_profile = format!("/p/{}", "a".repeat(59_997));
        assert_eq!(big_profile.len(), 60_000);
        std::fs::write(
            &pools_path,
            format!(
                "[pools.big]\nkind = \"subscription-window\"\nagent = \"claude-code\"\n\
                 profile = \"{big_profile}\"\n"
            ),
        )
        .expect("write big-profile pools file");
        let serve_dir = checked_serve_dir(&tree, "s");
        let server = spawn_server_with_timeouts(
            ServeOptions {
                pools_path: Some(pools_path),
                dir: Some(serve_dir),
            },
            Duration::from_secs(30),
            DEFAULT_IDLE_POLL_SLICE,
            Duration::from_millis(100),
            None,
        );

        let mut stalled = connect_client(&server.socket_path);
        stalled
            .set_write_timeout(Some(Duration::from_millis(50)))
            .expect("set stalled client write timeout");

        let stall_wire = format!(
            "{}\n",
            make_request("w-stall", &[("claude-code", "claude-opus-5-5")], None, None).render()
        );
        let mut server_closed = false;
        for _ in 0..64 {
            match stalled.write_all(stall_wire.as_bytes()) {
                Ok(()) => {}
                Err(err)
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
                    ) =>
                {
                    server_closed = true;
                    break;
                }
                Err(err)
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    break;
                }
                Err(err) => panic!("unexpected write error while bursting stalled client: {err}"),
            }
        }

        // While `stalled` remains unread, a separate client gets an immediate grant reply.
        let mut healthy = connect_client(&server.socket_path);
        let req_healthy_1 = make_request("w-hlth-1", &[("codex", "gpt-5")], None, None);
        let reply_healthy_1 = send_and_read_line(&mut healthy, &req_healthy_1.render());
        assert!(
            matches!(
                protocol::parse_answer(reply_healthy_1.as_bytes())
                    .expect("parse first healthy grant"),
                protocol::Answer::Grant(_)
            ),
            "expected Grant for first healthy ask, got: {reply_healthy_1}"
        );

        if !server_closed {
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                match stalled.write_all(stall_wire.as_bytes()) {
                    Ok(()) => {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    Err(err)
                        if matches!(
                            err.kind(),
                            std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
                        ) =>
                    {
                        server_closed = true;
                        break;
                    }
                    Err(err)
                        if matches!(
                            err.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) =>
                    {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    Err(err) => {
                        panic!("unexpected write error while probing stalled client: {err}")
                    }
                }
            }
        }

        drop(stalled);
        assert!(
            server_closed,
            "stalled client must be closed by write_timeout"
        );

        let req_healthy_2 = make_request("w-hlth-2", &[("codex", "gpt-5")], None, None);
        let reply_healthy_2 = send_and_read_line(&mut healthy, &req_healthy_2.render());
        assert!(
            matches!(
                protocol::parse_answer(reply_healthy_2.as_bytes())
                    .expect("parse second healthy grant"),
                protocol::Answer::Grant(_)
            ),
            "expected Grant for second healthy ask, got: {reply_healthy_2}"
        );
        drop(healthy);

        let (result, warnings) = server.stop_and_join();
        result.expect("server shuts down cleanly after write timeout test");
        assert!(
            warnings.is_empty(),
            "write timeout test must emit no warnings: {warnings:?}"
        );
    }

    /// Production source files, by repository-relative path.
    fn production_sources() -> Vec<(String, String)> {
        fn walk(dir: &Path, root: &Path, out: &mut Vec<(String, String)>) {
            let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
                .unwrap_or_else(|error| panic!("{} lists: {error}", dir.display()))
                .map(|entry| entry.expect("a directory entry").path())
                .collect();
            entries.sort();
            for path in entries {
                if path.is_dir() {
                    walk(&path, root, out);
                } else if path.extension().is_some_and(|extension| extension == "rs") {
                    let relative = path
                        .strip_prefix(root)
                        .expect("a file under the root")
                        .to_string_lossy()
                        .replace('\\', "/");
                    let source = std::fs::read_to_string(&path)
                        .unwrap_or_else(|error| panic!("{} reads: {error}", path.display()));
                    out.push((relative, source));
                }
            }
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut out = Vec::new();
        walk(&root.join("src"), root, &mut out);
        out
    }

    /// The files whose code, with comments and literals blanked, names the
    /// `capacity_serve` module from outside it.
    fn reaches_capacity_serve(sources: &[(String, String)]) -> Vec<&str> {
        sources
            .iter()
            .filter(|(path, _)| {
                path != "src/capacity_serve.rs" && !path.starts_with("src/capacity_serve/")
            })
            .filter(|(_, source)| {
                let code = crate::effects::blank_comments_and_strings(source);
                code.match_indices("capacity_serve").any(|(at, _)| {
                    let before = code.get(..at).and_then(|s| s.chars().next_back());
                    let after = code
                        .get(at + "capacity_serve".len()..)
                        .and_then(|s| s.chars().next());
                    let bounded =
                        |c: Option<char>| c.is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
                    bounded(before) && bounded(after)
                })
            })
            .map(|(path, _)| path.as_str())
            .collect()
    }

    #[test]
    fn only_the_cli_reaches_capacity_serve() {
        let sources = production_sources();
        assert!(
            sources.len() > 150,
            "only {} source files were read; the census is measuring nothing",
            sources.len()
        );
        for required in [
            "src/engine/coordinator.rs",
            "src/engine/resume.rs",
            "src/engine/topology/run.rs",
            "src/capacity.rs",
        ] {
            assert!(
                sources.iter().any(|(path, _)| path == required),
                "`{required}` is not in the census's domain"
            );
        }
        assert_eq!(
            reaches_capacity_serve(&sources),
            vec!["src/lib.rs", "src/main.rs"],
            "`capacity_serve` is a CLI-only handler (`upstroke capacity serve`), not an engine \
             path: the library root declares the module, the CLI calls it, and nothing else \
             (including frozen legacy engine modules such as `src/engine/coordinator.rs` and \
             `src/engine/resume.rs`, which allow `clippy::disallowed_methods`) may name it"
        );
    }

    #[test]
    fn the_census_sees_a_call_from_the_engine_and_ignores_prose_about_capacity_serve() {
        let planted = vec![
            (
                "src/engine/coordinator.rs".to_owned(),
                "fn f() { let _ = crate::capacity_serve::serve; }".to_owned(),
            ),
            (
                "src/engine/resume.rs".to_owned(),
                "use crate::{capacity_serve as cs};".to_owned(),
            ),
            (
                "src/engine/prose.rs".to_owned(),
                "// capacity_serve runs as a standalone handler\nconst S: &str = \"src/capacity_serve.rs\";\nfn capacity_serve_helper() {}\n"
                    .to_owned(),
            ),
            (
                "src/capacity_serve/log_codec.rs".to_owned(),
                "use crate::capacity_serve::SOCKET_FILE_NAME;".to_owned(),
            ),
        ];
        assert_eq!(
            reaches_capacity_serve(&planted),
            vec!["src/engine/coordinator.rs", "src/engine/resume.rs"]
        );
    }
}
