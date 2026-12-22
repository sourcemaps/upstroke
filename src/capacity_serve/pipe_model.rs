//! Pure model of the Windows named-pipe transport for `upstroke capacity serve`:
//! the pipe's name, the checked text of the owner's security identifier, the
//! owner-only security descriptors the transport applies, the verdicts on the
//! descriptors it reads back, the classes of the Win32 errors it meets, and the
//! slices it waits in.
//!
//! Performs no input or output, reads no clock and no environment, and compiles
//! on every target, so every rule here is tested on every host.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use sha2::{Digest, Sha256};
use thiserror::Error;

/// The local named-pipe namespace. A name outside it is not a local pipe.
pub const PIPE_PREFIX: &str = r"\\.\pipe\";

/// The fixed start of every pipe leaf this transport derives.
pub const PIPE_NAME_STEM: &str = "upstroke-capacity-serve-";

/// The domain separator hashed ahead of the directory's path, so no other
/// SHA-256 use in the crate can produce the same bytes for a different purpose.
pub const PIPE_NAME_DOMAIN: &[u8] = b"upstroke-capacity-serve-v1\0";

/// How many lowercase hexadecimal characters of the digest a pipe leaf keeps:
/// 128 bits.
pub const PIPE_HASH_HEX_CHARS: usize = 32;

/// The longest pipe name Windows accepts, prefix included, in UTF-16 code units.
pub const MAX_PIPE_PATH_CHARS: usize = 256;

/// The most connections the server serves at once.
pub const MAX_ACTIVE_CONNECTIONS: u32 = 64;

/// The pipe's instance limit: one for each active connection, and one more,
/// which is always the instance that listens.
pub const MAX_PIPE_INSTANCES: u32 = MAX_ACTIVE_CONNECTIONS + 1;

/// The in-bound and out-bound buffer size requested for each pipe instance.
pub const PIPE_BUFFER_BYTES: u32 = 65_536;

/// The default time-out, in milliseconds, recorded on the pipe.
pub const PIPE_DEFAULT_TIMEOUT_MS: u32 = 5_000;

const BACKSLASH: u16 = 0x5C;
const COLON: u16 = 0x3A;
const VERBATIM_PREFIX: [u16; 4] = [BACKSLASH, BACKSLASH, 0x3F, BACKSLASH];

/// The revision and the separator every canonical SID text begins with.
const SID_PREFIX: &str = "S-1-";
/// The identifier authority and at least one sub-authority.
const MIN_SID_GROUPS: usize = 2;
/// The identifier authority and at most `SID_MAX_SUB_AUTHORITIES` (15) sub-authorities.
const MAX_SID_GROUPS: usize = 16;
/// The decimal digits of `u32::MAX`.
const MAX_SID_GROUP_DIGITS: usize = 10;

/// The full name of a local named pipe, in its checked form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipeEndpoint(String);

impl PipeEndpoint {
    /// The pipe that serves the directory whose path Windows reports as
    /// `canonical`, in UTF-16 as the final-path query returns it.
    ///
    /// One trailing backslash is stripped, so the same directory gives the same
    /// name with or without it, unless the path is a drive root such as
    /// `\\?\C:\`, whose backslash is what makes it the root. The leaf is
    /// [`PIPE_NAME_STEM`] followed by the first [`PIPE_HASH_HEX_CHARS`]
    /// lowercase hexadecimal characters of the SHA-256 of [`PIPE_NAME_DOMAIN`]
    /// and the path's little-endian UTF-16 bytes: 65 characters in all, however
    /// long the path is.
    pub fn for_canonical_dir(canonical: &[u16]) -> Self {
        let dir = match canonical.split_last() {
            Some((&BACKSLASH, rest)) if !is_drive_root(canonical) => rest,
            _ => canonical,
        };
        let mut digest = Sha256::new();
        digest.update(PIPE_NAME_DOMAIN);
        for unit in dir {
            digest.update(unit.to_le_bytes());
        }
        let hex: String = digest
            .finalize()
            .iter()
            .flat_map(|byte| [byte >> 4, byte & 0x0F])
            .filter_map(|nibble| char::from_digit(u32::from(nibble), 16))
            .take(PIPE_HASH_HEX_CHARS)
            .collect();
        Self(format!("{PIPE_PREFIX}{PIPE_NAME_STEM}{hex}"))
    }

