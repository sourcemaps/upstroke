//! What a capture asks of a worktree before its Git stages anything there.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;
use std::fs::Metadata;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use super::{FiltersRefused, Workspace};
use crate::error::UpstrokeError;
use crate::workspace_manager::ManifestName;

/// The mode the index records a repository of its own under (a gitlink).
const GITLINK_MODE: &[u8] = b"160000";

/// The mode the index records a symbolic link under.
const LINK_MODE: &[u8] = b"120000";

/// The name of the entry that makes a directory a Git repository.
const DOT_GIT: &str = ".git";

/// The longest name, in bytes, that Linux and macOS state (`NAME_MAX`).
#[cfg(unix)]
const LONGEST_NAME: usize = 255;

/// What [`Workspace::repository_problem`] found in a worktree.
pub(crate) enum RepositoryAnswer {
    /// A repository, or a place that cannot be looked at: the sentence for
    /// the person who is asked.
    Problem(String),
    /// Neither, and the paths [`Workspace::filter_problem`] asks about.
    Held(HeldPaths),
}

/// The paths a staging of a worktree could read, as
/// [`Workspace::repository_problem`] listed them. Owned, because the listings
/// end with the call.
pub(crate) struct HeldPaths {
    /// The recorded paths that are still there, each once, in the index's
    /// order.
    recorded: Vec<Vec<u8>>,
    /// The untracked paths Git does not ignore.
    untracked: Vec<Vec<u8>>,
}

impl HeldPaths {
    /// The same without the untracked paths, for a capture with a declared
    /// deletion: its staging asks about those once the deletions are applied.
    pub(crate) fn recorded_only(self) -> Self {
        Self {
            untracked: Vec::new(),
            ..self
        }
    }
}

/// How the worktree's folders lead to a path, as [`Workspace::way_to`] finds
/// them.
pub(crate) enum WayTo {
    /// Every folder on the way is a real one, and no folder stands at the path.
    Real,
    /// This folder on the way is a link, on Windows a junction among them; the
    /// folders before it are real.
    Link(String),
    /// A folder on the way is missing, is no folder or cannot be looked at, or
    /// a real folder stands at the path, or the path cannot be looked at.
    Other,
}

impl Workspace {
    /// Whether the worktree holds something the capture's Git must not meet,
    /// as a sentence for the person who is asked; `None` when it holds
    /// nothing of the kind.
    ///
    /// The staging's `git add -A` starts Git inside every repository it meets
    /// in the worktree, and that Git obeys the repository's own configuration,
    /// which can name a program; it also runs the clean filter of any path an
    /// attribute puts under one. So four questions are asked, in this order,
    /// and the first that finds something is the answer: the three of
    /// [`Self::repository_problem`], then [`Self::filter_problem`] over the
    /// paths those found, with no path declared deleted. `manifest` is what
    /// holds the name of the worker's resolution manifest in this worktree.
    ///
    /// The staging asks all four at once, after it changed the index. The
    /// capture asks them in two parts, because it reads the worker's
    /// declarations between them: the third question must be answered before
    /// anything of the worktree is read, and the fourth leaves out the paths
    /// declared deleted.
    ///
    /// None of the Git commands asked starts Git inside a nested repository or
    /// runs a filter.
    ///
    /// The limit: the answer is what the worktree held when it was asked. The
    /// staging asks again after a repair's declared resolutions, between those
    /// that only leave the index and the others, and after the changes under a
    /// directory the manifest displaced, because each changes the index the
    /// answer was read from; on the host runner a process that outlives its
    /// worker can still write there between a question and the staging.
    pub(crate) fn capture_problem(
        &self,
        manifest: &ManifestName,
    ) -> Result<Option<String>, UpstrokeError> {
        match self.repository_problem()? {
            RepositoryAnswer::Problem(problem) => Ok(Some(problem)),
            RepositoryAnswer::Held(held) => self.filter_problem(&held, manifest, &[]),
        }
    }

