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
    ///    as Git itself walks it;
    /// 4. whether a path the staging would read is under a filter
    ///    (`worktree_filter_problem`), whose text is the answer.
    ///
    /// None of the Git commands asked starts Git inside a nested repository or
    /// runs a filter. An ignored repository is never entered and is not named,
    /// and neither is a `.git` directory put into a directory whose files are
    /// tracked, which `git add -A` does not treat as a repository.
    ///
    /// The worker's resolution manifest (`RESOLUTION_MANIFEST`) counts here as
    /// a path under a filter when an attribute covers it, although the staging
    /// leaves it out: that is the safe side, and no reason for a second
    /// listing.
    ///
    /// The limit: the answer is what the worktree held when it was asked. On
    /// the host runner a process that outlives its worker can still write
    /// there between this question and the staging.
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

        if let Some(path) = self.repository_in_a_recorded_place(&recorded)? {
            return Ok(Some(format!(
                "`{}` is a Git repository inside the worktree, and Upstroke's Git does not look \
                 inside one. Say in your answer that the worker must not leave a repository \
                 there. The next attempt starts in a fresh worktree.",
                shown(path)
            )));
        }

        self.worktree_filter_problem("git add")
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

    /// The first path the index records where a real directory now stands
    /// that holds an entry named `.git`. Each leading directory is looked at
    /// with `symlink_metadata`, from the root down, and the walk stops at the
    /// first one that is missing or is no real directory, so no path is ever
    /// resolved through a link; a leading directory found real is remembered
    /// and not looked at again.
    fn repository_in_a_recorded_place<'a>(
        &self,
        recorded: &[Recorded<'a>],
    ) -> Result<Option<&'a [u8]>, UpstrokeError> {
        let mut real: BTreeSet<&'a [u8]> = BTreeSet::new();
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
                if !self.is_real_directory(lead)? {
                    continue 'paths;
                }
                real.insert(lead);
            }
            if !self.is_real_directory(path)? {
                continue;
            }
            // A directory, a file or a link of this name all count.
            if looked_at(self.on_disk(path)?.join(DOT_GIT))?.is_some() {
                return Ok(Some(path));
            }
        }
        Ok(None)
    }

    /// Whether `path`, under the worktree's root, is a directory and not a
    /// link to one.
    fn is_real_directory(&self, path: &[u8]) -> Result<bool, UpstrokeError> {
        Ok(looked_at(self.on_disk(path)?)?.is_some_and(|metadata| metadata.is_dir()))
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
/// `None` when nothing does (`NotFound`, `NotADirectory`), and any other
/// failure to look is an error that names the path, never "nothing".
fn looked_at(path: PathBuf) -> Result<Option<Metadata>, UpstrokeError> {
    match std::fs::symlink_metadata(&path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(source) => match source.kind() {
            ErrorKind::NotFound | ErrorKind::NotADirectory => Ok(None),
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
