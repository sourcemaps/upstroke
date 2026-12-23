//! Whether a change leads a symbolic link out of the checkout its gates run in.
//!
//! A gate that follows such a link reads or changes files that belong to nobody's change, so the
//! judge asks here before it starts the first one. The answer is about the change: a link that
//! led out before it, with nothing on its way altered, is the operator's own.
//!
//! There are two ways to follow a link, and it has to stay inside the checkout on both. The system
//! takes a target name by name and goes through each link it meets. A program that follows links
//! itself, as Node's `realpathSync` and `require` do, can first shorten a target by its text, where
//! a name and the `..` after it fall away even when the name is a link's. The two can end in
//! different places, and any gate can be such a program.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use crate::error::UpstrokeError;
use crate::gates::GateFailure;
use crate::topology::paths::{GitPath, PathSet};
use crate::util::head;

/// How many links one walk follows, the link it starts at included. A link that takes more counts:
/// see [`WayOut`].
const LINKS_FOLLOWED: usize = 64;

/// How many links the worker is shown. With [`NAME_BYTES`] this keeps the whole text below
/// [`crate::gates::FEEDBACK_TAIL_BYTES`], so nothing has to cut its end off.
const LINKS_LISTED: usize = 10;

/// How many bytes of a name or a target the worker is shown.
const NAME_BYTES: usize = 200;

/// How many letters make a name that no system takes.
const TOO_MANY_LETTERS: usize = 65_536;

/// The failure of `gate`, the first one, when the change leads a link out of `checkout`.
///
/// `changed` is every path the change names. `edited` are those of them that Git marks as modified
/// and names in no other way: they were there before the change, and so were the folders they are
/// in. Such a path is no altered name, but for a link, which can go somewhere else now, and for one
/// that `checkout` does not list under exactly that name.
pub(super) fn failure(
    gate: &str,
    checkout: &Path,
    changed: &PathSet,
    edited: &[GitPath],
) -> Result<Option<GateFailure>, UpstrokeError> {
    let names = Names::new(changed, edited, entries_in(checkout)?, finds_in(checkout))?;
    let mut out = Vec::new();
    for (link, kind) in &names.entries {
        if *kind != Kind::Link {
            continue;
        }
        for way in [Way::System, Way::Text] {
            if let Some(way_out) = way_out(checkout, Path::new(link), &names, way)? {
                out.push((link, way_out));
                break;
            }
        }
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
    let by_text = if out.iter().any(|(_, way_out)| way_out.way == Way::Text) {
        " A link also leads out when it does so once each name and the `..` after it are taken out \
         of its target: some programs read a target like that."
    } else {
        ""
    };
    let by_limit = if out.iter().any(|(_, way_out)| way_out.too_many_links) {
        format!(
            " A link also counts when it takes more than {LINKS_FOLLOWED} links to come to its \
             end, itself included: no system follows as many, but some programs do."
        )
    } else {
        String::new()
    };
    let untold = match &names.untold {
        None => String::new(),
        Some(Untold::NoList) => " The change holds a file whose name has a backslash in it or is \
                                 not UTF-8, so which links it altered cannot be told, and every \
                                 link that leads out counts. Give that file another name, or put \
                                 it back if it was there before."
            .to_owned(),
        Some(Untold::Spelling(name)) => format!(
            " The change names {}, and this file system has that entry under another spelling, so \
             which links the change altered cannot be told, and every link that leads out counts. \
             Give it one spelling throughout, or put it back if it was there before.",
            shown(name)
        ),
    };
    Ok(Some(GateFailure {
        gate: gate.to_owned(),
        summary: format!(
            "not run, because with this change a link leads out of its checkout: {}{more}",
            shown(first)
        ),
        log_tail: format!(
            "With this change these links lead out of the checkout:\n{}\nNo gate was run: a gate \
             that follows such a link reads or changes files that are not part of the change. \
             Remove each link this change made, or point it at a path inside the checkout. Leave a \
             link that was there before as it is, and put back what the change altered on its \
             way.{by_text}{by_limit}{untold}",
            lines.join("\n")
        ),
    }))
}

/// `name` as the worker reads it: quoted and escaped, so that it stays on one line and no other
/// name looks like it, and not longer than a line can hold.
fn shown(name: &OsStr) -> String {
    head(&format!("{name:?}"), NAME_BYTES)
}

/// What the system says is at a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LookedAt {
    Entry(fs::FileType),
    Nothing,
    /// The system takes no such name, so no entry has it.
    NoSuchName,
}