    /// The first three of [`Self::capture_problem`]'s questions, in this
    /// order, the first that finds something being the answer:
    ///
    /// 1. whether the index records a repository of its own (an entry of mode
    ///    160000, at any stage), from `ls-files --stage`;
    /// 2. whether an untracked repository Git does not ignore stands in the
    ///    worktree, which `ls-files --others --exclude-standard` lists as one
    ///    path ending in a slash, with or without a commit in it. A listing Git
    ///    does not finish is refused as well, with the last line Git wrote;
    /// 3. whether a directory holding an entry named `.git` stands where the
    ///    index records a path (a repository put in a tracked file's place,
    ///    which neither listing shows), read from the filesystem alone, one
    ///    leading directory at a time from the root and never through a link,
    ///    as Git itself walks it, except on Windows, where Git goes through a
    ///    junction and the walk goes through any link to a folder. Only two
    ///    failures of a look on that walk mean that nothing stands at a place:
    ///    that it does not exist (`NotFound`, `NotADirectory`), and that its
    ///    last name, of more than 255 bytes, is too long, because nothing can
    ///    stand at such a name. Every other failure is refused as well, naming
    ///    the recorded path and the failure, because what stands behind it
    ///    cannot be told: a place the engine may not look at
    ///    (`PermissionDenied`), a path too long as a whole for the system,
    ///    which Git reaches from the worktree's root and so something can stand
    ///    there, and any other.
    ///
    /// When none finds anything, the answer is the paths a staging could read:
    /// the recorded paths the third question's walk found still there, and the
    /// untracked paths of the second question's listing. A recorded path that
    /// is gone, its file deleted or its place taken by a real directory, is
    /// not among them, because the staging only takes it out of the index;
    /// what a directory in its place holds is untracked and in the listing.
    ///
    /// None of the Git commands asked starts Git inside a nested repository or
    /// runs a filter. An ignored repository is never entered and is not named,
    /// and neither is a `.git` put into a directory in which the index still
    /// records a file: while it records one there, that directory is no
    /// repository to Git, and `git add -A` walks it as the worktree's own.
    pub(crate) fn repository_problem(&self) -> Result<RepositoryAnswer, UpstrokeError> {
        let staged = self.git_output_with_private_hooks(&["ls-files", "--stage", "-z"])?;
        let recorded = recorded_entries(&staged)?;
        if let Some(problem) = recorded_repository(&recorded) {
            return Ok(RepositoryAnswer::Problem(problem));
        }

        let listing = self.git_output_with_private_hooks(&[
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
        ]);
        if let Err(UpstrokeError::Git { message }) = &listing {
            let said = message
                .split_once(" failed: ")
                .map_or(&**message, |(_, said)| said);
            let last = said.lines().rfind(|line| !line.trim().is_empty());
            return Ok(RepositoryAnswer::Problem(format!(
                "Git cannot list the files the worktree holds ({}), so Upstroke cannot tell \
                 whether a Git repository stands there and stages nothing further. Check Git, \
                 memory and the disk first. If those are sound, say in your answer that the \
                 worker must leave a worktree Git can list, with no repository there unless Git \
                 ignores it. The next attempt starts in a fresh worktree.",
                shown(last.unwrap_or("no message").trim().as_bytes())
            )));
        }
        let others = listing?;
        if let Some(directory) = others
            .split(|byte| *byte == 0)
            .find_map(|path| path.strip_suffix(b"/"))
        {
            return Ok(RepositoryAnswer::Problem(format!(
                "`{}` is a Git repository inside the worktree, and Upstroke's Git does not look \
                 inside one. Say in your answer that the worker must not leave a repository \
                 there, or have Git ignore that path. The next attempt starts in a fresh \
                 worktree.",
                shown(directory)
            )));
        }

        let there = match self.repository_in_a_recorded_place(&recorded)? {
            Walked::Repository(path) => {
                return Ok(RepositoryAnswer::Problem(format!(
                    "`{}` is a Git repository inside the worktree, and Upstroke's Git does not \
                     look inside one. Say in your answer that the worker must not leave a \
                     repository there. The next attempt starts in a fresh worktree.",
                    shown(path)
                )));
            }
            Walked::Refused(path, error) if error.kind() == ErrorKind::PermissionDenied => {
                return Ok(RepositoryAnswer::Problem(format!(
                    "`{}` cannot be read, so Upstroke cannot tell whether a Git repository \
                     stands there. Say in your answer that the worker must leave every file and \
                     directory readable. The next attempt starts in a fresh worktree.",
                    shown(path)
                )));
            }
            Walked::Refused(path, error) => {
                return Ok(RepositoryAnswer::Problem(format!(
                    "`{}` cannot be looked at ({error}), so Upstroke cannot tell whether a Git \
                     repository stands there. If the path is too long, shorten it in your \
                     repository or say in your answer that the worker must not use it; \
                     otherwise check the disk first. The next attempt starts in a fresh \
                     worktree.",
                    shown(path)
                )));
            }
            Walked::There(there) => there,
        };

        Ok(RepositoryAnswer::Held(HeldPaths {
            recorded: there.into_iter().map(<[u8]>::to_vec).collect(),
            untracked: others
                .split(|byte| *byte == 0)
                .filter(|path| !path.is_empty())
                .map(<[u8]>::to_vec)
                .collect(),
        }))
    }

