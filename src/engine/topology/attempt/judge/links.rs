//! Whether a change leads a symbolic link out of the checkout its gates run in.
//!
//! A gate that follows such a link reads or changes files that belong to nobody's change, so the
//! judge asks here before it starts the first one. The answer is about the change: a link that
//! led out before it, with nothing on its way altered, is the operator's own.
//!
//! Programs agree on where a link goes while its target climbs only from the folder the link is in.
//! A `..` after a name, as in `a/../b`, each of them reads in its own way. A change can always write
//! its target without that. So a link the change added or altered counts when its own target has
//! such a `..`, wherever it leads.
//!
//! A link from before the change is not the change's to write anew, so what its target looks like
//! is no reason by itself to refuse the change. It is followed instead, and so is a link of the
//! change that has no such `..` itself, because it can go through one that has. When the change
//! altered a name on the way as the system goes, a `..` after a name in any target on that way
//! counts as well, wherever the way leads. A program can mix the two readings: Node's `require`
//! first asks the system whether there is an end, for which every name of a target has to be there,
//! and then shortens the target by its text. So a change can bring an older link to life that leads
//! out by its text alone.
//!
//! There are two ways to follow a link, and it has to stay inside the checkout on both. The system
//! takes a target name by name and goes through each link it meets. A program that follows links
//! itself, as Node's `realpathSync` and `require` do, can first shorten a target by its text, where
//! a name and the `..` after it fall away even when the name is a link's. The two can end in
//! different places, and any gate can be such a program.
//!
//! The system stops at a file, at a missing name and at a name it refuses. Python's `realpath`,
//! `realpath -m` and Perl's `abs_path` take a target name by name too, but go on there, and a `..`
//! takes them up again. So a walk goes on past each of these: only a link changes where it stands.
//!
//! Programs leave a loop of links at different links, and Python's `realpath` takes what comes
//! after a double slash there for a whole path. So a link that goes round in a loop counts, whoever
//! made it.
//!
//! `realpath -m` of GNU coreutils 8.32 also takes a link for one of a loop when it meets it twice
//! in the same text, which is one target, as it is written, with what was still to come after it.
//! That can happen on a way that has an end, when the text is read again from another folder. The
//! program keeps the link as a plain name then, and reads the next targets from the wrong folder.
//! Until there it goes as the system does. So the link counts at once, and the walk does not go on.
//! It also loses the rest of a text that is too long for its buffer, and can take a link for one of
//! a loop after that. So a link counts too when the targets on its way are longer than that buffer
//! in all.
//!
//! One entry can have several names where a file system ignores case or the form of a character,
//! and the checkout lists one. Programs tell links apart by the name or by the file, and some do
//! not find every name the system finds. So a link counts too when its way meets another one under
//! a name that is not listed.
//!
//! On Windows the programs of Cygwin and MSYS store some characters of a name as others, read those
//! back, and find `tool.exe` or `tool.lnk` under `tool`, up to version 3.5 `tool.exe.lnk` too. So
//! they can find an entry where the check finds none, or go up where it sees a name. A link counts
//! too when its way has such a name.
//!
//! What they found under a name where nothing is now cannot be told either, because the change can
//! have taken it away. So where a way leads out, such a name counts as altered there.
//!
//! Python's `realpath` on Windows reads a link from the folder a path names, when the system does
//! not give it the end. Behind a link to a folder that is another folder than the link's own, and
//! where a `..` leads from there is not walked. It does so with the last link of a path, and with
//! one before it when it is given its own answer again. So a link counts there, whoever made it,
//! when its way goes past a link with more of the way after it and later comes to a link whose
//! target, as the walk reads it, has a `..`.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf, is_separator};

use crate::error::UpstrokeError;
use crate::gates::GateFailure;
use crate::topology::paths::{GitPath, PathSet};
use crate::util::head;

/// How many links one walk follows, the link it starts at included. A link that takes more counts:
/// see [`WayOut`].
const LINKS_FOLLOWED: usize = 64;

/// How many bytes the targets on one walk can have in all. `realpath -m` of GNU coreutils 8.32
/// keeps the text it still has to read in a buffer as long as a path of the system, and loses what
/// was still to come when a text does not fit. No text is longer than all targets followed so far.
const TARGET_BYTES: usize = if cfg!(target_os = "macos") {
    1_023
} else {
    4_095
};

/// How many links the worker is shown. With [`NAME_BYTES`] this keeps the whole text below
/// [`crate::gates::FEEDBACK_TAIL_BYTES`], so nothing has to cut its end off.
const LINKS_LISTED: usize = 10;

/// How many bytes of a name or a target the worker is shown.
const NAME_BYTES: usize = 200;

/// The failure of `gate`, the first one, when a link in `checkout` counts: the change leads it out,
/// or it is not sure to stay ("The link check" in design 11).
///
/// `changed` is every path the change names. `edited` are those of them that Git marks as modified
/// and names in no other way: they were there before the change, and so were the folders they are
/// in. Such a path is no altered name, but for a link, which can go somewhere else now, and for one
/// that `checkout` does not list under exactly that name.
///
/// A path that is too long for the system with the checkout's folder in front cannot be looked at,
/// so the change fails for it too, whoever made it. On Windows such an error stops the run.
pub(super) fn failure(
    gate: &str,
    checkout: &Path,
    changed: &PathSet,
    edited: &[GitPath],
) -> Result<Option<GateFailure>, UpstrokeError> {
    match links_out(gate, checkout, changed, edited, cfg!(windows)) {
        Err(UpstrokeError::Io { path, source }) if too_long(checkout, &path, &source) => {
            Ok(Some(too_long_to_look_at(gate, checkout, &path)))
        }
        looked_at => looked_at,
    }
}

/// Whether `error`, given for `path`, says that the path is too long as a whole. Git writes a
/// checkout from inside it, so a path there can be longer than the system takes with the checkout
/// in front. The error's number is the one the system gives for a path longer than any it takes.
fn too_long(checkout: &Path, path: &Path, error: &io::Error) -> bool {
    let number = error.raw_os_error();
    cfg!(unix)
        && number.is_some()
        && path != checkout
        && kind_at(&checkout.join("n/".repeat(65_536)))
            .is_err_and(|refusal| refusal.raw_os_error() == number)
}

/// The failure of `gate` when `path`, which is in `checkout`, is too long to be looked at.
fn too_long_to_look_at(gate: &str, checkout: &Path, path: &Path) -> GateFailure {
    let path = shown(&slashed(path.strip_prefix(checkout).unwrap_or(path)));
    GateFailure {
        gate: gate.to_owned(),
        summary: format!("not run, because a path in its checkout is too long to look at: {path}"),
        log_tail: format!(
            "Before the first gate every link in its checkout is looked at, to see that none leads \
             out. With the checkout's own folder in front this path is too long for the system to \
             look at:\n{path}\nNo gate was run. If this change made the path, or a link that names \
             it, make it shorter. Leave what was there before as it is: only the operator can make \
             that shorter."
        ),
    }
}

/// The failure of `gate` when a link in `checkout` counts, as [`failure`] gives it. A path that
/// cannot be looked at is an error here, one that is too long too. `on_windows` is whether names
/// and ways count that some programs read in another way on Windows.
fn links_out(
    gate: &str,
    checkout: &Path,
    changed: &PathSet,
    edited: &[GitPath],
    on_windows: bool,
) -> Result<Option<GateFailure>, UpstrokeError> {
    let names = Names::new(
        changed,
        edited,
        entries_in(checkout)?,
        finds_in(checkout, on_windows),
    )?;
    let mut out = Vec::new();
    for (link, kind) in &names.entries {
        if *kind != Kind::Link {
            continue;
        }
        if names.counts(link)? && up_after_a_name(&target_of(&checkout.join(link))?) {
            out.push((
                link,
                WayOut {
                    counted: link.clone(),
                    way: None,
                    reason: Reason::UpAfterAName,
                },
            ));
            continue;
        }
        // Only the walk as the system goes gives this reason. A way out tells the worker more, so
        // the walk by the text is made first.
        let mut read_differently = None;
        for way in [Way::System, Way::Text] {
            match way_out(checkout, Path::new(link), &names, way, on_windows)? {
                None => {}
                Some(way_out) if way_out.reason == Reason::UpAfterAName => {
                    read_differently = Some((link, way_out));
                }
                Some(way_out) => {
                    out.push((link, way_out));
                    read_differently = None;
                    break;
                }
            }
        }
        out.extend(read_differently);
    }
    let [(first, _), others @ ..] = out.as_slice() else {
        return Ok(None);
    };
    let more = match others.len() {
        0 => String::new(),
        more => format!(" (and {more} more)"),
    };
    let mut lines = Vec::new();
    for (link, WayOut { counted, .. }) in out.iter().take(LINKS_LISTED) {
        let target = target_of(&checkout.join(link))?;
        let why = if counted == *link {
            String::new()
        } else {
            format!(" ({})", names.why(counted))
        };
        lines.push(format!(
            "{} -> {}{why}",
            shown(link),
            shown(target.as_os_str())
        ));
    }
    if out.len() > LINKS_LISTED {
        lines.push(format!("and {} more", out.len() - LINKS_LISTED));
    }
    let by_text = if out
        .iter()
        .any(|(_, way_out)| way_out.way == Some(Way::Text))
    {
        " Some programs first take each name and the `..` after it out of a target, so a link is \
         followed that way too."
    } else {
        ""
    };
    let one_counts_for = |reason: Reason| out.iter().any(|(_, way_out)| way_out.reason == reason);
    let by_limit = if one_counts_for(Reason::TooManyLinks) {
        format!(
            " A link also counts when it takes more than {LINKS_FOLLOWED} links, itself included: \
             no system follows as many, but some programs do."
        )
    } else {
        String::new()
    };
    let by_loop = if one_counts_for(Reason::Loop) {
        " A link also counts, whoever made it, when it goes round in a loop: programs leave a loop \
         at different links."
    } else {
        ""
    };
    let by_misread = if one_counts_for(Reason::Misread) {
        " A link also counts, whoever made it, when some programs can go wrong on its way: at a \
         link under a spelling the checkout lacks, at one met twice, at long targets, or on \
         Windows at a name Cygwin reads as another or a `..` behind a link."
    } else {
        ""
    };
    let by_step_up = if one_counts_for(Reason::UpAfterAName) {
        " A link also counts, wherever it leads, when this change made or altered it or its way \
         and a target there has a `..` after a name: programs differ on that."
    } else {
        ""
    };
    let untold = match &names.untold {
        None => String::new(),
        Some(Untold::NoList) => " The change holds a file whose name has a backslash in it or is \
                                 not UTF-8, so which links it altered cannot be told, and each of \
                                 them counts as altered. Give that file another name, or put it \
                                 back if it was there before."
            .to_owned(),
        Some(Untold::Spelling(name)) => format!(
            " The change names {}, and this file system can have that entry under another \
             spelling, so which links the change altered cannot be told, and each of them counts \
             as altered. Give it one spelling throughout, or put it back if it was there before.",
            shown(name)
        ),
    };
    let (summary, opening) = if out
        .iter()
        .all(|(_, way_out)| way_out.reason == Reason::Leaves)
    {
        (
            "a link leads out of its checkout",
            "lead out of the checkout",
        )
    } else {
        (
            "a link is not sure to stay in its checkout",
            "are not sure to stay in the checkout",
        )
    };
    Ok(Some(GateFailure {
        gate: gate.to_owned(),
        summary: format!(
            "not run, because with this change {summary}: {}{more}",
            shown(first)
        ),
        log_tail: format!(
            "With this change these links {opening}:\n{}\nNo gate was run: a gate that follows \
             such a link can read or change files outside the change. Point each link this change \
             added or altered straight at a path inside the checkout, with no `..` after a name; \
             or undo it: remove one it added, and give one it altered its old target back. Leave \
             every other link as it is, and put back what the change altered on its way.\
             {by_text}{by_limit}{by_loop}{by_misread}{by_step_up}{untold} If none of this helps, \
             or the task forbids it, only the operator can help.",
            lines.join("\n")
        ),
    }))
}

/// `name` as the worker reads it: quoted and escaped, so that it stays on one line and no other
/// name looks like it, and not longer than a line can hold.
fn shown(name: &OsStr) -> String {
    head(&format!("{name:?}"), NAME_BYTES)
}

/// What the system says is under a name of the checkout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LookedAt {
    Entry(fs::FileType),
    Nothing,
    /// The checkout's file system takes no such name, so no entry has it.
    NoSuchName,
}

