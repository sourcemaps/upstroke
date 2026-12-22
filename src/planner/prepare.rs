#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

mod output;

use std::fmt;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::planner::visible;

const STATE: &str = ".upstroke";

/// What `prepare` is asked to check.
pub struct Options {
    pub output: PathBuf,
}

/// What was true at one moment: the output's parent was an existing directory outside Upstroke's
/// state, and nothing was at the output's path. Nothing is reserved, so a later writer must check
/// again and must create the file only if it is still absent.
#[derive(Debug)]
pub struct Prepared {
    output: PathBuf,
    parent: PathBuf,
}

impl Prepared {
    /// The resolved parent joined to the typed name: exactly the path that was checked.
    pub fn output(&self) -> &Path {
        &self.output
    }

    /// The output's parent directory, resolved once.
    pub fn parent(&self) -> &Path {
        &self.parent
    }
}

/// Why `prepare` refused. Each one prints as one line that names no path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    StartingDirectory(ErrorKind),
    OutputName,
    ProtectedLocation,
    OutputParent,
    StateDirectory(ErrorKind),
    OutputExists,
    OutputUnreadable(ErrorKind),
}

impl fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = match self {
            Refusal::StartingDirectory(kind) => {
                format!("could not determine the starting directory: {kind}")
            }
            Refusal::OutputName => "the output needs an ordinary file name".to_string(),
            Refusal::ProtectedLocation => "the output is in a protected location".to_string(),
            Refusal::OutputParent => {
                "could not verify an existing output parent directory".to_string()
            }
            Refusal::StateDirectory(kind) => {
                format!("could not resolve an Upstroke state directory: {kind}")
            }
            Refusal::OutputExists => "the output already exists".to_string(),
            Refusal::OutputUnreadable(kind) => format!("could not inspect the output: {kind}"),
        };
        let reason = visible(&reason);
        write!(formatter, "{reason}. Nothing was asked or spent.")
    }
}

impl std::error::Error for Refusal {}

/// Checks the output in four steps, in this order: the path as typed, the starting directory, the
/// parent outside every state directory, and nothing at the target.
pub fn prepare(options: &Options) -> Result<Prepared, Refusal> {
    let name = output::typed_name(&options.output)?;
    if let Err(error) = std::env::current_dir() {
        return Err(Refusal::StartingDirectory(error.kind()));
    }
    let home = crate::rundir::default_private_root();
    let states = state_directories(&home, Path::new(STATE));
    let target = output::target(&options.output, name, &states)?;
    Ok(Prepared {
        output: target.output,
        parent: target.parent,
    })
}

/// The four state directories: the per-user root, the project's root, and the `runs` of each.
fn state_directories(home: &Path, project: &Path) -> [PathBuf; 4] {
    [
        home.to_path_buf(),
        home.join("runs"),
        project.to_path_buf(),
        project.join("runs"),
    ]
}