    /// The fourth of [`Self::capture_problem`]'s questions: whether a path the
    /// staging would read is under a filter the configuration names, asked of
    /// `filter_problem_for_paths` with no tree, whose text is the answer. It is
    /// asked about every path of `held` except the two the staging runs no
    /// filter for:
    ///
    /// - a recorded path among `deleted`, the paths the worker declared
    ///   deleted and the capture accepted, spelt as the index spells them: the
    ///   staging removes such a path, and no filter runs for it. An untracked
    ///   path is never left out this way, also when it stands under a path
    ///   declared deleted, because the staging adds it;
    /// - the worker's resolution manifest, when `manifest` holds one the
    ///   ignore rules do not keep out: the staging leaves that one path out by
    ///   the spelling the checkout lists it by, and so does this. A second
    ///   file whose name differs only by case is an ordinary path, and so is a
    ///   tracked file of the name.
    ///
    /// Nothing asked runs a filter.
    ///
    /// A deleted attributes file still answers from the index, as it can for
    /// the staging itself. A name nobody configured is left to the review-input
    /// read, which refuses it if the staged tree still has it.
    pub(crate) fn filter_problem(
        &self,
        held: &HeldPaths,
        manifest: &ManifestName,
        deleted: &[&str],
    ) -> Result<Option<String>, UpstrokeError> {
        let left_out = match manifest {
            ManifestName::Manifest {
                spelling,
                ignored: false,
                ..
            } => Some(spelling.as_bytes()),
            _ => None,
        };
        let recorded = held.recorded.iter().filter(|path| {
            !deleted
                .iter()
                .any(|gone| gone.as_bytes() == path.as_slice())
        });
        let untracked = held
            .untracked
            .iter()
            .filter(|path| left_out != Some(path.as_slice()));
        let mut paths = Vec::new();
        for path in recorded.chain(untracked) {
            paths.extend_from_slice(path);
            paths.push(0);
        }
        self.filter_problem_for_paths(paths, None, "git add", FiltersRefused::Configured)
    }

    /// The first of [`Self::capture_problem`]'s questions alone: whether the
    /// index this workspace reads records a repository of its own (an entry of
    /// mode 160000, at any stage), from `ls-files --stage`, answered with the
    /// same sentence; `None` when it records none. `ls-files` reads the index
    /// and starts Git inside no repository.
    pub(crate) fn recorded_repository_problem(&self) -> Result<Option<String>, UpstrokeError> {
        let staged = self.git_output_with_private_hooks(&["ls-files", "--stage", "-z"])?;
        Ok(recorded_repository(&recorded_entries(&staged)?))
    }

    /// How the worktree's folders lead to `path`, a path as the index spells
    /// it: each folder on the way is looked at with `symlink_metadata`, from
    /// the root down, and the first that is no real directory is the answer.
    /// With every one real, what stands at the path is looked at the same way.
    /// Nothing is read through a link.
    pub(crate) fn way_to(&self, path: &str) -> Result<WayTo, UpstrokeError> {
        for (at, _) in path.match_indices('/') {
            let Some(lead) = path.get(..at) else {
                continue;
            };
            match self.look(lead.as_bytes()) {
                looked if looked.is_real_directory() => {}
                Looked::Found(metadata) if metadata.file_type().is_symlink() => {
                    return Ok(WayTo::Link(lead.to_owned()));
                }
                Looked::Found(_) | Looked::Nothing | Looked::Refused(_) => {
                    return Ok(WayTo::Other);
                }
            }
        }
        let at_the_path = self.look(path.as_bytes());
        if at_the_path.is_real_directory() || matches!(at_the_path, Looked::Refused(_)) {
            return Ok(WayTo::Other);
        }
        Ok(WayTo::Real)
    }

