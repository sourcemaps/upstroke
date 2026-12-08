#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::error::UpstrokeError;
use crate::ir::Effort;
use crate::planner::{MAX_BRIEF_BYTES, visible};
use crate::review::PassBinding;
use crate::topology::events::RunnerKind;
use crate::util::terminal::TerminalLines;

const NO_DIRECTORY: &str = "upstroke plan creates no directory";
const KEPT: &str =
    "where runs and this machine's records are kept; upstroke plan writes no plan there";
const CONTAINER: &str = concat!(
    "this configuration runs its agents in a container; upstroke plan starts its agent ",
    "on the host, with the host's sign-in and not the container's",
);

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

#[derive(Debug, Clone)]
pub struct Prepared {
    pub binding: PassBinding,
    pub effort: Effort,
    pub pool: Option<String>,
    pub prompt: String,
    pub brief_bytes: usize,
    pub out: OutTarget,
    pub warnings: Vec<String>,
}

impl Prepared {
    pub fn render_dry_run(&self) -> String {
        let mut lines = TerminalLines::default();
        for warning in &self.warnings {
            lines.push(format_args!("warning: {}", visible(warning)));
        }
        let agent = visible(&self.binding.agent);
        let model = visible(&self.binding.model);
        let effort = self.effort;
        let pool = match &self.pool {
            Some(name) => format!(", pool {}", visible(name)),
            None => String::new(),
        };
        lines.push(format_args!(
            "planner: would ask {agent} {model} at {effort} effort{pool}"
        ));
        let size = self.prompt.len();
        let brief = self.brief_bytes;
        lines.push(format_args!("prompt: {size} bytes (brief {brief} bytes)"));
        let path = shown(&self.out.path());
        lines.push(format_args!(
            "out: {path} does not exist; its directory does"
        ));
        lines.push(format_args!(
            "limit: 2 calls and one 30-minute budget for the probe and both calls"
        ));
        lines.push(format_args!("dry run: nothing was asked, written or spent"));
        lines.into_string()
    }
}

pub fn prepare(options: &PlanOptions) -> Result<Prepared, UpstrokeError> {
    let out = out_target(&options.out, &options.cwd)?;
    let brief = match &options.brief {
        BriefSource::Text(text) => read_brief(text.as_bytes())?,
        BriefSource::File(path) => read_brief(std::fs::File::open(path).map_err(unread)?)?,
    };
    let mut warnings = Vec::new();
    let cfg = crate::config::load(
        options.config.as_deref(),
        &options.cwd,
        options.pools.as_deref(),
        &mut warnings,
    )?;
    if cfg.runner.kind == RunnerKind::Container {
        return Err(refused(CONTAINER));
    }
    let binding = crate::review::primary_binding(&cfg);
    let effort = cfg.review_effort();
    let pooled = crate::capacity::pool_for(&binding.agent, &cfg.pools);
    let pool = pooled.map(|found| found.name.clone());
    if crate::agent::adapter::by_id(&binding.agent).is_none() {
        let agent = visible(&binding.agent);
        let model = visible(&binding.model);
        let gives = format!("the configuration gives the reviewer {agent}/{model}");
        let said = format!("{gives}, and this build has no adapter for {agent}");
        return Err(refused(&said));
    }
    let prompt = crate::planner::request::prompt(&brief);
    Ok(Prepared {
        binding,
        effort,
        pool,
        prompt,
        brief_bytes: brief.len(),
        out,
        warnings,
    })
}

fn read_brief<R: Read>(reader: R) -> Result<String, UpstrokeError> {
    let mut bytes = Vec::new();
    let mut bounded = reader.take(MAX_BRIEF_BYTES as u64 + 1);
    bounded.read_to_end(&mut bytes).map_err(unread)?;
    if bytes.len() > MAX_BRIEF_BYTES {
        let said = format!("the brief is longer than {MAX_BRIEF_BYTES} bytes");
        return Err(refused(&said));
    }
    let Ok(brief) = String::from_utf8(bytes) else {
        return Err(refused("the brief is not UTF-8 text"));
    };
    if brief.trim().is_empty() {
        return Err(refused("the brief is empty"));
    }
    Ok(brief)
}

fn unread(error: std::io::Error) -> UpstrokeError {
    refused(&format!("the brief could not be read: {error}"))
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
