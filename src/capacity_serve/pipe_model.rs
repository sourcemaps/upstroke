//! Pure model of the Windows named-pipe transport for `upstroke capacity serve`:
//! the pipe's name, the rule that finds a path with a part Windows rewrites, the
//! rule that finds a path with a colon after its prefix, the path without the
//! separators at its end, the checked text of the owner's security identifier,
//! the owner-only security descriptors the transport applies, the verdicts on
//! the descriptors it reads back, the rule that the serve directory is made only
//! after a volume has said that it keeps access lists, the classes of the Win32
//! errors it meets, the slices it waits in, how it drives one overlapped
//! operation and one accept to a safe end, how it opens a busy pipe before a
//! deadline, and the bounded lines it splits its bytes into.
//!
//! Performs no input or output, reads no clock and no environment, and compiles
//! on every target, so every rule here is tested on every host. The transport
//! calls the same control flows with closures around its Win32 calls, so their
//! tests here cover the code that runs in production.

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

/// The pipe's instance limit: one for each active connection, and one more, the
/// anchor, so that the pipe's name never lacks an instance. The anchor listens
/// until a client connects to it. From then until the next instance is made no
/// instance listens, and none can be made while [`MAX_ACTIVE_CONNECTIONS`]
/// connections are open.
pub const MAX_PIPE_INSTANCES: u32 = MAX_ACTIVE_CONNECTIONS + 1;

/// The in-bound and out-bound buffer size requested for each pipe instance.
pub const PIPE_BUFFER_BYTES: u32 = 65_536;

/// The default time-out, in milliseconds, recorded on the pipe.
pub const PIPE_DEFAULT_TIMEOUT_MS: u32 = 5_000;

const BACKSLASH: u16 = 0x5C;
const SLASH: u16 = 0x2F;
const COLON: u16 = 0x3A;
const DOT: u16 = 0x2E;
const SPACE: u16 = 0x20;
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

/// Whether any part of `path`, in UTF-16, ends in a dot or a space. The parts
/// are what stands between backslashes and forward slashes, and an empty part
/// does not count.
///
/// Windows resolves the parts `.` and `..`, and drops the dots and the spaces at
/// the end of any other part, down to the whole of a part made of nothing else.
/// A path with such a part therefore names another directory than its parts say,
/// and the parent of the path may then not be the parent of the directory: it
/// can be the directory itself, or lie inside it. One rule covers `.`, `..`,
/// `...`, a part of spaces, and an ordinary name with a dot or a space at its
/// end.
pub fn has_part_ending_in_dot_or_space(path: &[u16]) -> bool {
    path.split(|unit| matches!(*unit, BACKSLASH | SLASH))
        .any(|part| matches!(part.last(), Some(&(DOT | SPACE))))
}

/// `path`, in UTF-16, without the separators at its end, however many there are
/// and however backslashes and forward slashes are mixed. In the verbatim form,
/// which begins with `\\?\`, only a backslash separates and a forward slash is
/// an ordinary character, so there only backslashes are left out.
///
/// With a separator at its end, the last part of a path is no longer a link
/// itself: Windows may open what the link leads to.
///
/// The caller asks only for a path that has a last name. The separator of a root
/// belongs to the root: `C:` alone names another folder than `C:\`, and a volume
/// without its separator names the device and not its root folder.
pub fn without_trailing_separators(path: &[u16]) -> &[u16] {
    let verbatim = path.starts_with(&VERBATIM_PREFIX);
    let mut kept = path;
    while let [rest @ .., last] = kept {
        let separates = *last == BACKSLASH || (*last == SLASH && !verbatim);
        if !separates {
            break;
        }
        kept = rest;
    }
    kept
}

/// Whether a colon stands anywhere after the first `prefix` units of `path`, in
/// UTF-16. A prefix longer than the path leaves nothing to search.
///
/// A part of a path that holds a colon names a stream of a file or a directory,
/// and `::$INDEX_ALLOCATION` behind a directory's name is the directory once
/// more. Behind the name of a link, Windows may open with it what the link leads
/// to.
///
/// A path may have one colon only, the one of its drive letter. So the caller
/// leaves out the prefix of a drive, such as `C:` or `\\?\C:`, and no other
/// prefix: for every other path `prefix` is 0, and a colon in the name of a
/// network share, a device or a volume is found too.
pub fn has_colon_after_prefix(path: &[u16], prefix: usize) -> bool {
    path.iter().skip(prefix).any(|unit| *unit == COLON)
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

/// The policy of the integrity label that both descriptors below hold: no write
/// up, no read up and no execute up. Each of the three keeps rights away from a
/// program that runs below the label's level: `NW` those that count as writing,
/// `NR` those that count as reading, and `NX` those that count as executing.
///
/// No execute up is among them because the rights it covers are enough to open
/// the pipe, and each such open takes one of the pipe's instances. For a file
/// object `FILE_READ_ATTRIBUTES` and `SYNCHRONIZE` count as executing too, so
/// `NR` alone does not keep them away.
///
/// An open that asks for no right at all is covered by none of the three, and
/// what Windows does with one is not tested here.
const OWN_LABEL_POLICY: &str = "NWNRNX";

/// The descriptor for each pipe instance: `sid` owns it, its protected access
/// list grants generic all access to `sid` and to no one else, and its
/// integrity label is medium with no write up, no read up and no execute up.
///
/// The owner is explicit because an elevated administrator's token would
/// otherwise make the Administrators group the owner.
///
/// The label holds off only programs that run below medium integrity.
pub fn owner_only_pipe_sddl(sid: &SidString) -> String {
    format!(
        "O:{sid}D:P(A;;GA;;;{sid})S:(ML;;{OWN_LABEL_POLICY};;;ME)",
        sid = sid.as_str()
    )
}

/// The descriptor for the serve directory: `sid` owns it, its protected access
/// list grants full file access to `sid` alone, and its integrity label is
/// medium with no write up, no read up and no execute up. Every file and
/// directory created inside it inherits the access list's entry and the label.
///
/// The owner is explicit for the reason [`owner_only_pipe_sddl`] gives.
///
/// The directory has a label of its own because a new directory otherwise takes
/// the label its parent passes on, and the protected flag of the access list
/// does not stop that. The label holds off only programs that run below medium
/// integrity.
pub fn owner_only_dir_sddl(sid: &SidString) -> String {
    format!(
        "O:{sid}D:P(A;OICI;FA;;;{sid})S:(ML;OICI;{OWN_LABEL_POLICY};;;ME)",
        sid = sid.as_str()
    )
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

/// The level of medium integrity: the one sub-authority of `S-1-16-8192`.
///
/// It is written out here because the `windows-sys` constant is in a feature
/// that this crate does not turn on, as that of [`FILE_PERSISTENT_ACLS`] is.
pub const MEDIUM_INTEGRITY_RID: u32 = 0x2000;

/// The bit of an integrity label's mask that says no write up: the label keeps a
/// program that runs below its level from writing to the object.
///
/// It is written out here because the `windows-sys` constant is in a feature
/// that this crate does not turn on, as that of [`MEDIUM_INTEGRITY_RID`] is.
const LABEL_NO_WRITE_UP: u32 = 0x1;

/// The kind of one entry of an access list, or of one integrity label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AceKind {
    /// A plain access-allowed entry.
    Allow,
    /// A plain access-denied entry.
    Deny,
    /// A mandatory integrity label.
    Label {
        /// The bits of the label's mask, as Windows wrote them: 0x1 is no write
        /// up, 0x2 is no read up and 0x4 is no execute up.
        policy: u32,
    },
    /// Every other entry type: object, callback, audit, alarm, and any type
    /// this model does not know.
    Other,
}

/// One entry of an access list, or one integrity label, as read back from a
/// descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AceView {
    /// What the entry does.
    pub kind: AceKind,
    /// The binary identifier the entry names, which for [`AceKind::Label`] is
    /// the integrity level; empty for [`AceKind::Other`].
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
    /// The object's integrity labels, in order; empty when it has none, which
    /// Windows treats as medium with no write up.
    pub labels: Vec<AceView>,
}

/// Accepts a pipe's descriptor only when `user` owns it, its protected access
/// list holds at least one entry, every one of them an allow entry for `user`,
/// and every integrity label it has is at medium or above and says no write up.
///
/// A pipe with no label is accepted, because Windows treats it as medium with no
/// write up. A label whose level cannot be read is refused. So is a label
/// without no write up, because without that bit the label itself does not keep
/// a program of a lower level from writing. The other bits of the policy change
/// no verdict; and a label that is only for inheriting is judged like any other,
/// which can only refuse more.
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
        AceKind::Label { .. } | AceKind::Other => {
            refuse("the pipe's access list holds an entry that is neither allow nor deny")
        }
    })?;
    verify_integrity_labels(&view.labels, "the pipe")
}

/// Accepts a directory's descriptor only when `user` owns it, or
/// `elevated_owner` does when that is given, it has an access list whose every
/// allow entry names `user`, [`LOCAL_SYSTEM_SID`] or
/// [`BUILTIN_ADMINISTRATORS_SID`], and every integrity label it has is at medium
/// or above and says no write up.
///
/// A deny entry is tolerated, because it only takes access away. Any other
/// entry type is refused, because this check cannot tell what it grants. An
/// empty list is accepted: it grants nothing.
///
/// A directory with no integrity label is accepted, because Windows treats it
/// as medium with no write up. A label whose level cannot be read is refused. So
/// is a label without no write up, because without that bit the label itself
/// does not keep a program of a lower level from writing. The other bits of the
/// policy change no verdict; and a label that is only for inheriting is judged
/// like any other, which can only refuse more.
///
/// Nothing more is required of a label. A directory that was there already is
/// accepted without a label, with one that lacks no read up or no execute up,
/// and with one that the files made inside do not inherit. A program of the same
/// user below medium integrity can then read what is in it, as Windows allows
/// for the user's other files.
///
/// A refusal is one short reason in plain words and holds no identifier.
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
        AceKind::Label { .. } | AceKind::Other => {
            refuse("the directory's access list holds an entry whose grant cannot be judged")
        }
    })?;
    verify_integrity_labels(&view.labels, "the directory")
}