    /// Whether nothing stands at `path`, as the index spells it. Staging such
    /// a path only takes it out of the index.
    pub(crate) fn nothing_stands_at(&self, path: &str) -> bool {
        matches!(self.look(path.as_bytes()), Looked::Nothing)
    }

    /// The third question's walk over the paths the index records, each path
    /// once however many stages record it. Each leading directory is looked at
    /// with `symlink_metadata`, from the root down, and a leading directory
    /// found real is remembered and not looked at again, so no path is ever
    /// resolved through a link, except on Windows: there a link to a folder is
    /// walked as the folder it leads to, because Git goes through a junction
    /// and the standard library cannot tell one from a symbolic link. A path is
    /// gone when a leading directory is missing or is no real directory, when
    /// nothing stands at it, or when a real directory stands in its place; that
    /// directory is looked into for an entry named `.git`, and the first path
    /// where one stands is the answer. Anything else at the path, a link among
    /// them, is there, and the paths still there are the answer when no
    /// repository stands at any path. Two failures of a look alone mean that
    /// nothing stands at a place, as [`looked_at`] reads them: the place does
    /// not exist (`NotFound`, `NotADirectory`), or its last name, of more than
    /// 255 bytes, is too long, so nothing can stand there. The first look that
    /// fails in any other way, on the way to a path, at the path or into the
    /// directory that stands at it, ends the walk, naming the recorded path and
    /// the failure; a path too long as a whole for the system is among them,
    /// because Git reaches it from the worktree's root and something can stand
    /// there. No failed look ends the run.
    ///
    /// One limit on Windows: a symbolic link to a folder, which Git does not go
    /// through, can be asked about without need. Where the index records a link
    /// (mode 120000), one is taken for that link if its target starts with a
    /// name, `.` or `..`. Every other target is looked behind, however it is
    /// spelled.
    fn repository_in_a_recorded_place<'a>(
        &self,
        recorded: &[Recorded<'a>],
    ) -> Result<Walked<'a>, UpstrokeError> {
        let mut real: BTreeSet<&'a [u8]> = BTreeSet::new();
        let mut gone: BTreeSet<&'a [u8]> = BTreeSet::new();
        let mut there = Vec::new();
        let mut previous: Option<&[u8]> = None;
        'paths: for entry in recorded {
            let path = entry.path;
            if previous == Some(path) {
                continue;
            }
            previous = Some(path);
            for lead in path
                .iter()
                .enumerate()
                .filter(|(_, byte)| **byte == b'/')
                .filter_map(|(at, _)| path.get(..at))
            {
                if real.contains(lead) {
                    continue;
                }
                if gone.contains(lead) {
                    continue 'paths;
                }
                match self.look(lead) {
                    Looked::Refused(error) => return Ok(Walked::Refused(path, error)),
                    looked if looked.is_real_directory() || looked.is_windows_folder_link() => {
                        real.insert(lead);
                    }
                    Looked::Found(_) | Looked::Nothing => {
                        gone.insert(lead);
                        continue 'paths;
                    }
                }
            }
            match self.look(path) {
                Looked::Nothing => {}
                Looked::Refused(error) => return Ok(Walked::Refused(path, error)),
                looked
                    if looked.is_real_directory()
                        || (looked.is_windows_folder_link()
                            && !(recorded
                                .iter()
                                .any(|entry| entry.path == path && entry.mode == LINK_MODE)
                                && self.leads_by_a_relative_path(path))) =>
                {
                    // A directory, a file or a link named `.git` all count.
                    match self.look(&[path, b"/", DOT_GIT.as_bytes()].concat()) {
                        Looked::Found(_) => return Ok(Walked::Repository(path)),
                        Looked::Nothing => {}
                        Looked::Refused(error) => return Ok(Walked::Refused(path, error)),
                    }
                }
                Looked::Found(_) => there.push(path),
            }
        }
        Ok(Walked::There(there))
    }

    /// Whether the link at `path` leads on from the folder it stands in. A link
    /// that cannot be read does not. Neither does a junction: Windows follows
    /// the path it stores from the top of the system's namespace.
    fn leads_by_a_relative_path(&self, path: &[u8]) -> bool {
        self.on_disk(path)
            .and_then(std::fs::read_link)
            .is_ok_and(|target| starts_from_its_folder(&target))
    }

    /// `path`, a path Git listed, under the worktree's root: from its bytes on
    /// Unix and through UTF-8 elsewhere, as `git_path` reads one. A path that is
    /// not UTF-8 has none there.
    fn on_disk(&self, path: &[u8]) -> std::io::Result<PathBuf> {
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            Ok(self.root.join(std::ffi::OsStr::from_bytes(path)))
        }
        #[cfg(not(unix))]
        {
            let path = std::str::from_utf8(path).map_err(|_| {
                std::io::Error::new(
                    ErrorKind::InvalidData,
                    "the path is not UTF-8, and no task can finish until it is renamed in your \
                     repository",
                )
            })?;
            Ok(self.root.join(path))
        }
    }

    /// What stands at `path`, a path Git listed, as [`looked_at`] reads it. A
    /// path this system cannot spell is [`Looked::Refused`]: no error of the
    /// run, and not "nothing", because Git for Windows finds a file there.
    fn look(&self, path: &[u8]) -> Looked {
        match self.on_disk(path) {
            Ok(path) => looked_at(&path),
            Err(error) => Looked::Refused(error),
        }
    }
}

