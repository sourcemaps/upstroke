//! What a capture asks of a worktree before its Git stages anything there.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;
use std::fs::Metadata;
use std::io::ErrorKind;
use std::path::PathBuf;

use super::Workspace;
use crate::error::UpstrokeError;
use crate::workspace_manager::RESOLUTION_MANIFEST;

/// The mode the index records a repository of its own under (a gitlink).
const GITLINK_MODE: &[u8] = b"160000";

/// The name of the entry that makes a directory a Git repository.
const DOT_GIT: &str = ".git";

impl Workspace {
    /// Whether the worktree holds something the capture's Git must not meet,
    /// as a sentence for the person who is asked; `None` when it holds
    /// nothing of the kind.
    ///
    /// The staging's `git add -A` starts Git inside every repository it meets
    /// in the worktree, and that Git obeys the repository's own configuration,
    /// which can name a program; it also runs the clean filter of any path an
    /// attribute puts under one. So four questions are asked, in this order,
    /// and the first that finds something is the answer:
    ///
    /// 1. whether the index records a repository of its own (an entry of mode
    ///    160000, at any stage), from `ls-files --stage`;
    /// 2. whether an untracked repository Git does not ignore stands in the
    ///    worktree, which `ls-files --others --exclude-standard` lists as one
    ///    path ending in a slash, with or without a commit in it;
    /// 3. whether a directory holding an entry named `.git` stands where the
    ///    index records a path (a repository put in a tracked file's place,
    ///    which neither listing shows), read from the filesystem alone, one
    ///    leading directory at a time from the root and never through a link,
    ///    as Git itself walks it; a place on that walk the engine may not look
    ///    at (`PermissionDenied`) is refused as well, naming the recorded
    ///    path, because what stands behind it cannot be told;
    /// 4. whether a path the staging would read is under a filter: the
    ///    recorded paths the third question's walk found still there, and the
    ///    untracked paths of the second question's listing, asked of
    ///    `filter_problem_for_paths` with no tree, whose text is the answer.
    ///    A recorded path that is gone, its file deleted or its place taken
    ///    by a real directory, is only taken out of the index by the staging,
    ///    which reads no content of it and runs no filter for it; what a
    ///    directory in its place holds is untracked and in the listing.
    ///
    /// None of the Git commands asked starts Git inside a nested repository or
    /// runs a filter. An ignored repository is never entered and is not named,
    /// and neither is a `.git` put into a directory in which the index still
    /// records a file: while it records one there, that directory is no
    /// repository to Git, and `git add -A` walks it as the worktree's own.
    ///
    /// The worker's resolution manifest (`RESOLUTION_MANIFEST`) is left out of
    /// the fourth question when it is untracked at exactly that name, because
    /// the staging leaves that root-level path out and so runs no filter for
    /// it. A tracked file of that name is the repository's, is staged like any
    /// other path, and counts like any other.
    ///
    /// The limit: the answer is what the worktree held when it was asked. The
    /// staging asks again after a repair's declared resolutions, which change
    /// the index the answer was read from; on the host runner a process that
    /// outlives its worker can still write there between a question and the
    /// staging.
    pub(crate) fn capture_problem(&self) -> Result<Option<String>, UpstrokeError> {
        let staged = self.git_output_with_private_hooks(&["ls-files", "--stage", "-z"])?;
        let recorded = recorded_entries(&staged)?;
        if let Some(problem) = recorded_repository(&recorded) {
            return Ok(Some(problem));
        }

        let others = self.git_output_with_private_hooks(&[
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
        ])?;
        if let Some(directory) = others
            .split(|byte| *byte == 0)
            .find_map(|path| path.strip_suffix(b"/"))
        {
            return Ok(Some(format!(
                "`{}` is a Git repository inside the worktree, and Upstroke's Git does not look \
                 inside one. Say in your answer that the worker must not leave a repository \
                 there, or have Git ignore that path. The next attempt starts in a fresh \
                 worktree.",
                shown(directory)
            )));
        }

        let there = match self.repository_in_a_recorded_place(&recorded)? {
            Walked::Repository(path) => {
                return Ok(Some(format!(
                    "`{}` is a Git repository inside the worktree, and Upstroke's Git does not \
                     look inside one. Say in your answer that the worker must not leave a \
                     repository there. The next attempt starts in a fresh worktree.",
                    shown(path)
                )));
            }
            Walked::Unreadable(path) => {
                return Ok(Some(format!(
                    "`{}` cannot be read, so Upstroke cannot tell whether a Git repository \
                     stands there. Say in your answer that the worker must leave every file and \
                     directory readable. The next attempt starts in a fresh worktree.",
                    shown(path)
                )));
            }
            Walked::There(there) => there,
        };

        let mut paths = Vec::new();
        for path in there {
            paths.extend_from_slice(path);
            paths.push(0);
        }
        for path in others
            .split(|byte| *byte == 0)
            .filter(|path| !path.is_empty() && *path != RESOLUTION_MANIFEST.as_bytes())
        {
            paths.extend_from_slice(path);
            paths.push(0);
        }
        self.filter_problem_for_paths(paths, None, "git add")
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

    /// The third question's walk over the paths the index records, each path
    /// once however many stages record it. Each leading directory is looked
    /// at with `symlink_metadata`, from the root down, and a leading directory
    /// found real is remembered and not looked at again, so no path is ever
    /// resolved through a link. A path is gone when a leading directory is
    /// missing or is no real directory, when nothing stands at it, or when a
    /// real directory stands in its place; that directory is looked into for
    /// an entry named `.git`, and the first path where one stands is the
    /// answer. Anything else at the path, a link among them, is there, and
    /// the paths still there are the answer when no repository stands at any
    /// path. The first place the walk may not look at (`PermissionDenied`)
    /// ends it, naming the recorded path on whose way it lies.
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
                match looked_at(self.on_disk(lead)?)? {
                    Looked::Forbidden => return Ok(Walked::Unreadable(path)),
                    looked if looked.is_real_directory() => {
                        real.insert(lead);
                    }
                    Looked::Found(_) | Looked::Nothing => {
                        gone.insert(lead);
                        continue 'paths;
                    }
                }
            }
            match looked_at(self.on_disk(path)?)? {
                Looked::Nothing => {}
                Looked::Forbidden => return Ok(Walked::Unreadable(path)),
                looked if looked.is_real_directory() => {
                    // A directory, a file or a link named `.git` all count.
                    match looked_at(self.on_disk(path)?.join(DOT_GIT))? {
                        Looked::Found(_) => return Ok(Walked::Repository(path)),
                        Looked::Nothing => {}
                        Looked::Forbidden => return Ok(Walked::Unreadable(path)),
                    }
                }
                Looked::Found(_) => there.push(path),
            }
        }
        Ok(Walked::There(there))
    }

    /// `path`, a path Git listed, under the worktree's root: from its bytes on
    /// Unix and through UTF-8 elsewhere, as `git_path` reads one.
    fn on_disk(&self, path: &[u8]) -> Result<PathBuf, UpstrokeError> {
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            Ok(self.root.join(std::ffi::OsStr::from_bytes(path)))
        }
        #[cfg(not(unix))]
        {
            let path = std::str::from_utf8(path).map_err(|error| UpstrokeError::Git {
                message: format!(
                    "git ls-files returned a path that is not valid UTF-8 ({error}): `{}`",
                    shown(path)
                ),
            })?;
            Ok(self.root.join(path))
        }
    }
}

