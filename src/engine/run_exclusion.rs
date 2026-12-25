#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::error::UpstrokeError;
use crate::rundir;
use crate::workspace::Workspace;

/// What a refused `upstroke run` tells the user to do. Only a clean checkout starts a run.
pub(super) const BEFORE_A_RUN: &str =
    "Move it out of the checkout, and commit that change if Git tracks it.";

/// What a refused resume tells the user to do.
pub(super) const BEFORE_A_RESUME: &str = "Move it out of the checkout, then resume again.";

/// Refuses a link at `.upstroke` or `.upstroke/runs` in `checkout`, one among the run folders there
/// or directly in one of them and, for a resume of `run`, one at that run's folder or anywhere in it.
/// A repository can commit a link, and the engine opens, writes and removes a run's files without
/// asking whether one stands on the way.
///
/// A link put there after this look is not noticed.
pub(super) fn refuse_links_on_the_way(
    checkout: &Path,
    run: Option<&str>,
) -> Result<(), UpstrokeError> {
    for folder in [checkout.join(".upstroke"), rundir::runs_root(checkout)] {
        if standing_at(&folder)?.is_some_and(|kind| kind.is_symlink()) {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "`{}` is a link. upstroke keeps a run's files in the checkout and never writes \
                     or removes them through a link, because a repository can commit one. For a \
                     new run, move the link out of the checkout, and commit that change if Git \
                     tracks it. This version doesn't resume a run through this link, nor one whose \
                     run folder isn't where it was when the run started. This command started no \
                     worker and wrote nothing through it.",
                    folder.display()
                ),
            });
        }
    }
    let mut left: Vec<PathBuf> = run
        .map(|run| rundir::public_dir(checkout, run))
        .into_iter()
        .collect();
    while let Some(path) = left.pop() {
        let Some(kind) = standing_at(&path)? else {
            continue;
        };
        if kind.is_symlink() {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "`{}` is a link at or inside the run's own folder, and upstroke never makes \
                     one there. Move it, and any other link anywhere in that folder, out of the \
                     checkout. Where a link stands in for a real file or folder, put the real \
                     one in its place. Then resume again. This command started no worker and \
                     wrote nothing through it.",
                    path.display()
                ),
            });
        }
        if kind.is_dir() {
            left.extend(entries_of(&path)?);
        }
    }
    for entry in entries_of(&rundir::runs_root(checkout))? {
        let Some(found) = standing_at(&entry)? else {
            continue;
        };
        if found.is_symlink() {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "`{}` is a link among upstroke's run folders. upstroke never makes one there, \
                     and a repository can commit one. A run and a resume clear away what stopped \
                     starts left in these folders, and never go through a link for that. Move the \
                     link out of the checkout. Where it stands in for a real file or folder, put \
                     the real one in its place. For a new run, commit that change if Git tracks \
                     it. Then run the command again. This command started no worker and wrote \
                     nothing through it.",
                    entry.display()
                ),
            });
        }
        if !found.is_dir() {
            continue;
        }
        for inside in entries_of(&entry)? {
            if standing_at(&inside)?.is_some_and(|kind| kind.is_symlink()) {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "`{}` is a link in a run's folder, and upstroke never makes one there. \
                         upstroke opens files in these folders, its lock files among them, and a \
                         repository can commit a link to a file it must not open. Move the link \
                         out of the checkout. Where it stands in for a real file or folder, put \
                         the real one in its place. For a new run, commit that change if Git \
                         tracks it. Then run the command again. This command started no worker and \
                         wrote nothing through it.",
                        inside.display()
                    ),
                });
            }
        }
    }
    Ok(())
}

