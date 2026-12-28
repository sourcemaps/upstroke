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

/// What to do about a refused link at the public boundary, among the run folders or in one.
const REPLACE_THE_LINK: &str = "Replace the link itself with the needed original directory or file \
     from a trusted copy, or move the unused link outside the checkout. Commit any tracked repair \
     before a fresh run";

/// Refuses a symbolic link at `.upstroke` or `.upstroke/runs` in `checkout`, at an entry immediately
/// under `runs` or at a direct child of a real run directory there and, for a resume of `run`, at or
/// anywhere below its public directory. The scan checks the locations startup and recovery may use
/// for run files and cleanup.
///
/// Scans entries reported as directories after checking for symbolic links. The walk of `run` has
/// no bound on the entries it reads. The scans are point-in-time observations.
pub(super) fn refuse_links_on_the_way(
    checkout: &Path,
    run: Option<&str>,
) -> Result<(), UpstrokeError> {
    for folder in [checkout.join(".upstroke"), rundir::runs_root(checkout)] {
        if standing_at(&folder)?.is_some_and(|kind| kind.is_symlink()) {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "`{}` is a symbolic link at Upstroke's public directory boundary. \
                     {REPLACE_THE_LINK}",
                    folder.display()
                ),
            });
        }
    }
    if let Some(run) = run {
        if let Some(link) = link_at_or_below(&rundir::public_dir(checkout, run))? {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "`{}` is a symbolic link at or inside the selected public run folder. Preserve \
                     the run's files. Restore needed entries from a matching trusted copy at the \
                     recorded public location, replacing the links themselves. Move unused links \
                     outside the checkout. Resume from the original starting directory. For a \
                     fresh run, use a clean checkout without links in the public paths it scans",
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
                    "`{}` is a symbolic link directly under `.upstroke/runs`. \
                     {REPLACE_THE_LINK}",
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
                        "`{}` is a symbolic link directly inside a public run folder. \
                         {REPLACE_THE_LINK}",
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

/// Refuses the private folder a resume's log names when it lies in this checkout, or when
/// [`checkout_around`] finds a Git checkout marker.
pub(super) fn refuse_a_private_folder_in_the_checkout(
    workspace: &Workspace,
    private_dir: &Path,
) -> Result<(), UpstrokeError> {
    if lies_in(private_dir, workspace.root())? {
        return Err(UpstrokeError::Refused {
            message: format!(
                "private run folder `{}` resolves inside checkout `{}`. Start a new run with a \
                 private root outside the checkout",
                private_dir.display(),
                workspace.root().display()
            ),
        });
    }
    if let Some(checkout) = checkout_around(private_dir)? {
        return Err(UpstrokeError::Refused {
            message: format!(
                "private run folder `{}` has a Git checkout marker at `{}` along its resolved \
                 ancestry. Restore the trusted private layout at its recorded path so the run \
                 folder resolves outside the checkout and clear of the reported marker. For a \
                 fresh run, choose a private root outside Git checkouts whose `runs` and run \
                 directories resolve beneath it, with no checkout markers along that path",
                private_dir.display(),
                checkout.join(".git").display()
            ),
        });
    }
    Ok(())
}

/// The first directory with a Git checkout marker ([`is_checkout`]) among the resolved `private_dir`
/// and its ancestors, up to the boundary containing the authorized private root. That boundary is not
/// checked.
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

/// Whether `place` has a Git checkout marker: a non-directory `.git` entry, including a stale
/// gitfile, or a `.git` directory that contains a `HEAD` entry. The probe follows `.git` links and
/// treats `NotFound` as absence.
fn is_checkout(place: &Path) -> Result<bool, UpstrokeError> {
    let git = place.join(".git");
    let head = git.join("HEAD");
    let (looked_up, found) = match fs::metadata(&git) {
        Ok(found) if found.is_dir() => (&head, fs::symlink_metadata(&head).map(drop)),
        found => (&git, found.map(drop)),
    };
    match found {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(UpstrokeError::Refused {
            message: format!(
                "could not inspect Git checkout marker `{}` ({error}). Check access to that path \
                 and its parents, then retry",
                looked_up.display()
            ),
        }),
    }
}

/// `path` with every link on the way followed.
fn resolved(path: &Path) -> Result<PathBuf, UpstrokeError> {
    fs::canonicalize(path).map_err(|error| not_looked_at(path, &error))
}

/// Whether the resolved `folder` is `root` or lies below it, by device and inode.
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

/// Compare the canonical path components returned by Windows.
#[cfg(not(unix))]
fn lies_in(folder: &Path, root: &Path) -> Result<bool, UpstrokeError> {
    Ok(resolved(folder)?.starts_with(resolved(root)?))
}

/// The type the OS reports for the entry at `path` itself, or `None` on `NotFound`.
fn standing_at(path: &Path) -> Result<Option<fs::FileType>, UpstrokeError> {
    match fs::symlink_metadata(path) {
        Ok(found) => Ok(Some(found.file_type())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(not_looked_at(path, &error)),
    }
}

/// Returns the directory entries, or an empty list if opening or iterating the listing returns
/// `NotFound`. Such an error while iterating discards the entries already listed.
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
            "could not inspect `{}` during startup ({error}). Check the entry type and access to \
             the path and its parents, then retry",
            path.display()
        ),
    }
}

/// Calls `make` if the checkout-root `.upstroke/.gitignore` is missing or is a readable, empty
/// regular file. Production callers pass `Workspace::ensure_run_exclusions`. A nonempty file passes
/// this check if it is regular, readable UTF-8 and contains `*` anywhere.
///
/// `repo_root` is the starting directory. After the containment check, this helper scans the
/// checkout root and the starting directory before inspecting the ignore entry.
///
/// The scans are point-in-time observations. The maker reads the ignore path again without comparing
/// file identity. A replacement after the last applicable check can affect the write, and an
/// interrupted write can leave partial contents. The test-only sequential resume calls the maker
/// directly.
pub(super) fn make_missing_run_exclusion(
    workspace: &Workspace,
    repo_root: &Path,
    make: impl FnOnce() -> Result<(), UpstrokeError>,
) -> Result<(), UpstrokeError> {
    if !lies_in(repo_root, workspace.root())? {
        return Err(UpstrokeError::Refused {
            message: format!(
                "starting directory `{}` compares outside Git's checkout at `{}`. Use a starting \
                 directory within that checkout",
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
        Err(error) => format!("reading it as UTF-8 failed ({error})"),
    };
    Err(UpstrokeError::Refused {
        message: format!(
            "Upstroke's ignore file `{}` is unusable ({why}). Replace the entry itself with a \
             readable regular UTF-8 file containing the single line `*`. Commit any tracked repair \
             before a fresh run",
            path.display()
        ),
    })
}

enum Found {
    Usable,
    Empty,
    Unusable(&'static str),
}

/// What stands at `path`. It is read only when its reported type is a regular file, because reading a
/// named pipe can block.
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