/// Accepts the integrity labels of `object`, "the pipe" or "the directory",
/// only when each of them is at medium or above and says no write up. An object
/// with no label is accepted.
///
/// The labels are judged in their order, and the first one refused gives the
/// reason. A label is refused when its level cannot be read, then when the level
/// is below medium, and then when its policy lacks [`LABEL_NO_WRITE_UP`]:
/// without that bit the label itself does not keep a program of a lower level
/// from writing. The other bits of the policy change no verdict.
///
/// A label's level is read only from an entry of the kind [`AceKind::Label`]
/// whose identifier is `S-1-16-` and one sub-authority: revision 1, one
/// sub-authority, the authority 16 as 6 big-endian bytes, then the level as 4
/// little-endian bytes. Anything else cannot be judged and is refused.
fn verify_integrity_labels(labels: &[AceView], object: &str) -> Result<(), String> {
    labels
        .iter()
        .try_for_each(|label| match (label.kind, label.sid.as_slice()) {
            (AceKind::Label { policy }, &[1, 1, 0, 0, 0, 0, 0, 16, b0, b1, b2, b3]) => {
                if u32::from_le_bytes([b0, b1, b2, b3]) < MEDIUM_INTEGRITY_RID {
                    refuse(&format!("{object}'s integrity label is below medium"))
                } else if policy & LABEL_NO_WRITE_UP == 0 {
                    refuse(&format!(
                        "{object}'s integrity label does not keep programs below it from writing"
                    ))
                } else {
                    Ok(())
                }
            }
            _ => refuse(&format!("{object}'s integrity label cannot be judged")),
        })
}

/// The flag a volume reports when it keeps and enforces access lists.
///
/// It is written out here because the `windows-sys` constant of the same name
/// is in a feature that this crate does not turn on.
pub const FILE_PERSISTENT_ACLS: u32 = 0x8;

/// Why [`make_where_acls_persist`] made no directory.
#[derive(Debug, PartialEq, Eq)]
pub enum MakeEnd<E> {
    /// The volume answered, and it does not keep access lists.
    NoAccessLists,
    /// The volume could not be asked, or making the directory failed.
    Failed(E),
}

/// Makes a directory that needs its access list from the moment it exists, and
/// only after a volume has said that it keeps access lists. Nothing here checks
/// that the directory is made on that volume.
///
/// A volume that keeps none drops the descriptor a directory is made with, and
/// reports no error, so the directory would admit everyone. `volume_flags`
/// therefore asks the volume for its flags first, and `make_directory` is called
/// only when [`FILE_PERSISTENT_ACLS`] is among them. No other flag is looked at.
/// Without that flag the answer is [`MakeEnd::NoAccessLists`]. When the question
/// fails, its error is returned as [`MakeEnd::Failed`]. In neither case is
/// `make_directory` called. An error of `make_directory` itself is returned as
/// [`MakeEnd::Failed`] too.
pub fn make_where_acls_persist<E>(
    volume_flags: impl FnOnce() -> Result<u32, E>,
    make_directory: impl FnOnce() -> Result<(), E>,
) -> Result<(), MakeEnd<E>> {
    let flags = volume_flags().map_err(MakeEnd::Failed)?;
    if flags & FILE_PERSISTENT_ACLS == 0 {
        return Err(MakeEnd::NoAccessLists);
    }
    make_directory().map_err(MakeEnd::Failed)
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
    /// A file or a path is missing: [`ERROR_FILE_NOT_FOUND`] or
    /// [`ERROR_PATH_NOT_FOUND`]. Only from a call that looks up a name, a
    /// pipe's or a directory's, does it say that nothing has that name.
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

/// The longest one wait for an overlapped operation lasts, in milliseconds,
/// whatever the deadline, so the time left is asked for again at least this
/// often.
pub const WAIT_CAP_MS: u32 = 5_000;

/// What starting an overlapped operation reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Issued {
    /// It finished at once, and its result is ready to collect.
    Done,
    /// It is pending: Windows holds its buffer and its `OVERLAPPED` record
    /// until it ends.
    Pending,
    /// It did not start, for this Win32 error code, so nothing is pending.
    Failed(u32),
}

/// What one wait for a pending operation reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waited {
    /// The operation has finished.
    Done,
    /// The server was asked to stop.
    Stopped,
    /// The slice passed and the operation is still pending.
    Elapsed,
    /// The wait itself failed, for this Win32 error code.
    Failed(u32),
}

/// Why an overlapped operation moved no bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IoEnd {
    /// The deadline passed while it was pending, and it was cancelled.
    TimedOut,
    /// The server was asked to stop while it was pending, and it was
    /// cancelled.
    Stopped,
    /// Waiting for it failed, for this Win32 error code, and it was cancelled.
    WaitFailed(u32),
    /// The event that the operation would signal could not be made, for this
    /// Win32 error code, so the operation was not started.
    EventFailed(u32),
    /// The operation itself failed, for this Win32 error code.
    Win32(u32),
}

/// Drives one overlapped operation to its end and returns the bytes it moved.
///
/// `issue` starts the operation. If it does not start, nothing is pending, and
/// its code is returned at once without a cancel or a collect. While it is
/// pending, `remaining_ms` gives the time left before the deadline, or `None`
/// when there is none, and `wait` waits at most the slice it is given:
/// [`WAIT_CAP_MS`], or less when the deadline is nearer. The wait ends when the
/// operation finishes, the deadline passes, the server is asked to stop or the
/// wait itself fails; in every case but the first, `cancel` asks Windows to
/// abandon the operation.
///
/// Windows owns the buffer and the `OVERLAPPED` record until the operation has
/// ended, so nothing may return while it is pending: once the operation is
/// pending, every path calls `collect` exactly once before it returns.
/// `collect` blocks until Windows has let go, and reports the bytes the
/// operation moved or its Win32 error code. Bytes are returned even after a
/// cancel, because the operation had already finished and work that is done
/// is never thrown away. [`ERROR_OPERATION_ABORTED`] after a cancel returns
/// the reason the wait ended, and any other code is [`IoEnd::Win32`].
pub fn drive(
    issue: impl FnOnce() -> Issued,
    mut remaining_ms: impl FnMut() -> Option<u128>,
    mut wait: impl FnMut(u32) -> Waited,
    cancel: impl FnOnce(),
    collect: impl FnOnce() -> Result<u32, u32>,
) -> Result<u32, IoEnd> {
    // Why the wait ended, when it was not because the operation finished.
    let ended = match issue() {
        Issued::Failed(code) => return Err(IoEnd::Win32(code)),
        Issued::Done => None,
        Issued::Pending => loop {
            let slice = match remaining_ms() {
                None => WAIT_CAP_MS,
                Some(0) => break Some(IoEnd::TimedOut),
                Some(left) => wait_slice_ms(left, WAIT_CAP_MS),
            };
            match wait(slice) {
                Waited::Done => break None,
                Waited::Elapsed => {}
                Waited::Stopped => break Some(IoEnd::Stopped),
                Waited::Failed(code) => break Some(IoEnd::WaitFailed(code)),
            }
        },
    };
    // From here every path runs the one `collect` below.
    if ended.is_some() {
        cancel();
    }
    match (collect(), ended) {
        (Ok(bytes), _) => Ok(bytes),
        (Err(ERROR_OPERATION_ABORTED), Some(reason)) => Err(reason),
        (Err(code), _) => Err(IoEnd::Win32(code)),
    }
}

/// The longest one wait for a busy pipe lasts, in milliseconds, so the open is
/// tried again at least this often.
pub const BUSY_WAIT_CAP_MS: u32 = 200;

/// Why an open gave no connection.
#[derive(Debug, PartialEq, Eq)]
pub enum OpenEnd<E> {
    /// Every instance of the pipe is taken.
    Busy,
    /// The open, or a wait for a free instance, failed.
    Failed(E),
}

/// Opens a pipe as a client, and while every instance is taken waits for one to
/// come free and opens again, until no time is left.
///
/// The first `open` is always made, whatever time is left. A success and an
/// [`OpenEnd::Failed`] are returned at once. After an [`OpenEnd::Busy`],
/// `remaining_ms` gives the time left before the deadline, and `wait` waits at
/// most the slice it is given: [`BUSY_WAIT_CAP_MS`], or less when the deadline
/// is nearer. The slice is never 0: with no time left the answer is
/// [`OpenEnd::Busy`] and there is no wait. A wait that fails is returned at once
/// as [`OpenEnd::Failed`]. `wait` answers `Ok` whenever the pipe is to be opened
/// again, whether an instance came free or the slice passed.
///
/// After the wait the time left is read once more, because the wait can use up
/// all of it, and an instance that is free by then would still connect, after
/// the deadline. With no time left the answer is [`OpenEnd::Busy`], and the pipe
/// is not opened again.
pub fn open_before_deadline<H, E>(
    mut open: impl FnMut() -> Result<H, OpenEnd<E>>,
    mut remaining_ms: impl FnMut() -> u128,
    mut wait: impl FnMut(u32) -> Result<(), E>,
) -> Result<H, OpenEnd<E>> {
    loop {
        match open() {
            Err(OpenEnd::Busy) => {}
            ended => return ended,
        }
        let slice = wait_slice_ms(remaining_ms(), BUSY_WAIT_CAP_MS);
        if slice == 0 {
            return Err(OpenEnd::Busy);
        }
        wait(slice).map_err(OpenEnd::Failed)?;
        if remaining_ms() == 0 {
            return Err(OpenEnd::Busy);
        }
    }
}

/// The state of a listener's anchor: the one instance of the pipe it always
/// keeps, so that the pipe's name never disappears.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    /// The anchor waits for a client.
    Listening,
    /// A client is connected to the anchor, and no instance has been created
    /// to take the anchor's place yet.
    Connected,
}

/// Why [`accept_next`] handed over no instance.
#[derive(Debug, PartialEq, Eq)]
pub enum AcceptEnd<E> {
    /// Waiting for a client on the anchor ended without one.
    Connect(IoEnd),
    /// A client is connected to the anchor, but the instance to take the
    /// anchor's place could not be created.
    Create(E),
}