/// What is at `path`. A link there is not followed.
fn look_at(path: &Path) -> Result<LookedAt, UpstrokeError> {
    let error = match fs::symlink_metadata(path) {
        Ok(entry) => return Ok(LookedAt::Entry(entry.file_type())),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(LookedAt::Nothing),
        Err(error) => error,
    };
    // `ErrorKind::InvalidFilename` is not stable in Rust 1.85, so a name that is too long for every
    // system shows which kind it is. A path that is too long is refused with the same kind though
    // each name in it is a good one. An entry can be there, and a program finds it from a folder on
    // the way. So the last name has to be refused alone too.
    let refused_alike = |name: &OsStr| {
        fs::symlink_metadata(name).is_err_and(|refusal| refusal.kind() == error.kind())
    };
    if refused_alike(OsStr::new(&"n".repeat(TOO_MANY_LETTERS)))
        && path.file_name().is_some_and(refused_alike)
    {
        return Ok(LookedAt::NoSuchName);
    }
    Err(UpstrokeError::Io {
        path: path.to_path_buf(),
        source: error,
    })
}

/// The target of the link at `path`, as it is written there.
fn target_of(path: &Path) -> Result<PathBuf, UpstrokeError> {
    fs::read_link(path).map_err(|source| UpstrokeError::Io {
        path: path.to_path_buf(),
        source,
    })
}

/// Whether the file system finds something under a name of `checkout`, by whatever spelling.
fn finds_in(checkout: &Path) -> impl Fn(&OsStr) -> Result<bool, UpstrokeError> {
    move |name: &OsStr| {
        look_at(&checkout.join(name)).map(|found| matches!(found, LookedAt::Entry(_)))
    }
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
/// nothing in it is, so where it is a folder it stands there like a submodule's.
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
        for entry in fs::read_dir(&listed).map_err(refused)? {
            let entry = entry.map_err(refused)?;
            empty = false;
            let path = folder.join(entry.file_name());
            let kind = entry.file_type().map_err(refused)?;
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
        let folders: BTreeSet<OsString> = changed
            .iter()
            .flat_map(|path| with_its_folders(path).skip(1))
            .map(OsStr::to_owned)
            .collect();
        let mut left_alone = BTreeSet::new();
        for (name, kind) in &entries {
            if *kind == Kind::Folder || changed.contains(name) || folders.contains(name) {
                continue;
            }
            for part in with_its_folders(name) {
                // The folders a name is in went in with it.
                if !left_alone.insert(part.to_owned()) {
                    break;
                }
            }
        }
        // In order and each once, because many paths can be in one folder that is gone.
        let gone: BTreeSet<&OsStr> = changed
            .iter()
            .filter_map(|path| first_unlisted(path, &entries))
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

    /// Whether `name`, on the way of a link that leads out, makes that link the change's.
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

/// The first part of `path`, from the top, that is none of `entries`. Nothing when a link or a
/// file comes before it: what the file system finds below that is not what the path names.
fn first_unlisted<'p>(path: &'p OsStr, entries: &Entries) -> Option<&'p OsStr> {
    let mut parts: Vec<&OsStr> = with_its_folders(path).collect();
    while let Some(part) = parts.pop() {
        match entries.get(part) {
            None => return Some(part),
            Some(Kind::Folder | Kind::Submodule) => {}
            Some(Kind::File | Kind::Link) => return None,
        }
    }
    None
}

/// The bytes of `name` before its last slash, none at the top, and those after it.
fn folder_and_last(name: &OsStr) -> (&[u8], &[u8]) {
    let mut parts = name.as_encoded_bytes().rsplitn(2, |byte| *byte == b'/');
    let last = parts.next().unwrap_or_default();
    (parts.next().unwrap_or_default(), last)
}

/// Whether a file system can have no other name for `part` than one that differs in the case of
/// its ASCII letters.
fn plain(part: &[u8]) -> bool {
    part.is_ascii()
        && !part.iter().any(|byte| matches!(byte, b'~' | b':'))
        && !matches!(part.last(), Some(b'.' | b' '))
}