/// `path` in the form in which the system takes each name as it is written. In a plain path Windows
/// drops a dot or a space at the end of a name, and can take a name such as `aux` for a device. A
/// folder can hold such names all the same, and a plain path then finds another entry or none.
#[cfg(windows)]
fn as_written(path: &Path) -> PathBuf {
    use std::path::Prefix;

    let mut parts = path.components();
    let mut written = match parts.next() {
        Some(Component::Prefix(prefix)) if path.is_absolute() => match prefix.kind() {
            Prefix::Disk(letter) => PathBuf::from(format!(r"\\?\{}:\", char::from(letter))),
            Prefix::UNC(server, share) => {
                let mut start = OsString::from(r"\\?\UNC\");
                start.push(server);
                start.push(r"\");
                start.push(share);
                PathBuf::from(start)
            }
            _ => return path.to_path_buf(),
        },
        _ => return path.to_path_buf(),
    };
    written.extend(parts.filter(|part| !matches!(part, Component::RootDir)));
    written
}

/// See the Windows half: there is nothing to do anywhere else.
#[cfg(not(windows))]
fn as_written(path: &Path) -> &Path {
    path
}

/// What kind of entry is at `path`. A link there is not followed.
fn kind_at(path: &Path) -> io::Result<fs::FileType> {
    fs::symlink_metadata(as_written(path)).map(|entry| entry.file_type())
}

/// The error numbers by which a system says that it takes no such name: one that is too long, one
/// that is not UTF-8 on macOS, or one that a file system refuses.
#[cfg(unix)]
const NAME_REFUSED: [i32; 3] = [
    // `ENAMETOOLONG`.
    if cfg!(target_os = "macos") { 63 } else { 36 },
    libc::EILSEQ,
    libc::EINVAL,
];

/// The same on Windows: `ERROR_INVALID_NAME`, `ERROR_BAD_PATHNAME` and
/// `ERROR_FILENAME_EXCED_RANGE`.
#[cfg(windows)]
const NAME_REFUSED: [i32; 3] = [123, 161, 206];

/// Whether `error` says that nothing is under a name. On Windows the kind `NotFound` also stands
/// for a drive or a share that cannot be reached.
fn nothing_is_there(error: &io::Error) -> bool {
    error.kind() == ErrorKind::NotFound
        && (cfg!(unix) || matches!(error.raw_os_error(), Some(2 | 3)))
}

/// What `lookup` finds under `name`, which counts from the top of `checkout`. `listed` is whether
/// the checkout lists an entry of exactly that name. No part of `name` itself starts with a drive
/// or another Windows prefix, so every path that is asked for lies in the checkout: another folder
/// can be on a file system that takes other names.
fn look_at(
    checkout: &Path,
    name: &Path,
    listed: bool,
    lookup: impl Fn(&Path) -> io::Result<fs::FileType>,
) -> Result<LookedAt, UpstrokeError> {
    let path = checkout.join(name);
    let error = match lookup(&path) {
        Ok(kind) => return Ok(LookedAt::Entry(kind)),
        Err(error) if !listed && nothing_is_there(&error) => return Ok(LookedAt::Nothing),
        Err(error) => error,
    };
    // Systems refuse a name with different errors, and give the same ones for other reasons. A path
    // that is too long is refused though each name in it is a good one: an entry can be there, and
    // a program finds it from a folder on the way. So the last name has to be refused in the same
    // way at the top of the checkout too. The lookup of the checkout padded with dots must also
    // succeed. On Unix that path is exactly as long in bytes as `checkout.join(last)`. Windows
    // removes that padding while making the plain absolute checkout verbatim; production has
    // already limited `<checkout>/.git` to 220 UTF-8 bytes. A listed entry is neither missing nor
    // a name that no system takes, whatever its lookup says. That, and every other error, such as
    // one of the disk or a refused access, stays an error.
    let number = error
        .raw_os_error()
        .filter(|number| NAME_REFUSED.contains(number));
    let refused_for_itself = |last: &OsStr| {
        let mut as_long = checkout.join("").into_os_string();
        as_long.push("./".repeat(last.len() / 2));
        if last.len() % 2 != 0 {
            as_long.push(".");
        }
        lookup(&checkout.join(last)).is_err_and(|refusal| refusal.raw_os_error() == number)
            && lookup(Path::new(&as_long)).is_ok()
    };
    if !listed && number.is_some() && name.file_name().is_some_and(refused_for_itself) {
        return Ok(LookedAt::NoSuchName);
    }
    Err(UpstrokeError::Io {
        path,
        source: error,
    })
}

/// The target of the link at `path`, as it is written there.
fn target_of(path: &Path) -> Result<PathBuf, UpstrokeError> {
    fs::read_link(as_written(path)).map_err(|source| UpstrokeError::Io {
        path: path.to_path_buf(),
        source,
    })
}

/// Whether the file system finds something under a name of `checkout`, by whatever spelling. It is
/// asked only for names that are not listed. On Windows a name that programs of Cygwin and MSYS can
/// take for another counts as found.
fn finds_in(checkout: &Path, on_windows: bool) -> impl Fn(&OsStr) -> Result<bool, UpstrokeError> {
    move |name: &OsStr| {
        let name = Path::new(name);
        // Which entry has such a name cannot be told. No lookup is made, because a part that starts
        // with a drive would lead out of the checkout.
        if on_windows
            && name
                .components()
                .any(|part| has_another_name(part.as_os_str()))
        {
            return Ok(true);
        }
        look_at(checkout, name, false, kind_at).map(|found| matches!(found, LookedAt::Entry(_)))
    }
}

/// Whether programs of Cygwin and MSYS can take `part` for another name on Windows. They store a
/// character that Windows refuses as one from U+F000 to U+F0FF, and read those back. On some
/// drives they also do so with a space at the start and a dot or a space at the end.
fn has_another_name(part: &OsStr) -> bool {
    let bytes = part.as_encoded_bytes();
    bytes.first() == Some(&b' ')
        || matches!(bytes.last(), Some(b'.' | b' '))
        || bytes.iter().any(|byte| {
            matches!(
                byte,
                1..=31 | b'"' | b'*' | b':' | b'<' | b'>' | b'?' | b'|'
            )
        })
        // U+F000 to U+F0FF: only they have these two bytes side by side.
        || bytes.windows(2).any(|two| matches!(two, [0xef, 0x80..=0x83]))
}

/// Whether a link stands under `name` with `.exe`, `.lnk` or `.exe.lnk` at its end. Those programs
/// look there too when nothing is under a name, under the last one up to version 3.5.
fn link_with_an_ending(
    checkout: &Path,
    name: &Path,
    entries: &Entries,
) -> Result<bool, UpstrokeError> {
    for ending in [".exe", ".lnk", ".exe.lnk"] {
        let mut name = name.as_os_str().to_owned();
        name.push(ending);
        let name = Path::new(&name);
        let listed = entries.contains_key(&slashed(name));
        let found = look_at(checkout, name, listed, kind_at)?;
        if matches!(found, LookedAt::Entry(kind) if kind.is_symlink()) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether only programs of Cygwin and MSYS take the file `name` for a link. They write one as a
/// plain file with the system attribute, or as a read-only `.lnk` file. Git for Windows does not.
#[cfg(any(windows, test))]
fn only_cygwin_links(name: &OsStr, attributes: u32) -> bool {
    const READ_ONLY: u32 = 0x1;
    const SYSTEM: u32 = 0x4;
    let shortcut = Path::new(name)
        .extension()
        .is_some_and(|end| end.eq_ignore_ascii_case("lnk"));
    attributes & SYSTEM != 0 || (shortcut && attributes & READ_ONLY != 0)
}

/// Whether the Windows attributes mark a reparse point. Every Windows symlink Rust reports is a
/// reparse point. Other entries can carry the attribute too.
#[cfg(any(windows, test))]
// Catch removal of the Windows production use despite the module's allowance.
#[warn(dead_code)]
fn is_reparse_point(attributes: u32) -> bool {
    const REPARSE_POINT: u32 = 0x400;
    attributes & REPARSE_POINT != 0
}

/// What stands under a name of the checkout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A folder with something in it.
    Folder,
    /// An empty folder: Git tracks none, so it is where a submodule goes.
    Submodule,
    File,
    Link,
}

/// The entries of a checkout by their names from its top, as the file system lists them and with
/// a slash between the parts.
type Entries = BTreeMap<OsString, Kind>;

/// Every entry of `checkout`. No link is followed. Git's own entry at the top is listed and
/// nothing in it is, so where it is a folder it stands there like a submodule's. On Windows it is
/// an error when one is a file that only programs of Cygwin and MSYS take for a link, or a reparse
/// point that Rust does not take for one.
fn entries_in(checkout: &Path) -> Result<Entries, UpstrokeError> {
    let mut entries = Entries::new();
    let mut folders = vec![PathBuf::new()];
    while let Some(folder) = folders.pop() {
        let listed = checkout.join(&folder);
        let refused = |source| UpstrokeError::Io {
            path: listed.clone(),
            source,
        };
        let mut empty = true;
        for entry in fs::read_dir(as_written(&listed)).map_err(refused)? {
            let entry = entry.map_err(refused)?;
            empty = false;
            let path = folder.join(entry.file_name());
            let kind = entry.file_type().map_err(refused)?;
            #[cfg(windows)]
            if !kind.is_symlink() {
                use std::os::windows::fs::MetadataExt as _;
                let attributes = entry.metadata().map_err(refused)?.file_attributes();
                let unsupported = if is_reparse_point(attributes) {
                    Some("a reparse point stands here, and where it leads cannot be told")
                } else if !kind.is_dir() && only_cygwin_links(&entry.file_name(), attributes) {
                    Some("only programs of Cygwin take this file for a link; use Git for Windows")
                } else {
                    None
                };
                if let Some(what) = unsupported {
                    return Err(UpstrokeError::Io {
                        path: checkout.join(&path),
                        source: io::Error::new(ErrorKind::Unsupported, what),
                    });
                }
            }
            let kind = if kind.is_symlink() {
                Kind::Link
            } else if kind.is_dir() {
                if path != Path::new(".git") {
                    folders.push(path.clone());
                }
                // Until something is found in it.
                Kind::Submodule
            } else {
                Kind::File
            };
            entries.insert(slashed(&path), kind);
        }
        // The top is no entry of its own, so nothing is changed for it.
        if let Some(kind) = entries.get_mut(&slashed(&folder)) {
            if !empty {
                *kind = Kind::Folder;
            }
        }
    }
    Ok(entries)
}

/// Why the change's list does not tell which names it altered.
enum Untold {
    /// The change has no list.
    NoList,
    /// The list has this name, which is no listed entry, and the file system finds one under it.
    Spelling(OsString),
}

/// The names of a checkout by what the change did to them. They are compared byte for byte.
struct Names<F> {
    entries: Entries,
    /// The paths the change altered: all it names but those that are only edited, are listed under
    /// exactly that name and are no link. An edited path that is not listed is one of these,
    /// because an entry with another spelling could hide there.
    changed: BTreeSet<OsString>,
    /// Every folder one of those paths is in. These names are altered too.
    folders: BTreeSet<OsString>,
    /// What stood there before the change: every file, link and submodule that is not an altered
    /// name, and every folder one of them is in. An edited file is one that was left alone.
    left_alone: BTreeSet<OsString>,
    /// Of each changed path the first part that is no listed entry, by the folder it was in as
    /// [`folder_and_last`] gives it. Not all of them when `untold` is set: every name counts then.
    taken_away: BTreeMap<Vec<u8>, TakenAway>,
    untold: Option<Untold>,
    /// Whether the file system finds something under a name, by whatever spelling.
    finds: F,
}

/// The names the change took away from one folder.
#[derive(Default)]
struct TakenAway {
    /// Whether one of them is not [`plain`].
    one_not_plain: bool,
    /// Each of them with its ASCII letters in lower case.
    lower_case: BTreeSet<Vec<u8>>,
}

impl<F: Fn(&OsStr) -> Result<bool, UpstrokeError>> Names<F> {
    fn new(
        changed: &PathSet,
        edited: &[GitPath],
        entries: Entries,
        finds: F,
    ) -> Result<Self, UpstrokeError> {
        let list = changed.prefixes();
        let only_edited: BTreeSet<&OsStr> = edited
            .iter()
            .map(|path| OsStr::new(path.as_str()))
            .filter(|path| entries.get(*path).is_some_and(|kind| *kind != Kind::Link))
            .collect();
        let changed: BTreeSet<OsString> = list
            .unwrap_or_default()
            .iter()
            .map(|path| OsStr::new(path.as_str()))
            .filter(|path| !only_edited.contains(path))
            .map(OsStr::to_owned)
            .collect();
        let mut folders = BTreeSet::new();
        for path in &changed {
            add_until_known(&mut folders, with_its_folders(path).skip(1));
        }
        let mut left_alone = BTreeSet::new();
        for (name, kind) in &entries {
            if *kind == Kind::Folder || changed.contains(name) || folders.contains(name) {
                continue;
            }
            add_until_known(&mut left_alone, with_its_folders(name));
        }
        // In order and each once, because many paths can be in one folder that is gone.
        let gone: BTreeSet<&OsStr> = changed
            .iter()
            .chain(&folders)
            .map(OsString::as_os_str)
            .filter(|name| gone_from_its_folder(name, &entries))
            .collect();
        let mut taken_away: BTreeMap<Vec<u8>, TakenAway> = BTreeMap::new();
        let mut untold = list.is_none().then_some(Untold::NoList);
        for name in gone {
            if finds(name)? {
                untold = Some(Untold::Spelling(name.to_owned()));
                break;
            }
            let (folder, last) = folder_and_last(name);
            let there = taken_away.entry(folder.to_vec()).or_default();
            there.one_not_plain |= !plain(last);
            there.lower_case.insert(last.to_ascii_lowercase());
        }
        Ok(Self {
            entries,
            changed,
            folders,
            left_alone,
            taken_away,
            untold,
            finds,
        })
    }

    fn altered(&self, name: &OsStr) -> bool {
        self.changed.contains(name) || self.folders.contains(name)
    }

    /// Whether `name`, on the way of a link, counts as altered by the change. Asked of a link's own
    /// name, whether the change added or altered that link.
    fn counts(&self, name: &OsStr) -> Result<bool, UpstrokeError> {
        if self.untold.is_some() {
            return Ok(true);
        }
        Ok(match self.entries.get(name) {
            Some(Kind::Folder | Kind::Submodule | Kind::Link) => !self.left_alone.contains(name),
            Some(Kind::File) => self.altered(name),
            // What the file system finds is an entry that is listed by another name.
            None => (self.finds)(name)? || self.altered(name) || self.can_be_one_taken_away(name),
        })
    }

    /// Whether `name` and one the change took away can have been two names of one entry on some
    /// file system.
    fn can_be_one_taken_away(&self, name: &OsStr) -> bool {
        let (folder, last) = folder_and_last(name);
        self.taken_away.get(folder).is_some_and(|gone| {
            gone.one_not_plain
                || !plain(last)
                || gone.lower_case.contains(&last.to_ascii_lowercase())
        })
    }

    /// Why `name` counts, for a link that has it on its way.
    fn why(&self, name: &OsStr) -> String {
        let folder = match self.entries.get(name) {
            Some(kind) => *kind == Kind::Folder,
            None => !self.changed.contains(name),
        };
        let shown = shown(name);
        if !self.altered(name) {
            format!("whether the change altered {shown}, on its way, cannot be told")
        } else if folder {
            format!("the change added {shown}, on its way, or replaced or removed everything in it")
        } else {
            format!("the change altered {shown}, on its way")
        }
    }
}

/// `name` and every folder it is in, the outermost last.
fn with_its_folders(name: &OsStr) -> impl Iterator<Item = &OsStr> {
    Path::new(name)
        .ancestors()
        .map(Path::as_os_str)
        .filter(|part| !part.is_empty())
}

/// Adds `parts`, a name and the folders it is in, the innermost first. It stops at the first one
/// that is there already, because the folders that one is in went in with it.
fn add_until_known<'p>(known: &mut BTreeSet<OsString>, parts: impl Iterator<Item = &'p OsStr>) {
    for part in parts {
        if known.contains(part) {
            return;
        }
        known.insert(part.to_owned());
    }
}

/// Whether `name` is no listed entry, and the folder it was in still is one. What the file system
/// finds below a link or a file is not what the path names.
fn gone_from_its_folder(name: &OsStr, entries: &Entries) -> bool {
    !entries.contains_key(name)
        && with_its_folders(name).nth(1).is_none_or(|folder| {
            matches!(entries.get(folder), Some(Kind::Folder | Kind::Submodule))
        })
}

/// The bytes of `name` before its last slash, none at the top, and those after it.
fn folder_and_last(name: &OsStr) -> (&[u8], &[u8]) {
    let mut parts = name.as_encoded_bytes().rsplitn(2, |byte| *byte == b'/');
    let last = parts.next().unwrap_or_default();
    (parts.next().unwrap_or_default(), last)
}

/// Whether any other ASCII name that a file system can have for `part` differs from it only in the
/// case of letters. A name with a control character is not taken for one.
fn plain(part: &[u8]) -> bool {
    part.is_ascii()
        && !part
            .iter()
            .any(|byte| byte.is_ascii_control() || matches!(byte, b'~' | b':'))
        && !matches!(part.last(), Some(b'.' | b' '))
}

/// One step of a walk.
enum Step {
    /// A target that starts at a root or a drive.
    Away,
    /// On Windows, a name that programs of Cygwin and MSYS can take for another.
    OtherName,
    /// `..`
    Up,
    Into(OsString),
}

/// How a walk reads the target of a link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// Name by name, as the system does.
    System,
    /// Shortened by its text first: a `..` takes away the name right before it.
    Text,
}

/// How a link leads out of the checkout, or why it cannot be said where it leads.
///
/// No system follows more than [`LINKS_FOLLOWED`] links, but some programs that follow links
/// themselves do, `realpath` and Python's `resolve` among them. So such a link counts, wherever it
/// leads. The walk does not just go on, because links that each go through the next one twice take
/// more steps than there is time for.
///
/// Programs that go on past a loop leave it at different links: each takes one of them as a plain
/// name and goes on with what comes after it. So a link that goes round in a loop counts too,
/// whoever made it and wherever it leads.
///
/// A link that meets the same link twice in the same text on the way as the system goes counts too,
/// whoever made it and wherever it leads, also where that way has an end. So does one whose way
/// meets a link under a name that is not listed, and one whose way has targets of more than
/// [`TARGET_BYTES`] bytes in all.
///
/// On Windows a link counts too, whoever made it and wherever it leads, when its way has a name
/// that programs of Cygwin and MSYS can take for another, or comes to a name where nothing is but a
/// link stands under the same name with an ending they add. So does one whose way goes past a link
/// with more of the way after it and later comes to a link whose target, as the walk reads it, has
/// a `..`.
///
/// A link the change added or altered counts when its own target has a `..` after a name, wherever
/// it leads. Programs read that in more ways than the two that are walked, and the change can write
/// the target without it. The target alone tells this, so no walk is made.
///
/// The two ways stay for the links from before the change. They are the operator's, and counting
/// them by their targets would refuse changes that did nothing to them. A link of the change that
/// has no such `..` itself can go through one of them, so it is walked in both ways too. When a
/// name on the way as the system goes counts, a `..` after a name in any target on that way is
/// enough, wherever the way leads.
///
/// None of this is asked after the way has left the checkout. A target is still read whole where
/// its link is met, by rules 2, 7 and 11 of "The link check", including the part that the way does
/// not reach; under rule 11, a `..` behind another link counts only as that way reads the target.
struct WayOut {
    /// The first name on the way that counts. On Windows, when there is none and the way leaves the
    /// checkout, the first one where nothing is. When there is none and the way does not leave the
    /// checkout, the link's own. The link's own too when no walk was made.
    counted: OsString,
    /// How the walk read the targets. None when no walk was made.
    way: Option<Way>,
    reason: Reason,
}

/// Why a link counts, and where its walk ended if one was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reason {
    /// The way leaves the checkout.
    Leaves,
    /// The walk would have followed more than [`LINKS_FOLLOWED`] links.
    TooManyLinks,
    /// The walk met a link again while it was still in that link's own target.
    Loop,
    /// Programs can go wrong on the way: the walk met a link under a name that is not listed, or,
    /// as the system goes, one twice in the same text, or the targets on it have more than
    /// [`TARGET_BYTES`] bytes in all. Or, on Windows, it came to a name that programs of Cygwin and
    /// MSYS can take for another, or went past a link with more of the way after it and later came
    /// to a link whose target, as the walk reads it, has a `..`.
    Misread,
    /// The change added or altered the link, and its own target has a `..` after a name. Or a name
    /// on the way as the system goes counts, and a target on that way has one.
    UpAfterAName,
}

/// Whether `target` has a `..` with a name anywhere before it. Its text alone tells that.
fn up_after_a_name(target: &Path) -> bool {
    target
        .components()
        .skip_while(|part| !matches!(part, Component::Normal(_)))
        .any(|part| matches!(part, Component::ParentDir))
}

/// The steps of a link's target, the last one first.
fn steps_back_from(target: &Path, way: Way, on_windows: bool) -> Vec<Step> {
    let mut steps = Vec::new();
    for component in target.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => steps.push(Step::Away),
            Component::CurDir => {}
            Component::ParentDir => {
                if way == Way::Text && matches!(steps.last(), Some(Step::Into(_))) {
                    steps.pop();
                } else {
                    steps.push(Step::Up);
                }
            }
            // What it stands for cannot be told, so a `..` after it does not take it away by the
            // text either.
            Component::Normal(part) if on_windows && has_another_name(part) => {
                steps.push(Step::OtherName);
            }
            Component::Normal(name) => steps.push(Step::Into(name.to_owned())),
        }
    }
    steps.reverse();
    steps
}

/// `target` as it is written, with a slash for each separator.
fn text_of(target: &Path) -> Vec<u8> {
    target
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .map(|byte| {
            if is_separator(char::from(*byte)) {
                b'/'
            } else {
                *byte
            }
        })
        .collect()
}

/// Where the first name or `..` of `text` ends that starts at `from` or later. The end of `text`
/// when there is none.
fn end_of_step(text: &[u8], from: usize) -> usize {
    let mut end = from;
    for part in text
        .get(from..)
        .unwrap_or_default()
        .split(|byte| *byte == b'/')
    {
        end += part.len();
        if !matches!(part, b"" | b".") {
            return end;
        }
        end += 1;
    }
    text.len()
}