/// What the third question's walk over the recorded paths found.
enum Walked<'a> {
    /// A directory holding an entry named `.git` stands at this recorded path.
    Repository(&'a [u8]),
    /// The walk may not look at a place on the way to this recorded path, or
    /// into the directory that stands at it.
    Unreadable(&'a [u8]),
    /// Neither: the recorded paths still there, each once, in the index's
    /// order.
    There(Vec<&'a [u8]>),
}

/// What stands at a place the walk looked at.
enum Looked {
    /// Something, a link read as a link.
    Found(Metadata),
    /// Nothing.
    Nothing,
    /// The engine may not look there.
    Forbidden,
}

impl Looked {
    /// Whether a directory stands there, and not a link to one.
    fn is_real_directory(&self) -> bool {
        matches!(self, Self::Found(metadata) if metadata.is_dir())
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

/// What stands at `path` itself, a link read as a link (`symlink_metadata`):
/// [`Looked::Nothing`] when nothing does (`NotFound`, `NotADirectory`), and
/// [`Looked::Forbidden`] when the engine may not look (`PermissionDenied`,
/// and only that), which the walk refuses as a sentence of its own. Any other
/// failure to look is an error that names the path, never "nothing".
fn looked_at(path: PathBuf) -> Result<Looked, UpstrokeError> {
    match std::fs::symlink_metadata(&path) {
        Ok(metadata) => Ok(Looked::Found(metadata)),
        Err(source) => match source.kind() {
            ErrorKind::NotFound | ErrorKind::NotADirectory => Ok(Looked::Nothing),
            ErrorKind::PermissionDenied => Ok(Looked::Forbidden),
            _ => Err(UpstrokeError::Io { path, source }),
        },
    }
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