/// One step of a walk.
enum Step {
    /// A target that starts at a root or a drive.
    Away,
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

/// How a link leads out of the checkout, or that it takes too many links to say where it leads.
///
/// No system follows more than [`LINKS_FOLLOWED`] links, but some programs that follow links
/// themselves do, `realpath` and Python's `resolve` among them. So such a link counts, wherever it
/// leads. The walk does not just go on, because links that each go through the next one twice take
/// more steps than there is time for.
struct WayOut {
    /// The first name on the way that counts. When there is none and the walk took too many links,
    /// the link's own.
    counted: OsString,
    way: Way,
    /// Whether the walk ended because it would have followed more than [`LINKS_FOLLOWED`] links.
    too_many_links: bool,
}

/// The steps of a link's target, the last one first.
fn steps_back_from(target: &Path, way: Way) -> Vec<Step> {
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
            Component::Normal(name) => steps.push(Step::Into(name.to_owned())),
        }
    }
    steps.reverse();
    steps
}

/// Follows `link`, reading each target on the way as `way` says. When the walk leaves `checkout`,
/// the first name it passed until then that counts, the link's own included. When it would follow
/// more than [`LINKS_FOLLOWED`] links, that name too, or the link's own where none counts. Nothing
/// when it stays inside, and nothing when it leaves with none of those names counting.
///
/// It stays inside when it comes to an entry that is neither a folder nor a link, or to a name the
/// system does not take: nothing goes on from there.
fn way_out(
    checkout: &Path,
    link: &Path,
    names: &Names<impl Fn(&OsStr) -> Result<bool, UpstrokeError>>,
    way: Way,
) -> Result<Option<WayOut>, UpstrokeError> {
    let (Some(folder), Some(name)) = (link.parent(), link.file_name()) else {
        return Ok(None);
    };
    // Where the walk stands: a path from the top with no link in it, but for a loop it went past.
    let mut at = folder.to_path_buf();
    let mut ahead = vec![Step::Into(name.to_owned())];
    let mut counted = None;
    let mut followed = 0;
    // The links whose targets the walk is still in, each with the number of steps that were ahead
    // when it was met.
    let mut within: Vec<(PathBuf, usize)> = Vec::new();
    // The last loop the walk went past.
    let mut looped: Option<PathBuf> = None;
    while let Some(step) = ahead.pop() {
        match step {
            Step::Away => return Ok(counted),
            Step::Up => {
                if !at.pop() {
                    return Ok(counted);
                }
                continue;
            }
            Step::Into(name) => at.push(name),
        }
        // Nothing is under a loop, and where the change altered a name there, the loop's own counts
        // already. The system is not asked: its answer is an error, or what it finds there when
        // only the text of a target makes the loop.
        if looped
            .as_ref()
            .is_some_and(|looped| at != *looped && at.starts_with(looped))
        {
            continue;
        }
        if counted.is_none() {
            let name = slashed(&at);
            if names.counts(&name)? {
                counted = Some(WayOut {
                    counted: name,
                    way,
                    too_many_links: false,
                });
            }
        }
        let here = checkout.join(&at);
        match look_at(&here)? {
            LookedAt::Entry(kind) if kind.is_symlink() => {
                // Only a link puts steps ahead, so here is soon enough to drop those that are done.
                within.retain(|(_, steps)| ahead.len() >= *steps);
                if within.iter().any(|(met, _)| *met == at) {
                    // A program can go on here as past a missing name, so the walk does.
                    looped = Some(at.clone());
                    continue;
                }
                if followed == LINKS_FOLLOWED {
                    let own = WayOut {
                        counted: slashed(link),
                        way,
                        too_many_links: true,
                    };
                    return Ok(Some(counted.map_or(own, |first| WayOut {
                        too_many_links: true,
                        ..first
                    })));
                }
                followed += 1;
                let target = target_of(&here)?;
                within.push((at.clone(), ahead.len()));
                at.pop();
                ahead.extend(steps_back_from(&target, way));
            }
            LookedAt::Entry(kind) if kind.is_dir() => {}
            // A gate can make a folder there, so the walk goes on as through one.
            LookedAt::Nothing => {}
            LookedAt::Entry(_) | LookedAt::NoSuchName => return Ok(None),
        }
    }
    Ok(None)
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

    use std::cell::RefCell;

    use crate::ladder::FailureKind;
    use crate::rundir::scratch_tree::ScratchTree;
    use crate::workspace_manager::fixture::{create_dir, link_directory, scratch, write_file};

    /// What the worker reads when a link leads out only by the text of a target.
    #[cfg(unix)]
    const BY_TEXT: &str = "A link also leads out when it does so once each name and the `..` after \
                           it are taken out of its target: some programs read a target like that.";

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
    #[cfg(unix)]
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
                "With this change these links lead out of the checkout:\n{}\n{}\nNo gate was run: \
                 a gate that follows such a link reads or changes files that are not part of the \
                 change. Remove each link this change made, or point it at a path inside the \
                 checkout. Leave a link that was there before as it is, and put back what the \
                 change altered on its way.",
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
            // Nothing goes on from a file, so `by-file` leads out only by its text, where this name
            // fell away.
            (&["file.txt"], &[]),
            // The file took the place of a folder.
            (&["file.txt", "file.txt/old.txt"], &[]),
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
                ],
            ),
            // `by-text` leads out only by its text, where this name fell away.
            (&["to-module"], &[]),
            // Empty folders, one in another, and Git's own were there before.
            (&[], &[]),
            (&["other.txt"], &[]),
        ] {
            assert_eq!(listed(changed, &[]), lines, "{changed:?}");
        }
        for (edited, lines) in [
            // The file was there before, and so was its folder.
            ("made/new.txt", &[][..]),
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
            "With this change these links lead out of the checkout:\n\
             \"earlier\" -> \"../outside\"\n\
             No gate was run: a gate that follows such a link reads or changes files that are not \
             part of the change. Remove each link this change made, or point it at a path inside \
             the checkout. Leave a link that was there before as it is, and put back what the \
             change altered on its way. The change holds a file whose name has a backslash in it \
             or is not UTF-8, so which links it altered cannot be told, and every link that leads \
             out counts. Give that file another name, or put it back if it was there before."
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_followed_as_the_system_does_and_by_its_text() {
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-followed");
        create_dir(&checkout.join("a/b"));
        write_file(&checkout.join("c/file.txt"), b"further down\n");
        // Links the cases go through. None of them is in the change.
        link_directory(Path::new("../c"), &checkout.join("a/to-c"));
        link_directory(Path::new(".."), &checkout.join("a/to-top"));
        link_directory(Path::new("../outside"), &checkout.join("away"));
        link_directory(Path::new("a/b"), &checkout.join("to-b"));

        let too_long = format!("{}/file.txt", "n".repeat(300));
        let up_past_too_long = format!("{}/../../outside", "n".repeat(300));
        let inside = [
            ("folder", "a/b"),
            ("a/b/file", "../../c/./file.txt"),
            ("a/top", ".."),
            ("missing", "nowhere/at/all"),
            ("below-a-file", "file.txt/further/../down"),
            ("loop", "loop"),
            // The system gives an error for a name there.
            ("below-a-loop", "loop/further"),
            ("round-1", "round-2"),
            ("round-2", "round-1"),
            ("through", "a/to-c/../file.txt"),
            ("too-long", too_long.as_str()),
        ];
        let out = [
            ("up", "../outside"),
            ("up-past-a-missing-name", "nowhere/../../outside"),
            ("a/b/up", "../../../outside"),
            ("out-and-back", "../checkout/file.txt"),
            // Only as the system follows it: by its text it is `a/outside`.
            ("text-stays-inside", "a/to-top/../outside"),
            (
                "loop-by-way-of-outside",
                "../checkout/loop-by-way-of-outside",
            ),
            // `loop` is the link to itself from the rows above.
            ("past-a-loop", "a/to-top/loop/../../outside"),
            ("second-link", "away/theirs.txt"),
            ("root", "/"),
        ];
        let out_by_text = [
            // The system goes from `a/b` up to the top of the checkout, and finds no `outside`
            // there.
            ("up-past-a-link", "to-b/../../outside"),
            ("second-link-by-text", "up-past-a-link/theirs.txt"),
            // The system does not go on from either name.
            ("up-past-a-file", "file.txt/../../outside"),
            ("up-past-a-name-that-is-too-long", up_past_too_long.as_str()),
        ];
        for (cases, leads_out, by_text) in [
            (&inside[..], false, false),
            (&out[..], true, false),
            (&out_by_text[..], true, true),
        ] {
            for &(link, target) in cases {
                link_directory(Path::new(target), &checkout.join(link));
                let failed = found(&checkout, &paths(&[link]));
                assert_eq!(
                    failed.as_ref().map(|failed| failed.summary.as_str()),
                    leads_out
                        .then(|| format!(
                            "not run, because with this change a link leads out of its checkout: \
                             \"{link}\""
                        ))
                        .as_deref(),
                    "{link} -> {target}"
                );
                assert_eq!(
                    failed.is_some_and(|failed| failed.log_tail.contains(BY_TEXT)),
                    by_text,
                    "{link} -> {target}"
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_worker_reads_once_that_a_target_is_also_read_by_its_text() {
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-by-text");
        create_dir(&checkout.join("a/b"));
        for (link, target) in [
            ("to-b", "a/b"),
            ("one", "to-b/../../outside"),
            ("other", "to-b/../../outside"),
            ("up", "../outside"),
        ] {
            link_directory(Path::new(target), &checkout.join(link));
        }

        let failed = found(&checkout, &PathSet::RepoWide).expect("three links lead out");
        assert_eq!(
            list_in(&failed),
            [
                r#""one" -> "to-b/../../outside""#,
                r#""other" -> "to-b/../../outside""#,
                r#""up" -> "../outside""#,
            ]
        );
        assert_eq!(failed.log_tail.matches(BY_TEXT).count(), 1, "{failed:?}");
        let between = format!(" on its way. {BY_TEXT} The change holds a file whose name has ");
        assert!(failed.log_tail.contains(&between), "{failed:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_that_takes_too_many_links_counts() {
        const BY_LIMIT: &str = "A link also counts when it takes more than 64 links to come to its \
                                end, itself included: no system follows as many, but some programs \
                                do.";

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
                .ends_with(&format!(" on its way. {BY_LIMIT}")),
            "{failed:?}"
        );
        assert_eq!(failed.log_tail.matches(BY_LIMIT).count(), 1, "{failed:?}");

        // A name on the way that the change altered is told.
        let failed = found(&checkout, &paths(&["link-10"])).expect("four links take too many");
        assert_eq!(
            list_in(&failed).first().copied(),
            Some(r#""link-00" -> "link-01" (the change altered "link-10", on its way)"#)
        );

        // The sentence stands between the one about the second way and the one about the list.
        create_dir(&checkout.join("a/b"));
        link("to-b", "a/b");
        link("by-text", "to-b/../../outside");
        let failed = found(&checkout, &PathSet::RepoWide).expect("five links count");
        let between = format!(" {BY_TEXT} {BY_LIMIT} The change holds a file whose name has ");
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
                " on its way. The change names \"{changed}\", and this file system has that entry \
                 under another spelling, so which links the change altered cannot be told, and \
                 every link that leads out counts. Give it one spelling throughout, or put it back \
                 if it was there before."
            );
            assert!(failed.log_tail.ends_with(&sentence), "{failed:?}");
        }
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

    #[test]
    fn a_name_no_system_takes_is_no_error() {
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-no-such-name");
        for (name, expected) in [
            ("n".repeat(300), LookedAt::NoSuchName),
            ("nowhere/file.txt".to_owned(), LookedAt::Nothing),
        ] {
            let found = look_at(&checkout.join(&name)).expect("no error");
            assert_eq!(found, expected, "{name}");
        }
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
            assert_refused_at(look_at(&went), &went, &format!("{case}, look_at"));

            let names = Names::new(&paths(&[]), &[], listed.clone(), finds_in(&checkout))
                .expect("nothing was taken away, so nothing is looked up");
            for way in [Way::System, Way::Text] {
                assert_refused_at(
                    way_out(&checkout, Path::new("went"), &names, way),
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
                Names::new(&paths(&["gone"]), &[], listed.clone(), finds_in(&checkout)),
                &gone,
                &format!("{case}, new"),
            );
        }

        let file = real.join("file.txt");
        assert_refused_at(target_of(&file), &file, "target_of an ordinary file");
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
                end.starts_with("No gate was run: ") && end.ends_with(" on its way."),
                "{end}"
            );
        }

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
}