/// Follows `link`, reading each target on the way as `way` says. When the walk leaves `checkout`,
/// the first name it passed until then that counts, the link's own included. When it would follow
/// more than [`LINKS_FOLLOWED`] links, comes to a loop, meets a link under a name that is not
/// listed or, as the system goes, twice in the same text, comes on Windows to a name that programs
/// of Cygwin and MSYS can take for another, goes there past a link with more of the way after it
/// and later comes to a link whose target, as the walk reads it, has a `..`, or has followed
/// targets of more than [`TARGET_BYTES`] bytes in all, that name too, or the link's own where none
/// counts. When the walk as the system goes stays inside, a name on it counts and a target on it
/// has a `..` after a name, that name too. Nothing when it stays inside otherwise, and nothing when
/// it leaves with none of those names counting. On Windows the first name on the way where nothing
/// is counts when it leaves and no other name does. It is an error when a listed entry is found as
/// a link and is listed as none, or the other way round.
///
/// Only a link changes where the walk stands. It goes on past an entry that is neither a folder nor
/// a link, past a missing name and past a name the system refuses, as some programs do. The name of
/// such a place can count. Below it nothing is looked up and no name counts, until a `..` goes up
/// again.
fn way_out(
    checkout: &Path,
    link: &Path,
    names: &Names<impl Fn(&OsStr) -> Result<bool, UpstrokeError>>,
    way: Way,
    on_windows: bool,
) -> Result<Option<WayOut>, UpstrokeError> {
    let (Some(folder), Some(name)) = (link.parent(), link.file_name()) else {
        return Ok(None);
    };
    // Where the walk stands: a path from the top with no link in it.
    let mut at = folder.to_path_buf();
    let mut ahead = vec![Step::Into(name.to_owned())];
    let mut counted = None;
    let mut followed = 0;
    let mut target_bytes = 0;
    // The links whose targets the walk is still in, each with the number of steps that were ahead
    // when it was met.
    let mut within: Vec<(PathBuf, usize)> = Vec::new();
    // What `realpath -m` of GNU coreutils 8.32 reads, byte for byte: the last target with what was
    // still to come after its link, and how far the walk is in it. And each link the walk
    // followed, with the text it was met in, also when the walk is done with that link. That
    // program goes name by name, so only the walk as the system asks for this.
    let mut text = text_of(Path::new(name));
    let mut read = 0;
    let mut met_in: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    // The last file, missing name or refused name the walk went past. One is enough: another name
    // at the same depth is not below it, so it is asked for anew.
    let mut dead_end: Option<PathBuf> = None;
    // On Windows the first name on the way where nothing is.
    let mut missing: Option<OsString> = None;
    // Whether the walk went past a link with more of the way after it.
    let mut through_a_link = false;
    // Whether a target on the way had a `..` after a name.
    let mut up_in_a_target = false;
    let leaves = |counted: Option<OsString>| {
        counted.map(|counted| WayOut {
            counted,
            way: Some(way),
            reason: Reason::Leaves,
        })
    };
    let always = |counted: Option<OsString>| WayOut {
        counted: counted.unwrap_or_else(|| slashed(link)),
        way: Some(way),
        reason: Reason::Misread,
    };
    while let Some(step) = ahead.pop() {
        read = end_of_step(&text, read);
        match step {
            Step::Away => return Ok(leaves(counted.or(missing))),
            Step::OtherName => return Ok(Some(always(counted))),
            Step::Up => {
                if !at.pop() {
                    return Ok(leaves(counted.or(missing)));
                }
                continue;
            }
            Step::Into(name) => at.push(name),
        }
        // Nothing is under a dead end, and where the change altered a name there, the dead end's
        // own counts already. The system is not asked: its answer can be an error for a path that
        // is too long.
        if dead_end
            .as_ref()
            .is_some_and(|dead_end| at != *dead_end && at.starts_with(dead_end))
        {
            continue;
        }
        let name = slashed(&at);
        let listed_kind = names.entries.get(&name).copied();
        let listed = listed_kind.is_some();
        if counted.is_none() && names.counts(&name)? {
            counted = Some(name);
        }
        let found = look_at(checkout, &at, listed, kind_at)?;
        // The list and the lookup have to mean the same entry.
        let is_link = matches!(found, LookedAt::Entry(kind) if kind.is_symlink());
        if listed_kind.is_some_and(|kind| (kind == Kind::Link) != is_link) {
            return Err(UpstrokeError::Io {
                path: checkout.join(&at),
                source: io::Error::other("the folder lists another kind of entry under this name"),
            });
        }
        match found {
            LookedAt::Entry(kind) if kind.is_symlink() => {
                // Only a link puts steps ahead, so here is soon enough to drop those that are done.
                within.retain(|(_, steps)| ahead.len() >= *steps);
                let looped = within.iter().any(|(met, _)| *met == at);
                let read_twice = way == Way::System
                    && met_in.iter().any(|(met, seen)| *met == at && *seen == text);
                let target = target_of(&checkout.join(&at))?;
                target_bytes += target.as_os_str().len();
                // Every link has a name that is listed, but for those in Git's own folder.
                let misread = !listed || read_twice || target_bytes > TARGET_BYTES;
                if looped || misread || followed == LINKS_FOLLOWED {
                    return Ok(Some(WayOut {
                        counted: counted.unwrap_or_else(|| slashed(link)),
                        way: Some(way),
                        reason: if looped {
                            Reason::Loop
                        } else if misread {
                            Reason::Misread
                        } else {
                            Reason::TooManyLinks
                        },
                    }));
                }
                followed += 1;
                up_in_a_target |= up_after_a_name(&target);
                within.push((at.clone(), ahead.len()));
                let mut next = text_of(&target);
                next.extend_from_slice(text.get(read..).unwrap_or_default());
                met_in.push((at.clone(), text));
                text = next;
                read = 0;
                at.pop();
                let steps = steps_back_from(&target, way, on_windows);
                // Python's `realpath` on Windows can read this link from the folder a path names.
                // Where it goes from there is not walked.
                if on_windows && through_a_link && steps.iter().any(|step| matches!(step, Step::Up))
                {
                    return Ok(Some(always(counted)));
                }
                through_a_link |= !ahead.is_empty();
                ahead.extend(steps);
            }
            LookedAt::Entry(kind) if kind.is_dir() => {}
            // The system stops here, but some programs do not. And where nothing is, a gate can
            // make a folder.
            stopped @ (LookedAt::Entry(_) | LookedAt::Nothing | LookedAt::NoSuchName) => {
                if on_windows && stopped == LookedAt::Nothing {
                    if link_with_an_ending(checkout, &at, &names.entries)? {
                        return Ok(Some(always(counted)));
                    }
                    // Whether a link stood here before the change cannot be told.
                    missing = missing.or_else(|| Some(slashed(&at)));
                }
                dead_end = Some(at.clone());
            }
        }
    }
    // A program that mixes the two readings goes another way from here. The change can have given
    // this way its end, or a gate can still make what is missing.
    Ok(counted
        .filter(|_| way == Way::System && up_in_a_target)
        .map(|counted| WayOut {
            counted,
            way: Some(way),
            reason: Reason::UpAfterAName,
        }))
}

