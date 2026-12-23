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

/// Refuses whatever stands at `.upstroke/.gitignore` that `Workspace::ensure_run_exclusions` must
/// not write over, and writes nothing itself. That function reads and writes through a link, which
/// a repository can commit, and it replaces a file without `*` or one it can't read as text. So
/// call this directly before each call of it. A missing file goes on to be made. So does an empty
/// one, which a process killed during that write leaves.
///
/// A file exchanged between this look and that write is not noticed.
pub(super) fn refuse_unusable_run_exclusion(workspace: &Workspace) -> Result<(), UpstrokeError> {
    let path = workspace.root().join(".upstroke").join(".gitignore");
    let why = match unusable(&path) {
        Ok(None) => return Ok(()),
        Ok(Some(why)) => why.to_owned(),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => format!("it can't be read: {error}"),
    };
    Err(UpstrokeError::Refused {
        message: format!(
            "`{}` can't serve as upstroke's ignore file: {why}. upstroke keeps a run's files out \
             of Git with a plain file there that holds `*`, and never replaces what it finds. \
             Remove it, or add a line `*` if the file is yours, and commit that change if Git \
             tracks the file. No worker was started and nothing was overwritten.",
            path.display()
        ),
    })
}

/// Why the file at `path` can't be the ignore file, if it can't. It is read only once it is known
/// to be a plain file, because reading a named pipe or a device may never end.
fn unusable(path: &Path) -> std::io::Result<Option<&'static str>> {
    let kind = fs::symlink_metadata(path)?.file_type();
    if kind.is_symlink() {
        return Ok(Some("it is a link"));
    }
    if !kind.is_file() {
        return Ok(Some("it is not a plain file"));
    }
    let text = fs::read_to_string(path)?;
    Ok((!text.is_empty() && !text.contains('*')).then_some("it holds no `*`"))
}
