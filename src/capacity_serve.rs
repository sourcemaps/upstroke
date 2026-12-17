//! Local capacity handler (`upstroke capacity serve`, DESIGN.md §13, §18, §20, §27).
//!
//! Owns startup serve-directory permission verification, single-instance advisory
//! locking, and the durable `log_version: 1` JSONL replay log. Spawns no child
//! processes and exports no writable handles.

// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]
#![forbid(clippy::disallowed_macros)]

mod log_codec;

use std::path::PathBuf;

use crate::capacity::Pool;
use crate::capacity::handler::Listed;
use crate::capacity::protocol::{self, Binding, Name, Profile, Token};
use crate::error::UpstrokeError;
use crate::util;
use crate::util::terminal::one_line;

#[cfg(unix)]
use std::collections::BTreeSet;
#[cfg(unix)]
use std::fs::{File, OpenOptions};
#[cfg(unix)]
use std::io::{Read as _, Write as _};
#[cfg(unix)]
use std::os::fd::AsRawFd as _;
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt as _;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _};
#[cfg(unix)]
use std::path::Path;
#[cfg(unix)]
use std::sync::{Mutex, OnceLock};

#[cfg(unix)]
use crate::capacity::handler::{Ledger, Record};
#[cfg(unix)]
use crate::config;

/// Canonical socket filename inside the capacity serve directory.
pub const SOCKET_FILE_NAME: &str = "serve.sock";

#[cfg(unix)]
const LOCK_FILE_NAME: &str = "serve.lock";

#[cfg(unix)]
const LOG_FILE_NAME: &str = "serve.jsonl";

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

/// Runs the local capacity handler using `options`, pushing any startup warnings
/// into `warnings`.
///
/// # Errors
///
/// Returns [`UpstrokeError`] if pool loading fails, the serve directory or its
/// parent fails safety verification, another instance holds the serve lock, the
/// replay log is corrupt or inconsistent, or the platform is unsupported.
pub fn serve(options: &ServeOptions, warnings: &mut Vec<String>) -> Result<(), UpstrokeError> {
    #[cfg(unix)]
    {
        serve_unix(options, warnings)
    }
    #[cfg(not(unix))]
    {
        serve_non_unix(options, warnings)
    }
}

#[cfg_attr(not(any(unix, test)), allow(dead_code))]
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
fn serve_unix(options: &ServeOptions, warnings: &mut Vec<String>) -> Result<(), UpstrokeError> {
    let pools = config::load_pools(options.pools_path.as_deref(), warnings)?;
    let _listed = pools_to_listed(&pools)?;
    let serve_dir = match &options.dir {
        Some(dir) => dir.clone(),
        None => default_serve_dir()?,
    };
    let socket_path = serve_dir.join(SOCKET_FILE_NAME);
    verify_sun_path(&socket_path)?;
    verify_serve_dir(&serve_dir)?;
    let _lock = acquire_serve_lock(&serve_dir)?;
    let log_path = serve_dir.join(LOG_FILE_NAME);
    let (_ledger, _log) = open_and_replay_log(&serve_dir, &log_path, warnings)?;
    Ok(())
}