/// What the third question's walk over the recorded paths found.
enum Walked<'a> {
    /// A directory holding an entry named `.git` stands at this recorded path.
    Repository(&'a [u8]),
    /// A look at a place on the way to this recorded path, at the path, or
    /// into the directory that stands at it failed with this error, and the
    /// failure does not say that nothing stands there: the engine may not
    /// look (`PermissionDenied`), the absolute path is too long for the
    /// system, or the look failed in another way.
    Refused(&'a [u8], std::io::Error),
    /// Neither: the recorded paths still there, each once, in the index's
    /// order.
    There(Vec<&'a [u8]>),
}

/// What stands at a place the walk looked at, as [`looked_at`] reads it.
enum Looked {
    /// Something, a link read as a link.
    Found(Metadata),
    /// Nothing, from one of two failures alone: the place does not exist
    /// (`NotFound`, `NotADirectory`), or its last name, of more than 255 bytes,
    /// is too long, so nothing can stand there.
    Nothing,
    /// The look failed with this error, and the failure does not say that
    /// nothing stands there: the engine may not look (`PermissionDenied`),
    /// the path is too long as a whole for the system, which Git reaches from
    /// the worktree's root and where something can stand, or the look failed
    /// in another way.
    Refused(std::io::Error),
}

impl Looked {
    /// Whether a directory stands there, and not a link to one.
    fn is_real_directory(&self) -> bool {
        matches!(self, Self::Found(metadata) if metadata.is_dir())
    }

    /// Whether a link to a folder stands there on Windows, a junction or a
    /// symbolic link: the standard library tells the two apart from a folder
    /// and not from each other, and Git goes through a junction. Never on
    /// another system.
    fn is_windows_folder_link(&self) -> bool {
        #[cfg(windows)]
        {
            use std::os::windows::fs::FileTypeExt as _;
            matches!(self, Self::Found(metadata) if metadata.file_type().is_symlink_dir())
        }
        #[cfg(not(windows))]
        {
            false
        }
    }
}

/// One record of `ls-files --stage -z`: the entry's mode and its path.
struct Recorded<'a> {
    mode: &'a [u8],
    path: &'a [u8],
}

/// The first question's answer over the records of `ls-files --stage -z`: the
/// sentence naming the first entry of mode 160000, at any stage.
fn recorded_repository(recorded: &[Recorded<'_>]) -> Option<String> {
    recorded
        .iter()
        .find(|entry| entry.mode == GITLINK_MODE)
        .map(|entry| {
            format!(
                "`{}` is recorded as a Git repository of its own (a submodule). Upstroke \
                 captures files only, so no task can finish while it is recorded.",
                shown(entry.path)
            )
        })
}

/// The records of `ls-files --stage -z`, each `<mode> <object> <stage>\t<path>`.
fn recorded_entries(listing: &[u8]) -> Result<Vec<Recorded<'_>>, UpstrokeError> {
    let mut entries = Vec::new();
    for record in listing
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
    {
        let malformed = || UpstrokeError::Git {
            message: format!(
                "git ls-files --stage returned a record without a tab or a space: `{}`",
                shown(record)
            ),
        };
        let mut at_tab = record.splitn(2, |byte| *byte == b'\t');
        let (Some(metadata), Some(path)) = (at_tab.next(), at_tab.next()) else {
            return Err(malformed());
        };
        let mut at_space = metadata.splitn(2, |byte| *byte == b' ');
        let (Some(mode), Some(_)) = (at_space.next(), at_space.next()) else {
            return Err(malformed());
        };
        entries.push(Recorded { mode, path });
    }
    Ok(entries)
}

/// Whether a link with this target leads on from the folder it stands in: the
/// target starts with a name, `.` or `..`. `Path::is_relative` is not enough on
/// Windows. It also says yes to a path with a root and no drive (`\folder`,
/// `\Device\...`), which a junction can store, and to one with a drive and no
/// root (`C:folder`).
pub(super) fn starts_from_its_folder(target: &Path) -> bool {
    matches!(
        target.components().next(),
        Some(Component::Normal(_) | Component::CurDir | Component::ParentDir)
    )
}

/// What stands at `path` itself, a link read as a link (`symlink_metadata`).
/// Two failures of the look alone are [`Looked::Nothing`]: that nothing
/// stands at `path` (`NotFound`, `NotADirectory`), and that its last name, of
/// more than 255 bytes, is too long, because nothing can stand at such a name
/// (`a_name_is_too_long`). Every other failure is [`Looked::Refused`] with
/// its error, which the walk asks about and never reads as "nothing": the
/// engine may not look (`PermissionDenied`, a sentence of its own), `path` is
/// too long as a whole for the system, which is not "nothing" because Git
/// reaches the recorded path from the worktree's root and something can stand
/// there, or the look failed in another way. No failure is an error of the
/// run.
fn looked_at(path: &Path) -> Looked {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => Looked::Found(metadata),
        Err(error) => match error.kind() {
            ErrorKind::NotFound | ErrorKind::NotADirectory => Looked::Nothing,
            ErrorKind::PermissionDenied => Looked::Refused(error),
            _ if a_name_is_too_long(path, &error) => Looked::Nothing,
            _ => Looked::Refused(error),
        },
    }
}