/// Accepts the next client and returns the instance that takes the anchor's
/// place.
///
/// When the anchor is listening, `connect` waits for a client on it. Success,
/// [`ERROR_PIPE_CONNECTED`] and [`ERROR_NO_DATA`] all mean a client connected
/// and make the anchor connected. The last is a client that connected and has
/// already left; its instance is handed over like any other, and its reader
/// sees the end of the stream. Any other end is returned, and the anchor keeps
/// listening.
///
/// With a client on the anchor, `create_next` creates the instance to take its
/// place. When that succeeds, the anchor is listening again, as the new
/// instance: the caller puts it in the anchor's place and hands the old one,
/// with its client, to a worker. When it fails, the anchor stays connected, so
/// the client keeps its place, the name keeps its instance, and the next call
/// goes straight to `create_next`.
pub fn accept_next<H, E>(
    anchor: &mut Anchor,
    connect: impl FnOnce() -> Result<(), IoEnd>,
    create_next: impl FnOnce() -> Result<H, E>,
) -> Result<H, AcceptEnd<E>> {
    if *anchor == Anchor::Listening {
        match connect() {
            Ok(()) | Err(IoEnd::Win32(ERROR_PIPE_CONNECTED | ERROR_NO_DATA)) => {
                *anchor = Anchor::Connected;
            }
            Err(end) => return Err(AcceptEnd::Connect(end)),
        }
    }
    match create_next() {
        Ok(next) => {
            *anchor = Anchor::Listening;
            Ok(next)
        }
        Err(error) => Err(AcceptEnd::Create(error)),
    }
}

/// The most bytes one frame may hold: a line of at most
/// [`MAX_LINE_BYTES`](crate::capacity::protocol::MAX_LINE_BYTES) bytes and the
/// line feed that ends it.
pub const MAX_FRAME_BYTES: usize = crate::capacity::protocol::MAX_LINE_BYTES + 1;

/// What [`LineAccumulator::push`] finds in the bytes it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// One line, without the line feed that ended it.
    Line(Vec<u8>),
    /// The bound was reached with no line feed: this frame is too long, and so
    /// is every later answer.
    TooLong,
    /// No line feed yet: the next bytes are needed.
    NeedMore,
}

/// Splits a byte stream into lines bounded as the Unix transport bounds them,
/// whatever chunks the bytes arrive in.
///
/// A reader pushes each chunk it receives and, after every [`Frame::Line`],
/// pushes an empty slice until the answer is something else, so the model
/// holds at most the bound and the one chunk last pushed. Each byte is searched
/// for a line feed once, however few bytes each chunk holds. Giving out a line
/// copies that line alone, and for such a reader the bytes after the last line
/// of a chunk are moved once, however many lines the chunk holds.
#[derive(Debug)]
pub struct LineAccumulator {
    /// The most bytes one frame may hold, its line feed included.
    max_frame: usize,
    /// The buffer of the bytes received: those before `given_out` have been
    /// given out in a line, and the others have not. It is empty whenever no
    /// byte is left to give out.
    held: Vec<u8>,
    /// The position in `held` of the first byte not yet given out.
    given_out: usize,
    /// How many of the bytes not yet given out, from the first of them, are
    /// searched and hold no line feed.
    searched: usize,
    /// Whether the bound was reached without a line feed, which no later byte
    /// can undo.
    overflowed: bool,
}

impl LineAccumulator {
    /// An accumulator that holds nothing and bounds each frame, its line feed
    /// included, at `max_frame` bytes.
    pub fn new(max_frame: usize) -> Self {
        Self {
            max_frame,
            held: Vec::new(),
            given_out: 0,
            searched: 0,
            overflowed: false,
        }
    }

    /// Adds `bytes` to what is held and reports the next frame.
    ///
    /// The bound counts from the first byte not yet given out. When a line feed
    /// lies within `max_frame` bytes from there, a copy of the line before it is
    /// given out, and the bytes after it stay where they are for the next call.
    /// When `max_frame` bytes are held and none of them is a line feed, the
    /// frame is too long: what is held is freed, and every later call answers
    /// [`Frame::TooLong`] without holding more. Otherwise more bytes are needed.
    /// An empty `bytes` asks for a line that is already held.
    ///
    /// The bytes given out are dropped from the buffer before `bytes` that are
    /// not empty are added, when nothing is left after them, and when more
    /// bytes are needed.
    pub fn push(&mut self, bytes: &[u8]) -> Frame {
        if self.overflowed {
            return Frame::TooLong;
        }
        if !bytes.is_empty() {
            self.drop_given_out();
            self.held.extend_from_slice(bytes);
        }
        let left = self.held.get(self.given_out..).unwrap_or_default();
        let bound = left.len().min(self.max_frame);
        let unsearched = left.get(self.searched..bound).unwrap_or_default();
        if let Some(offset) = unsearched.iter().position(|&byte| byte == b'\n') {
            let line_feed = self.searched + offset;
            let line = left.get(..line_feed).unwrap_or_default().to_vec();
            self.given_out += line_feed + 1;
            self.searched = 0;
            if self.given_out == self.held.len() {
                self.drop_given_out();
            }
            return Frame::Line(line);
        }
        if bound == self.max_frame {
            self.overflowed = true;
            self.held = Vec::new();
            self.given_out = 0;
            self.searched = 0;
            return Frame::TooLong;
        }
        self.searched = bound;
        self.drop_given_out();
        Frame::NeedMore
    }

    /// Drops the bytes already given out: the bytes after them, if any, move to
    /// a buffer of their own size, and the old buffer is freed.
    fn drop_given_out(&mut self) {
        if self.given_out == 0 {
            return;
        }
        self.held = self
            .held
            .get(self.given_out..)
            .map(<[u8]>::to_vec)
            .unwrap_or_default();
        self.given_out = 0;
    }

    /// Whether part of a frame is held: bytes that end no line yet, or a frame
    /// that reached the bound. A reader asks when the stream ends, to tell an
    /// end between two lines from an end inside one.
    pub fn has_partial(&self) -> bool {
        self.overflowed || !self.held.is_empty()
    }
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

    use std::cell::{Cell, RefCell};
    use std::collections::{BTreeMap, BTreeSet};

    #[cfg(unix)]
    use std::sync::atomic::AtomicBool;
    #[cfg(unix)]
    use std::time::Duration;