    /// Accepts `text` only as [`PIPE_PREFIX`] followed by one non-empty leaf
    /// that holds no backslash, no slash, no `..`, no NUL and no other control
    /// character, at most [`MAX_PIPE_PATH_CHARS`] UTF-16 code units in all.
    ///
    /// A remote pipe such as `\\host\pipe\x` and a disk path are refused,
    /// because neither begins with the exact local prefix.
    pub fn parse_local(text: &str) -> Result<Self, PipeNameError> {
        let leaf = text
            .strip_prefix(PIPE_PREFIX)
            .ok_or(PipeNameError::NotLocal)?;
        if text.encode_utf16().count() > MAX_PIPE_PATH_CHARS {
            return Err(PipeNameError::TooLong);
        }
        if leaf.is_empty() {
            return Err(PipeNameError::EmptyLeaf);
        }
        if let Some(refusal) = leaf.chars().find_map(refusal_of) {
            return Err(refusal);
        }
        if leaf.contains("..") {
            return Err(PipeNameError::DotDot);
        }
        Ok(Self(text.to_owned()))
    }

    /// The full pipe name.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The full pipe name in UTF-16, with one trailing NUL.
    pub fn to_wide_nul(&self) -> Vec<u16> {
        self.0.encode_utf16().chain(std::iter::once(0)).collect()
    }
}

/// Why [`PipeEndpoint::parse_local`] refused a name.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PipeNameError {
    /// The name does not begin with the exact local prefix: a remote pipe, a
    /// disk path, or anything else.
    #[error("a local pipe name begins with `{}`", PIPE_PREFIX)]
    NotLocal,
    /// The prefix is the whole name.
    #[error("the pipe name has no leaf after `{}`", PIPE_PREFIX)]
    EmptyLeaf,
    /// The leaf holds a backslash, so it is more than one leaf.
    #[error("the pipe leaf contains a backslash")]
    Backslash,
    /// The leaf holds a slash, which path normalisation may read as a separator.
    #[error("the pipe leaf contains a slash")]
    Slash,
    /// The leaf holds `..`.
    #[error("the pipe leaf contains `..`")]
    DotDot,
    /// The leaf holds a NUL, which would end the name early in UTF-16.
    #[error("the pipe leaf contains a NUL")]
    Nul,
    /// The leaf holds a control character other than NUL.
    #[error("the pipe leaf contains a control character")]
    ControlCharacter,
    /// The name is longer than Windows accepts.
    #[error(
        "the pipe name is longer than {} UTF-16 code units",
        MAX_PIPE_PATH_CHARS
    )]
    TooLong,
}

/// The checked text of a Windows security identifier, in its canonical form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidString(String);

impl SidString {
    /// Accepts only `S-1-` followed by 2 to 16 groups separated by single
    /// dashes, each 1 to 10 ASCII digits that fit a `u32`, with no leading zero
    /// unless the group is `0`. Nothing else, so the text can be spliced into a
    /// security descriptor string without changing its structure.
    pub fn parse(text: &str) -> Option<Self> {
        let groups = text.strip_prefix(SID_PREFIX)?;
        let count = groups.split('-').count();
        let canonical = (MIN_SID_GROUPS..=MAX_SID_GROUPS).contains(&count)
            && groups.split('-').all(is_canonical_group);
        canonical.then(|| Self(text.to_owned()))
    }

    /// The identifier's text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The descriptor for each pipe instance: `sid` owns it, and its protected
/// access list grants generic all access to `sid` and to no one else.
///
/// The owner is explicit because an elevated administrator's token would
/// otherwise make the Administrators group the owner.
pub fn owner_only_pipe_sddl(sid: &SidString) -> String {
    format!("O:{sid}D:P(A;;GA;;;{sid})", sid = sid.as_str())
}

/// The descriptor for the serve directory: `sid` owns it, and its protected
/// access list grants full file access to `sid` alone, inherited by every file
/// and directory created inside it.
///
/// The owner is explicit for the reason [`owner_only_pipe_sddl`] gives.
pub fn owner_only_dir_sddl(sid: &SidString) -> String {
    format!("O:{sid}D:P(A;OICI;FA;;;{sid})", sid = sid.as_str())
}

/// The binary form of `S-1-5-18`, Local System: revision 1, one sub-authority,
/// the NT authority 5 as 6 big-endian bytes, then the sub-authority 18 as 4
/// little-endian bytes.
pub const LOCAL_SYSTEM_SID: [u8; 12] = [1, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0];

/// The binary form of `S-1-5-32-544`, the built-in Administrators group:
/// revision 1, two sub-authorities, the NT authority 5 as 6 big-endian bytes,
/// then the sub-authorities 32 and 544 as 4 little-endian bytes each.
pub const BUILTIN_ADMINISTRATORS_SID: [u8; 16] =
    [1, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, 0x20, 0x02, 0, 0];

/// The kind of one entry of an access list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AceKind {
    /// A plain access-allowed entry.
    Allow,
    /// A plain access-denied entry.
    Deny,
    /// Every other entry type: object, callback, audit, alarm, and any type
    /// this model does not know.
    Other,
}

