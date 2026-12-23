#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use crate::error::UpstrokeError;
use crate::workspace::Workspace;

/// What a refused `upstroke run` tells the user to do. Only a clean checkout starts a run.
pub(super) const BEFORE_A_RUN: &str = "\
    Remove it, or add a line `*` if the file is yours, and commit that change if Git tracks the \
    file.";

/// What a refused resume tells the user to do.
pub(super) const BEFORE_A_RESUME: &str = "\
    Move it out of the checkout, or add a line `*` if the file is yours, then resume again.";

/// The same for a run with a schema 1 to 3 log; it goes with the engine that drives those runs.
/// That resume first puts the checkout back to the run's last commit. So an edit would not last, and
/// where that commit holds the file as it stands, `git clean` would then delete the run's own log.
pub(super) const BEFORE_A_SEQUENTIAL_RESUME: &str = "\
    If the run's branch holds it as it stands, this run can't go on: commit the repair on your own \
    branch and start a new run. Otherwise move it out of the checkout, commit nothing, and resume \
    again.";

/// Calls `make`, which is `Workspace::ensure_run_exclusions`, only when `.upstroke/.gitignore` is
/// missing or empty, and refuses whatever else can't serve. That function reads the file again and
/// replaces it when that read fails, and it reads and writes through a link, which a repository can
/// commit. So never call it anywhere else in the engine. A process killed while it writes leaves an
/// empty file.
///
/// A file put there between this look and that write is not noticed.
pub(super) fn make_missing_run_exclusion(
    workspace: &Workspace,
    way_out: &str,
    make: impl FnOnce() -> Result<(), UpstrokeError>,
) -> Result<(), UpstrokeError> {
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
            "`{}` can't serve as upstroke's ignore file: {why}. upstroke keeps a run's files out \
             of Git with a plain file there that holds `*`, and never replaces what it finds. \
             {way_out} This command started no worker and left that file as it was.",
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