/// Refuses the private folder a resume's log names when it lies in the checkout: a repository can
/// commit both, and the engine writes a run's settings and reviews there without asking whether a
/// link stands at one of their files.
pub(super) fn refuse_a_private_folder_in_the_checkout(
    workspace: &Workspace,
    private_dir: &Path,
) -> Result<(), UpstrokeError> {
    let resolved =
        |path: &Path| fs::canonicalize(path).map_err(|error| not_looked_at(path, &error));
    if resolved(private_dir)?.starts_with(resolved(workspace.root())?) {
        return Err(UpstrokeError::Refused {
            message: format!(
                "this run's log names `{}` as its private folder, and that lies in the checkout. \
                 A resume goes on only with a private folder outside the checkout, because a \
                 repository can commit such a folder together with the log. This command started \
                 no worker and wrote nothing there.",
                private_dir.display()
            ),
        });
    }
    Ok(())
}

/// What stands at `path` itself, or `None` for nothing.
fn standing_at(path: &Path) -> Result<Option<fs::FileType>, UpstrokeError> {
    match fs::symlink_metadata(path) {
        Ok(found) => Ok(Some(found.file_type())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(not_looked_at(path, &error)),
    }
}

/// What a folder holds: nothing, if it is gone by now.
fn entries_of(folder: &Path) -> Result<Vec<PathBuf>, UpstrokeError> {
    let listed: std::io::Result<Vec<PathBuf>> =
        fs::read_dir(folder).and_then(|entries| entries.map(|entry| Ok(entry?.path())).collect());
    match listed {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        listed => listed.map_err(|error| not_looked_at(folder, &error)),
    }
}

fn not_looked_at(path: &Path, error: &std::io::Error) -> UpstrokeError {
    UpstrokeError::Refused {
        message: format!(
            "`{}` can't be looked at: {error}. A run's files go there, and upstroke first makes \
             sure that no link stands on the way. This command started no worker and wrote \
             nothing there.",
            path.display()
        ),
    }
}

/// Calls `make`, which is `Workspace::ensure_run_exclusions`, only when `.upstroke/.gitignore` is
/// missing or empty, and refuses whatever else can't serve. That function reads the file again and
/// replaces it when that read fails, and it reads and writes through a link, which a repository can
/// commit. So a command reaches it only through here. The engine for schema 1 to 3 runs, which only
/// its own tests still start, calls it directly. A process killed while it writes leaves an empty
/// file.
///
/// `repo_root` is where the run's files go. It is a folder below the workspace's root when the
/// command was started in one.
///
/// A file put there between this look and that write is not noticed.
pub(super) fn make_missing_run_exclusion(
    workspace: &Workspace,
    repo_root: &Path,
    way_out: &str,
    make: impl FnOnce() -> Result<(), UpstrokeError>,
) -> Result<(), UpstrokeError> {
    for checkout in [workspace.root(), repo_root] {
        refuse_links_on_the_way(checkout, None)?;
    }
    let path = workspace.root().join(".upstroke").join(".gitignore");
    let why = match look(&path) {
        Ok(Found::Usable) => return Ok(()),
        Ok(Found::Empty) => return make(),
        Ok(Found::Unusable(why)) => why.to_owned(),
        Err(error) if error.kind() == ErrorKind::NotFound => return make(),
        Err(error) => format!("it can't be read: {error}"),
    };
    Err(UpstrokeError::Refused {
        message: format!(
            "`{}` can't serve as upstroke's ignore file: {why}. upstroke writes that file only \
             where it is missing or empty. {way_out} This command started no worker and left that \
             file as it was.",
            path.display()
        ),
    })
}

enum Found {
    Usable,
    Empty,
    Unusable(&'static str),
}

/// What stands at `path`. It is read only once it is known to be a plain file, because reading a
/// named pipe or a device may never end.
fn look(path: &Path) -> std::io::Result<Found> {
    let kind = fs::symlink_metadata(path)?.file_type();
    if kind.is_symlink() {
        return Ok(Found::Unusable("it is a link"));
    }
    if !kind.is_file() {
        return Ok(Found::Unusable("it is not a plain file"));
    }
    let text = fs::read_to_string(path)?;
    Ok(if text.is_empty() {
        Found::Empty
    } else if text.contains('*') {
        Found::Usable
    } else {
        Found::Unusable("it holds no `*`")
    })
}
