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

/// What has to hold before `upstroke run` goes on past the ignore file.
pub(super) const BEFORE_A_RUN: &str = "A run starts only when nothing stands there, or an empty \
     file, or a plain UTF-8 file with a `*` in it.";

/// What has to hold before a resume goes on past it.
pub(super) const BEFORE_A_RESUME: &str = "A resume goes on only when nothing stands there, or an \
     empty file, or a plain UTF-8 file with a `*` in it.";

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
                    "`{}` is a link. A run and a resume write and remove files there, and a \
                     repository can commit a link, so they stop at one. A run can be resumed only \
                     with its folder where it was when the run started. This command started no \
                     worker.",
                    folder.display()
                ),
            });
        }
    }
    if let Some(run) = run {
        if let Some(link) = link_at_or_below(&rundir::public_dir(checkout, run))? {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "`{}` is a link at or inside the run's own folder, and upstroke never makes \
                     one there. A resume opens and writes files in that folder, and a repository \
                     can commit a link, so it stops at one. A run can be resumed only with its \
                     folder where it was when the run started, its log and plan in it, and no \
                     link. This command started no worker and wrote nothing through it.",
                    link.display()
                ),
            });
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
                     starts left in these folders, so they refuse a link they find there. A run \
                     can be resumed only with its folder where it was when the run started. This \
                     command started no worker.",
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
                         repository can commit a link to a file it must not open. A run can be \
                         resumed only with its folder where it was when the run started, its log \
                         and plan in it, and no link. This command started no worker.",
                        inside.display()
                    ),
                });
            }
        }
    }
    Ok(())
}

/// The first link found at `top` or anywhere below it.
fn link_at_or_below(top: &Path) -> Result<Option<PathBuf>, UpstrokeError> {
    let mut left = vec![top.to_path_buf()];
    while let Some(path) = left.pop() {
        let Some(kind) = standing_at(&path)? else {
            continue;
        };
        if kind.is_symlink() {
            return Ok(Some(path));
        }
        if kind.is_dir() {
            left.extend(entries_of(&path)?);
        }
    }
    Ok(None)
}

/// Refuses the private folder a resume's log names when it lies in this checkout, or in another one
/// below the private root. A repository can commit that folder together with the log.
pub(super) fn refuse_a_private_folder_in_the_checkout(
    workspace: &Workspace,
    private_dir: &Path,
) -> Result<(), UpstrokeError> {
    if lies_in(private_dir, workspace.root())? {
        return Err(UpstrokeError::Refused {
            message: format!(
                "this run's log names `{}` as its private folder, and that lies in the checkout. A \
                 resume goes on only with a private folder outside the checkout, because a \
                 repository can commit such a folder together with the log. This command started \
                 no worker.",
                private_dir.display()
            ),
        });
    }
    if let Some(checkout) = checkout_around(private_dir)? {
        return Err(UpstrokeError::Refused {
            message: format!(
                "this run's log names `{}` as its private folder, and that lies in the Git \
                 checkout at `{}`. A repository can commit such a folder together with the log, \
                 so a resume stops there. This command started no worker.",
                private_dir.display(),
                checkout.display()
            ),
        });
    }
    Ok(())
}

/// The Git checkout that holds `private_dir` and not its private root, if one does: at `runs`, at
/// the run's own folder, or where a link at `runs` leads. The root itself is not asked. It is the
/// user's own: today's home folder gives it, or a caller of the library named it.
fn checkout_around(private_dir: &Path) -> Result<Option<PathBuf>, UpstrokeError> {
    let run = resolved(private_dir)?;
    // `RootDerived` takes a private folder only in the form `<private root>/runs/<run>`.
    let root = resolved(private_dir.ancestors().nth(2).unwrap_or(private_dir))?;
    for place in run.ancestors().take_while(|place| !root.starts_with(place)) {
        if is_checkout(place)? {
            return Ok(Some(place.to_path_buf()));
        }
    }
    Ok(None)
}

/// Whether Git could take `place` for the top of a checkout. It follows a link at `.git`, and it
/// passes over a folder of that name with no `HEAD` in it. `HEAD` itself can be a link that leads
/// nowhere yet.
fn is_checkout(place: &Path) -> Result<bool, UpstrokeError> {
    let git = place.join(".git");
    let found = fs::metadata(&git).and_then(|found| {
        if found.is_dir() {
            fs::symlink_metadata(git.join("HEAD")).map(drop)
        } else {
            Ok(())
        }
    });
    match found {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(UpstrokeError::Refused {
            message: format!(
                "`{}` can't be looked at: {error}. It could show that this run's private folder \
                 lies in a Git checkout, and a repository can commit such a folder, so a resume \
                 stops there. This command started no worker.",
                git.display()
            ),
        }),
    }
}

/// `path` with every link on the way followed.
fn resolved(path: &Path) -> Result<PathBuf, UpstrokeError> {
    fs::canonicalize(path).map_err(|error| not_looked_at(path, &error))
}

/// Whether `folder`, with every link on the way followed, is `root` or lies below it. The folders
/// themselves are compared, because a path can spell one in another letter case.
#[cfg(unix)]
fn lies_in(folder: &Path, root: &Path) -> Result<bool, UpstrokeError> {
    use std::os::unix::fs::MetadataExt as _;
    let found = |path: &Path| {
        fs::metadata(path)
            .map(|found| (found.dev(), found.ino()))
            .map_err(|error| not_looked_at(path, &error))
    };
    let root = found(root)?;
    for place in resolved(folder)?.ancestors() {
        if found(place)? == root {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Windows gives a resolved path in the letter case it is stored in.
#[cfg(not(unix))]
fn lies_in(folder: &Path, root: &Path) -> Result<bool, UpstrokeError> {
    Ok(resolved(folder)?.starts_with(resolved(root)?))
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
            "`{}` can't be looked at: {error}. A run's files go there, and a link could stand on \
             the way. This command started no worker.",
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
/// The folder a command was started in is asked about first. On Windows it can lie behind a link
/// that leads out of the checkout, and Git builds differ in whether they still find this repository
/// from there.
///
/// A file put there between this look and that write is not noticed.
pub(super) fn make_missing_run_exclusion(
    workspace: &Workspace,
    repo_root: &Path,
    way_out: &str,
    make: impl FnOnce() -> Result<(), UpstrokeError>,
) -> Result<(), UpstrokeError> {
    if !lies_in(repo_root, workspace.root())? {
        return Err(UpstrokeError::Refused {
            message: format!(
                "`{}`, the folder this command was started in, leads out of the checkout at `{}`. \
                 A run's files go below that folder, and a repository can commit a link that leads \
                 elsewhere, so a run and a resume stop there. This command started no worker.",
                repo_root.display(),
                workspace.root().display()
            ),
        });
    }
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