#[cfg(not(unix))]
fn serve_non_unix(
    _options: &ServeOptions,
    _warnings: &mut Vec<String>,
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
/// permissions against symlink/rename substitution by other users.
///
/// Unconditionally refuses world-writable non-sticky parents. Refuses
/// group-writable non-sticky parents only when owned by a different user or
/// group than the effective process credentials (permitting Linux UPG
/// `umask 0002` `0775` directories owned by the operator).
#[cfg(unix)]
fn parent_mode_is_safe(
    parent_mode: u32,
    parent_uid: u32,
    parent_gid: u32,
    euid: u32,
    egid: u32,
) -> bool {
    let sticky = parent_mode & 0o1000 != 0;
    let world_writable = parent_mode & 0o002 != 0;
    if world_writable && !sticky {
        return false;
    }
    let group_writable = parent_mode & 0o020 != 0;
    if group_writable && !sticky && (parent_uid != euid || parent_gid != egid) {
        return false;
    }
    true
}

#[cfg(unix)]
fn create_private_serve_dir(serve_dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.mode(0o700);
    builder.create(serve_dir)
}

#[cfg(unix)]
fn verify_serve_dir(serve_dir: &Path) -> Result<(), UpstrokeError> {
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
                "parent directory `{}` of capacity serve directory `{}` has unsafe permissions \
                 {:04o} (writable by other users without the sticky bit); tighten its permissions \
                 or choose another --dir. Nothing was started",
                one_line(parent.display().to_string()),
                one_line(serve_dir.display().to_string()),
                parent_mode,
            ),
        });
    }

    let made_dir = match create_private_serve_dir(serve_dir) {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => false,
        Err(source) => {
            return Err(UpstrokeError::Filesystem {
                operation: "create private capacity serve directory",
                path: serve_dir.to_path_buf(),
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
        .open(serve_dir)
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
            path: serve_dir.to_path_buf(),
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
    Ok(())
}

#[cfg(unix)]
fn serve_lock_claims() -> &'static Mutex<BTreeSet<(u64, u64)>> {
    static CLAIMS: OnceLock<Mutex<BTreeSet<(u64, u64)>>> = OnceLock::new();
    CLAIMS.get_or_init(|| Mutex::new(BTreeSet::new()))
}

/// Consolidated RAII cleanup guard for `capacity serve` resources.
#[cfg(unix)]
enum CleanupGuard {
    LockClaim { file: Option<File>, key: (u64, u64) },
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
#[derive(Debug)]
struct ServeLog {
    path: PathBuf,
    file: File,
}

#[cfg(unix)]
impl ServeLog {
    // Wired into the Unix-socket accept loop in Task 2.
    #[cfg_attr(not(test), allow(dead_code))]
    fn append_and_sync(&mut self, record: &Record) -> Result<(), UpstrokeError> {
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
    warnings: &mut Vec<String>,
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
        warnings.push(one_line(format!(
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
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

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
            (Err(UpstrokeError::Refused { .. }), Err(UpstrokeError::Refused { .. })) => {}
            (dir, socket) => panic!("unexpected default path mismatch: {dir:?} vs {socket:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn parent_mode_predicate_allows_own_upg_0775_and_sticky_1777_and_refuses_0777_or_foreign_0775()
    {
        // Own-user/own-group 0775 non-sticky (Linux UPG umask 0002) passes.
        assert!(parent_mode_is_safe(0o775, 1000, 1000, 1000, 1000));
        // Standard private / read-only parents pass.
        assert!(parent_mode_is_safe(0o700, 1000, 1000, 1000, 1000));
        assert!(parent_mode_is_safe(0o755, 0, 0, 1000, 1000));
        // Sticky 1777 (e.g. /tmp owned by root) passes.
        assert!(parent_mode_is_safe(0o1777, 0, 0, 1000, 1000));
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
        assert!(matches!(
            pools_to_listed(&bad_agent),
            Err(UpstrokeError::Refused { .. })
        ));

        let empty_profile = vec![make_pool("bad", "claude-code", Some(""), true)];
        assert!(matches!(
            pools_to_listed(&empty_profile),
            Err(UpstrokeError::Refused { .. })
        ));
    }

    #[cfg(unix)]
    fn scratch(tag: &str) -> crate::rundir::scratch_tree::ScratchTree {
        let parent = std::env::temp_dir();
        crate::rundir::scratch_tree::acquire(&parent, tag).expect("acquire scratch tree")
    }

    #[cfg(unix)]
    #[test]
    fn verify_sun_path_enforces_platform_byte_limit() {
        let max_bytes = max_sun_path_bytes();
        let ok_path = PathBuf::from("/".to_owned() + &"a".repeat(max_bytes - 1));
        verify_sun_path(&ok_path).expect("exact limit passes");

        let too_long = PathBuf::from("/".to_owned() + &"a".repeat(max_bytes));
        assert!(matches!(
            verify_sun_path(&too_long),
            Err(UpstrokeError::Refused { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn verify_serve_dir_creates_0700_and_refuses_symlink_or_group_other_without_chmod() {
        use std::os::unix::fs::PermissionsExt as _;

        let tree = scratch("capacity-serve-dir");
        let root = tree.path();

        // Own-user/own-group 0775 parent + fresh serve dir succeeds and makes 0700.
        let upg_parent = root.join("upg-parent");
        std::fs::create_dir(&upg_parent).expect("upg parent");
        std::fs::set_permissions(&upg_parent, std::fs::Permissions::from_mode(0o775))
            .expect("chmod 0775");
        let serve_dir = upg_parent.join("serve");
        verify_serve_dir(&serve_dir).expect("fresh serve dir under own 0775 parent passes");
        let mode = std::fs::metadata(&serve_dir).expect("stat").mode() & 0o7777;
        assert_eq!(mode, 0o700);

        // Existing dir with group/other bits is refused and NEVER chmodded.
        let loose_dir = upg_parent.join("loose");
        std::fs::create_dir(&loose_dir).expect("loose dir");
        std::fs::set_permissions(&loose_dir, std::fs::Permissions::from_mode(0o750))
            .expect("chmod 0750");
        let err = verify_serve_dir(&loose_dir).expect_err("0750 serve dir must be refused");
        assert!(matches!(err, UpstrokeError::Refused { .. }), "{err}");
        assert!(err.to_string().contains("0750"), "{err}");
        assert_eq!(
            std::fs::metadata(&loose_dir).expect("stat").mode() & 0o7777,
            0o750,
            "verify_serve_dir must never chmod an existing directory"
        );

        // Symlink at serve_dir is refused.
        let link_dir = upg_parent.join("link-serve");
        std::os::unix::fs::symlink(&serve_dir, &link_dir).expect("symlink");
        let link_err = verify_serve_dir(&link_dir).expect_err("symlink serve dir must be refused");
        assert!(
            matches!(link_err, UpstrokeError::Refused { .. }),
            "{link_err}"
        );

        // World-writable non-sticky parent (0777) is refused.
        let world_parent = root.join("world-parent");
        std::fs::create_dir(&world_parent).expect("world parent");
        std::fs::set_permissions(&world_parent, std::fs::Permissions::from_mode(0o777))
            .expect("chmod 0777");
        let under_world = world_parent.join("serve");
        let world_err =
            verify_serve_dir(&under_world).expect_err("0777 non-sticky parent must be refused");
        assert!(
            matches!(world_err, UpstrokeError::Refused { .. }),
            "{world_err}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn acquire_serve_lock_excludes_second_claim_and_releases_on_drop() {
        let tree = scratch("capacity-serve-lock");
        let serve_dir = tree.path().join("serve");
        verify_serve_dir(&serve_dir).expect("serve dir");

        let first = acquire_serve_lock(&serve_dir).expect("first lock succeeds");
        let second = acquire_serve_lock(&serve_dir);
        assert!(
            matches!(second, Err(UpstrokeError::Refused { .. })),
            "second in-process lock must be refused"
        );
        drop(first);

        let third = acquire_serve_lock(&serve_dir).expect("lock succeeds after drop");
        drop(third);
    }

    #[cfg(unix)]
    #[test]
    fn open_and_replay_log_appends_truncates_torn_tail_and_refuses_corrupt_complete_line() {
        use crate::capacity::protocol::{Candidate, Candidates, Request, Time};

        let tree = scratch("capacity-serve-log");
        let serve_dir = tree.path().join("serve");
        verify_serve_dir(&serve_dir).expect("serve dir");
        let log_path = serve_dir.join(LOG_FILE_NAME);

        let mut warnings = Vec::new();
        let (mut ledger, mut log) =
            open_and_replay_log(&serve_dir, &log_path, &mut warnings).expect("open fresh log");
        assert!(warnings.is_empty());

        let t0 = Time::from_unix(1_796_704_200).expect("valid time");
        let req = Request::new(
            Token::new("run-1:task-a").expect("work"),
            Token::new("implement").expect("class"),
            Candidates::new(vec![Candidate {
                agent: Token::new("claude-code").expect("agent"),
                model: Name::of("claude-opus-5-5"),
            }])
            .expect("candidates"),
            None,
            None,
        )
        .expect("request");
        let record = ledger.decide(req.render().as_bytes(), t0, &[]);
        ledger.apply(&record).expect("apply fresh grant");
        log.append_and_sync(&record).expect("append grant");
        drop(log);

        // Append a torn trailing line without LF.
        let mut raw = OpenOptions::new()
            .append(true)
            .open(&log_path)
            .expect("open for torn tail");
        raw.write_all(br#"{"log_version":1,"kind":"asked","torn"#)
            .expect("write torn tail");
        drop(raw);

        let mut replay_warnings = Vec::new();
        let (replayed, _log2) =
            open_and_replay_log(&serve_dir, &log_path, &mut replay_warnings).expect("replay ok");
        assert_eq!(replayed, ledger);
        assert_eq!(replay_warnings.len(), 1, "{replay_warnings:?}");
        assert!(
            replay_warnings[0].contains("truncated torn trailing line"),
            "{replay_warnings:?}"
        );

        // Append a corrupt complete line; reopen must fail closed.
        let mut raw = OpenOptions::new()
            .append(true)
            .open(&log_path)
            .expect("open for corrupt line");
        raw.write_all(b"{\"log_version\":99}\n")
            .expect("write corrupt complete line");
        drop(raw);

        let mut corrupt_warnings = Vec::new();
        let err = open_and_replay_log(&serve_dir, &log_path, &mut corrupt_warnings)
            .expect_err("corrupt complete line must fail closed");
        assert!(matches!(err, UpstrokeError::EventLog { .. }), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn serve_foundation_runs_startup_steps_cleanly() {
        let tree = scratch("capacity-serve-e2e");
        let pools_path = tree.path().join("pools.toml");
        std::fs::write(
            &pools_path,
            "[pools.main]\nkind = \"subscription-window\"\nagent = \"claude-code\"\n",
        )
        .expect("pools file");
        let serve_dir = tree.path().join("state").join("serve");
        let options = ServeOptions {
            pools_path: Some(pools_path),
            dir: Some(serve_dir.clone()),
        };
        let mut warnings = Vec::new();
        serve(&options, &mut warnings).expect("serve foundation succeeds");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(serve_dir.is_dir());
        assert!(serve_dir.join(LOCK_FILE_NAME).is_file());
        assert!(serve_dir.join(LOG_FILE_NAME).is_file());
    }
}