/// `path` with a slash between its names, as Git spells it.
fn slashed(path: &Path) -> OsString {
    let mut name = OsString::new();
    for component in path.components() {
        if !name.is_empty() {
            name.push("/");
        }
        name.push(component);
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::cell::{Cell, RefCell};

    use crate::ladder::FailureKind;
    use crate::rundir::scratch_tree::ScratchTree;
    use crate::workspace_manager::fixture::{create_dir, link_directory, scratch, write_file};

    /// What the worker reads when a link counts on the way by the text of its targets.
    #[cfg(unix)]
    const BY_TEXT: &str = "Some programs first take each name and the `..` after it out of a \
                           target, so a link is followed that way too.";

    /// What the worker reads when a link counts for a `..` after a name in a target.
    #[cfg(unix)]
    const BY_STEP_UP: &str = "A link also counts, wherever it leads, when this change made or \
                              altered it or its way and a target there has a `..` after a name: \
                              programs differ on that.";

    /// What the worker reads when a link takes too many links to come to its end.
    #[cfg(unix)]
    const BY_LIMIT: &str = "A link also counts when it takes more than 64 links, itself included: \
                            no system follows as many, but some programs do.";

    /// What the worker reads when a link counts for a loop.
    #[cfg(unix)]
    const BY_LOOP: &str = "A link also counts, whoever made it, when it goes round in a loop: \
                           programs leave a loop at different links.";

    /// What the worker reads when a link counts because programs can go wrong on its way.
    #[cfg(unix)]
    const BY_MISREAD: &str = "A link also counts, whoever made it, when some programs can go wrong \
                              on its way: at a link under a spelling the checkout lacks, at one \
                              met twice, at long targets, or on Windows at a name Cygwin reads as \
                              another or a `..` behind a link.";

    /// What the worker reads behind the list, whatever the links count for.
    const TO_DO: &str = "No gate was run: a gate that follows such a link can read or change files \
                         outside the change. Point each link this change added or altered straight \
                         at a path inside the checkout, with no `..` after a name; or undo it: \
                         remove one it added, and give one it altered its old target back. Leave \
                         every other link as it is, and put back what the change altered on its \
                         way.";

    /// What the worker reads last, whatever the links count for.
    const BY_OPERATOR: &str = "If none of this helps, or the task forbids it, only the operator \
                               can help.";

    /// A checkout with a file in it, and a folder with a file beside it.
    fn checkout_beside_a_folder(tag: &str) -> (ScratchTree, PathBuf, PathBuf) {
        let tree = scratch(tag);
        let checkout = tree.path().join("checkout");
        let outside = tree.path().join("outside");
        write_file(&checkout.join("file.txt"), b"in the change\n");
        write_file(&outside.join("theirs.txt"), b"not in the change\n");
        (tree, checkout, outside)
    }

    fn git_paths(names: &[&str]) -> Vec<GitPath> {
        names.iter().map(|name| GitPath::from(*name)).collect()
    }

    fn paths(names: &[&str]) -> PathSet {
        PathSet::Prefixes {
            paths: git_paths(names),
        }
    }

    /// What is found when nothing was only edited.
    fn found(checkout: &Path, changed: &PathSet) -> Option<GateFailure> {
        found_edited(checkout, changed, &[])
    }

    fn found_edited(checkout: &Path, changed: &PathSet, edited: &[&str]) -> Option<GateFailure> {
        failure("check", checkout, changed, &git_paths(edited)).expect("the checkout is read")
    }

    /// What is found when `changed` is the one changed path and the switch is on or off.
    #[cfg(unix)]
    fn found_with_switch(
        checkout: &Path,
        changed: &str,
        edited: &[&str],
        on_windows: bool,
        row: &str,
    ) -> Option<GateFailure> {
        links_out(
            "check",
            checkout,
            &paths(&[changed]),
            &git_paths(edited),
            on_windows,
        )
        .unwrap_or_else(|error| panic!("{row}: {error}"))
    }

    /// Makes each of `entries`: a link with the target it has, or a file when it has none.
    #[cfg(unix)]
    fn make_each(checkout: &Path, entries: &[(&str, Option<&str>)]) {
        for &(entry, target) in entries {
            let path = checkout.join(entry);
            let Some(target) = target else {
                write_file(&path, b"a plain file\n");
                continue;
            };
            create_dir(path.parent().expect("an entry is in a folder"));
            link_directory(Path::new(target), &path);
        }
    }

    /// The line of the list for `link`, which counts itself.
    fn line_of(checkout: &Path, link: &str) -> String {
        let target = fs::read_link(checkout.join(link)).expect("a link");
        format!("\"{link}\" -> {}", head(&format!("{target:?}"), 200))
    }

    /// The lines between the first sentence and the last.
    #[cfg(unix)]
    fn list_in(failed: &GateFailure) -> Vec<&str> {
        let lines: Vec<&str> = failed.log_tail.lines().collect();
        let [_, list @ .., _] = lines.as_slice() else {
            panic!("a list between two sentences: {failed:?}");
        };
        list.to_vec()
    }

    /// The entries of a made-up checkout.
    fn entries(listed: &[(&str, Kind)]) -> Entries {
        listed
            .iter()
            .map(|(name, kind)| (OsString::from(name), *kind))
            .collect()
    }

    /// The name the worker is told when the change's list does not tell which names it altered.
    fn told<F>(names: &Names<F>) -> Option<&OsStr> {
        match &names.untold {
            None => None,
            Some(Untold::Spelling(name)) => Some(name),
            Some(Untold::NoList) => panic!("this change has a list"),
        }
    }

    /// The listed names that count.
    fn counting(names: &Names<impl Fn(&OsStr) -> Result<bool, UpstrokeError>>) -> Vec<&OsStr> {
        names
            .entries
            .keys()
            .map(OsString::as_os_str)
            .filter(|name| names.counts(name).expect("no lookup fails"))
            .collect()
    }

    /// Asserts that `answer` is the error of a lookup at `path`.
    fn assert_refused_at<T>(answer: Result<T, UpstrokeError>, path: &Path, case: &str) {
        match answer {
            // One of the paths is too long to be shown.
            Err(UpstrokeError::Io { path: at, .. }) => assert!(at == path, "{case}: another path"),
            Err(error) => panic!("{case}: {error}"),
            Ok(_) => panic!("{case}: no error"),
        }
    }

    #[test]
    fn a_changed_link_out_of_the_checkout_is_named_with_its_target() {
        let (_tree, checkout, outside) = checkout_beside_a_folder("links-named");
        create_dir(&checkout.join("deep"));
        link_directory(&outside, &checkout.join("deep").join("inner"));
        link_directory(&outside, &checkout.join("packages"));

        let failed = found(
            &checkout,
            &paths(&["deep/inner", "file.txt", "gone.txt", "packages"]),
        )
        .expect("two links lead out");
        let attempt = crate::engine::classify::gate_failure(&failed);
        assert_eq!(attempt.kind, FailureKind::GateFailed);
        assert_eq!(
            attempt.reason,
            "gate `check` failed: not run, because with this change a link leads out of its \
             checkout: \"deep/inner\" (and 1 more)"
        );
        assert_eq!(
            failed.log_tail,
            format!(
                "With this change these links lead out of the checkout:\n{}\n{}\n{TO_DO} \
                 {BY_OPERATOR}",
                line_of(&checkout, "deep/inner"),
                line_of(&checkout, "packages")
            )
        );

        let one = found(&checkout, &paths(&["packages"])).expect("one link leads out");
        assert_eq!(
            one.summary,
            "not run, because with this change a link leads out of its checkout: \"packages\""
        );
    }

    #[test]
    fn a_link_that_was_not_changed_is_not_looked_at() {
        let (_tree, checkout, outside) = checkout_beside_a_folder("links-unchanged");
        link_directory(&outside, &checkout.join("earlier"));
        for beside in ["not-earlier", "earlier-too", "deep/earlier"] {
            write_file(&checkout.join(beside), b"in the change\n");
        }
        for changed in [
            paths(&[]),
            paths(&["file.txt"]),
            paths(&["file.txt", "not-earlier"]),
            paths(&["earlier-too"]),
            paths(&["deep/earlier"]),
            // Two that the change removed.
            paths(&["lier", "earl"]),
        ] {
            let failed = found(&checkout, &changed);
            assert!(failed.is_none(), "{changed:?}: {failed:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_older_link_counts_when_the_change_altered_its_way() {
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-older");
        write_file(&checkout.join("made/new.txt"), b"in the change\n");
        create_dir(&checkout.join("module"));
        create_dir(&checkout.join("holder/module"));
        write_file(&checkout.join(".git/HEAD"), b"Git's own\n");
        for (link, target) in [
            ("vendor", "."),
            ("to-made", "made"),
            ("to-module", "holder/module"),
            ("by-file", "file.txt/../../outside"),
            ("by-git", ".git/../../outside"),
            ("by-gone", "gone/../../outside"),
            ("by-holder", "holder/../../outside"),
            ("by-link", "vendor/../outside"),
            ("by-made", "made/../../outside"),
            ("by-module", "module/../../outside"),
            ("by-second-link", "to-made/../../outside"),
            ("by-text", "to-module/../../outside"),
        ] {
            link_directory(Path::new(target), &checkout.join(link));
        }
        let listed = |changed: &[&str], edited: &[&str]| -> Vec<String> {
            let Some(failed) = found_edited(&checkout, &paths(changed), edited) else {
                return Vec::new();
            };
            let lines: Vec<&str> = failed.log_tail.lines().collect();
            let [_, listed @ .., _] = lines.as_slice() else {
                panic!("{changed:?}, {edited:?}: a list between two sentences: {failed:?}");
            };
            listed.iter().map(|line| (*line).to_owned()).collect()
        };

        let by_file =
            r#""by-file" -> "file.txt/../../outside" (the change altered "file.txt", on its way)"#;
        let by_gone =
            r#""by-gone" -> "gone/../../outside" (the change altered "gone", on its way)"#;
        let by_link =
            r#""by-link" -> "vendor/../outside" (the change altered "vendor", on its way)"#;
        let by_made = r#""by-made" -> "made/../../outside" (the change added "made", on its way, or replaced or removed everything in it)"#;
        let by_second_link = r#""by-second-link" -> "to-made/../../outside" (the change added "made", on its way, or replaced or removed everything in it)"#;
        for (changed, lines) in [
            (&["vendor"][..], &[by_link][..]),
            // The link took the place of a folder, and through it the old path is found again.
            (&["vendor", "vendor/file.txt"], &[by_link]),
            // The system does not go on from a file, but some programs do.
            (&["file.txt"], &[by_file]),
            // The file took the place of a folder.
            (&["file.txt", "file.txt/old.txt"], &[by_file]),
            (&["made/new.txt"], &[by_made, by_second_link]),
            (&["gone"], &[by_gone]),
            (
                &["gone/old.txt"],
                &[
                    r#""by-gone" -> "gone/../../outside" (the change added "gone", on its way, or replaced or removed everything in it)"#,
                ],
            ),
            (
                &["module"],
                &[
                    r#""by-module" -> "module/../../outside" (the change altered "module", on its way)"#,
                ],
            ),
            (
                &["holder/module"],
                &[
                    r#""by-holder" -> "holder/../../outside" (the change added "holder", on its way, or replaced or removed everything in it)"#,
                    r#""by-text" -> "to-module/../../outside" (the change added "holder", on its way, or replaced or removed everything in it)"#,
                ],
            ),
            // `by-text` leads out only by its text, where this name falls away. The system goes
            // through it.
            (
                &["to-module"],
                &[
                    r#""by-text" -> "to-module/../../outside" (the change altered "to-module", on its way)"#,
                ],
            ),
            // Empty folders, one in another, and Git's own were there before.
            (&[], &[]),
            (&["other.txt"], &[]),
        ] {
            assert_eq!(listed(changed, &[]), lines, "{changed:?}");
        }
        for (edited, lines) in [
            // The file was there before, and so was its folder.
            ("made/new.txt", &[][..]),
            ("file.txt", &[]),
            // A submodule at another commit.
            ("module", &[]),
            // A link that goes somewhere else now.
            ("vendor", &[by_link]),
            // Nothing is listed under that name.
            ("gone", &[by_gone]),
        ] {
            assert_eq!(listed(&[edited], &[edited]), lines, "{edited:?} edited");
        }

        write_file(&checkout.join("made/old.txt"), b"left alone\n");
        assert_eq!(
            listed(&["made/new.txt"], &[]),
            Vec::<String>::new(),
            "the file that was left alone shows that the folder was there before"
        );
        assert_eq!(
            listed(&["made/new.txt", "made/old.txt"], &[]),
            [by_made, by_second_link]
        );
        assert_eq!(
            listed(&["made/new.txt", "made/old.txt"], &["made/old.txt"]),
            Vec::<String>::new(),
            "the file that was only edited shows it too"
        );
    }

    #[cfg(unix)]
    #[test]
    fn every_link_out_counts_when_the_change_has_no_list() {
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-no-list");
        create_dir(&checkout.join(".git"));
        for (link, target) in [
            (".git/hooks", "../../outside"),
            ("earlier", "../outside"),
            ("inside", "file.txt"),
        ] {
            link_directory(Path::new(target), &checkout.join(link));
        }

        let failed = found(&checkout, &PathSet::RepoWide).expect("the older link counts");
        assert_eq!(
            failed.log_tail,
            format!(
                "With this change these links lead out of the checkout:\n\"earlier\" -> \
                 \"../outside\"\n{TO_DO} The change holds a file whose name has a backslash in it \
                 or is not UTF-8, so which links it altered cannot be told, and each of them \
                 counts as altered. Give that file another name, or put it back if it was there \
                 before. {BY_OPERATOR}"
            )
        );
    }

    #[test]
    fn a_step_up_after_a_name_is_told_from_the_target_alone() {
        for (target, expected) in [
            ("a/../b", true),
            ("../a/../c", true),
            ("a/b/../file", true),
            ("to-b/../../outside", true),
            ("../a", false),
            ("../..", false),
            ("./../a", false),
            ("..", false),
            ("file.txt", false),
            ("/no-such-folder", false),
        ] {
            assert_eq!(up_after_a_name(Path::new(target)), expected, "{target}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_changed_link_with_a_step_up_after_a_name_counts() {
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-step-up");
        create_dir(&checkout.join("a/b"));
        create_dir(&checkout.join("c"));
        // All of them stay inside, on both ways.
        let links = [
            ("to-b", "a/b"),
            ("one-up", "a/../b"),
            ("two-up", "a/b/../file"),
            ("a/over", "../a/../c"),
            ("by-link-up", "to-b/../c"),
            ("a/up", "../a"),
            ("a/b/top", "../.."),
            ("a/dot", "./../a"),
            ("plain", "file.txt"),
        ];
        for (link, target) in links {
            link_directory(Path::new(target), &checkout.join(link));
        }

        let every = links.map(|(link, _)| link);
        let one_up = r#""one-up" -> "a/../b""#;
        let with_a_step_up = [
            r#""a/over" -> "../a/../c""#,
            r#""by-link-up" -> "to-b/../c""#,
            one_up,
            r#""two-up" -> "a/b/../file""#,
        ];
        for (case, changed, edited, expected) in [
            ("all changed", paths(&every), &[][..], &with_a_step_up[..]),
            ("all edited", paths(&every), &every, &with_a_step_up),
            ("no list", PathSet::RepoWide, &[], &with_a_step_up),
            ("one-up changed", paths(&["one-up"]), &[], &[one_up]),
            // `by-link-up` goes through this one, and is itself as it was.
            (
                "to-b changed",
                paths(&["to-b"]),
                &[],
                &[r#""by-link-up" -> "to-b/../c" (the change altered "to-b", on its way)"#],
            ),
        ] {
            let failed = found_edited(&checkout, &changed, edited)
                .unwrap_or_else(|| panic!("{case}: a link counts"));
            assert_eq!(list_in(&failed), expected, "{case}");
            assert_eq!(
                failed.log_tail.matches(BY_STEP_UP).count(),
                1,
                "{case}: {failed:?}"
            );
        }

        for (changed, edited) in [("file.txt", &[][..]), ("file.txt", &["file.txt"])] {
            let failed = found_edited(&checkout, &paths(&[changed]), edited);
            assert!(
                failed.is_none(),
                "{changed}, edited: {edited:?}: {failed:?}"
            );
        }
    }

    // The operator's `current` led to `v1`. A retry can keep the tree that failed, so the text has
    // to name a way out of it.
    #[cfg(unix)]
    #[test]
    fn a_link_that_the_change_pointed_elsewhere_can_be_put_right() {
        use crate::workspace_manager::fixture::unlink_directory;

        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-pointed-elsewhere");
        make_each(
            &checkout,
            &[
                ("assets/logo.txt", None),
                ("v1/a.txt", None),
                ("v2/a.txt", None),
                ("current", Some("assets/../v1")),
            ],
        );
        let failed =
            found_edited(&checkout, &paths(&["current"]), &["current"]).expect("the link counts");
        assert_eq!(
            failed.summary,
            "not run, because with this change a link is not sure to stay in its checkout: \
             \"current\""
        );
        assert_eq!(
            failed.log_tail,
            format!(
                "With this change these links are not sure to stay in the checkout:\n\"current\" \
                 -> \"assets/../v1\"\n{TO_DO} {BY_STEP_UP} {BY_OPERATOR}"
            )
        );
        // Its old target back, and then straight at another folder.
        for (target, changed) in [("v1", &[][..]), ("v2", &["current"])] {
            unlink_directory(&checkout.join("current"));
            link_directory(Path::new(target), &checkout.join("current"));
            let failed = found_edited(&checkout, &paths(changed), changed);
            assert!(failed.is_none(), "{target}: {failed:?}");
        }
    }

    // Node asks the system whether `older` has an end, and only then shortens the target by its
    // text. So the first three changes can make it load files beside the checkout.
    #[cfg(unix)]
    #[test]
    fn a_link_that_the_change_brings_to_life_counts() {
        let by_h = r#" (the change altered "h", on its way)"#;
        let by_c =
            r#" (the change added "c", on its way, or replaced or removed everything in it)"#;
        // Where `h` leads, the changed path, what was only edited, and what stands behind each
        // line when links count.
        for (h, changed, edited, why) in [
            ("c/d", "h", &[][..], Some(by_h)),
            // Nothing is there yet, but a gate can make that folder.
            ("made/deep", "h", &[], Some(by_h)),
            // A plain file, in a folder that is new with it.
            ("c/d", "c/d/keep.txt", &[], Some(by_c)),
            ("c/d", "c/d/keep.txt", &["c/d/keep.txt"], None),
            // The links had an end before, and led to the same place.
            ("c/d", "outside/new.js", &[], None),
            ("c/d", "file.txt", &["file.txt"], None),
        ] {
            let (_tree, checkout, _outside) = checkout_beside_a_folder("links-brought-to-life");
            make_each(
                &checkout,
                &[
                    ("c/d/keep.txt", None),
                    ("outside/m.js", None),
                    ("outside/new.js", None),
                    ("h", Some(h)),
                    ("older", Some("h/../../outside")),
                    // The target with the `..` is another link's.
                    ("through", Some("older/m.js")),
                    // It stays inside in both readings.
                    ("beside", Some("h/../file.txt")),
                    // No target on its way has a `..`.
                    ("plain", Some("c/d/keep.txt")),
                ],
            );

            let row = format!("h -> {h}, {changed} changed, edited: {edited:?}");
            let failed = found_edited(&checkout, &paths(&[changed]), edited);
            let listed = failed.as_ref().map(list_in).unwrap_or_default();
            let expected: Vec<String> = why
                .iter()
                .flat_map(|why| {
                    ["beside", "older", "through"]
                        .map(|link| format!("{}{why}", line_of(&checkout, link)))
                })
                .collect();
            assert_eq!(listed, expected, "{row}: {failed:?}");
            if let Some(failed) = failed {
                assert!(
                    failed
                        .log_tail
                        .ends_with(&format!(" on its way. {BY_STEP_UP} {BY_OPERATOR}")),
                    "{row}: {failed:?}"
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_followed_as_the_system_does_and_by_its_text() {
        use crate::workspace_manager::fixture::unlink_directory;

        /// A link, its target, and the changed path where that is not the link itself. An @ stands
        /// for a name that is too long.
        type Row = (&'static str, &'static str, Option<&'static str>);

        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-followed");
        // So a link that is new in this folder does not make the folder new.
        write_file(&checkout.join("a/b/keep.txt"), b"left alone\n");
        write_file(&checkout.join("c/file.txt"), b"further down\n");
        // Links the rows go through. None of them is changed unless a row says so.
        for (link, target) in [
            ("a/to-c", "../c"),
            ("a/to-top", ".."),
            ("away", "../outside"),
            ("to-b", "a/b"),
            ("to-file", "file.txt"),
            // The system goes from `a/b` up to the top of the checkout, and finds no `outside`
            // there.
            ("up-past-a-link", "to-b/../../outside"),
        ] {
            link_directory(Path::new(target), &checkout.join(link));
        }

        let inside: [Row; 5] = [
            ("folder", "a/b", None),
            ("a/b/file", "../../c/./file.txt", None),
            ("a/top", "..", None),
            ("missing", "nowhere/at/all", None),
            ("too-long", "@/file.txt", None),
        ];
        // They stay inside on both ways too, but a target on the way has a `..` after a name.
        let read_differently: [Row; 4] = [
            ("below-a-file", "file.txt/further/../down", Some("file.txt")),
            (
                "past-a-file-and-back",
                "a/to-top/file.txt/../file.txt",
                Some("a/to-top"),
            ),
            (
                "past-a-too-long-name-and-back",
                "a/to-top/@/../file.txt",
                Some("a/to-top"),
            ),
            ("through", "a/to-c/../file.txt", Some("a/to-c")),
        ];
        let out: [Row; 14] = [
            ("up", "../outside", None),
            (
                "up-past-a-missing-name",
                "nowhere/../../outside",
                Some("nowhere"),
            ),
            ("a/b/up", "../../../outside", None),
            ("out-and-back", "../checkout/file.txt", None),
            // Only as the system follows it: by its text it is `a/outside`.
            ("text-stays-inside", "a/to-top/../outside", Some("a/to-top")),
            (
                "loop-by-way-of-outside",
                "../checkout/loop-by-way-of-outside",
                None,
            ),
            ("second-link", "away/theirs.txt", None),
            ("root", "/", None),
            // The system does not go on from a file or from a name it refuses, but some programs do.
            ("past-a-file", "file.txt/../../outside", Some("file.txt")),
            ("past-a-name-that-is-too-long", "@/../../outside", Some("@")),
            // By their text the rest stay inside.
            (
                "past-a-file-after-a-link",
                "a/to-top/file.txt/../../outside",
                Some("a/to-top"),
            ),
            (
                "below-a-file-after-a-link",
                "a/to-top/file.txt/further/../../../outside",
                Some("a/to-top"),
            ),
            (
                "past-a-linked-file-after-a-link",
                "a/to-top/to-file/../../outside",
                Some("a/to-top"),
            ),
            (
                "past-a-too-long-name-after-a-link",
                "a/to-top/@/../../outside",
                Some("a/to-top"),
            ),
        ];
        let out_by_text: [Row; 1] = [("second-link-by-text", "up-past-a-link/theirs.txt", None)];

        let too_long = "n".repeat(300);
        // The links of `rows` are there together, and for no other row.
        let check = |rows: &[Row], summary: Option<&str>, sentence: Option<&str>| {
            for &(link, target, _) in rows {
                let target = target.replace('@', &too_long);
                link_directory(Path::new(&target), &checkout.join(link));
            }
            for &(link, target, changed) in rows {
                let changed = changed.unwrap_or(link);
                let failed = found(&checkout, &paths(&[&changed.replace('@', &too_long)]));
                let row = format!("{link} -> {target}, changed: {changed}");
                assert_eq!(
                    failed.as_ref().map(|failed| failed.summary.as_str()),
                    summary
                        .map(|summary| format!(
                            "not run, because with this change a link {summary} its checkout: \
                             \"{link}\""
                        ))
                        .as_deref(),
                    "{row}"
                );
                for told in [BY_TEXT, BY_STEP_UP] {
                    assert_eq!(
                        failed
                            .as_ref()
                            .is_some_and(|failed| failed.log_tail.contains(told)),
                        sentence == Some(told),
                        "{row}: {told}"
                    );
                }
            }
            for (link, ..) in rows {
                unlink_directory(&checkout.join(link));
            }
        };
        for (rows, summary, sentence) in [
            (&inside[..], None, None),
            (
                &read_differently[..],
                Some("is not sure to stay in"),
                Some(BY_STEP_UP),
            ),
            (&out[..], Some("leads out of"), None),
            (&out_by_text[..], Some("leads out of"), Some(BY_TEXT)),
        ] {
            for row in rows {
                check(std::slice::from_ref(row), summary, sentence);
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_way_that_goes_round_in_a_loop_and_then_up_counts() {
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-loop-then-up");
        create_dir(&checkout.join("a/b"));
        create_dir(&checkout.join("c/d"));
        for (link, target) in [
            ("loop", "loop"),
            ("a/to-top", ".."),
            ("a/b/back", "../../round"),
            ("round", "a/b/back"),
            ("a/b/one", "../../c/d/two"),
            ("c/d/two", "../../a/b/one"),
            ("c/d/up", "../.."),
            ("a/b/past-two-depths", "back/../../outside"),
            ("past-a-loop", "a/to-top/loop/../../outside"),
            ("past-one-depth", "a/b/one/../up/../outside"),
            ("stays-inside", "loop/../file.txt"),
        ] {
            link_directory(Path::new(target), &checkout.join(link));
        }

        let assert_by_loop = |failed: &GateFailure, row: &str| {
            assert!(
                failed
                    .log_tail
                    .ends_with(&format!(" on its way. {BY_LOOP} {BY_OPERATOR}")),
                "{row}: {failed:?}"
            );
            assert_eq!(
                failed.log_tail.matches(BY_LOOP).count(),
                1,
                "{row}: {failed:?}"
            );
        };
        let by_two = r#" (the change altered "c/d/two", on its way)"#;
        for (changed, edited, by_two) in [
            // The change added this link.
            ("c/d/up", &[][..], ""),
            // It altered the link.
            ("c/d/up", &["c/d/up"], ""),
            ("c/d/two", &["c/d/two"], by_two),
            ("file.txt", &["file.txt"], ""),
        ] {
            let row = format!("{changed}, edited: {edited:?}");
            let failed = found_edited(&checkout, &paths(&[changed]), edited)
                .unwrap_or_else(|| panic!("{row}: nine links count"));
            assert_eq!(
                list_in(&failed),
                [
                    r#""a/b/back" -> "../../round""#,
                    &format!(r#""a/b/one" -> "../../c/d/two"{by_two}"#),
                    r#""a/b/past-two-depths" -> "back/../../outside""#,
                    r#""c/d/two" -> "../../a/b/one""#,
                    r#""loop" -> "loop""#,
                    r#""past-a-loop" -> "a/to-top/loop/../../outside""#,
                    &format!(r#""past-one-depth" -> "a/b/one/../up/../outside"{by_two}"#),
                    r#""round" -> "a/b/back""#,
                    r#""stays-inside" -> "loop/../file.txt""#,
                ],
                "{row}"
            );
            assert_by_loop(&failed, &row);
        }

        // The sentence stands between the one about 64 links and the one about a `..` after a name,
        // which the one about the list follows.
        for number in 0..=64 {
            link_directory(
                Path::new(&format!("link-{:02}", number + 1)),
                &checkout.join(format!("link-{number:02}")),
            );
        }
        let failed = found(&checkout, &PathSet::RepoWide).expect("ten links count");
        assert_eq!(list_in(&failed).len(), 10, "{failed:?}");
        let between = format!(
            " but some programs do. {BY_LOOP} {BY_STEP_UP} The change holds a file whose name has "
        );
        assert!(failed.log_tail.contains(&between), "{failed:?}");

        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-loop-then-up-more");
        create_dir(&checkout.join("a/b"));
        create_dir(&checkout.join("c/d"));
        for (link, target) in [
            ("loop", "loop"),
            ("below", "loop/further"),
            ("alone", "alone"),
            ("m", "a/b"),
            ("p", "alone/.."),
            ("python", "p/m/../../outside"),
            ("a/b/one", "../../c/d/two"),
            ("c/d/two", "../../a/b/one"),
            ("a/to-ring", "b/one"),
            ("c/to-loop", "../loop"),
        ] {
            link_directory(Path::new(target), &checkout.join(link));
        }
        let by_alone = r#" (the change altered "alone", on its way)"#;
        for (changed, edited, by_alone) in [
            // The change added this link.
            ("alone", &[][..], by_alone),
            ("file.txt", &["file.txt"], ""),
        ] {
            let row = format!("{changed}, edited: {edited:?}");
            let failed = found_edited(&checkout, &paths(&[changed]), edited)
                .unwrap_or_else(|| panic!("{row}: all links but `m` count"));
            assert_eq!(
                list_in(&failed),
                [
                    r#""a/b/one" -> "../../c/d/two""#,
                    r#""a/to-ring" -> "b/one""#,
                    r#""alone" -> "alone""#,
                    r#""below" -> "loop/further""#,
                    r#""c/d/two" -> "../../a/b/one""#,
                    r#""c/to-loop" -> "../loop""#,
                    r#""loop" -> "loop""#,
                    &format!(r#""p" -> "alone/.."{by_alone}"#),
                    &format!(r#""python" -> "p/m/../../outside"{by_alone}"#),
                ],
                "{row}"
            );
            assert_by_loop(&failed, &row);
        }
    }

    // Python's `realpath` goes to `/tmp/outside` by `packages`: it leaves the loop there and takes
    // what comes after the two slashes for a path from the root.
    #[cfg(unix)]
    #[test]
    fn a_link_that_goes_round_in_a_loop_counts() {
        // A folder if there is one, the links and the list when the change added the first of them.
        let trees = [
            (
                None,
                &[("loop", "loop"), ("below", "loop/further")][..],
                &[
                    r#""below" -> "loop/further" (the change altered "loop", on its way)"#,
                    r#""loop" -> "loop""#,
                ][..],
            ),
            (
                None,
                &[("round-1", "round-2"), ("round-2", "round-1")],
                &[
                    r#""round-1" -> "round-2""#,
                    r#""round-2" -> "round-1" (the change altered "round-1", on its way)"#,
                ],
            ),
            (
                Some("a/b"),
                &[("round", "a/b/back"), ("a/b/back", "../../round")],
                &[
                    r#""a/b/back" -> "../../round" (the change altered "round", on its way)"#,
                    r#""round" -> "a/b/back""#,
                ],
            ),
            (
                None,
                &[("packages", "packages//tmp/outside")],
                &[r#""packages" -> "packages//tmp/outside""#],
            ),
            (None, &[("a", "a//")], &[r#""a" -> "a//""#]),
            (
                Some("sub"),
                &[("sub/a", "../sub/a//")],
                &[r#""sub/a" -> "../sub/a//""#],
            ),
            (
                None,
                &[
                    ("chained", "mid//tmp/outside"),
                    ("mid", "loop"),
                    ("loop", "loop"),
                ],
                &[
                    r#""chained" -> "mid//tmp/outside""#,
                    r#""loop" -> "loop""#,
                    r#""mid" -> "loop""#,
                ],
            ),
        ];

        // Each case that is wrong is told, not only the first one.
        let mut wrong = Vec::new();
        for (folder, links, lines) in trees {
            let (_tree, checkout, _outside) = checkout_beside_a_folder("links-in-a-loop");
            if let Some(folder) = folder {
                create_dir(&checkout.join(folder));
            }
            for (link, target) in links {
                link_directory(Path::new(target), &checkout.join(link));
            }

            let added = links[0].0;
            let on_its_way = format!(r#" (the change altered "{added}", on its way)"#);
            let without: Vec<&str> = lines
                .iter()
                .map(|line| line.strip_suffix(on_its_way.as_str()).unwrap_or(line))
                .collect();
            for (changed, edited, expected) in [
                (added, &[][..], lines),
                ("file.txt", &["file.txt"], &without),
            ] {
                let failed = found_edited(&checkout, &paths(&[changed]), edited);
                let right = failed.as_ref().is_some_and(|failed| {
                    list_in(failed) == expected
                        && failed
                            .log_tail
                            .ends_with(&format!(" on its way. {BY_LOOP} {BY_OPERATOR}"))
                        && failed.log_tail.matches(BY_LOOP).count() == 1
                });
                if !right {
                    wrong.push(format!(
                        "{links:?}, {changed} changed: not {expected:?} but {failed:?}"
                    ));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    // A program that takes one link of such a loop as a plain name can go up from there, though no
    // `..` is ahead where the walk meets a link again.
    #[cfg(unix)]
    #[test]
    fn a_loop_that_a_program_can_leave_upwards_counts() {
        // A folder, the file in it if there is one, the links, the path that changed and the list.
        let trees = [
            (
                "p/q",
                Some("p/q/keep"),
                &[
                    ("Y", "."),
                    ("Z", "p/q"),
                    ("O", "Y/Z/../../C"),
                    ("n1", "C"),
                    ("C", "O"),
                ][..],
                "C",
                &[
                    r#""C" -> "O""#,
                    r#""O" -> "Y/Z/../../C" (the change altered "C", on its way)"#,
                    r#""n1" -> "C" (the change altered "C", on its way)"#,
                ][..],
            ),
            (
                "c",
                Some("c/keep"),
                &[("a", "b/../../../a"), ("b", "c/a/../a/a"), ("s1", "a")],
                // It is not there any more.
                "c/a",
                &[
                    r#""a" -> "b/../../../a" (the change altered "c/a", on its way)"#,
                    // It has an end, but its target has a `..` after a name.
                    r#""b" -> "c/a/../a/a" (the change altered "c/a", on its way)"#,
                    r#""s1" -> "a" (the change altered "c/a", on its way)"#,
                ],
            ),
            (
                "a/a",
                None,
                &[
                    ("c", "a/.."),
                    ("a/a/c", "../../c/b/../../a"),
                    ("b", "a/a"),
                    ("s1", "a/b"),
                    ("a/b", "a/c/b"),
                ],
                "a/b",
                &[
                    r#""a/b" -> "a/c/b""#,
                    r#""s1" -> "a/b" (the change altered "a/b", on its way)"#,
                ],
            ),
            (
                "sub/dir",
                None,
                &[
                    ("L", "Y/Z"),
                    ("Y", "sub/dir"),
                    ("sub/dir/Z", "../../L"),
                    ("s1", "L"),
                ],
                "L",
                &[
                    r#""L" -> "Y/Z""#,
                    r#""s1" -> "L" (the change altered "L", on its way)"#,
                    r#""sub/dir/Z" -> "../../L" (the change altered "L", on its way)"#,
                ],
            ),
        ];

        // Each case that is wrong is told, not only the first one.
        let mut wrong = Vec::new();
        for (folder, file, links, changed, lines) in trees {
            let (_tree, checkout, _outside) = checkout_beside_a_folder("links-loop-left-upwards");
            create_dir(&checkout.join(folder));
            if let Some(file) = file {
                write_file(&checkout.join(file), b"left alone\n");
            }
            for (link, target) in links {
                link_directory(Path::new(target), &checkout.join(link));
            }

            let on_its_way = format!(r#" (the change altered "{changed}", on its way)"#);
            // `b` of the second tree goes round in no loop.
            let read_differently = |line: &str| line.starts_with(r#""b" -> "c/a/"#);
            let without: Vec<&str> = lines
                .iter()
                .filter(|line| !read_differently(line))
                .map(|line| line.strip_suffix(on_its_way.as_str()).unwrap_or(line))
                .collect();
            for (changed, edited, expected) in [
                (changed, &[][..], lines),
                ("file.txt", &["file.txt"], &without),
            ] {
                let sentences = if expected.iter().any(|line| read_differently(line)) {
                    format!("{BY_LOOP} {BY_STEP_UP}")
                } else {
                    BY_LOOP.to_owned()
                };
                let failed = found_edited(&checkout, &paths(&[changed]), edited);
                let right = failed.as_ref().is_some_and(|failed| {
                    list_in(failed) == expected
                        && failed
                            .log_tail
                            .ends_with(&format!(" on its way. {sentences} {BY_OPERATOR}"))
                        && failed.log_tail.matches(BY_LOOP).count() == 1
                });
                if !right {
                    wrong.push(format!(
                        "{links:?}, {changed} changed: not {expected:?} but {failed:?}"
                    ));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    // `realpath -m` of GNU coreutils 8.32 ends beside the checkout for `s` in both trees.
    #[cfg(unix)]
    #[test]
    fn a_link_met_twice_in_the_same_text_counts() {
        // The system comes to `file.txt` by `s`.
        let with_an_end = (
            "E",
            "k/d/e/k",
            &[
                ("k/k", "d/e"),
                ("k/d/e/N", "../../M"),
                ("k/M", "k/k/N"),
                ("k/d/e/k/N", "../../../../file.txt"),
                ("s", "k/k/N"),
                // The same with something still to come after each target.
                ("t", "k/k/N/further"),
                // The system comes to nothing by this one, and 8.32 too. The walk by the text comes
                // to `s`.
                ("down", "deep/er"),
                ("by-text", "down/../s"),
            ][..],
        );
        // The system leaves the checkout by `s`.
        let that_leaves = (
            "F",
            "k/p/p/k",
            &[
                ("k/p/k", "."),
                ("k/p/M", "k/p/k/M"),
                ("k/p/p/k/M", "../../../../../outside"),
                ("s", "k/p/k/M"),
            ][..],
        );
        let by_itself = [r#""s" -> "k/k/N""#, r#""t" -> "k/k/N/further""#];
        let by_another = [
            r#""s" -> "k/k/N" (the change altered "k/M", on its way)"#,
            r#""t" -> "k/k/N/further" (the change altered "k/M", on its way)"#,
        ];
        for ((tree, folder, links), cases) in [
            (
                with_an_end,
                &[
                    ("s", &[][..], &by_itself[..]),
                    ("file.txt", &["file.txt"], &by_itself),
                    ("k/M", &[], &by_another),
                ][..],
            ),
            (that_leaves, &[("s", &[], &[r#""s" -> "k/p/k/M""#])]),
        ] {
            let (_tree, checkout, _outside) = checkout_beside_a_folder("links-met-twice");
            create_dir(&checkout.join(folder));
            create_dir(&checkout.join("deep/er"));
            for (link, target) in links {
                link_directory(Path::new(target), &checkout.join(link));
            }
            for &(changed, edited, expected) in cases {
                let row = format!("{tree}, changed: {changed}, edited: {edited:?}");
                let failed = found_edited(&checkout, &paths(&[changed]), edited)
                    .unwrap_or_else(|| panic!("{row}: a link counts"));
                assert_eq!(list_in(&failed), expected, "{row}");
                assert!(
                    failed
                        .log_tail
                        .ends_with(&format!(" on its way. {BY_MISREAD} {BY_OPERATOR}")),
                    "{row}: {failed:?}"
                );
                assert_eq!(
                    failed.log_tail.matches(BY_MISREAD).count(),
                    1,
                    "{row}: {failed:?}"
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_met_twice_in_other_texts_does_not_count() {
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-other-texts");
        write_file(&checkout.join("docs/v2/home.html"), b"left alone\n");
        // The last one meets `docs/current` twice, each time with something else still to come.
        let links = [
            ("docs/current", "v2"),
            ("docs/v2/index.html", "../current/home.html"),
            ("docs/latest", "current/index.html"),
        ];
        for (link, target) in links {
            link_directory(Path::new(target), &checkout.join(link));
        }
        for changed in [paths(&links.map(|(link, _)| link)), PathSet::RepoWide] {
            let failed = found(&checkout, &changed);
            assert!(failed.is_none(), "{changed:?}: {failed:?}");
        }

        // `start` meets `lib/lib` twice, the second time in the text of `lib/pick`. Only the exact
        // text of the first time makes 8.32 go wrong.
        for (pick, counts) in [
            ("lib/lib/./next", false),
            ("lib/lib//next", false),
            ("lib/lib/next/", false),
            ("v/../lib/lib/next", false),
            ("lib/lib/next", true),
        ] {
            let (_tree, checkout, _outside) = checkout_beside_a_folder("links-other-spelling");
            make_each(
                &checkout,
                &[
                    ("start", Some("lib/lib/next")),
                    ("lib/lib", Some("v")),
                    ("lib/v/next", Some("../pick")),
                    ("lib/pick", Some(pick)),
                    ("lib/v/lib/next", None),
                ],
            );
            let failed = found_edited(&checkout, &paths(&["file.txt"]), &["file.txt"]);
            let listed = failed.as_ref().map(list_in).unwrap_or_default();
            let expected: &[&str] = if counts {
                &[r#""start" -> "lib/lib/next""#]
            } else {
                &[]
            };
            assert_eq!(listed, expected, "{pick}: {failed:?}");
        }
    }

    #[test]
    fn a_text_is_read_as_it_is_written() {
        for (text, from, end) in [
            ("", 0, 0),
            ("a/b", 0, 1),
            ("a/b", 1, 3),
            ("a/./b", 1, 5),
            ("a//b", 1, 4),
            ("./a", 0, 3),
            ("a/", 1, 2),
            ("a/..", 1, 4),
        ] {
            assert_eq!(end_of_step(text.as_bytes(), from), end, "{text:?}, {from}");
        }
        let with_a_backslash = if cfg!(windows) { "a/b" } else { r"a\b" };
        for (target, text) in [
            ("a/./b", "a/./b"),
            ("a//b", "a//b"),
            ("a/", "a/"),
            (r"a\b", with_a_backslash),
        ] {
            assert_eq!(text_of(Path::new(target)), text.as_bytes(), "{target:?}");
        }
    }

    #[test]
    fn a_link_met_under_another_spelling_counts() {
        let (_tree, checkout, outside) = checkout_beside_a_folder("links-other-spelling");
        for folder in ["kept", "caf\u{e9}"] {
            write_file(&checkout.join(folder).join("file.txt"), b"left alone\n");
            link_directory(&outside, &checkout.join(folder).join("link"));
        }
        // The last name of both links is listed at the top too, so it alone does not tell that a
        // link is listed.
        write_file(&checkout.join("link"), b"left alone\n");
        let other_case = "Kept/link";
        let other_form = "cafe\u{301}/link";
        let finds = |asked: &str| kind_at(&checkout.join(asked)).is_ok();
        if cfg!(windows) {
            assert!(finds(other_case), "Windows ignores case");
        }
        if cfg!(target_os = "macos") {
            assert!(finds(other_form), "macOS ignores the form of a character");
        }

        let where_found = |asked: &str| finds(asked).then_some(Reason::Misread);
        // The asked link, the entry that is not listed if there is one, and the reason.
        for (asked, unlisted, reason) in [
            ("kept/link", None, None),
            ("caf\u{e9}/link", None, None),
            (other_case, None, where_found(other_case)),
            (other_form, None, where_found(other_form)),
            ("kept/link", Some("kept/link"), Some(Reason::Misread)),
            ("kept/file.txt", Some("kept/file.txt"), None),
        ] {
            let row = format!("{asked:?}, not listed: {unlisted:?}");
            let mut entries = entries_in(&checkout).expect("the checkout is read");
            if let Some(unlisted) = unlisted {
                let taken_out = entries.remove(OsStr::new(unlisted));
                assert!(taken_out.is_some(), "{row}: it was listed");
            }
            let names = Names::new(
                &paths(&[]),
                &[],
                entries,
                finds_in(&checkout, cfg!(windows)),
            )
            .expect("nothing was taken away, so nothing is looked up");
            for way in [Way::System, Way::Text] {
                let answer = way_out(&checkout, Path::new(asked), &names, way, cfg!(windows))
                    .unwrap_or_else(|error| panic!("{row}, {way:?}: {error}"));
                assert_eq!(
                    answer.map(|way_out| way_out.reason),
                    reason,
                    "{row}, {way:?}"
                );
            }
        }
    }

    // `realpath -m` of GNU coreutils 8.32 goes wrong on the way of `s` where the system finds the
    // second spelling.
    #[cfg(unix)]
    #[test]
    fn a_link_met_under_two_spellings_counts() {
        for (first, second) in [("k", "K"), ("\u{e9}", "e\u{301}")] {
            let (_tree, checkout, _outside) = checkout_beside_a_folder("links-two-spellings");
            create_dir(&checkout.join(format!("{first}/d/e/{first}")));
            let to_second = format!("{first}/d/e/N");
            for (link, target) in [
                (format!("{first}/{first}"), "d/e".to_owned()),
                (to_second.clone(), format!("../../../{second}/M")),
                (format!("{first}/M"), format!("{first}/{first}/N")),
                (
                    format!("{first}/d/e/{first}/N"),
                    "../../../../file.txt".to_owned(),
                ),
                ("s".to_owned(), format!("{first}/{first}/N")),
            ] {
                link_directory(Path::new(&target), &checkout.join(link));
            }

            let row = format!("{first:?} and {second:?}");
            let failed = found_edited(&checkout, &paths(&["file.txt"]), &["file.txt"]);
            if kind_at(&checkout.join(second)).is_err() {
                assert!(failed.is_none(), "{row}: {failed:?}");
                continue;
            }
            let failed = failed.unwrap_or_else(|| panic!("{row}: two links count"));
            let mut links = [to_second.as_str(), "s"];
            links.sort_unstable();
            let untold = format!(
                " (whether the change altered {}, on its way, cannot be told)",
                shown(OsStr::new(second))
            );
            assert_eq!(
                list_in(&failed),
                links.map(|link| format!("{}{untold}", line_of(&checkout, link))),
                "{row}"
            );
            assert!(
                failed
                    .log_tail
                    .ends_with(&format!(" on its way. {BY_MISREAD} {BY_OPERATOR}")),
                "{row}: {failed:?}"
            );
            assert_eq!(
                failed.log_tail.matches(BY_MISREAD).count(),
                1,
                "{row}: {failed:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_with_long_targets_on_its_way_counts() {
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-long-targets");
        create_dir(&checkout.join("k/d/e/k"));
        let first = "./".repeat(50);
        let rest = "/x".repeat(TARGET_BYTES / 2 - 40);
        for (link, target) in [
            ("k/k", "d/e".to_owned()),
            ("k/d/e/N", format!("../../M{rest}")),
            ("k/M", format!("{first}k/k/N")),
            ("k/d/e/k/N", "../../../../file.txt".to_owned()),
            ("s", format!("{first}k/k/N")),
        ] {
            link_directory(Path::new(&target), &checkout.join(link));
        }
        for (changed, edited) in [("s", &[][..]), ("file.txt", &["file.txt"])] {
            let failed = found_edited(&checkout, &paths(&[changed]), edited)
                .unwrap_or_else(|| panic!("{changed}: two links count"));
            assert_eq!(
                list_in(&failed),
                ["k/d/e/N", "s"].map(|link| line_of(&checkout, link)),
                "{changed}"
            );
            assert!(
                failed
                    .log_tail
                    .ends_with(&format!(" on its way. {BY_MISREAD} {BY_OPERATOR}")),
                "{changed}: {failed:?}"
            );
            assert_eq!(
                failed.log_tail.matches(BY_MISREAD).count(),
                1,
                "{changed}: {failed:?}"
            );
        }

        // The targets on the way of `exact` have as many bytes as they can have in all, and those
        // of `over` two more.
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-long-targets-limit");
        let long = format!("{}x", "x/".repeat((TARGET_BYTES - 5) / 2));
        for (link, target) in [
            ("long", long.as_str()),
            ("exact", "long"),
            ("over", "./long"),
        ] {
            link_directory(Path::new(target), &checkout.join(link));
        }
        let failed = found_edited(&checkout, &paths(&["file.txt"]), &["file.txt"])
            .expect("one link has too long targets on its way");
        assert_eq!(list_in(&failed), [line_of(&checkout, "over")]);
    }

    // Not every other system takes a target as long as this one.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_long_target_below_a_missing_name_is_no_error() {
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-long-target");
        link_directory(Path::new(&"a/".repeat(2_040)), &checkout.join("long"));
        for changed in ["long", "file.txt"] {
            let failed = found(&checkout, &paths(&[changed]));
            assert!(failed.is_none(), "{changed}: {failed:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_worker_reads_once_that_a_target_is_also_read_by_its_text() {
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-by-text");
        create_dir(&checkout.join("a/b"));
        for (link, target) in [
            ("to-b", "a/b"),
            ("by-text", "to-b/../../outside"),
            ("one", "by-text"),
            ("other", "by-text/theirs.txt"),
            ("up", "../outside"),
        ] {
            link_directory(Path::new(target), &checkout.join(link));
        }

        let failed = found(&checkout, &PathSet::RepoWide).expect("four links count");
        assert_eq!(
            list_in(&failed),
            [
                r#""by-text" -> "to-b/../../outside""#,
                r#""one" -> "by-text""#,
                r#""other" -> "by-text/theirs.txt""#,
                r#""up" -> "../outside""#,
            ]
        );
        assert_eq!(failed.log_tail.matches(BY_TEXT).count(), 1, "{failed:?}");
        let between =
            format!(" on its way. {BY_TEXT} {BY_STEP_UP} The change holds a file whose name has ");
        assert!(failed.log_tail.contains(&between), "{failed:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_that_takes_too_many_links_counts() {
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-too-many");
        let link = |name: &str, target: &str| {
            link_directory(Path::new(target), &checkout.join(name));
        };
        // 65 links from the first one on, and 64 from the second.
        for number in 0..64 {
            link(
                &format!("link-{number:02}"),
                &format!("link-{:02}", number + 1),
            );
        }
        link("link-64", "file.txt");
        // One link met again and again, each time after it is done.
        link("same", ".");
        link("often", &format!("{}file.txt", "same/".repeat(64)));
        // Each takes twice the links of the one before and itself: 63 by `twice-6`, then 127.
        link("twice-1", ".");
        for number in 2..=7 {
            let before = number - 1;
            link(
                &format!("twice-{number}"),
                &format!("twice-{before}/twice-{before}"),
            );
        }
        link("way-out", "twice-7/../outside");

        let failed = found(&checkout, &paths(&["file.txt"])).expect("four links take too many");
        assert_eq!(
            list_in(&failed),
            ["link-00", "often", "twice-7", "way-out"].map(|link| line_of(&checkout, link))
        );
        assert!(
            failed
                .log_tail
                .ends_with(&format!(" on its way. {BY_LIMIT} {BY_OPERATOR}")),
            "{failed:?}"
        );
        assert_eq!(failed.log_tail.matches(BY_LIMIT).count(), 1, "{failed:?}");

        // A name on the way that the change altered is told.
        let failed = found(&checkout, &paths(&["link-10"])).expect("four links take too many");
        assert_eq!(
            list_in(&failed).first().copied(),
            Some(r#""link-00" -> "link-01" (the change altered "link-10", on its way)"#)
        );

        // The sentence stands between the one about the second way and the one about a `..` after a
        // name, which the one about the list follows.
        create_dir(&checkout.join("a/b"));
        link("to-b", "a/b");
        link("by-text", "to-b/../../outside");
        link("to-by-text", "by-text");
        let failed = found(&checkout, &PathSet::RepoWide).expect("six links count");
        let between =
            format!(" {BY_TEXT} {BY_LIMIT} {BY_STEP_UP} The change holds a file whose name has ");
        assert!(failed.log_tail.contains(&between), "{failed:?}");
    }

    // A target counts from the folder its link stands in: a correct link is not refused for a
    // shorter path to it, and the same target in another folder can lead out.
    #[cfg(unix)]
    #[test]
    fn a_link_is_read_from_the_folder_it_stands_in() {
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-own-folder");
        for folder in ["assets/img", "dist", "docs/versions/v2"] {
            create_dir(&checkout.join(folder));
        }
        let to_img = Path::new("../../../assets/img");
        link_directory(Path::new("versions/v2"), &checkout.join("docs/current"));
        link_directory(to_img, &checkout.join("docs/versions/v2/img"));
        for changed in [
            &["docs/current", "docs/versions/v2/img"][..],
            &["docs/versions/v2/img"],
            &["docs/current"],
        ] {
            let failed = found(&checkout, &paths(changed));
            assert!(failed.is_none(), "{changed:?}: {failed:?}");
        }

        link_directory(to_img, &checkout.join("dist/img"));
        let failed = found(&checkout, &paths(&["dist/img"])).expect("the link in `dist` leads out");
        assert_eq!(list_in(&failed), [r#""dist/img" -> "../../../assets/img""#]);
    }

    #[test]
    fn a_name_in_another_case_counts_where_the_file_system_finds_it() {
        let (_tree, checkout, outside) = checkout_beside_a_folder("links-other-case");
        link_directory(&outside, &checkout.join("Packages"));
        // Git lists no name with a slash at its end. It is here for the systems that tell case
        // apart: they find the link by it, so the sentence is read there too.
        for changed in ["packages", "Packages/"] {
            let finds = fs::symlink_metadata(checkout.join(changed)).is_ok();
            let failed = found(&checkout, &paths(&[changed]));
            assert_eq!(failed.is_some(), finds, "{changed}: {failed:?}");
            let Some(failed) = failed else {
                continue;
            };
            let sentence = format!(
                " on its way. The change names \"{changed}\", and this file system can have that \
                 entry under another spelling, so which links the change altered cannot be told, \
                 and each of them counts as altered. Give it one spelling throughout, or put it \
                 back if it was there before. {BY_OPERATOR}"
            );
            assert!(failed.log_tail.ends_with(&sentence), "{failed:?}");
        }
    }

    // Only the first of these names brings the 40 folders; each other one meets the innermost.
    #[test]
    fn the_folders_of_many_names_are_taken_once() {
        let deep = vec!["d"; 40].join("/");
        let taken = Cell::new(0);
        let mut folders = BTreeSet::new();
        for number in 0..500 {
            let name = OsString::from(format!("{deep}/{number}.txt"));
            let parts = with_its_folders(&name).skip(1);
            add_until_known(&mut folders, parts.inspect(|_| taken.set(taken.get() + 1)));
        }
        assert_eq!(folders.len(), 40);
        assert_eq!(taken.get(), 40 + 499);
    }

    #[test]
    fn a_changed_name_that_is_another_entrys_leaves_no_name_told() {
        let checkout_with = |folder: &str| {
            entries(&[
                (folder, Kind::Folder),
                (&format!("{folder}/new.txt"), Kind::File),
                (&format!("{folder}/old.txt"), Kind::File),
                ("earlier", Kind::Link),
                ("file.txt", Kind::File),
            ])
        };
        // `second` is the name among the changed ones by which the file system finds `listed`
        // too, and what is in it. When it does not, the listed names that count are `known`.
        let check = |folder: &str,
                     changed: &[&str],
                     edited: &[&str],
                     listed: &str,
                     second: &str,
                     known: &[&str]| {
            let checkout = checkout_with(folder);
            let edited = git_paths(edited);
            for finds_second in [true, false] {
                let finds = |name: &OsStr| {
                    let below = Path::new(name).strip_prefix(second);
                    Ok(checkout.contains_key(name)
                        || finds_second
                            && below.is_ok_and(|below| {
                                checkout.contains_key(&slashed(&Path::new(listed).join(below)))
                            }))
                };
                let names = Names::new(&paths(changed), &edited, checkout.clone(), finds)
                    .expect("no lookup fails");
                let case = format!("{changed:?}, {second:?} found: {finds_second}");
                if finds_second {
                    assert_eq!(told(&names), Some(OsStr::new(second)), "{case}");
                    let every: Vec<&OsStr> = checkout.keys().map(OsString::as_os_str).collect();
                    assert_eq!(counting(&names), every, "{case}");
                    let nowhere = names.counts(OsStr::new("nowhere"));
                    assert!(nowhere.expect("no lookup fails"), "{case}");
                } else {
                    assert_eq!(told(&names), None, "{case}");
                    assert_eq!(counting(&names), known, "{case}");
                }
            }
        };
        for (folder, second) in [
            ("packages", "PACKAG~1"),
            ("packages", "Packages"),
            ("packages", "packages."),
            ("caf\u{e9}", "cafe\u{301}"),
        ] {
            let changed = format!("{second}/new.txt");
            check(folder, &[&changed], &[], folder, second, &[]);
        }
        // Two changed paths that are one entry.
        let listed = "packages/new.txt";
        for (changed, first, second) in [
            ("Packages/new.txt", "packages", "Packages"),
            ("packages/NEW.txt", listed, "packages/NEW.txt"),
        ] {
            check(
                "packages",
                &[listed, changed],
                &[],
                first,
                second,
                &[listed],
            );
        }
        // The path that is another entry's name is only edited.
        let second = "packages/NEW.txt";
        check("packages", &[second], &[second], listed, second, &[]);

        // A file took the place of a folder. This file system would find anything.
        let looked_up = RefCell::new(Vec::new());
        let below_a_file = paths(&["file.txt", "file.txt/old.txt", "file.txt/deep/old.txt"]);
        let finds = |name: &OsStr| {
            looked_up.borrow_mut().push(name.to_owned());
            Ok(true)
        };
        let names = Names::new(&below_a_file, &[], checkout_with("packages"), finds)
            .expect("no lookup fails");
        assert_eq!(told(&names), None);
        assert_eq!(*looked_up.borrow(), Vec::<OsString>::new());
        assert_eq!(counting(&names), ["file.txt"]);

        // Listed names, and one that was taken away.
        let checkout = checkout_with("packages");
        let names = Names::new(
            &paths(&["earlier", "gone.txt", "packages/new.txt"]),
            &[],
            checkout.clone(),
            |name: &OsStr| Ok(checkout.contains_key(name)),
        )
        .expect("no lookup fails");
        assert_eq!(told(&names), None);
        assert_eq!(counting(&names), ["earlier", "packages/new.txt"]);
    }

    #[test]
    fn a_name_that_can_be_another_entrys_counts() {
        let checkout = entries(&[
            ("kept", Kind::Folder),
            ("kept/old.txt", Kind::File),
            ("other", Kind::Folder),
            ("other/old.txt", Kind::File),
        ]);
        // What the change took away, a name on a link's way, whether the file system finds
        // something under that name, and whether the name counts.
        let table: &[(&[&str], &str, bool, bool)] = &[
            // The folder that was left alone, by its listed name and by others.
            (&[], "kept", true, false),
            (&["KEPT"], "kept", true, false),
            (&[], "KEPT", true, true),
            (&[], "KEPT~1", true, true),
            (&[], "went", true, true),
            // Nothing is under the name from here on.
            (&[], "gone", false, false),
            // It was taken away.
            (&["gone"], "gone", false, true),
            (&["gone/old.txt"], "gone", false, true),
            (&["gone/old.txt"], "gone/old.txt", false, true),
            // It differs in nothing but the case of ASCII letters.
            (&["gone by.txt"], "Gone BY.txt", false, true),
            (&["kept/gone"], "kept/GONE", false, true),
            // One of the two is not plain.
            (&["g\u{f6}ne"], "went", false, true),
            (&["went"], "g\u{f6}ne", false, true),
            (&["gone~1"], "went", false, true),
            (&["went"], "gone~1", false, true),
            (&["gone:x"], "went", false, true),
            (&["went"], "gone:x", false, true),
            (&["gone."], "went", false, true),
            (&["went"], "gone.", false, true),
            (&["gone "], "went", false, true),
            (&["went"], "gone ", false, true),
            (&["gone\u{1}"], "gone", false, true),
            (&["gone"], "gone\u{7f}", false, true),
            (&["gone\u{200c}"], "gone", false, true),
            // Both are plain: a dot and a space make a name another only at its end.
            (&["gone by.txt"], "went by.txt", false, false),
            // In another folder.
            (&["kept/gone~1"], "other/gone~1", false, false),
            // Several were taken away: one that is not plain stands between two that are, and only
            // its own folder is asked.
            (&["away", "gone~1", "later"], "went", false, true),
            (&["away", "gone~1", "later"], "kept/went", false, false),
            (&["away", "kept/GONE"], "kept/gone", false, true),
            (&["away", "kept/GONE"], "gone", false, false),
        ];
        for &(taken_away, name, found, counts) in table {
            let finds = |asked: &OsStr| Ok(found && asked == name);
            let names = Names::new(&paths(taken_away), &[], checkout.clone(), finds)
                .expect("no lookup fails");
            let row = format!("{taken_away:?}, {name:?} found: {found}");
            assert_eq!(told(&names), None, "{row}");
            let counted = names.counts(OsStr::new(name)).expect("no lookup fails");
            assert_eq!(counted, counts, "{row}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_control_character_counts_only_beside_a_way_out() {
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-control-character");
        make_each(
            &checkout,
            &[
                ("odd\u{1}name", None),
                ("sub/file.txt", None),
                ("inside", Some("file.txt")),
                ("broken", Some("gone.txt")),
                ("packages", Some("../outside")),
                ("to-odd", Some("odd\u{1}name")),
            ],
        );
        for (changed, edited) in [
            ("dir\u{1}", &[][..]),
            ("odd\u{1}name", &[]),
            ("odd\u{1}name", &["odd\u{1}name"]),
        ] {
            let failed = found_edited(&checkout, &paths(&[changed]), edited);
            assert!(failed.is_none(), "{changed:?}, {edited:?}: {failed:?}");
        }

        make_each(&checkout, &[("older", Some("dir/../../outside"))]);
        for (taken_away, counts) in [
            ("dir\u{1}", true),
            ("dir\u{7f}", true),
            ("sub/dir\u{1}", false),
        ] {
            let failed = found(&checkout, &paths(&[taken_away]));
            let listed: Vec<bool> = failed
                .as_ref()
                .map(list_in)
                .unwrap_or_default()
                .iter()
                .map(|line| line.starts_with(&line_of(&checkout, "older")))
                .collect();
            let expected: &[bool] = if counts { &[true] } else { &[] };
            assert_eq!(listed, expected, "{taken_away:?}: {failed:?}");
        }
    }

    #[test]
    fn a_name_no_system_takes_is_no_error() {
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-no-such-name");
        let look = |name: &OsStr| {
            look_at(&checkout, Path::new(name), false, kind_at)
                .unwrap_or_else(|error| panic!("{name:?}: {error}"))
        };
        let with_a_star = if cfg!(windows) {
            LookedAt::NoSuchName
        } else {
            LookedAt::Nothing
        };
        for (name, expected) in [
            ("n".repeat(300), LookedAt::NoSuchName),
            ("nowhere/file.txt".to_owned(), LookedAt::Nothing),
            ("any*.txt".to_owned(), with_a_star),
        ] {
            assert_eq!(look(OsStr::new(&name)), expected, "{name}");
        }

        // macOS refuses this name, and other systems only find nothing.
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt as _;

            let found = look(OsStr::from_bytes(b"\xff"));
            assert!(!matches!(found, LookedAt::Entry(_)), "{found:?}");
        }
    }

    #[test]
    fn a_lookup_that_fails_is_no_missing_name() {
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-failed-lookup");
        let folder = kind_at(&checkout).expect("the checkout is there");
        let refused = if cfg!(windows) {
            [123, 161, 206]
        } else if cfg!(target_os = "macos") {
            [63, 92, 22]
        } else {
            [36, 84, 22]
        };
        assert_eq!(NAME_REFUSED, refused);

        for name in ["gone", "deep/gone"] {
            let look = |number: i32, listed: bool| {
                look_at(&checkout, Path::new(name), listed, |path: &Path| {
                    if path == checkout {
                        Ok(folder)
                    } else {
                        Err(io::Error::from_raw_os_error(number))
                    }
                })
            };
            for number in refused {
                let row = format!("{name}, {number}");
                let found = look(number, false).expect(&row);
                assert_eq!(found, LookedAt::NoSuchName, "{row}");
            }
            // An error of the disk, a refused access, and a drive, a share or a server that cannot
            // be reached on Windows.
            for number in [5, 13, 15, 53, 67] {
                assert_refused_at(
                    look(number, false),
                    &checkout.join(name),
                    &format!("{name}, {number}"),
                );
            }
            assert_eq!(look(2, false).expect(name), LookedAt::Nothing, "{name}");
            assert_refused_at(
                look(2, true),
                &checkout.join(name),
                &format!("{name}, listed"),
            );
        }
    }

    #[test]
    fn a_refused_name_is_looked_up_in_the_checkout() {
        /// Two error numbers that mean "not found" on no system.
        const ONE: Option<i32> = Some(NAME_REFUSED[0]);
        const OTHER: Option<i32> = Some(NAME_REFUSED[1]);

        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-refused-name");
        let folder = kind_at(&checkout).expect("the checkout is there");
        let name = Path::new("deep/refused");
        let in_its_place = checkout.join(name);
        let at_the_top = checkout.join("refused");
        // The error number of the name in its place, the one at the top of the checkout, whether an
        // entry of that name is listed, whether the checkout is refused itself, and whether that
        // makes it a name that no system takes.
        for (case, first, top, listed, checkout_refused, no_such_name) in [
            ("refused in both places", ONE, ONE, false, false, true),
            ("another number at the top", ONE, OTHER, false, false, false),
            ("no numbers", None, None, false, false, false),
            ("a listed entry", ONE, ONE, true, false, false),
            ("a refused checkout", ONE, ONE, false, true, false),
        ] {
            let asked = RefCell::new(Vec::new());
            let lookup = |path: &Path| {
                asked.borrow_mut().push(path.to_path_buf());
                if path == checkout && !checkout_refused {
                    return Ok(folder);
                }
                let number = if path == at_the_top { top } else { first };
                Err(match number {
                    Some(number) => io::Error::from_raw_os_error(number),
                    None => io::Error::other("refused"),
                })
            };
            let found = look_at(&checkout, name, listed, lookup);
            if no_such_name {
                assert_eq!(found.expect(case), LookedAt::NoSuchName, "{case}");
            } else {
                assert_refused_at(found, &in_its_place, case);
            }
            let asked = asked.into_inner();
            assert_eq!(asked.first(), Some(&in_its_place), "{case}");
            assert!(
                asked.iter().all(|path| path.starts_with(&checkout)),
                "{case}: {asked:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_good_name_that_is_too_long_behind_the_checkout_fails_the_change() {
        let tree = scratch("links-long-checkout");
        let short = fs::canonicalize(tree.path()).expect("a path without a link");
        let most = TARGET_BYTES + 1; // `PATH_MAX`, with the zero at its end
        let mut long = short.clone();
        while long.as_os_str().len() < most - 302 {
            long.push("c".repeat(100));
        }
        long.push("c".repeat(most - 101 - long.as_os_str().len()));
        write_file(&long.join("file.txt"), b"in the change\n");

        let (missing, no_such_name) = (Some(LookedAt::Nothing), Some(LookedAt::NoSuchName));
        for (checkout, way, length, expected) in [
            (&short, "", 255, missing),
            (&short, "", 256, no_such_name),
            (&short, "", 257, no_such_name),
            (&short, "d/".repeat(most).as_str(), 255, None),
            (&short, "d/".repeat(most).as_str(), 256, no_such_name),
            (&long, "", 98, missing),
            (&long, "", 99, None),
            (&long, "", 255, None),
            (&long, "", 256, None),
            (&long, "d/", 96, missing),
            (&long, "d/", 97, None),
            (&long, "d/", 99, None),
            (&long, "d/", 256, None),
        ] {
            let case = format!("{} and {length} bytes, {expected:?}", way.len());
            let name = way.to_owned() + &"n".repeat(length);
            let asked = RefCell::new(PathBuf::new());
            let found = look_at(checkout, Path::new(&name), false, |path: &Path| {
                asked.replace(path.to_path_buf());
                kind_at(path)
            });
            let Some(expected) = expected else {
                assert_refused_at(found, &checkout.join(&name), &case);
                continue;
            };
            assert_eq!(found.expect(&case), expected, "{case}");
            if expected == LookedAt::NoSuchName {
                let dots = "./".repeat(128) + if length == 257 { "." } else { "" };
                assert_eq!(asked.take().as_os_str(), short.join(dots).as_os_str());
            }
        }

        let name = "n".repeat(150);
        let expected =
            format!("not run, because a path in its checkout is too long to look at: \"{name}\"");
        let failed = found(&long, &paths(&[&name])).expect("whether it is gone is not known");
        assert_eq!(failed.summary, expected);
        link_directory(Path::new(&name), &long.join("older"));
        let failed = found(&long, &paths(&["file.txt"])).expect("the way is not known");
        assert_eq!(failed.summary, expected);
    }

    // The names of this file system can be longer than a path the system takes.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_path_that_is_too_long_is_an_error_where_its_names_are_not() {
        let checkout = Path::new("/proc/self");
        let name = "n".repeat(300);
        let found = look_at(checkout, Path::new(&name), false, kind_at).expect("no error");
        assert_eq!(found, LookedAt::Nothing, "the name alone is only missing");

        let link = PathBuf::from(format!("{}{name}", "n/".repeat(3_000)));
        let refused = checkout.join(&link);
        // This finds nothing itself, so the error is the one of the walk.
        let names = Names::new(&paths(&[]), &[], Entries::new(), |_: &OsStr| Ok(false))
            .expect("no lookup fails");
        for way in [Way::System, Way::Text] {
            assert_refused_at(
                way_out(checkout, &link, &names, way, cfg!(windows)),
                &refused,
                &format!("way_out, {way:?}"),
            );
        }
        assert_refused_at(
            finds_in(checkout, cfg!(windows))(link.as_os_str()),
            &refused,
            "finds_in",
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_name_that_cannot_be_looked_up_is_an_error() {
        let (tree, real, _outside) = checkout_beside_a_folder("links-refused");
        link_directory(Path::new("loop"), &tree.path().join("loop"));
        let listed = entries(&[("went", Kind::Link)]);
        for (case, checkout) in [
            ("behind a loop", tree.path().join("loop/checkout")),
            ("too long a path", tree.path().join("n/".repeat(65_536))),
        ] {
            let went = checkout.join("went");
            assert_refused_at(
                look_at(&checkout, Path::new("went"), false, kind_at),
                &went,
                &format!("{case}, look_at"),
            );

            let names = Names::new(
                &paths(&[]),
                &[],
                listed.clone(),
                finds_in(&checkout, cfg!(windows)),
            )
            .expect("nothing was taken away, so nothing is looked up");
            for way in [Way::System, Way::Text] {
                assert_refused_at(
                    way_out(&checkout, Path::new("went"), &names, way, cfg!(windows)),
                    &went,
                    &format!("{case}, way_out, {way:?}"),
                );
            }
            let gone = checkout.join("gone");
            assert_refused_at(
                names.counts(OsStr::new("gone")),
                &gone,
                &format!("{case}, counts"),
            );
            assert_refused_at(
                Names::new(
                    &paths(&["gone"]),
                    &[],
                    listed.clone(),
                    finds_in(&checkout, cfg!(windows)),
                ),
                &gone,
                &format!("{case}, new"),
            );
        }

        let file = real.join("file.txt");
        assert_refused_at(target_of(&file), &file, "target_of an ordinary file");
    }

    #[cfg(unix)]
    #[test]
    fn a_path_too_long_to_look_at_fails_the_change() {
        use crate::workspace_manager::fixture::rename;

        let (tree, checkout, _outside) = checkout_beside_a_folder("links-long-path");
        // Each folder goes, with all that is in it by then, to the end of the next one's chain, and
        // the last one into the checkout. So no call here gets a path that is too long.
        let name = "n".repeat(200);
        let chain = Path::new(&name).join(&name).join(&name);
        let folders: Vec<PathBuf> = (1..=8)
            .map(|number| tree.path().join(format!("folder-{number}")))
            .collect();
        for folder in &folders {
            create_dir(&folder.join(&chain));
        }
        let ends = folders
            .iter()
            .skip(1)
            .map(|folder| folder.join(&chain))
            .chain([checkout.clone()]);
        for (folder, end) in folders.iter().zip(ends) {
            rename(folder, &end.join("d"));
        }

        // Two hundred bytes of it, its first quote included.
        let path = format!("\"d/{}\u{2026}", "n".repeat(197));
        for (case, changed, edited) in [
            ("only edited", paths(&["file.txt"]), &["file.txt"][..]),
            ("no list", PathSet::RepoWide, &[]),
        ] {
            let failed = found_edited(&checkout, &changed, edited)
                .unwrap_or_else(|| panic!("{case}: a path is too long"));
            assert_eq!(failed.gate, "check", "{case}");
            assert_eq!(
                failed.summary,
                format!("not run, because a path in its checkout is too long to look at: {path}"),
                "{case}"
            );
            assert_eq!(
                failed.log_tail,
                format!(
                    "Before the first gate every link in its checkout is looked at, to see that \
                     none leads out. With the checkout's own folder in front this path is too long \
                     for the system to look at:\n{path}\nNo gate was run. If this change made the \
                     path, or a link that names it, make it shorter. Leave what was there before \
                     as it is: only the operator can make that shorter."
                ),
                "{case}"
            );
        }

        let long = PathBuf::from("n/".repeat(65_536));
        link_directory(Path::new("loop"), &tree.path().join("loop"));
        let behind_a_loop = tree.path().join("loop/checkout");
        let long_itself = tree.path().join(&long);
        for (case, checkout, error, expected) in [
            (
                "target_of the long name",
                &checkout,
                target_of(&checkout.join(&long)).err(),
                true,
            ),
            (
                "look_at the long name",
                &checkout,
                look_at(&checkout, &long, false, kind_at).err(),
                true,
            ),
            (
                "finds_in, for the long name",
                &checkout,
                finds_in(&checkout, cfg!(windows))(long.as_os_str()).err(),
                true,
            ),
            (
                "look_at a name in a checkout behind a loop",
                &behind_a_loop,
                look_at(&behind_a_loop, Path::new("went"), false, kind_at).err(),
                false,
            ),
            (
                "entries_in a checkout whose own path is too long",
                &long_itself,
                entries_in(&long_itself).err(),
                false,
            ),
        ] {
            let Some(UpstrokeError::Io { path, source }) = error else {
                panic!("{case}: not the error of a path");
            };
            assert_eq!(
                too_long(checkout, &path, &source),
                expected,
                "{case}: {source}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_target_that_is_not_text_is_followed() {
        use std::os::unix::ffi::OsStrExt as _;

        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-target-not-text");
        for (link, target) in [
            ("down", &b"\xff/file.txt"[..]),
            ("up", b"\xff/../../outside"),
        ] {
            link_directory(Path::new(OsStr::from_bytes(target)), &checkout.join(link));
        }
        for changed in ["down", "file.txt"] {
            let failed = found(&checkout, &paths(&[changed]));
            assert!(failed.is_none(), "{changed}: {failed:?}");
        }

        let failed = found(&checkout, &PathSet::RepoWide).expect("the older link leads out");
        assert_eq!(list_in(&failed), [r#""up" -> "\xFF/../../outside""#]);
    }

    // On Windows programs of Cygwin and MSYS follow each link that counts here out of the checkout.
    #[cfg(unix)]
    #[test]
    fn a_name_that_cygwin_reads_as_another_counts() {
        /// An entry, and its target when it is a link and no plain file.
        type Made = (&'static str, Option<&'static str>);
        /// What was there before, what the change adds, and the link that counts.
        type Row = (&'static [Made], Made, Option<&'static str>);

        /// This target stands for the absolute path of the folder outside.
        const OUTSIDE: &str = "OUTSIDE";

        let rows: [Row; 13] = [
            (
                &[("sub/older", Some("bad*link/../../outside"))],
                ("sub/bad\u{f02a}link", Some(".")),
                Some("sub/older"),
            ),
            (
                &[
                    ("sub/keep.txt", None),
                    ("older", Some("sub/bad*link/../../outside")),
                ],
                ("sub/bad\u{f02a}link", Some("..")),
                Some("older"),
            ),
            (
                &[
                    ("sub/keep.txt", None),
                    ("older", Some("sub/bad*dir/l/../../outside")),
                ],
                ("sub/bad\u{f02a}dir/l", Some("..")),
                Some("older"),
            ),
            (
                &[("sub/older", Some("bad./../../outside"))],
                ("sub/bad\u{f02e}", Some(".")),
                Some("sub/older"),
            ),
            (
                &[("sub/older", Some("bad /../../outside"))],
                ("sub/bad\u{f020}", Some(".")),
                Some("sub/older"),
            ),
            (
                &[("sub/older", Some(" bad/../../outside"))],
                ("sub/\u{f020}bad", Some(".")),
                Some("sub/older"),
            ),
            (&[], ("up", Some("\u{f02e}\u{f02e}/outside")), Some("up")),
            (
                &[("sub/older", Some("tool/../../outside"))],
                ("sub/tool.exe", Some(".")),
                Some("sub/older"),
            ),
            (
                &[("sub/older", Some("tool/../../outside"))],
                ("sub/tool.lnk", Some(".")),
                Some("sub/older"),
            ),
            (
                &[("sub/older", Some("tool/../../outside"))],
                ("sub/tool.exe.lnk", Some(".")),
                Some("sub/older"),
            ),
            // Nothing counts in the rest: an older link to an absolute place, a plain file with
            // that name, and a character past the last one these programs use.
            (
                &[("sub/keep.txt", None), ("older", Some(OUTSIDE))],
                ("sub/new.txt", None),
                None,
            ),
            (
                &[("sub/older", Some("tool/../../outside"))],
                ("sub/tool.exe", None),
                None,
            ),
            (
                &[("sub/older", Some("bad\u{f100}x/../../outside"))],
                ("sub/new.txt", None),
                None,
            ),
        ];
        for (number, (before, added, counts)) in (1..).zip(rows) {
            let (_tree, checkout, outside) = checkout_beside_a_folder("links-read-as-another");
            for &(entry, target) in before.iter().chain([&added]) {
                let path = checkout.join(entry);
                let Some(target) = target else {
                    write_file(&path, b"a plain file\n");
                    continue;
                };
                create_dir(path.parent().expect("an entry is in a folder"));
                let target = if target == OUTSIDE {
                    outside.as_path()
                } else {
                    Path::new(target)
                };
                link_directory(target, &path);
            }

            for (case, changed, edited) in [
                ("the entry added", added.0, &[][..]),
                ("file.txt edited", "file.txt", &["file.txt"]),
            ] {
                for on_windows in [true, false] {
                    let row = format!("row {number}, {case}, switch on: {on_windows}");
                    let failed = links_out(
                        "check",
                        &checkout,
                        &paths(&[changed]),
                        &git_paths(edited),
                        on_windows,
                    )
                    .unwrap_or_else(|error| panic!("{row}: {error}"));
                    let Some(link) = counts.filter(|_| on_windows) else {
                        assert!(failed.is_none(), "{row}: {failed:?}");
                        continue;
                    };
                    let failed = failed.unwrap_or_else(|| panic!("{row}: a link counts"));
                    assert_eq!(list_in(&failed), [line_of(&checkout, link)], "{row}");
                    assert!(
                        failed
                            .log_tail
                            .ends_with(&format!(" on its way. {BY_MISREAD} {BY_OPERATOR}")),
                        "{row}: {failed:?}"
                    );
                    assert_eq!(
                        failed.log_tail.matches(BY_MISREAD).count(),
                        1,
                        "{row}: {failed:?}"
                    );
                }
            }
        }
    }

    // Programs of Cygwin and MSYS find `tool.exe` and `tool.lnk` under `tool`. Whether the change
    // took a link away there cannot be told.
    #[cfg(unix)]
    #[test]
    fn a_missing_name_counts_on_windows() {
        let untold = r#" (whether the change altered "tool", on its way, cannot be told)"#;
        // The changed path, whether a file is written there, and what was only edited.
        for (changed, written, edited) in [
            ("tool.exe", false, &[][..]),
            ("tool.exe", true, &[]),
            ("TOOL.EXE", false, &[]),
            ("TOOL.EXE", true, &[]),
            ("tool.exe/new.txt", true, &[]),
            ("tool.lnk", false, &[]),
            ("file.txt", true, &["file.txt"]),
        ] {
            let (_tree, checkout, outside) = checkout_beside_a_folder("links-missing-name");
            make_each(
                &checkout,
                &[
                    ("p/q/keep.txt", None),
                    ("a", Some(".")),
                    ("older", Some("a/tool/../../outside")),
                    ("to-far", Some("tool/../far")),
                    // These two do not count: one stays inside, and nothing is missing on the way
                    // of the other.
                    ("inside", Some("tool/../p")),
                    ("by-itself", Some("p/../../outside")),
                ],
            );
            link_directory(&outside, &checkout.join("far"));
            if written {
                write_file(&checkout.join(changed), b"in the change\n");
            }

            for on_windows in [true, false] {
                let row = format!(
                    "{changed}, written: {written}, edited: {edited:?}, switch on: {on_windows}"
                );
                let failed = found_with_switch(&checkout, changed, edited, on_windows, &row);
                if !on_windows {
                    assert!(failed.is_none(), "{row}: {failed:?}");
                    continue;
                }
                let failed = failed.unwrap_or_else(|| panic!("{row}: two links count"));
                assert_eq!(
                    list_in(&failed),
                    ["older", "to-far"].map(|link| format!("{}{untold}", line_of(&checkout, link))),
                    "{row}"
                );
                assert!(!failed.log_tail.contains(BY_MISREAD), "{row}: {failed:?}");
            }
        }
    }

    // Python's `realpath` on Windows can read `x/A` of the first tree as `outside` beside the
    // checkout.
    #[cfg(unix)]
    #[test]
    fn a_link_behind_a_linked_folder_counts_on_windows() {
        // Four kinds of links do not count: one straight to the link (`straight`), one to a link
        // with no `..` (`no-step-up`), one to a link to its own folder (`dot`), and those of a
        // macOS framework.
        let first = [
            ("a/b/plain.txt", None),
            ("outside/file.txt", None),
            ("x", Some("a/b")),
            ("a/b/A", Some("../../outside")),
            ("a/b/down", Some("plain.txt")),
            ("a/b/here", Some(".")),
            ("s", Some("x/A")),
            ("straight", Some("a/b/A")),
            ("no-step-up", Some("x/down")),
            ("dot", Some("x/here")),
            ("middle", Some("x/A/file.txt")),
            ("named", Some("x/../b/A")),
        ];
        let second = [
            ("x", Some("p/q")),
            ("p/q/keep", None),
            ("p/q/x", Some("../../t")),
            ("p/q/a", Some("../../outside")),
            ("t/b", Some("../a")),
            ("t/d", Some(".")),
            ("s", Some("x/x/b")),
            ("by-dot", Some("x/x/d")),
            ("docs/current", Some("versions/v2")),
            ("docs/versions/v2/img", Some("../../../assets/img")),
            ("assets/img", None),
            ("logo", Some("docs/current/img")),
            ("Foo.framework/Versions/A/Foo", None),
            ("Foo.framework/Versions/A/Headers/foo.h", None),
            ("Foo.framework/Versions/Current", Some("A")),
            ("Foo.framework/Headers", Some("Versions/Current/Headers")),
            ("Foo.framework/Foo", Some("Versions/Current/Foo")),
        ];
        let by_x = r#" (the change altered "x", on its way)"#;
        let by_a = r#" (the change altered "a/b/A", on its way)"#;
        let by_outside =
            r#" (the change added "outside", on its way, or replaced or removed everything in it)"#;
        for (tree, entries, links, cases) in [
            (
                "first tree",
                &first[..],
                ["middle", "named", "s"],
                // The changed path, what was only edited, the entry that is not made, what stands
                // behind each line, and behind that of `named` where the switch is off: there it
                // counts alone, for the `..` in its target.
                &[
                    ("s", &[][..], None, "", None),
                    ("x", &[], None, by_x, Some(by_x)),
                    ("a/b/A", &[], None, by_a, Some(by_a)),
                    (
                        "outside/file.txt",
                        &[],
                        Some("outside/file.txt"),
                        "",
                        Some(by_outside),
                    ),
                    ("file.txt", &["file.txt"], None, "", None),
                ][..],
            ),
            (
                "second tree",
                &second,
                ["by-dot", "logo", "s"],
                &[
                    ("p/q/a", &[], None, "", None),
                    ("file.txt", &["file.txt"], Some("p/q/a"), "", None),
                ],
            ),
        ] {
            for &(changed, edited, not_made, why, named) in cases {
                let (_tree, checkout, _outside) = checkout_beside_a_folder("links-behind-a-folder");
                let made: Vec<(&str, Option<&str>)> = entries
                    .iter()
                    .copied()
                    .filter(|(entry, _)| Some(*entry) != not_made)
                    .collect();
                make_each(&checkout, &made);

                for on_windows in [true, false] {
                    let row = format!(
                        "{tree}, {changed}, edited: {edited:?}, not made: {not_made:?}, switch \
                         on: {on_windows}"
                    );
                    let failed = found_with_switch(&checkout, changed, edited, on_windows, &row);
                    if !on_windows {
                        let expected =
                            named.map(|why| format!("{}{why}", line_of(&checkout, "named")));
                        let listed = failed.as_ref().map(list_in).unwrap_or_default();
                        assert_eq!(listed, expected.as_slice(), "{row}: {failed:?}");
                        continue;
                    }
                    let failed = failed.unwrap_or_else(|| panic!("{row}: three links count"));
                    assert_eq!(
                        list_in(&failed),
                        links.map(|link| format!("{}{why}", line_of(&checkout, link))),
                        "{row}"
                    );
                    assert!(
                        failed
                            .log_tail
                            .ends_with(&format!(" on its way. {BY_MISREAD} {BY_OPERATOR}")),
                        "{row}: {failed:?}"
                    );
                    assert_eq!(
                        failed.log_tail.matches(BY_MISREAD).count(),
                        1,
                        "{row}: {failed:?}"
                    );
                }
            }
        }
    }

    // The rule asks only whether more of the way comes after a link, not where that link leads.
    #[cfg(unix)]
    #[test]
    fn a_link_behind_a_linked_file_counts_on_windows() {
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-behind-a-file");
        make_each(
            &checkout,
            &[
                ("base.txt", None),
                ("d/t", Some("../base.txt")),
                ("d/alias", Some("t")),
                // It has no end, because `base.txt` is a file.
                ("preview", Some("d/alias/notes")),
                // Nothing comes after a link on this way.
                ("shown", Some("d/alias")),
            ],
        );
        for on_windows in [true, false] {
            let row = format!("switch on: {on_windows}");
            let failed = found_with_switch(&checkout, "file.txt", &["file.txt"], on_windows, &row);
            let listed = failed.as_ref().map(list_in).unwrap_or_default();
            let expected: &[&str] = if on_windows {
                &[r#""preview" -> "d/alias/notes""#]
            } else {
                &[]
            };
            assert_eq!(listed, expected, "{row}: {failed:?}");
        }
    }

    // The system comes to `c/z` only by `direct`. By its text `start` comes to it too, and there
    // `m/..` has fallen away.
    #[cfg(unix)]
    #[test]
    fn a_step_up_that_falls_away_by_the_text_does_not_count_on_windows() {
        for (z, counting) in [
            ("m/../n", &["direct"][..]),
            ("../c/n", &["direct", "start"]),
        ] {
            let (_tree, checkout, _outside) = checkout_beside_a_folder("links-shortened-step-up");
            make_each(
                &checkout,
                &[
                    ("c/m/keep.txt", None),
                    ("c/n", None),
                    ("q/b/z", None),
                    ("q/r/keep.txt", None),
                    ("a", Some("q/r")),
                    ("b", Some("c")),
                    ("c/z", Some(z)),
                    ("direct", Some("b/z")),
                    ("start", Some("a/../b/z")),
                ],
            );
            for on_windows in [true, false] {
                let row = format!("{z}, switch on: {on_windows}");
                let failed =
                    found_with_switch(&checkout, "file.txt", &["file.txt"], on_windows, &row);
                let listed = failed.as_ref().map(list_in).unwrap_or_default();
                let expected: Vec<String> = counting
                    .iter()
                    .filter(|_| on_windows)
                    .map(|link| line_of(&checkout, link))
                    .collect();
                assert_eq!(listed, expected, "{row}: {failed:?}");
            }
        }
    }

    // Three links of the operator's. Below a file nothing is looked up.
    #[cfg(unix)]
    #[test]
    fn what_comes_after_the_way_out_is_not_asked() {
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-after-the-way-out");
        make_each(
            &checkout,
            &[
                ("below-a-file", Some("file.txt/gone/../../../outside")),
                ("odd", Some("../outside/bad*name")),
                ("round", Some("../checkout/round")),
            ],
        );
        for on_windows in [true, false] {
            let row = format!("switch on: {on_windows}");
            let failed = found_with_switch(&checkout, "file.txt", &["file.txt"], on_windows, &row);
            assert!(failed.is_none(), "{row}: {failed:?}");
        }
    }

    // The way leaves at the first character of `c/z` and of `long`. No link here is the change's.
    #[cfg(unix)]
    #[test]
    fn a_target_is_read_whole_where_its_link_is_met() {
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-read-whole");
        let long = format!("/{}x", "x/".repeat((TARGET_BYTES - 7) / 2));
        make_each(
            &checkout,
            &[
                ("c/keep.txt", None),
                ("a", Some("c")),
                ("c/z", Some("/gone/../also-gone")),
                ("long", Some(long.as_str())),
                ("over", Some("./long")),
                ("start", Some("a/z")),
            ],
        );
        for (on_windows, counting) in [(true, &["over", "start"][..]), (false, &["over"])] {
            let row = format!("switch on: {on_windows}");
            let failed = found_with_switch(&checkout, "file.txt", &["file.txt"], on_windows, &row);
            let listed = failed.as_ref().map(list_in).unwrap_or_default();
            let expected: Vec<String> = counting
                .iter()
                .map(|link| line_of(&checkout, link))
                .collect();
            assert_eq!(listed, expected, "{row}: {failed:?}");
        }
    }

    #[test]
    fn a_file_only_cygwin_takes_for_a_link_is_told_apart() {
        let names = ["tool.lnk", "tool.LNK", "link"];
        for (attributes, expected) in [
            // The system attribute.
            (0x4, [true, true, true]),
            // Read-only.
            (0x1, [true, true, false]),
            // The one Windows gives a new file, and none.
            (0x20, [false, false, false]),
            (0, [false, false, false]),
        ] {
            assert_eq!(
                names.map(|name| only_cygwin_links(OsStr::new(name), attributes)),
                expected,
                "{names:?}, attributes: {attributes:#x}"
            );
        }
    }

    #[test]
    fn an_entry_with_the_reparse_attribute_is_told_apart() {
        for (attributes, expected) in [
            (0x400, true),
            // With the one of a folder, and with the one Windows gives a new file.
            (0x400 | 0x10, true),
            (0x400 | 0x20, true),
            // None, and those two without it.
            (0, false),
            (0x10, false),
            (0x20, false),
            // The bits next to it.
            (0x200, false),
            (0x800, false),
        ] {
            assert_eq!(
                is_reparse_point(attributes),
                expected,
                "attributes: {attributes:#x}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_file_only_cygwin_takes_for_a_link_stops_the_run() {
        use crate::workspace_manager::fixture::write_file_with_attributes;

        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-only-cygwin");
        let changed = paths(&["file.txt"]);
        write_file_with_attributes(&checkout.join("plain"), b"a plain file\n", 0x80);
        let failed = found(&checkout, &changed);
        assert!(failed.is_none(), "no such file yet: {failed:?}");

        let link = checkout.join("link");
        write_file_with_attributes(&link, b"!<symlink>../outside", 0x4);
        assert_refused_at(
            failure("check", &checkout, &changed, &[]),
            &link,
            "a file with the system attribute",
        );
    }

    // The names are looked up as they are written. Should another entry be found all the same, the
    // run stops.
    #[test]
    fn an_entry_of_another_kind_than_listed_is_an_error() {
        let (_tree, checkout, outside) = checkout_beside_a_folder("links-other-kind");
        create_dir(&checkout.join("folder"));
        link_directory(&outside, &checkout.join("link"));
        for (name, listed, agrees) in [
            ("link", Kind::Link, true),
            ("link", Kind::File, false),
            ("link", Kind::Folder, false),
            ("file.txt", Kind::File, true),
            ("file.txt", Kind::Link, false),
            ("folder", Kind::Submodule, true),
            ("folder", Kind::Link, false),
        ] {
            let names = Names::new(&paths(&[]), &[], entries(&[(name, listed)]), |_: &OsStr| {
                Ok(false)
            })
            .expect("no lookup fails");
            for way in [Way::System, Way::Text] {
                let row = format!("{name}, listed as {listed:?}, {way:?}");
                let answer = way_out(&checkout, Path::new(name), &names, way, cfg!(windows));
                if agrees {
                    assert!(matches!(answer, Ok(None)), "{row}");
                } else {
                    assert_refused_at(answer, &checkout.join(name), &row);
                }
            }
        }
    }

    // A plain path makes and finds `foo` for `foo.`, so each name is made by a rename to the path as
    // it is written.
    #[cfg(windows)]
    #[test]
    fn a_listed_name_is_looked_up_as_it_is_written() {
        use crate::workspace_manager::fixture::rename;

        for (plain, written) in [
            (r"C:\a\foo.", r"\\?\C:\a\foo."),
            (r"\\server\share\a\nul", r"\\?\UNC\server\share\a\nul"),
            (r"\\?\C:\a\foo.", r"\\?\C:\a\foo."),
        ] {
            assert_eq!(
                as_written(Path::new(plain)).as_os_str(),
                OsStr::new(written)
            );
        }

        // A link, a folder with a link in it, and whether a plain path finds `foo` and `bar` there.
        for (link, folder, shadowed) in [
            ("foo.", "bar.", true),
            ("foo ", "bar.", true),
            ("aux", "nul", false),
        ] {
            for beside in [true, false] {
                let row = format!("{link:?}, {folder:?}, neighbours: {beside}");
                let (_tree, checkout, outside) = checkout_beside_a_folder("links-as-written");
                for device in ["aux", "nul"] {
                    let found = look_at(&checkout, Path::new(device), false, kind_at);
                    assert_eq!(found.expect(device), LookedAt::Nothing, "{device}");
                }
                create_dir(&checkout.join("made"));
                link_directory(&outside, &checkout.join("made").join("inner"));
                link_directory(&outside, &checkout.join("made-link"));
                if beside {
                    write_file(&checkout.join("foo"), b"a neighbour\n");
                    write_file(&checkout.join("bar").join("inner"), b"a neighbour\n");
                }
                rename(&checkout.join("made"), &as_written(&checkout.join(folder)));
                rename(
                    &checkout.join("made-link"),
                    &as_written(&checkout.join(link)),
                );
                if beside && shadowed {
                    for name in [checkout.join(link), checkout.join(folder).join("inner")] {
                        let plain = fs::symlink_metadata(&name).expect("a neighbour");
                        assert!(plain.is_file(), "{row}: a plain path finds the neighbour");
                    }
                }

                let older = found_edited(&checkout, &paths(&["file.txt"]), &["file.txt"]);
                assert!(older.is_none(), "{row}: {older:?}");
                for changed in [link.to_owned(), format!("{folder}/inner")] {
                    let failed = found(&checkout, &paths(&[&changed]))
                        .unwrap_or_else(|| panic!("{row}: {changed:?} leads out"));
                    assert_eq!(
                        failed.summary,
                        format!(
                            "not run, because with this change a link leads out of its checkout: {}",
                            shown(OsStr::new(&changed))
                        ),
                        "{row}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_drive_inside_a_target_counts() {
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-drive-inside");
        for target in ["sub/C:foo", "sub/C:", "a/b/C:foo/../../bar"] {
            for way in [Way::System, Way::Text] {
                let other_name = steps_back_from(Path::new(target), way, true)
                    .iter()
                    .any(|step| matches!(step, Step::OtherName));
                assert!(other_name, "{target}, {way:?}");
            }
        }
        // On Windows a lookup of the last one, joined to the checkout, would find a folder outside
        // it.
        for name in ["sub/C:foo", "sub/C:", "C:"] {
            let found = finds_in(&checkout, true)(OsStr::new(name)).expect("no lookup fails");
            assert!(found, "{name}");
        }
    }

    #[test]
    fn a_name_that_windows_refuses_counts() {
        let with_another = (1..=31_u8)
            .map(char::from)
            .chain("\"*:<>?|\u{f000}\u{f0ff}".chars())
            .map(|character| format!("ab{character}c"))
            .chain([" ab", "ab ", "ab."].map(str::to_owned))
            .map(|name| (name, true));
        let with_none = ["a.b", ".hidden", "a b", "ab\u{efff}c", "ab\u{f100}c"]
            .map(|name| (name.to_owned(), false));
        for (name, has_another) in with_another.chain(with_none) {
            let target = format!("sub/{name}");
            for way in [Way::System, Way::Text] {
                for on_windows in [true, false] {
                    let row = format!("{target:?}, {way:?}, switch on: {on_windows}");
                    let steps = steps_back_from(Path::new(&target), way, on_windows);
                    assert_eq!(
                        steps.iter().any(|step| matches!(step, Step::OtherName)),
                        on_windows && has_another,
                        "{row}"
                    );
                    assert!(
                        !steps.iter().any(|step| matches!(step, Step::Away)),
                        "{row}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_changed_name_that_windows_refuses_leaves_no_name_told() {
        let (_tree, checkout, outside) = checkout_beside_a_folder("links-changed-refused-name");
        let folder = checkout.join("sub");
        create_dir(&folder);
        link_directory(&outside, &folder.join("bad\u{f02a}link"));

        // A `git` of MSYS lists the link by this name.
        let failed = found(&checkout, &paths(&["sub/bad*link"]));
        assert_eq!(failed.is_some(), cfg!(windows), "{failed:?}");
        let Some(failed) = failed else {
            return;
        };
        assert_eq!(
            failed.summary,
            format!(
                "not run, because with this change a link leads out of its checkout: {}",
                shown(OsStr::new("sub/bad\u{f02a}link"))
            )
        );
        let sentence = " The change names \"sub/bad*link\", and this file system can have that \
                        entry under another spelling, so which links the change altered cannot be \
                        told";
        assert!(failed.log_tail.contains(sentence), "{failed:?}");
    }

    // Other systems refuse such a name.
    #[cfg(target_os = "linux")]
    #[test]
    fn names_that_are_not_text_are_told_apart() {
        use std::os::unix::ffi::OsStrExt as _;

        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-not-text");
        let target = Path::new("../outside");
        link_directory(target, &checkout.join(OsStr::from_bytes(b"older\xff")));
        let changed = paths(&["older\u{fffd}"]);
        let failed = found(&checkout, &changed);
        assert!(failed.is_none(), "{failed:?}");

        let failed = found(&checkout, &PathSet::RepoWide).expect("the link leads out");
        assert_eq!(list_in(&failed), [r#""older\xFF" -> "../outside""#]);

        link_directory(target, &checkout.join("older\u{fffd}"));
        let failed = found(&checkout, &changed).expect("the link of the changed name leads out");
        assert_eq!(list_in(&failed), ["\"older\u{fffd}\" -> \"../outside\""]);
    }

    #[cfg(unix)]
    #[test]
    fn what_the_worker_is_told_is_bounded_and_one_line_for_each_link() {
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-bounded");
        // As long as a file system takes a name, and of characters that are each shown as six.
        let folder = "\u{1f}".repeat(255);
        write_file(&checkout.join(&folder).join("new.txt"), b"in the change\n");
        let changed = paths(&[&format!("{folder}/new.txt")]);
        let link_each = |firsts: std::ops::RangeInclusive<char>| {
            for first in firsts {
                link_directory(
                    Path::new(&format!("{folder}/../../outside")),
                    &checkout.join(format!("{first}{}", "\u{1f}".repeat(254))),
                );
            }
            found(&checkout, &changed).expect("every link leads out")
        };
        // Two hundred bytes of each name, its first quote and its escapes included.
        let name = |first: &str| -> String {
            format!("\"{first}{}", r"\u{1f}".repeat(255))
                .chars()
                .take(200)
                .chain(['\u{2026}'])
                .collect()
        };
        let way = name("");
        let mut listed: Vec<String> = [
            r"\u{1}", r"\u{2}", r"\u{3}", r"\u{4}", r"\u{5}", r"\u{6}", r"\u{7}", r"\u{8}", r"\t",
            r"\n",
        ]
        .iter()
        .map(|first| {
            format!(
                "{} -> {way} (the change added {way}, on its way, or replaced or removed everything in it)",
                name(first)
            )
        })
        .collect();

        for (firsts, more, last) in [
            ('\u{1}'..='\u{a}', "(and 9 more)", None),
            ('\u{b}'..='\u{d}', "(and 12 more)", Some("and 3 more")),
        ] {
            let failed = link_each(firsts);
            assert_eq!(
                failed.summary,
                format!(
                    "not run, because with this change a link leads out of its checkout: {} {more}",
                    name(r"\u{1}")
                )
            );
            assert!(
                failed.log_tail.len() < crate::gates::FEEDBACK_TAIL_BYTES,
                "{} bytes",
                failed.log_tail.len()
            );
            listed.extend(last.map(str::to_owned));
            let lines: Vec<&str> = failed.log_tail.lines().collect();
            let [first, between @ .., end] = lines.as_slice() else {
                panic!("a list between two sentences: {lines:#?}");
            };
            assert_eq!(
                *first,
                "With this change these links lead out of the checkout:"
            );
            assert_eq!(between, listed);
            assert!(
                end.starts_with("No gate was run: ")
                    && end.ends_with(&format!(" on its way. {BY_OPERATOR}")),
                "{end}"
            );
        }

        // Ten links with long names, at least one for each reason to count, and no list of the
        // changed paths. None of those with short names counts.
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-bounded-reasons");
        create_dir(&checkout.join("a/b"));
        create_dir(&checkout.join("k/d/e/k"));
        create_dir(&checkout.join(&folder));
        let long = |first: char| format!("{first}{}", "\u{1f}".repeat(254));
        for (link, target) in [
            ("to-b", "a/b"),
            ("same", "."),
            ("k/k", "d/e"),
            ("k/d/e/N", "../../M"),
            ("k/M", "k/k/N"),
            ("k/d/e/k/N", "../../../../file.txt"),
        ] {
            link_directory(Path::new(target), &checkout.join(link));
        }
        for (first, target) in [
            // Out as the system follows it.
            ('A', format!("../outside/{folder}")),
            ('B', format!("../outside/{folder}")),
            // A `..` after a name.
            ('C', format!("{folder}/../../outside")),
            ('D', "to-b/../../outside".to_owned()),
            ('E', "same/../file.txt".to_owned()),
            // Out only by the text of a target.
            ('F', long('D')),
            ('G', format!("{}/{folder}", long('D'))),
            // More than 64 links.
            ('H', format!("{}{folder}", "same/".repeat(64))),
            // A link met twice in the same text.
            ('I', format!("k/k/N/{folder}")),
            // A loop.
            ('J', long('J')),
        ] {
            link_directory(Path::new(&target), &checkout.join(long(first)));
        }
        let failed = found(&checkout, &PathSet::RepoWide).expect("ten links count");
        let listed: Vec<String> = ('A'..='J')
            .map(|first| {
                let target = fs::read_link(checkout.join(long(first))).expect("a link");
                format!(
                    "{} -> {}",
                    name(&first.to_string()),
                    shown(target.as_os_str())
                )
            })
            .collect();
        assert_eq!(list_in(&failed), listed);
        for sentence in [
            BY_TEXT,
            BY_LIMIT,
            BY_LOOP,
            BY_MISREAD,
            BY_STEP_UP,
            "The change holds a file whose name has a backslash in it or is not UTF-8, ",
        ] {
            assert!(failed.log_tail.contains(sentence), "{sentence}: {failed:?}");
        }
        assert!(
            failed.log_tail.len() < crate::gates::FEEDBACK_TAIL_BYTES,
            "{} bytes",
            failed.log_tail.len()
        );

        // The name of the link has a line break where the name of the folder has a space.
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-line-break");
        create_dir(&checkout.join("way out"));
        link_directory(
            Path::new("way out/../../outside"),
            &checkout.join("way\nout"),
        );
        for (changed, line) in [
            ("way\nout", r#""way\nout" -> "way out/../../outside""#),
            (
                "way out",
                r#""way\nout" -> "way out/../../outside" (the change altered "way out", on its way)"#,
            ),
        ] {
            let failed = found(&checkout, &paths(&[changed])).expect("the link leads out");
            assert_eq!(list_in(&failed), [line], "{changed:?}");
        }
    }

    // The longest text there is: ten links with long names, each with the longest reason, and
    // behind them one link for each sentence.
    #[cfg(unix)]
    #[test]
    fn every_sentence_fits_behind_ten_long_links() {
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-longest-text");
        create_dir(&checkout.join("a/b"));
        let folder = "\u{1f}".repeat(255);
        let new_file = format!("{folder}/new.txt");
        write_file(&checkout.join(&new_file), b"in the change\n");
        for first in '\u{1}'..='\u{a}' {
            link_directory(
                Path::new(&format!("{folder}/../../outside")),
                &checkout.join(format!("{first}{}", "\u{1f}".repeat(254))),
            );
        }
        let often = format!("{}file.txt", "same/".repeat(64));
        let long = format!("{}x", "x/".repeat((TARGET_BYTES - 5) / 2));
        make_each(
            &checkout,
            &[
                // The change made these two.
                ("down", Some("a/b")),
                ("here", Some(".")),
                // None of these counts.
                ("by-text", Some("to-b/../../outside")),
                ("long", Some(long.as_str())),
                ("same", Some(".")),
                ("to-b", Some("a/b")),
                // One for each sentence.
                ("z-limit", Some(often.as_str())),
                ("z-loop", Some("z-loop")),
                ("z-misread", Some("./long")),
                ("z-step-up", Some("down/../file.txt")),
                ("z-text", Some("here/by-text")),
            ],
        );
        let failed = found(&checkout, &paths(&[new_file.as_str(), "down", "here"]))
            .expect("fifteen links count");
        assert_eq!(list_in(&failed).last().copied(), Some("and 5 more"));
        let sentences = format!(
            " on its way. {BY_TEXT} {BY_LIMIT} {BY_LOOP} {BY_MISREAD} {BY_STEP_UP} {BY_OPERATOR}"
        );
        assert!(failed.log_tail.ends_with(&sentences), "{failed:?}");
        assert!(
            failed.log_tail.len() < crate::gates::FEEDBACK_TAIL_BYTES,
            "{} bytes",
            failed.log_tail.len()
        );
    }
}