/// Whether `failed`, a failed look at `path`, means that nothing can stand at
/// `path` because its last name is too long. The walk looks at one name at a
/// time below a folder it found real, so no earlier name can be at fault. The
/// answer is yes only when that last name is longer than 255 bytes, the
/// longest name Linux and macOS state (`NAME_MAX`), and the path as a whole is
/// not too long. A shorter name that a file system refuses is a refused look.
///
/// A name too long and a path too long as a whole fail with one code, whose
/// number differs between Unix systems, so the code is read from a look at
/// 128 KiB of slashes: a path of slashes alone holds no name, and what is
/// refused there is the path as a whole. A failure with another code, or with
/// none, is no name's. A failure with that code is told apart by a look at as
/// many slashes as `path` has bytes, which no name can make fail: refused
/// with the same code, `path` is too long as a whole and the answer is no.
/// When the look at 128 KiB of slashes gives no code, the answer is no, and
/// on a system other than Unix it is always no.
#[cfg(unix)]
pub(super) fn a_name_is_too_long(path: &Path, failed: &std::io::Error) -> bool {
    use std::os::unix::ffi::OsStrExt;

    let last_name = path.file_name().map_or(0, |name| name.as_bytes().len());
    let code_of_slashes = |count: usize| {
        std::fs::symlink_metadata("/".repeat(count))
            .err()
            .and_then(|error| error.raw_os_error())
    };
    let Some(too_long) = code_of_slashes(128 * 1024) else {
        return false;
    };
    failed.raw_os_error() == Some(too_long)
        && last_name > LONGEST_NAME
        && code_of_slashes(path.as_os_str().as_bytes().len()) != Some(too_long)
}

/// Whether a failed look failed because a name is too long: never, on a
/// system other than Unix.
#[cfg(not(unix))]
fn a_name_is_too_long(_path: &Path, _failed: &std::io::Error) -> bool {
    false
}

/// A path Git listed, as the question shows it: lossily decoded, with every
/// control character written as its escape, so that a name the worker chose
/// cannot start a line of its own.
fn shown(path: &[u8]) -> String {
    let mut shown = String::new();
    for character in String::from_utf8_lossy(path).chars() {
        if character.is_control() {
            shown.extend(character.escape_default());
        } else {
            shown.push(character);
        }
    }
    shown
}