    #[cfg(unix)]
    use crate::capacity_serve::framing;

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
    fn a_path_part_that_ends_in_a_dot_or_a_space_is_found() {
        let spellings = [
            ("a last part `..`", r"C:\work\serve\scratch\..", true),
            ("a middle part `..`", r"C:\work\scratch\..\serve", true),
            (
                "a last part `..` after forward slashes",
                "C:/work/serve/scratch/..",
                true,
            ),
            (
                "a middle part `..` between forward slashes",
                "C:/work/scratch/../serve",
                true,
            ),
            ("a last part `.`", r"C:\work\serve\.", true),
            ("a middle part `.`", r"C:\work\.\serve", true),
            ("a last part `...`", r"C:\work\serve\...", true),
            ("a last part of one space", r"C:\work\serve\ ", true),
            (
                "a last part of a dot and a space",
                r"C:\work\serve\. ",
                true,
            ),
            ("a name that ends in a dot", r"C:\work\serve.", true),
            ("a name that ends in a space", r"C:\work\serve ", true),
            ("a middle part that ends in a dot", r"C:\work.\serve", true),
            ("the device form", r"\\.\C:\work\serve", true),
            ("an ordinary path", r"C:\work\serve", false),
            ("a trailing backslash", r"C:\work\serve\", false),
            ("a doubled backslash", r"C:\work\\serve", false),
            ("a name with a dot inside", r"C:\work\serve.d", false),
            ("a name that begins with a dot", r"C:\work\.serve", false),
            ("a name with a space inside", r"C:\work\my serve", false),
            ("a drive root", r"C:\", false),
            ("the verbatim form", r"\\?\C:\work\serve", false),
            ("a network share", r"\\host\share\serve", false),
            ("an empty path", "", false),
        ];
        for (what, path, expected) in spellings {
            assert_eq!(
                has_part_ending_in_dot_or_space(&wide(path)),
                expected,
                "{what}: {path:?}"
            );
        }
    }

    #[test]
    fn trailing_separators_are_left_out_of_a_path() {
        let spellings = [
            (r"C:\work\serve", r"C:\work\serve"),
            (r"C:\work\serve\", r"C:\work\serve"),
            (r"C:\work\serve/", r"C:\work\serve"),
            (r"C:\work\serve\\", r"C:\work\serve"),
            (r"C:\work\serve\\\", r"C:\work\serve"),
            (r"C:\work\serve\/", r"C:\work\serve"),
            (r"C:\work\serve/\", r"C:\work\serve"),
            // The doubled separator in the middle stays.
            (r"C:\work\\serve\", r"C:\work\\serve"),
            (r"\\host\share\serve\", r"\\host\share\serve"),
            // In the verbatim form a forward slash is an ordinary character.
            (r"\\?\C:\work\serve\", r"\\?\C:\work\serve"),
            (r"\\?\C:\work\serve\\", r"\\?\C:\work\serve"),
            (r"\\?\C:\work\serve/", r"\\?\C:\work\serve/"),
            (r"\\?\C:\work\serve/\", r"\\?\C:\work\serve/"),
            ("", ""),
        ];
        for (path, expected) in spellings {
            let path_units = wide(path);
            let kept = without_trailing_separators(&path_units);
            assert_eq!(
                kept,
                wide(expected).as_slice(),
                "{path:?} becomes {expected:?}, not {:?}",
                String::from_utf16_lossy(kept)
            );
        }
    }

    #[test]
    fn a_colon_after_the_prefix_is_found() {
        let spellings = [
            (r"C:\work\serve:stream", 2, true),
            (r"C:\work\serve::$INDEX_ALLOCATION", 2, true),
            (r"C:\work:stream\serve", 2, true),
            (r"C:\work\C:\serve", 2, true),
            // The last unit is the colon.
            (r"C:\work\serve:", 2, true),
            (r"\\?\C:\work\serve:stream", 6, true),
            (r"\\?\C:\work:stream\serve", 6, true),
            (r"C:\work", 0, true),
            (r"\\host\share:stream\serve", 0, true),
            (r"\\?\UNC\host\share:stream\serve", 0, true),
            (
                r"\\?\Volume{00000000-0000-0000-0000-000000000000}:stream\serve",
                0,
                true,
            ),
            (r"C:\work\serve", 2, false),
            (r"C:\", 2, false),
            (r"\\?\C:\work\serve", 6, false),
            (r"\\host\share\serve", 0, false),
            (
                r"\\?\Volume{00000000-0000-0000-0000-000000000000}\serve",
                0,
                false,
            ),
            ("", 0, false),
            // The prefix is longer than the path.
            (r"C:\", 10, false),
        ];
        for (path, prefix, expected) in spellings {
            assert_eq!(
                has_colon_after_prefix(&wide(path), prefix),
                expected,
                "{path:?} with a prefix of {prefix} units"
            );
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
            "O:S-1-5-21-1-2-3-1001D:P(A;;GA;;;S-1-5-21-1-2-3-1001)S:(ML;;NWNRNX;;;ME)"
        );
        assert_eq!(
            owner_only_dir_sddl(&sid),
            "O:S-1-5-21-1-2-3-1001D:P(A;OICI;FA;;;S-1-5-21-1-2-3-1001)S:(ML;OICI;NWNRNX;;;ME)"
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

    fn label(sid: &[u8], policy: u32) -> AceView {
        AceView {
            kind: AceKind::Label { policy },
            sid: sid.to_vec(),
        }
    }

    /// `S-1-16-` and `level`, the identifier of an integrity level.
    fn integrity_sid(level: u32) -> Vec<u8> {
        sid(16, &[level])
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
            labels: Vec::new(),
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
            (
                SecurityView {
                    aces: vec![allow(&user), label(&integrity_sid(0x2000), 0x1)],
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
            labels: Vec::new(),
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
            (
                owned(vec![allow(&user), label(&integrity_sid(0x2000), 0x1)]),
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

    /// How the checks judge a list of integrity labels.
    #[derive(Debug, Clone, Copy)]
    enum LabelVerdict {
        Accepted,
        BelowMedium,
        CannotBeJudged,
        AdmitsWriting,
    }

    /// Lists of integrity labels: what each one is, its entries, and how the
    /// checks of a pipe and of a directory judge it. Where the policy of a label
    /// is not named, it is 0x1, no write up alone.
    fn label_lists() -> Vec<(&'static str, Vec<AceView>, LabelVerdict)> {
        use LabelVerdict::{Accepted, AdmitsWriting, BelowMedium, CannotBeJudged};

        let with = |level, policy| label(&integrity_sid(level), policy);
        let at = |level| with(level, 0x1);
        let medium = integrity_sid(0x2000);
        let other_with_medium = AceView {
            kind: AceKind::Other,
            sid: medium.clone(),
        };
        vec![
            ("no label", Vec::new(), Accepted),
            ("medium", vec![at(0x2000)], Accepted),
            ("medium plus", vec![at(0x2100)], Accepted),
            ("high", vec![at(0x3000)], Accepted),
            ("system", vec![at(0x4000)], Accepted),
            ("untrusted", vec![at(0)], BelowMedium),
            ("low", vec![at(0x1000)], BelowMedium),
            ("one below medium", vec![at(0x1FFF)], BelowMedium),
            (
                "medium and then low",
                vec![at(0x2000), at(0x1000)],
                BelowMedium,
            ),
            (
                "another authority",
                vec![label(&sid(5, &[0x2000]), 0x1)],
                CannotBeJudged,
            ),
            (
                "no sub-authority",
                vec![label(&sid(16, &[]), 0x1)],
                CannotBeJudged,
            ),
            (
                "two sub-authorities",
                vec![label(&sid(16, &[0x2000, 0]), 0x1)],
                CannotBeJudged,
            ),
            (
                "an identifier cut to 11 bytes",
                vec![label(&[1, 1, 0, 0, 0, 0, 0, 16, 0x00, 0x20, 0], 0x1)],
                CannotBeJudged,
            ),
            (
                "revision 2",
                vec![label(&[2, 1, 0, 0, 0, 0, 0, 16, 0x00, 0x20, 0, 0], 0x1)],
                CannotBeJudged,
            ),
            ("an empty identifier", vec![label(&[], 0x1)], CannotBeJudged),
            ("an allow entry", vec![allow(&medium)], CannotBeJudged),
            (
                "an entry of another kind",
                vec![other_with_medium],
                CannotBeJudged,
            ),
            ("medium with 0x0", vec![with(0x2000, 0x0)], AdmitsWriting),
            ("medium with 0x2", vec![with(0x2000, 0x2)], AdmitsWriting),
            ("medium with 0x4", vec![with(0x2000, 0x4)], AdmitsWriting),
            ("medium with 0x6", vec![with(0x2000, 0x6)], AdmitsWriting),
            (
                "medium with 0xFFFF_FFFE",
                vec![with(0x2000, 0xFFFF_FFFE)],
                AdmitsWriting,
            ),
            ("high with 0x0", vec![with(0x3000, 0x0)], AdmitsWriting),
            ("high with 0x6", vec![with(0x3000, 0x6)], AdmitsWriting),
            ("medium with 0x3", vec![with(0x2000, 0x3)], Accepted),
            ("medium with 0x5", vec![with(0x2000, 0x5)], Accepted),
            ("medium with 0x7", vec![with(0x2000, 0x7)], Accepted),
            ("high with 0x7", vec![with(0x3000, 0x7)], Accepted),
            (
                "medium with 0x7 and then medium with 0x0",
                vec![with(0x2000, 0x7), with(0x2000, 0x0)],
                AdmitsWriting,
            ),
            (
                "medium with 0x0 and then medium with 0x7",
                vec![with(0x2000, 0x0), with(0x2000, 0x7)],
                AdmitsWriting,
            ),
            ("low with 0x0", vec![with(0x1000, 0x0)], BelowMedium),
            ("low with 0x7", vec![with(0x1000, 0x7)], BelowMedium),
            (
                "two sub-authorities with 0x0",
                vec![label(&sid(16, &[0x2000, 0]), 0x0)],
                CannotBeJudged,
            ),
            (
                "medium with 0x0 and then low with 0x1",
                vec![with(0x2000, 0x0), with(0x1000, 0x1)],
                AdmitsWriting,
            ),
        ]
    }

    #[test]
    fn a_pipe_with_an_integrity_label_below_medium_is_refused() {
        let user = user_sid();
        let trusted = SecurityView {
            owner: Some(user.clone()),
            dacl_present: true,
            dacl_protected: true,
            aces: vec![allow(&user)],
            labels: Vec::new(),
        };
        for (what, labels, verdict) in label_lists() {
            let view = SecurityView {
                labels,
                ..trusted.clone()
            };
            let expected = match verdict {
                LabelVerdict::Accepted => Ok(()),
                LabelVerdict::BelowMedium => refusal("the pipe's integrity label is below medium"),
                LabelVerdict::CannotBeJudged => {
                    refusal("the pipe's integrity label cannot be judged")
                }
                LabelVerdict::AdmitsWriting => refusal(
                    "the pipe's integrity label does not keep programs below it from writing",
                ),
            };
            assert_eq!(
                verify_pipe_security(&view, &user),
                expected,
                "a pipe with these integrity labels: {what}"
            );
        }
    }

    #[test]
    fn a_directory_with_an_integrity_label_below_medium_is_refused() {
        let user = user_sid();
        let trusted = SecurityView {
            owner: Some(user.clone()),
            dacl_present: true,
            dacl_protected: true,
            aces: vec![allow(&user)],
            labels: Vec::new(),
        };
        for (what, labels, verdict) in label_lists() {
            let view = SecurityView {
                labels,
                ..trusted.clone()
            };
            let expected = match verdict {
                LabelVerdict::Accepted => Ok(()),
                LabelVerdict::BelowMedium => {
                    refusal("the directory's integrity label is below medium")
                }
                LabelVerdict::CannotBeJudged => {
                    refusal("the directory's integrity label cannot be judged")
                }
                LabelVerdict::AdmitsWriting => refusal(
                    "the directory's integrity label does not keep programs below it from writing",
                ),
            };
            assert_eq!(
                verify_dir_security(&view, &user, None),
                expected,
                "a directory with these integrity labels: {what}"
            );
        }
    }

    /// One call [`make_where_acls_persist`] made to a fake volume.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum VolumeCall {
        /// The volume was asked for its flags.
        Asked,
        /// The directory was made.
        Made,
    }

    /// What [`make_where_acls_persist`] returns on a volume that answers the
    /// question with `flags` and the making of a directory with `made`, and
    /// every call it made, in order.
    fn made_on_volume(
        flags: Result<u32, u32>,
        made: Result<(), u32>,
    ) -> (Result<(), MakeEnd<u32>>, Vec<VolumeCall>) {
        let calls = RefCell::new(Vec::new());
        let result = make_where_acls_persist(
            || {
                calls.borrow_mut().push(VolumeCall::Asked);
                flags
            },
            || {
                calls.borrow_mut().push(VolumeCall::Made);
                made
            },
        );
        (result, calls.into_inner())
    }

    #[test]
    fn a_directory_is_made_only_where_the_volume_keeps_access_lists() {
        assert_eq!(
            FILE_PERSISTENT_ACLS, 0x0000_0008,
            "the flag has its documented value"
        );

        for flags in [FILE_PERSISTENT_ACLS, u32::MAX] {
            for (made, expected) in [
                (Ok(()), Ok(())),
                (
                    Err(ERROR_ACCESS_DENIED),
                    Err(MakeEnd::Failed(ERROR_ACCESS_DENIED)),
                ),
            ] {
                assert_eq!(
                    made_on_volume(Ok(flags), made),
                    (expected, vec![VolumeCall::Asked, VolumeCall::Made]),
                    "with the flags {flags:#010x}, the volume is asked once, then the directory \
                     is made once, and its answer {made:?} comes back"
                );
            }
        }

        for flags in [0, !FILE_PERSISTENT_ACLS] {
            assert_eq!(
                made_on_volume(Ok(flags), Ok(())),
                (Err(MakeEnd::NoAccessLists), vec![VolumeCall::Asked]),
                "with the flags {flags:#010x}, the volume is asked once and no directory is made"
            );
        }
    }

    #[test]
    fn a_volume_that_cannot_be_asked_gets_no_directory() {
        for code in FAILURE_CODES {
            assert_eq!(
                made_on_volume(Err(code), Ok(())),
                (Err(MakeEnd::Failed(code)), vec![VolumeCall::Asked]),
                "a question that fails with {code} is asked once, and no directory is made"
            );
        }
        // A volume that answers without the flag gets no directory either, and
        // its answer is not that of a failed question.
        assert_eq!(
            made_on_volume(Ok(0), Ok(())),
            (Err(MakeEnd::NoAccessLists), vec![VolumeCall::Asked]),
            "a volume that keeps no access lists is told apart from one that cannot be asked"
        );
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

    fn line(text: &str) -> Frame {
        Frame::Line(text.as_bytes().to_vec())
    }

    /// Pushes each step's text into one accumulator bounded at `max_frame`,
    /// and checks the frame it answers, whether it then holds part of a frame,
    /// that it holds at most `max_frame` bytes and the last chunk pushed, that
    /// it has searched every byte it holds before it asks for more, and that it
    /// holds nothing once the bound is reached.
    fn check_steps(max_frame: usize, steps: &[(&str, Frame, bool)]) {
        let mut lines = LineAccumulator::new(max_frame);
        assert!(!lines.has_partial(), "a new accumulator holds nothing");
        let mut chunk = 0;
        for (step, (text, frame, partial)) in steps.iter().enumerate() {
            if !text.is_empty() {
                chunk = text.len();
            }
            assert_eq!(
                &lines.push(text.as_bytes()),
                frame,
                "step {step} pushes {text:?}"
            );
            assert_eq!(
                lines.has_partial(),
                *partial,
                "after step {step}, a partial frame is held: {partial}"
            );
            assert!(
                lines.held.len() <= max_frame + chunk,
                "after step {step}, at most the bound and the last chunk are held"
            );
            match frame {
                Frame::Line(_) => assert_eq!(
                    lines.searched, 0,
                    "after step {step}, the bytes after the line are not searched yet"
                ),
                Frame::TooLong => assert!(
                    lines.held.is_empty(),
                    "after step {step}, nothing is held past the bound"
                ),
                Frame::NeedMore => assert_eq!(
                    lines.searched,
                    lines.held.len(),
                    "after step {step}, every byte held is searched"
                ),
            }
        }
    }

    #[test]
    fn a_frame_is_bounded_and_the_bytes_after_a_line_are_kept() {
        const MAX: usize = 4;

        // Several lines in one push come out one by one, an empty line among
        // them, and the bytes after each line are kept for the next call.
        let several = [
            ("", Frame::NeedMore, false),
            ("ab\n\ncd\nef", line("ab"), true),
            ("", line(""), true),
            ("", line("cd"), true),
            ("", Frame::NeedMore, true),
            ("g", Frame::NeedMore, true),
            // The line feed is byte `MAX` of the frame.
            ("\nh", line("efg"), true),
            ("", Frame::NeedMore, true),
            ("\n", line("h"), false),
            ("", Frame::NeedMore, false),
        ];
        check_steps(MAX, &several);

        // A line whose line feed is byte `MAX` is accepted, in one chunk or
        // one byte at a time.
        let at_the_bound = [
            ("abc\n", line("abc"), false),
            ("a", Frame::NeedMore, true),
            ("b", Frame::NeedMore, true),
            ("c", Frame::NeedMore, true),
            ("\n", line("abc"), false),
        ];
        check_steps(MAX, &at_the_bound);

        // `MAX` bytes without a line feed are too long, and stay so.
        let in_one_chunk = [
            ("abcd\n", Frame::TooLong, true),
            ("\n", Frame::TooLong, true),
            ("", Frame::TooLong, true),
        ];
        check_steps(MAX, &in_one_chunk);
        let one_byte_at_a_time = [
            ("a", Frame::NeedMore, true),
            ("b", Frame::NeedMore, true),
            ("c", Frame::NeedMore, true),
            ("d", Frame::TooLong, true),
            ("\nab\n", Frame::TooLong, true),
            ("", Frame::TooLong, true),
        ];
        check_steps(MAX, &one_byte_at_a_time);

        // The bytes kept after a line are bounded like any others.
        let kept = [
            ("a\nb\ncdef\ng\n", line("a"), true),
            ("", line("b"), true),
            ("", Frame::TooLong, true),
            ("", Frame::TooLong, true),
        ];
        check_steps(MAX, &kept);
    }

    #[test]
    fn a_line_is_given_out_without_moving_the_bytes_after_it() {
        let size = usize::try_from(PIPE_BUFFER_BYTES).expect("the buffer size fits a usize");
        let mut lines = LineAccumulator::new(MAX_FRAME_BYTES);
        assert_eq!(
            lines.push(&vec![b'\n'; size]),
            line(""),
            "the chunk gives its first line"
        );
        let address = lines.held.as_ptr();
        let length = lines.held.len();
        for given in 2..=size {
            assert_eq!(
                lines.push(&[]),
                line(""),
                "line {given} of {size} is given out"
            );
            if given < size {
                assert_eq!(
                    (lines.held.as_ptr(), lines.held.len()),
                    (address, length),
                    "line {given} of {size} leaves the buffer where it is and as long as it is"
                );
            }
        }
        assert_eq!(
            lines.push(&[]),
            Frame::NeedMore,
            "the chunk gives as many lines as it has bytes"
        );
        assert!(!lines.has_partial(), "nothing is left of the chunk");

        // The rest of the third line comes in while the two lines given out
        // are still in the buffer.
        for (bytes, whole) in [
            ("first\nsecond\nthi", "first"),
            ("", "second"),
            ("rd\n", "third"),
        ] {
            assert_eq!(
                lines.push(bytes.as_bytes()),
                line(whole),
                "a push of {bytes:?} gives a whole line"
            );
        }
        assert_eq!(lines.push(&[]), Frame::NeedMore, "no fourth line is held");
        assert!(!lines.has_partial(), "nothing is left of the third line");
    }

    /// How a byte stream splits into frames: its lines, whether a frame
    /// reached the bound, and the bytes received that are in no line.
    #[cfg(unix)]
    #[derive(Debug, PartialEq, Eq)]
    struct Split {
        lines: Vec<Vec<u8>>,
        too_long: bool,
        unread: Vec<u8>,
    }

    /// How the model splits `chunks`, each pushed in turn and followed by empty
    /// pushes until no line is left.
    #[cfg(unix)]
    fn model_split(chunks: &[Vec<u8>]) -> Split {
        let mut model = LineAccumulator::new(MAX_FRAME_BYTES);
        let mut lines = Vec::new();
        for chunk in chunks {
            let mut frame = model.push(chunk);
            assert!(
                model.held.len() <= MAX_FRAME_BYTES + chunk.len(),
                "the model holds at most the bound and one chunk"
            );
            while let Frame::Line(line) = frame {
                lines.push(line);
                frame = model.push(&[]);
            }
            if frame == Frame::TooLong {
                return Split {
                    lines,
                    too_long: true,
                    unread: model.held,
                };
            }
        }
        assert_eq!(
            model.has_partial(),
            !model.held.is_empty(),
            "a partial frame is held exactly when bytes are"
        );
        Split {
            lines,
            too_long: false,
            unread: model.held,
        }
    }

    /// How the Unix reader splits `chunks`, given one per read.
    ///
    /// The reader drops the line feed its buffer keeps, so its lines compare
    /// with the model's as they are. One more line feed after the chunks makes
    /// it give out, as its last line, the bytes it received and framed in no
    /// line.
    #[cfg(unix)]
    fn unix_split(chunks: &[Vec<u8>]) -> Split {
        let closing: &[u8] = b"\n";
        let mut source = chunks
            .iter()
            .map(Vec::as_slice)
            .chain(std::iter::once(closing));
        let timeouts = framing::ReadTimeouts {
            line: Duration::from_secs(3_600),
            idle_poll_slice: Duration::from_secs(1),
        };
        let shutting_down = AtomicBool::new(false);
        let mut pending = Vec::new();
        let mut lines = Vec::new();
        loop {
            let read = framing::read_bounded_line_with(
                &mut source,
                |_, _| Ok(()),
                |source, buffer| {
                    let Some(chunk) = source.next() else {
                        return Ok(0);
                    };
                    buffer
                        .get_mut(..chunk.len())
                        .expect("a test chunk fits the reader's buffer")
                        .copy_from_slice(chunk);
                    Ok(chunk.len())
                },
                &mut pending,
                &shutting_down,
                timeouts,
            );
            match read {
                framing::LineRead::Line(line) => lines.push(line),
                framing::LineRead::Overlong(_) => {
                    return Split {
                        lines,
                        too_long: true,
                        unread: pending,
                    };
                }
                framing::LineRead::CloseSilently => break,
            }
        }
        let unread = lines
            .pop()
            .expect("the closing line feed ends one more line");
        Split {
            lines,
            too_long: false,
            unread,
        }
    }

    /// `stream` cut into chunks, each as long as `size` gives for the offset it
    /// starts at, the last one shorter if the stream ends first.
    #[cfg(unix)]
    fn cut(stream: &[u8], mut size: impl FnMut(usize) -> usize) -> Vec<Vec<u8>> {
        let mut chunks = Vec::new();
        let mut rest = stream;
        let mut offset = 0;
        while !rest.is_empty() {
            let (chunk, tail) = rest.split_at(size(offset).clamp(1, rest.len()));
            chunks.push(chunk.to_vec());
            offset += chunk.len();
            rest = tail;
        }
        chunks
    }

    /// `splitmix64`, whose fixed seed makes every run draw the same trials.
    struct SplitMix64(u64);

    impl SplitMix64 {
        fn next_u64(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut mixed = self.0;
            mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            mixed ^ (mixed >> 31)
        }

        /// A number below `bound`, which is not 0.
        fn below(&mut self, bound: usize) -> usize {
            let bound = u64::try_from(bound).expect("a test bound fits in 64 bits");
            usize::try_from(self.next_u64() % bound).expect("a number below a usize is a usize")
        }

        /// A number below `bound`, which is not 0.
        fn below_u32(&mut self, bound: u32) -> u32 {
            u32::try_from(self.next_u64() % u64::from(bound))
                .expect("a number below a u32 is a u32")
        }

        /// One of `items`, which is not empty.
        fn pick<T: Copy>(&mut self, items: &[T]) -> T {
            let index = self.below(items.len());
            *items
                .get(index)
                .expect("an index below the length is in bounds")
        }
    }

    #[cfg(unix)]
    impl SplitMix64 {
        /// Any byte but a line feed.
        fn byte_other_than_line_feed(&mut self) -> u8 {
            let byte = u8::try_from(self.below(255)).expect("a number below 255 is a byte");
            if byte < b'\n' { byte } else { byte + 1 }
        }
    }

    #[cfg(unix)]
    #[test]
    fn random_chunks_split_like_the_unix_reader() {
        let mut random = SplitMix64(0x5EED_0F11_E500_0001);
        for trial in 0..10_000 {
            let length = random.below(97);
            let one_in = 1 + random.below(8);
            let stream: Vec<u8> = (0..length)
                .map(|_| {
                    if random.below(one_in) == 0 {
                        b'\n'
                    } else {
                        random.byte_other_than_line_feed()
                    }
                })
                .collect();
            let largest = 1 + random.below(16);
            let chunks = cut(&stream, |_| 1 + random.below(largest));
            assert_eq!(
                model_split(&chunks),
                unix_split(&chunks),
                "trial {trial} cuts {stream:?} into {chunks:?}"
            );
        }
    }

    /// The line lengths, the verdict and the unread bytes of `split`, short
    /// enough to print.
    #[cfg(unix)]
    fn outline(split: &Split) -> String {
        let lengths: Vec<usize> = split.lines.iter().map(Vec::len).collect();
        format!(
            "lines of {lengths:?} bytes, too long: {}, unread: {:?}",
            split.too_long, split.unread
        )
    }

    #[cfg(unix)]
    #[test]
    fn the_unix_reader_and_the_model_agree_at_the_frame_bound() {
        assert_eq!(
            MAX_FRAME_BYTES,
            framing::MAX_FRAME_BYTES,
            "both readers bound a frame at the same length"
        );
        let longest = vec![b'a'; MAX_FRAME_BYTES - 1];
        // The line feed as the last byte allowed, then one byte too late, each
        // followed by bytes a reader keeps when it accepts the frame.
        let mut in_time = longest.clone();
        in_time.extend_from_slice(b"\nbc\nd");
        let mut too_late = longest.clone();
        too_late.extend_from_slice(b"a\nbc\nd");
        let accepted = Split {
            lines: vec![longest, b"bc".to_vec()],
            too_long: false,
            unread: b"d".to_vec(),
        };
        let refused = Split {
            lines: Vec::new(),
            too_long: true,
            unread: Vec::new(),
        };

        let byte_by_byte_near_the_bound = |offset: usize| {
            if offset + 8_192 < MAX_FRAME_BYTES - 1 {
                8_192
            } else {
                1
            }
        };
        for (stream, verdict) in [(&in_time, &accepted), (&too_late, &refused)] {
            for chunks in [
                cut(stream, |_| 8_192),
                cut(stream, |_| 8_191),
                cut(stream, byte_by_byte_near_the_bound),
            ] {
                let unix = unix_split(&chunks);
                let model = model_split(&chunks);
                assert!(
                    unix == *verdict,
                    "the Unix reader gives {}, not {}",
                    outline(&unix),
                    outline(verdict)
                );
                assert!(
                    model == *verdict,
                    "the model gives {}, not {}",
                    outline(&model),
                    outline(verdict)
                );
            }
        }
    }

    /// Win32 codes a fake operation fails with. None of them is
    /// `ERROR_OPERATION_ABORTED`, which a cancelled operation reports.
    const FAILURE_CODES: [u32; 4] = [
        ERROR_ACCESS_DENIED,
        ERROR_BROKEN_PIPE,
        ERROR_NO_DATA,
        ERROR_PIPE_NOT_CONNECTED,
    ];

    /// One call [`drive`] made to a fake operation, with what it answered.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Call {
        Issue(Issued),
        Remaining(Option<u128>),
        Wait(u32, Waited),
        Cancel,
        Collect(Result<u32, u32>),
    }

    /// An overlapped operation that answers [`drive`] from a script.
    #[derive(Debug)]
    struct FakeOperation {
        /// What starting it reports.
        issued: Issued,
        /// The time left each time it is asked for, in turn; once these run
        /// out, the deadline has passed.
        remaining: Vec<Option<u128>>,
        /// What each wait reports, in turn; once these run out, every wait
        /// elapses.
        waits: Vec<Waited>,
        /// What collecting it reports.
        collected: Result<u32, u32>,
    }

    impl FakeOperation {
        /// A script drawn from `random`.
        fn random(random: &mut SplitMix64) -> Self {
            let issued = match random.below(4) {
                0 => Issued::Done,
                1 => Issued::Failed(random.pick(&FAILURE_CODES)),
                _ => Issued::Pending,
            };
            let rounds = random.below(8);
            let remaining = (0..rounds)
                .map(|_| match random.below(8) {
                    0 => Some(0),
                    1 | 2 => None,
                    3 => Some(u128::MAX),
                    _ => Some(u128::from(1 + random.below_u32(20_000))),
                })
                .collect();
            let waits = (0..rounds)
                .map(|_| match random.below(8) {
                    0 => Waited::Done,
                    1 => Waited::Stopped,
                    2 => Waited::Failed(random.pick(&FAILURE_CODES)),
                    _ => Waited::Elapsed,
                })
                .collect();
            let collected = match random.below(3) {
                0 => Ok(random.below_u32(65_537)),
                1 => Err(ERROR_OPERATION_ABORTED),
                _ => Err(random.pick(&FAILURE_CODES)),
            };
            Self {
                issued,
                remaining,
                waits,
                collected,
            }
        }

        /// What [`drive`] returns for this script, and every call it made, in
        /// order.
        fn run(&self) -> (Result<u32, IoEnd>, Vec<Call>) {
            // The five closures append to one log. `drive` calls them one at
            // a time, so no borrow of the log outlives the call that takes it.
            let calls = RefCell::new(Vec::new());
            let record = |call| calls.borrow_mut().push(call);
            let mut remaining = self.remaining.iter().copied();
            let mut waits = self.waits.iter().copied();
            let result = drive(
                || {
                    record(Call::Issue(self.issued));
                    self.issued
                },
                || {
                    let left = remaining.next().unwrap_or(Some(0));
                    record(Call::Remaining(left));
                    left
                },
                |slice| {
                    let waited = waits.next().unwrap_or(Waited::Elapsed);
                    record(Call::Wait(slice, waited));
                    waited
                },
                || record(Call::Cancel),
                || {
                    record(Call::Collect(self.collected));
                    self.collected
                },
            );
            (result, calls.into_inner())
        }
    }

    #[test]
    fn a_pending_operation_is_collected_before_drive_returns() {
        let mut random = SplitMix64(0x5EED_0F11_E500_0002);
        let mut paths = BTreeSet::new();
        for trial in 0..10_000 {
            let operation = FakeOperation::random(&mut random);
            let (result, calls) = operation.run();
            let Some((first, after_issue)) = calls.split_first() else {
                panic!("trial {trial}: {operation:?} is never issued");
            };
            assert_eq!(
                *first,
                Call::Issue(operation.issued),
                "trial {trial}: the operation is issued first in {calls:?}"
            );
            if let Issued::Failed(code) = operation.issued {
                assert!(
                    after_issue.is_empty(),
                    "trial {trial}: nothing is cancelled or collected after a synchronous \
                     failure, but {calls:?}"
                );
                assert_eq!(result, Err(IoEnd::Win32(code)), "trial {trial}");
                paths.insert(("failed to start", "not collected"));
                continue;
            }

            let collects = calls
                .iter()
                .filter(|call| matches!(call, Call::Collect(_)))
                .count();
            assert_eq!(
                collects, 1,
                "trial {trial}: collect runs exactly once in {calls:?}"
            );
            let Some((Call::Collect(_), before_collect)) = after_issue.split_last() else {
                panic!("trial {trial}: collect runs last in {calls:?}");
            };
            let (cancelled, waiting) = match before_collect.split_last() {
                Some((Call::Cancel, waiting)) => (true, waiting),
                _ => (false, before_collect),
            };
            assert!(
                !waiting.contains(&Call::Cancel),
                "trial {trial}: cancel runs at most once, just before collect, in {calls:?}"
            );

            // How the wait ended, and whether it ended because the operation
            // was done.
            let (ending, done) = match (operation.issued, waiting.split_last()) {
                (Issued::Done, None) => ("done at once", true),
                (Issued::Pending, Some((last, rounds))) => {
                    assert!(
                        rounds.iter().all(|call| matches!(
                            call,
                            Call::Remaining(None | Some(1..)) | Call::Wait(_, Waited::Elapsed)
                        )),
                        "trial {trial}: the wait goes round again only while time is left and \
                         its slices elapse, in {calls:?}"
                    );
                    match last {
                        Call::Wait(_, Waited::Done) => ("finished", true),
                        Call::Remaining(Some(0)) => ("timed out", false),
                        Call::Wait(_, Waited::Stopped) => ("stopped", false),
                        Call::Wait(_, Waited::Failed(_)) => ("wait failed", false),
                        _ => panic!(
                            "trial {trial}: the wait ends on a call that ends nothing in {calls:?}"
                        ),
                    }
                }
                _ => panic!("trial {trial}: {operation:?} is waited for wrongly in {calls:?}"),
            };
            assert_eq!(
                cancelled, !done,
                "trial {trial}: cancel runs exactly when the wait did not end in Done, in {calls:?}"
            );

            let collected = match operation.collected {
                Ok(bytes) => {
                    assert_eq!(
                        result,
                        Ok(bytes),
                        "trial {trial}: the bytes collected are returned, in {calls:?}"
                    );
                    "bytes"
                }
                Err(code) => {
                    assert!(
                        result.is_err(),
                        "trial {trial}: a failure collected is returned, in {calls:?}"
                    );
                    if code == ERROR_OPERATION_ABORTED {
                        "aborted"
                    } else {
                        "failed"
                    }
                }
            };
            paths.insert((ending, collected));
        }

        let mut every_path = BTreeSet::from([("failed to start", "not collected")]);
        for ending in [
            "done at once",
            "finished",
            "timed out",
            "stopped",
            "wait failed",
        ] {
            for collected in ["bytes", "aborted", "failed"] {
                every_path.insert((ending, collected));
            }
        }
        assert_eq!(
            paths, every_path,
            "the trials reach every path through drive"
        );
    }

    #[test]
    fn work_that_is_done_survives_a_deadline_and_a_stop() {
        /// How a wait is scripted to end: the time left each time it is asked
        /// for, what each wait reports, and the reason that ends it.
        type Ending = (&'static [Option<u128>], &'static [Waited], IoEnd);

        let reasons: [Ending; 3] = [
            (&[Some(40), Some(0)], &[Waited::Elapsed], IoEnd::TimedOut),
            (&[None], &[Waited::Stopped], IoEnd::Stopped),
            (
                &[Some(40)],
                &[Waited::Failed(ERROR_ACCESS_DENIED)],
                IoEnd::WaitFailed(ERROR_ACCESS_DENIED),
            ),
        ];
        for (remaining, waits, reason) in reasons {
            let outcomes = [
                (Ok(17), Ok(17)),
                (Ok(0), Ok(0)),
                (Err(ERROR_OPERATION_ABORTED), Err(reason)),
                (Err(ERROR_BROKEN_PIPE), Err(IoEnd::Win32(ERROR_BROKEN_PIPE))),
            ];
            for (collected, expected) in outcomes {
                let operation = FakeOperation {
                    issued: Issued::Pending,
                    remaining: remaining.to_vec(),
                    waits: waits.to_vec(),
                    collected,
                };
                let (result, calls) = operation.run();
                assert_eq!(
                    result, expected,
                    "a wait that ends as {reason:?} and collects {collected:?}"
                );
                assert!(
                    calls.ends_with(&[Call::Cancel, Call::Collect(collected)]),
                    "the operation is cancelled, then collected: {calls:?}"
                );
            }
        }
    }

    /// The slices [`drive`] waits in, and what it returns, on a clock that each
    /// wait moves on by its whole slice, when the deadline is `deadline_ms`
    /// away, or there is none, and the operation finishes `finishes_after_ms`
    /// after it starts, having moved 7 bytes.
    fn sliced(
        deadline_ms: Option<u128>,
        finishes_after_ms: u128,
    ) -> (Vec<u32>, Result<u32, IoEnd>) {
        let now = Cell::new(0_u128);
        let finished = || now.get() >= finishes_after_ms;
        let mut slices = Vec::new();
        let result = drive(
            || Issued::Pending,
            || deadline_ms.map(|deadline| deadline.saturating_sub(now.get())),
            |slice| {
                slices.push(slice);
                now.set(now.get() + u128::from(slice));
                if finished() {
                    Waited::Done
                } else {
                    Waited::Elapsed
                }
            },
            || {},
            || {
                if finished() {
                    Ok(7)
                } else {
                    Err(ERROR_OPERATION_ABORTED)
                }
            },
        );
        (slices, result)
    }

    #[test]
    fn the_wait_is_sliced_to_the_deadline() {
        const NEVER: u128 = u128::MAX;
        let cap = u128::from(WAIT_CAP_MS);
        let past_u32 = u128::from(u32::MAX) + 1;
        let cases = [
            (
                "no deadline",
                None,
                2 * cap + 1,
                vec![WAIT_CAP_MS; 3],
                Ok(7),
            ),
            (
                "a long deadline",
                Some(2 * cap + 345),
                NEVER,
                vec![WAIT_CAP_MS, WAIT_CAP_MS, 345],
                Err(IoEnd::TimedOut),
            ),
            (
                "a deadline past u32::MAX ms",
                Some(past_u32),
                2 * cap,
                vec![WAIT_CAP_MS; 2],
                Ok(7),
            ),
            (
                "a short deadline",
                Some(250),
                NEVER,
                vec![250],
                Err(IoEnd::TimedOut),
            ),
            (
                "a short deadline the operation meets",
                Some(250),
                250,
                vec![250],
                Ok(7),
            ),
            (
                "a deadline 1 ms away",
                Some(1),
                NEVER,
                vec![1],
                Err(IoEnd::TimedOut),
            ),
            (
                "a deadline already past",
                Some(0),
                NEVER,
                Vec::new(),
                Err(IoEnd::TimedOut),
            ),
        ];
        for (name, deadline, finishes_after, slices, result) in cases {
            assert_eq!(sliced(deadline, finishes_after), (slices, result), "{name}");
        }
    }

    /// What a simulated client's open gives: a connection, or why there is none.
    type Opened = Result<&'static str, OpenEnd<u32>>;

    /// What [`open_before_deadline`] did on a simulated clock.
    #[derive(Debug, PartialEq, Eq)]
    struct Attempt {
        /// What it returned.
        result: Opened,
        /// The moment of each open, in milliseconds from the call.
        opened_at: Vec<u128>,
        /// The slice each wait was given.
        slices: Vec<u32>,
    }

    /// Runs [`open_before_deadline`] with the deadline `deadline_ms` away, on a
    /// clock that only the waits move. `open_at` answers an open made at the
    /// moment it is given, and `waits` says for each wait, in turn, how long it
    /// lasts or the code it fails with.
    fn attempt(
        deadline_ms: u128,
        open_at: impl Fn(u128) -> Opened,
        waits: &[Result<u128, u32>],
    ) -> Attempt {
        let now = Cell::new(0_u128);
        let mut waits = waits.iter().copied();
        let mut opened_at = Vec::new();
        let mut slices = Vec::new();
        let result = open_before_deadline(
            || {
                opened_at.push(now.get());
                open_at(now.get())
            },
            || deadline_ms.saturating_sub(now.get()),
            |slice| {
                slices.push(slice);
                let lasted = waits
                    .next()
                    .expect("no wait is made beyond those the case expects")?;
                now.set(now.get() + lasted);
                Ok(())
            },
        );
        Attempt {
            result,
            opened_at,
            slices,
        }
    }

    /// The opens of a pipe whose instances are all taken until `free_at_ms`.
    fn free_from(free_at_ms: u128) -> impl Fn(u128) -> Opened {
        move |now| {
            if now >= free_at_ms {
                Ok("a connection")
            } else {
                Err(OpenEnd::Busy)
            }
        }
    }

    #[test]
    fn no_open_is_tried_after_the_deadline() {
        // An instance comes free as the wait ends, so another open would
        // connect.
        for (what, wait_ends_at) in [("at", 150), ("past", 165)] {
            assert_eq!(
                attempt(150, free_from(wait_ends_at), &[Ok(wait_ends_at)]),
                Attempt {
                    result: Err(OpenEnd::Busy),
                    opened_at: vec![0],
                    slices: vec![150],
                },
                "a wait that ends {what} the deadline is followed by no open"
            );
        }

        for (what, free_at, result) in [
            ("a busy pipe", 1, Err(OpenEnd::Busy)),
            ("a free pipe", 0, Ok("a connection")),
        ] {
            assert_eq!(
                attempt(0, free_from(free_at), &[]),
                Attempt {
                    result,
                    opened_at: vec![0],
                    slices: Vec::new(),
                },
                "with no time left at the call, {what} is opened once and not waited for"
            );
        }
    }

    #[test]
    fn a_busy_pipe_is_opened_once_it_is_free() {
        let cap = u128::from(BUSY_WAIT_CAP_MS);
        let deadline = 2 * cap + 50;

        // Two waits last their whole slice. Two more end early, the first of
        // them for an instance that another client takes.
        assert_eq!(
            attempt(
                deadline,
                free_from(2 * cap + 30),
                &[Ok(cap), Ok(cap), Ok(20), Ok(10)]
            ),
            Attempt {
                result: Ok("a connection"),
                opened_at: vec![0, cap, 2 * cap, 2 * cap + 20, 2 * cap + 30],
                slices: vec![BUSY_WAIT_CAP_MS, BUSY_WAIT_CAP_MS, 50, 30],
            },
            "each wait is given the cap, or the time left when that is less"
        );

        // Each failure comes with time left, so only the failure ends the
        // attempt.
        assert_eq!(
            attempt(
                deadline,
                free_from(cap + 1),
                &[Ok(cap), Err(ERROR_ACCESS_DENIED)]
            ),
            Attempt {
                result: Err(OpenEnd::Failed(ERROR_ACCESS_DENIED)),
                opened_at: vec![0, cap],
                slices: vec![BUSY_WAIT_CAP_MS; 2],
            },
            "a wait that fails ends the attempt with its error"
        );
        let missing_at_the_cap = |now| {
            if now == cap {
                Err(OpenEnd::Failed(ERROR_FILE_NOT_FOUND))
            } else {
                free_from(cap + 1)(now)
            }
        };
        assert_eq!(
            attempt(deadline, missing_at_the_cap, &[Ok(cap)]),
            Attempt {
                result: Err(OpenEnd::Failed(ERROR_FILE_NOT_FOUND)),
                opened_at: vec![0, cap],
                slices: vec![BUSY_WAIT_CAP_MS],
            },
            "a later open that fails ends the attempt with its error"
        );
    }

    /// The most instances a simulated pipe holds at once.
    fn instance_limit() -> usize {
        usize::try_from(MAX_PIPE_INSTANCES).expect("the instance limit fits a usize")
    }

    /// The other end of one simulated pipe instance.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Peer {
        /// No client has connected: the instance listens.
        Nobody,
        /// The client with this number is connected.
        Client(u32),
        /// The client with this number connected and has already left.
        Left(u32),
    }

    impl Peer {
        /// The client that connected to the instance, if one did.
        fn client(self) -> Option<u32> {
            match self {
                Peer::Nobody => None,
                Peer::Client(client) | Peer::Left(client) => Some(client),
            }
        }
    }

    /// One simulated pipe instance.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct Instance {
        /// Its other end.
        peer: Peer,
        /// Whether `connect` has reported its client to the listener.
        accepted: bool,
    }

    /// The instances of one simulated pipe, by number, and what became of the
    /// clients that connected to them.
    #[derive(Debug, Default)]
    struct PipeTable {
        instances: BTreeMap<u32, Instance>,
        /// The instances handed to workers.
        workers: Vec<u32>,
        /// Every client that connected, in the order they did.
        connected: Vec<u32>,
        /// The clients whose workers have finished with them.
        served: Vec<u32>,
        /// The number the next instance is given.
        next_instance: u32,
        /// The number the next client is given.
        next_client: u32,
    }

    impl PipeTable {
        /// Creates a listening instance, unless the pipe already holds as many
        /// as its limit allows or `refused` gives the code creation fails with.
        fn create(&mut self, refused: Option<u32>) -> Result<u32, u32> {
            if self.instances.len() >= instance_limit() {
                return Err(ERROR_PIPE_BUSY);
            }
            if let Some(code) = refused {
                return Err(code);
            }
            let number = self.next_instance;
            self.next_instance += 1;
            self.instances.insert(
                number,
                Instance {
                    peer: Peer::Nobody,
                    accepted: false,
                },
            );
            Ok(number)
        }

        /// A new client connects to instance `number` if it listens, and
        /// otherwise finds every instance busy and goes away.
        fn arrive(&mut self, number: u32) {
            let Some(instance) = self.instances.get_mut(&number) else {
                return;
            };
            if instance.peer == Peer::Nobody {
                instance.peer = Peer::Client(self.next_client);
                self.connected.push(self.next_client);
                self.next_client += 1;
            }
        }

        /// The client connected to instance `number`, if one is, leaves at
        /// once.
        fn leave(&mut self, number: u32) {
            if let Some(instance) = self.instances.get_mut(&number) {
                if let Peer::Client(client) = instance.peer {
                    instance.peer = Peer::Left(client);
                }
            }
        }

        /// `connect` on instance `number`: a client that is already there is
        /// reported at once, as Windows reports it; otherwise a new client
        /// connects while the wait lasts when `waited` is `None`, and the wait
        /// ends as `waited` says when it is not.
        fn connect(&mut self, number: u32, waited: Option<IoEnd>) -> Result<(), IoEnd> {
            let instance = self
                .instances
                .get_mut(&number)
                .expect("connect is called on an instance that exists");
            assert!(
                !instance.accepted,
                "connect is never called again on an instance whose client was accepted"
            );
            let answer = match (instance.peer, waited) {
                (Peer::Client(_), _) => Err(IoEnd::Win32(ERROR_PIPE_CONNECTED)),
                (Peer::Left(_), _) => Err(IoEnd::Win32(ERROR_NO_DATA)),
                (Peer::Nobody, Some(end)) => return Err(end),
                (Peer::Nobody, None) => {
                    instance.peer = Peer::Client(self.next_client);
                    self.connected.push(self.next_client);
                    self.next_client += 1;
                    Ok(())
                }
            };
            instance.accepted = true;
            answer
        }

        /// The worker at `index` finishes with its client, and its instance
        /// is closed.
        fn finish(&mut self, index: usize) {
            let number = self.workers.swap_remove(index);
            let client = self
                .instances
                .remove(&number)
                .and_then(|instance| instance.peer.client())
                .expect("a worker's instance exists and holds a client");
            self.served.push(client);
        }

        /// Checks that the anchor, instance `anchor_number`, exists and is
        /// connected exactly when its client was accepted, that every instance
        /// is the anchor or a worker's, that every worker holds an accepted
        /// client, and that every client that connected is on an instance or
        /// has been served, once.
        fn check(&self, anchor_number: u32, anchor: Anchor, trial: usize, step: usize) {
            let Some(held) = self.instances.get(&anchor_number) else {
                panic!("trial {trial}, step {step}: the anchor is gone from {self:?}");
            };
            assert_eq!(
                anchor == Anchor::Connected,
                held.accepted,
                "trial {trial}, step {step}: the anchor is connected exactly when its client was \
                 accepted, in {self:?}"
            );
            assert!(
                self.instances.len() <= instance_limit(),
                "trial {trial}, step {step}: the pipe holds at most its limit, in {self:?}"
            );
            let mut owned: Vec<u32> = self
                .workers
                .iter()
                .copied()
                .chain([anchor_number])
                .collect();
            owned.sort_unstable();
            assert!(
                self.instances.keys().copied().eq(owned),
                "trial {trial}, step {step}: every instance is the anchor or a worker's, in \
                 {self:?}"
            );
            assert!(
                self.workers.iter().all(|number| {
                    self.instances.get(number).is_some_and(|instance| {
                        instance.accepted && instance.peer.client().is_some()
                    })
                }),
                "trial {trial}, step {step}: every worker holds an accepted client, in {self:?}"
            );
            let mut accounted: Vec<u32> = self
                .instances
                .values()
                .filter_map(|instance| instance.peer.client())
                .chain(self.served.iter().copied())
                .collect();
            accounted.sort_unstable();
            assert_eq!(
                accounted, self.connected,
                "trial {trial}, step {step}: no client that connected is lost, in {self:?}"
            );
        }
    }

    #[test]
    fn an_accept_never_leaves_the_name_without_an_instance() {
        let mut random = SplitMix64(0x5EED_0F11_E500_0004);
        let mut seen = BTreeSet::new();
        for trial in 0..10_000 {
            // The closures given to `accept_next` and the steps between its
            // calls each borrow the table only for as long as they run.
            let table = RefCell::new(PipeTable::default());
            let mut anchor_number = table
                .borrow_mut()
                .create(None)
                .expect("the listener creates its first instance");
            let mut anchor = Anchor::Listening;
            // How often a worker finishes in this trial: never in some, so
            // that the table fills.
            let finishing = random.below(4);
            for step in 0..random.below(200) {
                match random.below(6 + finishing) {
                    0 => table.borrow_mut().arrive(anchor_number),
                    1 => table.borrow_mut().leave(anchor_number),
                    2..=5 => {
                        let waited = match random.below(8) {
                            0 => Some(IoEnd::TimedOut),
                            1 => Some(IoEnd::Stopped),
                            2 => Some(IoEnd::WaitFailed(ERROR_ACCESS_DENIED)),
                            3 => Some(IoEnd::Win32(ERROR_BROKEN_PIPE)),
                            _ => None,
                        };
                        let refused = (random.below(12) == 0).then_some(ERROR_ACCESS_DENIED);
                        let before = anchor;
                        let accepted = accept_next(
                            &mut anchor,
                            || {
                                let answer = table.borrow_mut().connect(anchor_number, waited);
                                seen.insert(match answer {
                                    Ok(()) => "a client connected during the wait",
                                    Err(IoEnd::Win32(ERROR_PIPE_CONNECTED)) => {
                                        "a client was already connected"
                                    }
                                    Err(IoEnd::Win32(ERROR_NO_DATA)) => "a client had already left",
                                    Err(_) => "no client came",
                                });
                                answer
                            },
                            || table.borrow_mut().create(refused),
                        );
                        match accepted {
                            Ok(next) => {
                                let handed = std::mem::replace(&mut anchor_number, next);
                                table.borrow_mut().workers.push(handed);
                                assert_eq!(
                                    anchor,
                                    Anchor::Listening,
                                    "trial {trial}, step {step}: the anchor listens after a \
                                     success"
                                );
                                assert_eq!(
                                    table.borrow().instances.get(&anchor_number),
                                    Some(&Instance {
                                        peer: Peer::Nobody,
                                        accepted: false,
                                    }),
                                    "trial {trial}, step {step}: a listening instance exists \
                                     after a success"
                                );
                                seen.insert(if before == Anchor::Connected {
                                    "handed over after a failed creation"
                                } else {
                                    "handed over"
                                });
                            }
                            Err(AcceptEnd::Connect(_)) => {}
                            Err(AcceptEnd::Create(ERROR_PIPE_BUSY)) => {
                                assert_eq!(
                                    table.borrow().instances.len(),
                                    instance_limit(),
                                    "trial {trial}, step {step}: creation fails as busy only \
                                     when the table is full"
                                );
                                seen.insert("the table was full");
                            }
                            Err(AcceptEnd::Create(_)) => {
                                seen.insert("a creation failed");
                            }
                        }
                    }
                    _ => {
                        let workers = table.borrow().workers.len();
                        if workers > 0 {
                            let index = random.below(workers);
                            table.borrow_mut().finish(index);
                        }
                    }
                }
                table.borrow().check(anchor_number, anchor, trial, step);
            }
        }

        let every_way = BTreeSet::from([
            "a client connected during the wait",
            "a client was already connected",
            "a client had already left",
            "no client came",
            "handed over",
            "handed over after a failed creation",
            "the table was full",
            "a creation failed",
        ]);
        assert_eq!(seen, every_way, "the trials reach every way an accept goes");
    }

    #[test]
    fn a_failed_next_instance_keeps_the_connected_client() {
        let accepting = [
            Ok(()),
            Err(IoEnd::Win32(ERROR_PIPE_CONNECTED)),
            Err(IoEnd::Win32(ERROR_NO_DATA)),
        ];
        for answer in accepting {
            for failures in 1..=3 {
                let mut anchor = Anchor::Listening;
                // The client on the anchor, by number: each `connect` brings
                // the next one.
                let mut on_anchor = None;
                let mut clients = 1_u32..;
                let mut connects = 0;
                for call in 0..=failures {
                    let created = if call < failures {
                        Err(ERROR_PIPE_BUSY)
                    } else {
                        Ok("the next instance")
                    };
                    let result = accept_next(
                        &mut anchor,
                        || {
                            connects += 1;
                            on_anchor = clients.next();
                            answer
                        },
                        || created,
                    );
                    assert_eq!(
                        connects, 1,
                        "after {answer:?}, call {call} does not connect again"
                    );
                    if call < failures {
                        assert_eq!(result, Err(AcceptEnd::Create(ERROR_PIPE_BUSY)));
                        assert_eq!(
                            anchor,
                            Anchor::Connected,
                            "after {answer:?}, call {call} keeps the client on the anchor"
                        );
                    } else {
                        assert_eq!(result, Ok("the next instance"));
                        assert_eq!(
                            anchor,
                            Anchor::Listening,
                            "after {answer:?}, call {call} leaves the new instance listening"
                        );
                    }
                }
                assert_eq!(
                    on_anchor,
                    Some(1),
                    "after {answer:?} and {failures} failed creations, the instance handed \
                     over holds the client that connected first"
                );
            }
        }
    }
}