/// One entry of an access list, as read back from a descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AceView {
    /// What the entry does.
    pub kind: AceKind,
    /// The binary identifier the entry names; empty for [`AceKind::Other`].
    pub sid: Vec<u8>,
}

/// The parts of a security descriptor the transport judges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecurityView {
    /// The owner's binary identifier, if the descriptor names one.
    pub owner: Option<Vec<u8>>,
    /// Whether the descriptor has an access list. Without one, every access is
    /// granted to everyone.
    pub dacl_present: bool,
    /// Whether the access list is protected from inherited entries.
    pub dacl_protected: bool,
    /// The access list's entries, in order.
    pub aces: Vec<AceView>,
}

/// Accepts a pipe's descriptor only when `user` owns it and its protected
/// access list holds at least one entry, every one of them an allow entry for
/// `user`.
///
/// A refusal is one short reason in plain words and holds no identifier.
pub fn verify_pipe_security(view: &SecurityView, user: &[u8]) -> Result<(), String> {
    match view.owner.as_deref() {
        None => return refuse("the pipe has no owner"),
        Some(owner) if owner != user => return refuse("the pipe is owned by someone else"),
        Some(_) => {}
    }
    if !view.dacl_present {
        return refuse("the pipe has no access list, so it admits everyone");
    }
    if !view.dacl_protected {
        return refuse("the pipe's access list is not protected from inherited entries");
    }
    if view.aces.is_empty() {
        return refuse("the pipe's access list has no entry");
    }
    view.aces.iter().try_for_each(|ace| match ace.kind {
        AceKind::Allow if ace.sid == user => Ok(()),
        AceKind::Allow => refuse("the pipe admits someone other than its owner"),
        AceKind::Deny => refuse("the pipe's access list holds a deny entry"),
        AceKind::Other => {
            refuse("the pipe's access list holds an entry that is neither allow nor deny")
        }
    })
}

/// Accepts a directory's descriptor only when `user` owns it, or
/// `elevated_owner` does when that is given, and it has an access list whose
/// every allow entry names `user`, [`LOCAL_SYSTEM_SID`] or
/// [`BUILTIN_ADMINISTRATORS_SID`].
///
/// A deny entry is tolerated, because it only takes access away. Any other
/// entry type is refused, because this check cannot tell what it grants. An
/// empty list is accepted: it grants nothing. A refusal is one short reason in
/// plain words and holds no identifier.
pub fn verify_dir_security(
    view: &SecurityView,
    user: &[u8],
    elevated_owner: Option<&[u8]>,
) -> Result<(), String> {
    match view.owner.as_deref() {
        None => return refuse("the directory has no owner"),
        Some(owner) if owner != user && elevated_owner != Some(owner) => {
            return refuse("the directory is owned by someone else");
        }
        Some(_) => {}
    }
    if !view.dacl_present {
        return refuse("the directory has no access list, so it admits everyone");
    }
    view.aces.iter().try_for_each(|ace| match ace.kind {
        AceKind::Deny => Ok(()),
        AceKind::Allow
            if ace.sid == user
                || ace.sid == LOCAL_SYSTEM_SID
                || ace.sid == BUILTIN_ADMINISTRATORS_SID =>
        {
            Ok(())
        }
        AceKind::Allow => refuse(
            "the directory admits someone other than the user, the system and the administrators",
        ),
        AceKind::Other => {
            refuse("the directory's access list holds an entry whose grant cannot be judged")
        }
    })
}

