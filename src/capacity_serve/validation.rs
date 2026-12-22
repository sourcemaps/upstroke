//! Pure configuration, path, permission, and metadata validation for
//! `upstroke capacity serve` (DESIGN.md §13, §18, §20, §27).

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

#[cfg(unix)]
use std::fs::Metadata;
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt as _;
#[cfg(unix)]
use std::os::unix::fs::{FileTypeExt as _, MetadataExt as _};
#[cfg(unix)]
use std::path::{Path, PathBuf};

use crate::capacity::Pool;
use crate::capacity::handler::Listed;
use crate::capacity::protocol::{self, Binding, Name, Profile, Token};
use crate::error::UpstrokeError;
use crate::util::terminal::one_line;

#[cfg(unix)]
use super::Unreached;

pub(super) fn pools_to_listed(pools: &[Pool]) -> Result<Vec<Listed>, UpstrokeError> {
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
pub(super) const fn max_sun_path_bytes() -> usize {
    if cfg!(target_os = "macos") { 103 } else { 107 }
}

#[cfg(unix)]
pub(super) fn verify_sun_path(socket_path: &Path) -> Result<(), UpstrokeError> {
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

#[cfg(unix)]
pub(super) fn verify_client_socket_path(socket: &Path) -> Result<&Path, Unreached> {
    let bytes = socket.as_os_str().as_bytes();
    if bytes.is_empty() {
        return Err(Unreached::InvalidSocketPath {
            reason: "socket path is empty".to_owned(),
        });
    }
    if bytes.contains(&0) {
        return Err(Unreached::InvalidSocketPath {
            reason: "socket path contains an interior NUL byte".to_owned(),
        });
    }
    if bytes.ends_with(b"/") {
        return Err(Unreached::InvalidSocketPath {
            reason: format!(
                "socket path `{}` ends with a trailing `/`",
                one_line(socket.display().to_string()),
            ),
        });
    }
    let Some(parent) = socket.parent().filter(|path| !path.as_os_str().is_empty()) else {
        return Err(Unreached::InvalidSocketPath {
            reason: format!(
                "socket path `{}` has no parent directory",
                one_line(socket.display().to_string()),
            ),
        });
    };
    if socket.file_name().is_none_or(|name| name.is_empty()) {
        return Err(Unreached::InvalidSocketPath {
            reason: format!(
                "socket path `{}` has no file name",
                one_line(socket.display().to_string()),
            ),
        });
    }
    let max_bytes = max_sun_path_bytes();
    if bytes.len() > max_bytes {
        return Err(Unreached::InvalidSocketPath {
            reason: format!(
                "socket path `{}` is {} bytes, exceeding the {max_bytes}-byte Unix domain socket \
                 path limit",
                one_line(socket.display().to_string()),
                bytes.len(),
            ),
        });
    }
    Ok(parent)
}

#[cfg(unix)]
pub(super) fn verify_client_parent_metadata(
    parent: &Path,
    parent_meta: &Metadata,
    euid: u32,
) -> Result<(), Unreached> {
    if !parent_meta.file_type().is_dir() {
        return Err(Unreached::InsecureSocket {
            reason: format!(
                "parent `{}` is not a directory",
                one_line(parent.display().to_string()),
            ),
        });
    }
    if parent_meta.uid() != euid {
        return Err(Unreached::InsecureSocket {
            reason: format!(
                "parent directory `{}` is owned by uid {}, not effective uid {euid}",
                one_line(parent.display().to_string()),
                parent_meta.uid(),
            ),
        });
    }
    let parent_mode = parent_meta.mode() & 0o7777;
    if parent_mode & 0o077 != 0 {
        return Err(Unreached::InsecureSocket {
            reason: format!(
                "parent directory `{}` has mode {parent_mode:04o}, granting group or other access",
                one_line(parent.display().to_string()),
            ),
        });
    }
    if parent_mode & 0o7000 != 0 {
        return Err(Unreached::InsecureSocket {
            reason: format!(
                "parent directory `{}` has special mode bits set ({parent_mode:04o})",
                one_line(parent.display().to_string()),
            ),
        });
    }
    Ok(())
}

#[cfg(unix)]
pub(super) fn verify_client_socket_metadata(
    socket: &Path,
    sock_meta: &Metadata,
    euid: u32,
) -> Result<(), Unreached> {
    if sock_meta.file_type().is_symlink() {
        return Err(Unreached::InsecureSocket {
            reason: format!(
                "socket path `{}` is a symlink",
                one_line(socket.display().to_string()),
            ),
        });
    }
    if !sock_meta.file_type().is_socket() {
        return Err(Unreached::InsecureSocket {
            reason: format!(
                "socket path `{}` is not a Unix domain socket",
                one_line(socket.display().to_string()),
            ),
        });
    }
    if sock_meta.uid() != euid {
        return Err(Unreached::InsecureSocket {
            reason: format!(
                "socket `{}` is owned by uid {}, not effective uid {euid}",
                one_line(socket.display().to_string()),
                sock_meta.uid(),
            ),
        });
    }
    let sock_mode = sock_meta.mode() & 0o7777;
    if sock_mode & 0o077 != 0 {
        return Err(Unreached::InsecureSocket {
            reason: format!(
                "socket `{}` has mode {sock_mode:04o}, granting group or other access",
                one_line(socket.display().to_string()),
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
pub(super) fn parent_mode_is_safe(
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
pub(super) fn normalize_serve_dir(serve_dir: &Path) -> Result<PathBuf, UpstrokeError> {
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
pub(super) fn resolve_serve_dir_parent(serve_dir: &Path) -> Result<&Path, UpstrokeError> {
    match serve_dir.parent() {
        Some(path) if path.as_os_str().is_empty() => Ok(Path::new(".")),
        Some(path) => Ok(path),
        None => Err(UpstrokeError::Refused {
            message: format!(
                "capacity serve directory `{}` has no parent directory. Nothing was started",
                one_line(serve_dir.display().to_string()),
            ),
        }),
    }
}

#[cfg(unix)]
pub(super) fn verify_parent_metadata(
    parent: &Path,
    serve_dir: &Path,
    parent_meta: &Metadata,
    euid: u32,
    egid: u32,
) -> Result<(), UpstrokeError> {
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
    Ok(())
}

#[cfg(unix)]
pub(super) fn verify_serve_dir_type_and_owner(
    serve_dir: &Path,
    dir_meta: &Metadata,
    euid: u32,
) -> Result<(), UpstrokeError> {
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
    Ok(())
}

#[cfg(unix)]
pub(super) fn verify_serve_dir_mode(
    serve_dir: &Path,
    dir_meta: &Metadata,
) -> Result<(), UpstrokeError> {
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
pub(super) fn verify_kernel_parent_metadata(
    serve_dir: &Path,
    parent: &Path,
    parent_meta: &Metadata,
    real_parent_meta: &Metadata,
    euid: u32,
    egid: u32,
) -> Result<(), UpstrokeError> {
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
    Ok(())
}

#[cfg(unix)]
pub(super) fn verify_private_regular_file(
    path: &Path,
    meta: &Metadata,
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
pub(super) fn verify_existing_socket_path(
    socket_path: &Path,
    meta: &Metadata,
) -> Result<(), UpstrokeError> {
    if !meta.file_type().is_socket() {
        return Err(UpstrokeError::Refused {
            message: format!(
                "capacity serve socket path `{}` already exists and is not a Unix domain \
                 socket; refusing to unlink or overwrite it. Nothing was started",
                one_line(socket_path.display().to_string()),
            ),
        });
    }
    Ok(())
}

#[cfg(unix)]
pub(super) fn verify_bound_socket_metadata(
    socket_path: &Path,
    bound_meta: &Metadata,
) -> Result<(), UpstrokeError> {
    if !bound_meta.file_type().is_socket() {
        return Err(UpstrokeError::Refused {
            message: format!(
                "bound capacity serve socket path `{}` is not a Unix domain socket. Nothing was \
                 started",
                one_line(socket_path.display().to_string()),
            ),
        });
    }
    Ok(())
}

#[cfg(unix)]
pub(super) fn verify_lock_lstat_file_type(
    lock_path: &Path,
    lstat_meta: &Metadata,
) -> Result<(), UpstrokeError> {
    if !lstat_meta.file_type().is_file() {
        return Err(UpstrokeError::Refused {
            message: format!(
                "capacity serve lock `{}` is not a regular file. Nothing was started",
                one_line(lock_path.display().to_string()),
            ),
        });
    }
    Ok(())
}

#[cfg(unix)]
pub(super) fn verify_log_inode_unchanged(
    log_path: &Path,
    initial_meta: &Metadata,
    append_meta: &Metadata,
) -> Result<(), UpstrokeError> {
    if append_meta.dev() != initial_meta.dev() || append_meta.ino() != initial_meta.ino() {
        return Err(UpstrokeError::Refused {
            message: format!(
                "capacity serve log `{}` was replaced between replay and append open. Nothing was \
                 started",
                one_line(log_path.display().to_string()),
            ),
        });
    }
    Ok(())
}
