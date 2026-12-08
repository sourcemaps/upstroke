#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use crate::error::UpstrokeError;

const NO_DIRECTORY: &str = "upstroke plan creates no directory";
const KEPT: &str =
    "where runs and this machine's records are kept; upstroke plan writes no plan there";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BriefSource {
    Text(String),
    File(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanOptions {
    pub brief: BriefSource,
    pub out: PathBuf,
    pub config: Option<PathBuf>,
    pub cwd: PathBuf,
    pub pools: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutTarget {
    pub dir: PathBuf,
    pub name: OsString,
}

impl OutTarget {
    pub fn path(&self) -> PathBuf {
        self.dir.join(&self.name)
    }
}

pub fn out_target(out: &Path, cwd: &Path) -> Result<OutTarget, UpstrokeError> {
    let given = if out.is_absolute() {
        out.to_path_buf()
    } else {
        cwd.join(out)
    };
    let path = shown(&given);
    let (Some(name), Some(parent)) = (given.file_name(), given.parent()) else {
        return Err(refused(&format!("--out {path} names no file")));
    };
    absent(&given, std::fs::symlink_metadata(&given))?;
    let dir = match std::fs::canonicalize(parent) {
        Ok(dir) if dir.is_dir() => dir,
        Ok(_) => return Err(unresolved(&path, parent, "it is not a directory")),
        Err(error) => return Err(unresolved(&path, parent, &error.to_string())),
    };
    if dir.components().any(|c| is_upstroke(c.as_os_str())) || is_upstroke(name) {
        let said = format!("--out {path} is under a .upstroke directory, {KEPT}");
        return Err(refused(&said));
    }
    Ok(OutTarget {
        dir,
        name: name.to_os_string(),
    })
}

fn absent<T>(out: &Path, looked: std::io::Result<T>) -> Result<(), UpstrokeError> {
    let said = match looked {
        Ok(_) => "exists; upstroke plan never replaces a file".to_owned(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => format!("could not be looked at: {error}"),
    };
    Err(refused(&format!("--out {} {said}", shown(out))))
}

fn unresolved(path: &str, parent: &Path, cause: &str) -> UpstrokeError {
    let dir = shown(parent);
    let said = format!("--out {path}: its directory {dir} could not be resolved");
    refused(&format!("{said}: {cause}; {NO_DIRECTORY}"))
}

fn is_upstroke(part: &OsStr) -> bool {
    part.as_encoded_bytes().eq_ignore_ascii_case(b".upstroke")
}

fn shown(path: &Path) -> String {
    crate::planner::visible(&path.display().to_string())
}

fn refused(said: &str) -> UpstrokeError {
    let message = format!("{said}. Nothing was asked or spent");
    UpstrokeError::Refused { message }
}