/// The system cannot find the file specified.
pub const ERROR_FILE_NOT_FOUND: u32 = 2;
/// The system cannot find the path specified.
pub const ERROR_PATH_NOT_FOUND: u32 = 3;
/// Access is denied.
pub const ERROR_ACCESS_DENIED: u32 = 5;
/// The pipe has been ended.
pub const ERROR_BROKEN_PIPE: u32 = 109;
/// The semaphore timeout period has expired.
pub const ERROR_SEM_TIMEOUT: u32 = 121;
/// All pipe instances are busy.
pub const ERROR_PIPE_BUSY: u32 = 231;
/// The pipe is being closed.
pub const ERROR_NO_DATA: u32 = 232;
/// No process is on the other end of the pipe.
pub const ERROR_PIPE_NOT_CONNECTED: u32 = 233;
/// There is a process on the other end of the pipe.
pub const ERROR_PIPE_CONNECTED: u32 = 535;
/// The I/O operation has been aborted.
pub const ERROR_OPERATION_ABORTED: u32 = 995;
/// Overlapped I/O operation is in progress.
pub const ERROR_IO_PENDING: u32 = 997;

/// What a Win32 error code means to the transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Win32Class {
    /// No pipe of that name exists: [`ERROR_FILE_NOT_FOUND`] or
    /// [`ERROR_PATH_NOT_FOUND`].
    Missing,
    /// [`ERROR_ACCESS_DENIED`].
    AccessDenied,
    /// Every instance of the pipe is in use: [`ERROR_PIPE_BUSY`].
    Busy,
    /// The other end has gone: [`ERROR_BROKEN_PIPE`], [`ERROR_NO_DATA`] or
    /// [`ERROR_PIPE_NOT_CONNECTED`].
    PeerClosed,
    /// Any other code, kept as it was reported.
    Other(u32),
}

/// The class of the Win32 error `code`.
pub fn classify_win32(code: u32) -> Win32Class {
    match code {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Win32Class::Missing,
        ERROR_ACCESS_DENIED => Win32Class::AccessDenied,
        ERROR_PIPE_BUSY => Win32Class::Busy,
        ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED => Win32Class::PeerClosed,
        other => Win32Class::Other(other),
    }
}

/// How long one wait may last, in milliseconds: the smaller of `remaining_ms`
/// and `cap_ms`.
///
/// It is 0 only when `remaining_ms` or `cap_ms` is 0, so a caller that stops
/// at 0 can never spin.
pub fn wait_slice_ms(remaining_ms: u128, cap_ms: u32) -> u32 {
    u32::try_from(remaining_ms).map_or(cap_ms, |remaining| remaining.min(cap_ms))
}

/// A refusal of a descriptor for `reason`.
fn refuse(reason: &str) -> Result<(), String> {
    Err(reason.to_owned())
}

/// Whether `path` is a drive root such as `\\?\C:\` or `C:\`.
fn is_drive_root(path: &[u16]) -> bool {
    let local = path.strip_prefix(&VERBATIM_PREFIX).unwrap_or(path);
    matches!(
        local,
        [letter, COLON, BACKSLASH]
            if u8::try_from(*letter).is_ok_and(|byte| byte.is_ascii_alphabetic())
    )
}

/// The reason one character of a pipe leaf refuses it, if it does.
fn refusal_of(character: char) -> Option<PipeNameError> {
    match character {
        '\0' => Some(PipeNameError::Nul),
        '\\' => Some(PipeNameError::Backslash),
        '/' => Some(PipeNameError::Slash),
        other if other.is_control() => Some(PipeNameError::ControlCharacter),
        _ => None,
    }
}

/// Whether `group` is the canonical decimal text of a `u32`.
fn is_canonical_group(group: &str) -> bool {
    let digits = !group.is_empty()
        && group.len() <= MAX_SID_GROUP_DIGITS
        && group.bytes().all(|byte| byte.is_ascii_digit());
    let no_leading_zero = group == "0" || !group.starts_with('0');
    digits && no_leading_zero && group.parse::<u32>().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SERVE_DIR: &str = r"\\?\C:\Users\dev\AppData\Local\upstroke\serve";

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn leaf_of(dir: &str) -> String {
        let endpoint = PipeEndpoint::for_canonical_dir(&wide(dir));
        endpoint
            .as_str()
            .strip_prefix(PIPE_PREFIX)
            .expect("every derived name begins with the local prefix")
            .to_owned()
    }

    #[test]
    fn an_endpoint_is_a_stable_65_character_name_of_the_directory() {
        let endpoint = PipeEndpoint::for_canonical_dir(&wide(SERVE_DIR));
        assert_eq!(
            endpoint.as_str(),
            r"\\.\pipe\upstroke-capacity-serve-d9feadeb2597a83490f80b5d4784a92c"
        );
        assert_eq!(
            leaf_of(SERVE_DIR),
            "upstroke-capacity-serve-d9feadeb2597a83490f80b5d4784a92c"
        );
        assert_eq!(endpoint.as_str().chars().count(), 65);
        assert_eq!(
            PipeEndpoint::for_canonical_dir(&wide(SERVE_DIR)),
            endpoint,
            "the same directory names the same pipe every time"
        );
        assert_eq!(
            PipeEndpoint::parse_local(endpoint.as_str()),
            Ok(endpoint.clone()),
            "a derived name is a local pipe name"
        );

        let other = PipeEndpoint::for_canonical_dir(&wide(r"\\?\D:\work\upstroke\serve"));
        assert_ne!(other, endpoint, "another directory names another pipe");
        assert_eq!(other.as_str().chars().count(), 65);

        let wide_name = endpoint.to_wide_nul();
        let (last, name) = wide_name
            .split_last()
            .expect("the wide name holds at least its NUL");
        assert_eq!(*last, 0, "the wide name ends in one NUL");
        assert_eq!(name, wide(endpoint.as_str()).as_slice());
        assert!(!name.contains(&0), "the name holds no other NUL");
    }

    #[test]
    fn one_trailing_separator_is_stripped_except_on_a_drive_root() {
        let bare = leaf_of(SERVE_DIR);
        assert_eq!(
            leaf_of(&format!("{SERVE_DIR}\\")),
            bare,
            "one trailing backslash names the same directory"
        );
        assert_ne!(
            leaf_of(&format!("{SERVE_DIR}\\\\")),
            bare,
            "only one trailing backslash is stripped"
        );

        let root = leaf_of(r"\\?\C:\");
        assert_eq!(
            root,
            "upstroke-capacity-serve-f79ce8587480ebdca544ceacc31a6375"
        );
        assert_ne!(leaf_of(r"\\?\C:"), root, "a drive root keeps its backslash");
    }

    #[test]
    fn parse_local_refuses_every_name_that_is_not_one_local_leaf() {
        let longest = format!(
            "{PIPE_PREFIX}{}",
            "a".repeat(MAX_PIPE_PATH_CHARS - PIPE_PREFIX.len())
        );
        let too_long = format!("{longest}a");
        // A character outside the Basic Multilingual Plane is two UTF-16 code
        // units, and the limit counts what Windows counts.
        let longest_wide = format!(
            "{PIPE_PREFIX}{}\u{1F600}",
            "a".repeat(MAX_PIPE_PATH_CHARS - PIPE_PREFIX.len() - 2)
        );
        let too_long_wide = format!(
            "{PIPE_PREFIX}{}\u{1F600}",
            "a".repeat(MAX_PIPE_PATH_CHARS - PIPE_PREFIX.len() - 1)
        );

        for accepted in [
            r"\\.\pipe\x",
            r"\\.\pipe\upstroke-capacity-serve-0123",
            r"\\.\pipe\a.b",
            longest.as_str(),
            longest_wide.as_str(),
        ] {
            assert_eq!(
                PipeEndpoint::parse_local(accepted).map(|endpoint| endpoint.as_str().to_owned()),
                Ok(accepted.to_owned()),
                "{accepted:?} is one local leaf"
            );
        }

        let refusals: [(PipeNameError, &[&str]); 8] = [
            (
                PipeNameError::NotLocal,
                &[
                    r"\\host\pipe\x",
                    r"C:\Users\dev\x",
                    r"\\?\pipe\x",
                    r"\\.\PIPE\x",
                    r"\\.\pipe",
                    "",
                ],
            ),
            (PipeNameError::EmptyLeaf, &[r"\\.\pipe\"]),
            (
                PipeNameError::Backslash,
                &[r"\\.\pipe\a\b", r"\\.\pipe\a\", r"\\.\pipe\\a"],
            ),
            (PipeNameError::Slash, &[r"\\.\pipe\a/b", r"\\.\pipe\/a"]),
            (
                PipeNameError::DotDot,
                &[r"\\.\pipe\..", r"\\.\pipe\a..b", r"\\.\pipe\a.."],
            ),
            (
                PipeNameError::Nul,
                &["\\\\.\\pipe\\a\0b", "\\\\.\\pipe\\\0"],
            ),
            (
                PipeNameError::ControlCharacter,
                &[
                    "\\\\.\\pipe\\a\tb",
                    "\\\\.\\pipe\\a\nb",
                    "\\\\.\\pipe\\a\u{7F}",
                    "\\\\.\\pipe\\a\u{85}",
                ],
            ),
            (
                PipeNameError::TooLong,
                &[too_long.as_str(), too_long_wide.as_str()],
            ),
        ];
        for (reason, names) in refusals {
            for name in names {
                assert_eq!(
                    PipeEndpoint::parse_local(name),
                    Err(reason.clone()),
                    "{name:?} is refused for {reason:?}"
                );
            }
        }
    }

    #[test]
    fn a_sid_is_accepted_only_in_its_canonical_text() {
        let sixteen_groups = format!("S-1-5{}", "-1".repeat(15));
        let seventeen_groups = format!("{sixteen_groups}-1");

        for accepted in [
            "S-1-5-18",
            "S-1-5-21-1-2-3-1001",
            "S-1-0-0",
            "S-1-5-4294967295",
            sixteen_groups.as_str(),
        ] {
            assert_eq!(
                SidString::parse(accepted).as_ref().map(SidString::as_str),
                Some(accepted),
                "{accepted:?} is a canonical SID"
            );
        }

        for refused in [
            "",
            "s-1-5-18",
            "S-1-5",
            "S-1-",
            "S-1-5--18",
            "S-1-5-18-",
            "S-2-5-18",
            "S-1-+5-18",
            "S-1-5-+18",
            "S-1-5--1",
            "S-1-5- 18",
            "S-1-5-18 ",
            " S-1-5-18",
            "S-1-05-18",
            "S-1-5-018",
            "S-1-5-4294967296",
            "S-1-5-04294967295",
            seventeen_groups.as_str(),
            "S-1-5-18)(A;;GA;;;WD",
        ] {
            assert_eq!(
                SidString::parse(refused),
                None,
                "{refused:?} is not a canonical SID"
            );
        }
    }

    #[test]
    fn the_descriptors_name_only_the_owner_and_are_protected() {
        let sid = SidString::parse("S-1-5-21-1-2-3-1001").expect("a canonical SID");
        assert_eq!(
            owner_only_pipe_sddl(&sid),
            "O:S-1-5-21-1-2-3-1001D:P(A;;GA;;;S-1-5-21-1-2-3-1001)"
        );
        assert_eq!(
            owner_only_dir_sddl(&sid),
            "O:S-1-5-21-1-2-3-1001D:P(A;OICI;FA;;;S-1-5-21-1-2-3-1001)"
        );
    }

    /// The binary form of the identifier with the one-byte identifier
    /// `authority` and `sub_authorities`, laid out as Windows lays it out.
    fn sid(authority: u8, sub_authorities: &[u32]) -> Vec<u8> {
        let count =
            u8::try_from(sub_authorities.len()).expect("a test SID has few sub-authorities");
        let mut bytes = vec![1, count, 0, 0, 0, 0, 0, authority];
        for sub_authority in sub_authorities {
            bytes.extend_from_slice(&sub_authority.to_le_bytes());
        }
        bytes
    }

    fn user_sid() -> Vec<u8> {
        sid(5, &[21, 1, 2, 3, 1001])
    }

    fn stranger_sid() -> Vec<u8> {
        sid(5, &[21, 1, 2, 3, 1002])
    }

    /// `S-1-1-0`, Everyone.
    fn everyone_sid() -> Vec<u8> {
        sid(1, &[0])
    }

    fn allow(sid: &[u8]) -> AceView {
        AceView {
            kind: AceKind::Allow,
            sid: sid.to_vec(),
        }
    }

    fn deny(sid: &[u8]) -> AceView {
        AceView {
            kind: AceKind::Deny,
            sid: sid.to_vec(),
        }
    }

    fn other_entry() -> AceView {
        AceView {
            kind: AceKind::Other,
            sid: Vec::new(),
        }
    }

    fn refusal(reason: &str) -> Result<(), String> {
        Err(reason.to_owned())
    }

    #[test]
    fn a_pipe_is_trusted_only_when_its_owner_is_the_only_one_admitted() {
        let user = user_sid();
        let stranger = stranger_sid();
        let trusted = SecurityView {
            owner: Some(user.clone()),
            dacl_present: true,
            dacl_protected: true,
            aces: vec![allow(&user)],
        };
        assert_eq!(verify_pipe_security(&trusted, &user), Ok(()));

        let refused = [
            (
                SecurityView {
                    owner: None,
                    ..trusted.clone()
                },
                "the pipe has no owner",
            ),
            (
                SecurityView {
                    owner: Some(stranger.clone()),
                    ..trusted.clone()
                },
                "the pipe is owned by someone else",
            ),
            (
                SecurityView {
                    dacl_present: false,
                    ..trusted.clone()
                },
                "the pipe has no access list, so it admits everyone",
            ),
            (
                SecurityView {
                    dacl_protected: false,
                    ..trusted.clone()
                },
                "the pipe's access list is not protected from inherited entries",
            ),
            (
                SecurityView {
                    aces: Vec::new(),
                    ..trusted.clone()
                },
                "the pipe's access list has no entry",
            ),
            (
                SecurityView {
                    aces: vec![allow(&user), allow(&stranger)],
                    ..trusted.clone()
                },
                "the pipe admits someone other than its owner",
            ),
            (
                SecurityView {
                    aces: vec![allow(&user), deny(&user)],
                    ..trusted.clone()
                },
                "the pipe's access list holds a deny entry",
            ),
            (
                SecurityView {
                    aces: vec![allow(&user), other_entry()],
                    ..trusted.clone()
                },
                "the pipe's access list holds an entry that is neither allow nor deny",
            ),
        ];
        for (view, reason) in refused {
            assert_eq!(
                verify_pipe_security(&view, &user),
                refusal(reason),
                "{view:?} is refused because {reason}"
            );
        }
    }

    #[test]
    fn a_directory_admits_the_user_system_and_administrators_only() {
        let user = user_sid();
        let stranger = stranger_sid();
        let everyone = everyone_sid();
        let admins = BUILTIN_ADMINISTRATORS_SID.as_slice();
        let owned = |aces: Vec<AceView>| SecurityView {
            owner: Some(user.clone()),
            dacl_present: true,
            dacl_protected: true,
            aces,
        };

        let accepted_lists = [
            Vec::new(),
            vec![allow(&user)],
            vec![allow(&LOCAL_SYSTEM_SID)],
            vec![allow(admins)],
            vec![allow(&user), allow(&LOCAL_SYSTEM_SID), allow(admins)],
            vec![allow(&user), deny(&everyone)],
        ];
        for aces in accepted_lists {
            for dacl_protected in [true, false] {
                let view = SecurityView {
                    dacl_protected,
                    ..owned(aces.clone())
                };
                assert_eq!(
                    verify_dir_security(&view, &user, None),
                    Ok(()),
                    "{view:?} admits only the user, the system and the administrators"
                );
            }
        }

        let elevated = SecurityView {
            owner: Some(admins.to_vec()),
            ..owned(vec![allow(&user)])
        };
        assert_eq!(
            verify_dir_security(&elevated, &user, Some(admins)),
            Ok(()),
            "the elevated owner is accepted when it is given"
        );
        assert_eq!(
            verify_dir_security(&elevated, &user, None),
            refusal("the directory is owned by someone else"),
            "the elevated owner is refused when it is not given"
        );
        assert_eq!(
            verify_dir_security(&elevated, &user, Some(stranger.as_slice())),
            refusal("the directory is owned by someone else"),
            "only the given elevated owner is accepted"
        );
        assert_eq!(
            verify_dir_security(&owned(vec![allow(&user)]), &user, Some(admins)),
            Ok(()),
            "the user is still accepted as the owner when an elevated owner is given"
        );

        let foreign_owner = SecurityView {
            owner: Some(stranger.clone()),
            ..owned(vec![allow(&user)])
        };
        let no_owner = SecurityView {
            owner: None,
            ..owned(vec![allow(&user)])
        };
        let absent_list = SecurityView {
            dacl_present: false,
            ..owned(Vec::new())
        };
        let refused = [
            (
                owned(vec![allow(&user), allow(&everyone)]),
                "the directory admits someone other than the user, the system and the administrators",
            ),
            (
                owned(vec![allow(&user), other_entry()]),
                "the directory's access list holds an entry whose grant cannot be judged",
            ),
            (foreign_owner, "the directory is owned by someone else"),
            (no_owner, "the directory has no owner"),
            (
                absent_list,
                "the directory has no access list, so it admits everyone",
            ),
        ];
        for (view, reason) in refused {
            for elevated_owner in [None, Some(admins)] {
                assert_eq!(
                    verify_dir_security(&view, &user, elevated_owner),
                    refusal(reason),
                    "{view:?} is refused because {reason}"
                );
            }
        }
    }

    #[test]
    fn the_well_known_identifiers_have_their_documented_bytes() {
        assert_eq!(
            LOCAL_SYSTEM_SID,
            [
                0x01, // revision 1
                0x01, // one sub-authority
                0x00, 0x00, 0x00, 0x00, 0x00, 0x05, // the NT authority, big-endian
                0x12, 0x00, 0x00, 0x00, // 18, little-endian
            ]
        );
        assert_eq!(
            BUILTIN_ADMINISTRATORS_SID,
            [
                0x01, // revision 1
                0x02, // two sub-authorities
                0x00, 0x00, 0x00, 0x00, 0x00, 0x05, // the NT authority, big-endian
                0x20, 0x00, 0x00, 0x00, // 32, little-endian
                0x20, 0x02, 0x00, 0x00, // 544, little-endian
            ]
        );
        assert_eq!(
            sid(5, &[18]),
            LOCAL_SYSTEM_SID,
            "the test encoder writes the same layout"
        );
        assert_eq!(sid(5, &[32, 544]), BUILTIN_ADMINISTRATORS_SID);
    }

    #[test]
    fn win32_codes_have_their_documented_class() {
        let documented = [
            (ERROR_FILE_NOT_FOUND, 2, Win32Class::Missing),
            (ERROR_PATH_NOT_FOUND, 3, Win32Class::Missing),
            (ERROR_ACCESS_DENIED, 5, Win32Class::AccessDenied),
            (ERROR_BROKEN_PIPE, 109, Win32Class::PeerClosed),
            (ERROR_SEM_TIMEOUT, 121, Win32Class::Other(121)),
            (ERROR_PIPE_BUSY, 231, Win32Class::Busy),
            (ERROR_NO_DATA, 232, Win32Class::PeerClosed),
            (ERROR_PIPE_NOT_CONNECTED, 233, Win32Class::PeerClosed),
            (ERROR_PIPE_CONNECTED, 535, Win32Class::Other(535)),
            (ERROR_OPERATION_ABORTED, 995, Win32Class::Other(995)),
            (ERROR_IO_PENDING, 997, Win32Class::Other(997)),
        ];
        for (constant, code, class) in documented {
            assert_eq!(constant, code, "the constant has its documented value");
            assert_eq!(classify_win32(code), class, "code {code} is {class:?}");
        }
        // ERROR_MORE_DATA, next to the codes of a closed peer and none of them.
        assert_eq!(classify_win32(234), Win32Class::Other(234));
    }

    #[test]
    fn a_wait_slice_is_capped_and_is_zero_only_at_the_deadline() {
        const CAP: u32 = 50;
        let cap = u128::from(CAP);
        // Past `u32::MAX`, where a truncating conversion would wrap to 0.
        let past_u32 = u128::from(u32::MAX) + 1;
        let expected = [
            (0, 0),
            (1, 1),
            (cap, CAP),
            (cap + 1, CAP),
            (past_u32, CAP),
            (u128::MAX, CAP),
        ];
        for (remaining, slice) in expected {
            assert_eq!(
                wait_slice_ms(remaining, CAP),
                slice,
                "{remaining} ms remaining under a {CAP} ms cap"
            );
        }

        for cap_ms in [0, 1, CAP, u32::MAX] {
            for remaining in [0, 1, cap, cap + 1, past_u32, u128::MAX] {
                let slice = wait_slice_ms(remaining, cap_ms);
                assert!(slice <= cap_ms, "the slice never exceeds its cap");
                assert!(
                    u128::from(slice) <= remaining,
                    "the slice never passes the deadline"
                );
                assert_eq!(
                    slice == 0,
                    remaining == 0 || cap_ms == 0,
                    "{remaining} ms remaining under a {cap_ms} ms cap is 0 only at the deadline \
                     or under a cap of 0"
                );
            }
        }
        assert_eq!(wait_slice_ms(u128::MAX, u32::MAX), u32::MAX);
        assert_eq!(wait_slice_ms(past_u32, u32::MAX), u32::MAX);
    }

    #[cfg(unix)]
    #[test]
    fn the_connection_limit_is_the_unix_server_limit() {
        assert_eq!(
            usize::try_from(MAX_ACTIVE_CONNECTIONS).ok(),
            Some(crate::capacity_serve::workers::MAX_CONCURRENT_CONNECTIONS),
            "the Windows server serves as many connections at once as the Unix server"
        );
    }
}
