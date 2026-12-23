//! The skill that ships with upstroke: its text, the folder each agent reads it from, what is there
//! now, and what a command may do about it. Nothing here changes a file.
#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use crate::error::UpstrokeError;
use crate::util::terminal::{TerminalLines, one_line};

const SKILL: &str = include_str!("../skills/upstroke/SKILL.md");

/// The skill's text with LF line endings, whatever endings the build's checkout had.
#[must_use]
pub fn text() -> String {
    SKILL.replace("\r\n", "\n")
}

/// An agent that can read the skill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agent {
    ClaudeCode,
    Codex,
    Copilot,
    Antigravity,
}

impl Agent {
    /// Every agent, once each.
    pub const ALL: [Self; 4] = [
        Self::ClaudeCode,
        Self::Codex,
        Self::Copilot,
        Self::Antigravity,
    ];

    /// The agent's name on the command line, which is also its adapter's id.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::Copilot => "copilot",
            Self::Antigravity => "antigravity",
        }
    }

    const fn folder(self) -> Folder {
        match self {
            Self::ClaudeCode => Folder::Claude,
            Self::Codex | Self::Copilot => Folder::Shared,
            Self::Antigravity => Folder::Antigravity,
        }
    }
}

/// A folder of skills under the home directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Folder {
    Claude,
    Shared,
    Antigravity,
}

impl Folder {
    /// The folders in the order a report lists them.
    const ALL: [Self; 3] = [Self::Claude, Self::Shared, Self::Antigravity];

    const fn parts(self) -> &'static [&'static str] {
        match self {
            Self::Claude => &[".claude", "skills"],
            Self::Shared => &[".agents", "skills"],
            Self::Antigravity => &[".gemini", "config", "skills"],
        }
    }

    /// The agents that read this folder, as a report names them.
    const fn readers(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Shared => "Codex, GitHub Copilot and Antigravity",
            Self::Antigravity => "Antigravity",
        }
    }

    /// The values of `--agent` that choose this folder, as a report names them.
    const fn agent_values(self) -> &'static str {
        match self {
            Self::Claude => "claude-code",
            Self::Shared => "codex or copilot",
            Self::Antigravity => "antigravity",
        }
    }
}

/// A home directory that was an existing directory, at an absolute path, when it was checked.
#[derive(Debug)]
pub struct Home(PathBuf);

impl Home {
    /// Accepts an absolute path to an existing directory, or to a link to one.
    ///
    /// # Errors
    ///
    /// [`UpstrokeError::Refused`], with the reason, for everything else: no path, an empty or
    /// relative one, or one that is missing, cannot be read or is not a directory.
    pub fn check(home: Option<PathBuf>) -> Result<Self, UpstrokeError> {
        let Some(home) = home else {
            return Err(refused("no home directory is known"));
        };
        let problem = if home.is_absolute() {
            match std::fs::metadata(&home) {
                Ok(found) if found.is_dir() => return Ok(Self(home)),
                Ok(_) => "is not a directory".to_owned(),
                Err(error) if error.kind() == ErrorKind::NotFound => "does not exist".to_owned(),
                Err(error) => format!("cannot be read: {error}"),
            }
        } else {
            "is not an absolute path".to_owned()
        };
        let shown = one_line(home.display().to_string());
        Err(refused(&format!(
            "the home directory \"{shown}\" {problem}"
        )))
    }

    /// Where the skill belongs for `agent` in this home. Nothing has to exist there.
    #[must_use]
    pub fn place(&self, agent: Agent) -> Place {
        self.place_in(agent.folder())
    }

    fn place_in(&self, folder: Folder) -> Place {
        let dir = self.skills(folder).join("upstroke");
        let file = dir.join("SKILL.md");
        Place {
            folder,
            shared: self.skills(Folder::Shared),
            dir,
            file,
        }
    }

    fn skills(&self, folder: Folder) -> PathBuf {
        let mut path = self.0.clone();
        // One part at a time, so that Windows shows one kind of separator.
        path.extend(folder.parts());
        path
    }
}

/// The skill's directory and file in one folder of one home.
#[derive(Debug, PartialEq, Eq)]
pub struct Place {
    folder: Folder,
    /// The shared folder of skills in the same home, which Antigravity reads beside its own.
    shared: PathBuf,
    dir: PathBuf,
    file: PathBuf,
}

impl Place {
    /// The directory `upstroke` inside the agent's folder of skills.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The file `SKILL.md` inside [`Place::dir`].
    #[must_use]
    pub fn file(&self) -> &Path {
        &self.file
    }

    /// The path of [`Place::file`] as one line of text, safe to print whatever is in it.
    #[must_use]
    pub fn shown(&self) -> String {
        one_line(self.file.display().to_string())
    }
}

/// What a command was asked to do with the skill at a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Install,
    Uninstall,
}

/// The one thing left to do for a [`Change`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Write [`text`] to the place's file.
    Write,
    /// Delete the place's file.
    Delete,
    /// The place already is as the change wants it.
    Nothing,
}

/// Looks at `place` once and says what `change` needs. With `force`, a file that differs from the
/// skill may be replaced or deleted. This changes nothing itself.
///
/// # Errors
///
/// [`UpstrokeError::Refused`], with the reason and what to do, when the file differs and `force` is
/// off, when a link or anything else upstroke does not write is in the way, and when the place
/// cannot be read.
pub fn next_step(place: &Place, change: Change, force: bool) -> Result<Step, UpstrokeError> {
    decide(change, &look(place), force)
}

/// Looks at each folder of `home` and says what is there and which agents read it: two lines for
/// each folder.
#[must_use]
pub fn status(home: &Home) -> String {
    let mut lines = TerminalLines::default();
    for folder in Folder::ALL {
        let place = home.place_in(folder);
        let file = place.file.display();
        match look(&place) {
            State::NotInstalled => lines.push(format_args!("{file}: not installed")),
            State::Installed => lines.push(format_args!("{file}: installed")),
            State::Differs(_) => lines.push(format_args!(
                "{file}: differs (edited, or written by another version of upstroke)"
            )),
            State::NotManaged(path, reason) => lines.push(format_args!(
                "{file}: not managed: {} {}",
                path.display(),
                reason.text()
            )),
            State::CannotBeRead(_, error) => {
                lines.push(format_args!("{file}: cannot be read: {error}"));
            }
        }
        lines.push(format_args!(
            "  read by {} (--agent {})",
            folder.readers(),
            folder.agent_values()
        ));
    }
    lines.into_string()
}

/// Says in two lines what was done at `place`, once `step` is carried out for `change`.
#[must_use]
pub fn report(place: &Place, change: Change, step: Step) -> String {
    let file = place.file.display();
    let readers = place.folder.readers();
    let mut lines = TerminalLines::default();
    match (step, change) {
        (Step::Write, Change::Install | Change::Uninstall) => {
            lines.push(format_args!("installed {file}"));
            lines.push(format_args!("  read by {readers}"));
        }
        (Step::Nothing, Change::Install) => {
            lines.push(format_args!("already installed: {file}"));
            lines.push(format_args!("  read by {readers}"));
        }
        (Step::Delete, Change::Install | Change::Uninstall) => {
            lines.push(format_args!("deleted {file}"));
            match place.folder {
                Folder::Claude | Folder::Shared => {
                    lines.push(format_args!("  it was read by {readers}"));
                }
                Folder::Antigravity => lines.push(format_args!(
                    "  Antigravity also reads {}; `upstroke skill status` shows whether the skill \
                     is there",
                    place.shared.display()
                )),
            }
        }
        (Step::Nothing, Change::Uninstall) => {
            lines.push(format_args!("not installed: {file}"));
            lines.push(format_args!("  nothing to delete"));
        }
    }
    lines.into_string()
}

/// What one look finds at a place, with the path that a refusal names.
#[derive(Debug)]
enum State<'a> {
    NotInstalled,
    Installed,
    Differs(&'a Path),
    NotManaged(&'a Path, Reason),
    CannotBeRead(&'a Path, std::io::Error),
}

/// Why upstroke does not manage what it found.
#[derive(Debug, Clone, Copy)]
enum Reason {
    Link,
    NotAFolder,
    NotAnOrdinaryFile,
}

impl Reason {
    /// The reason as it follows the path.
    const fn text(self) -> &'static str {
        match self {
            Self::Link => "is a link",
            Self::NotAFolder => "is not a folder",
            Self::NotAnOrdinaryFile => "is not an ordinary file",
        }
    }
}

/// The steps of a look that can fail.
#[derive(Debug, Clone, Copy)]
enum Stage {
    Looking,
    Opening,
    Reading,
}

/// `force` overrides a difference and nothing else.
fn decide(change: Change, state: &State<'_>, force: bool) -> Result<Step, UpstrokeError> {
    match (state, change) {
        (State::NotInstalled, Change::Install) => Ok(Step::Write),
        (State::NotInstalled, Change::Uninstall) | (State::Installed, Change::Install) => {
            Ok(Step::Nothing)
        }
        (State::Installed, Change::Uninstall) => Ok(Step::Delete),
        (State::Differs(_), Change::Install) if force => Ok(Step::Write),
        (State::Differs(_), Change::Uninstall) if force => Ok(Step::Delete),
        (State::Differs(file), Change::Install) => Err(differs(file, "replace")),
        (State::Differs(file), Change::Uninstall) => Err(differs(file, "delete")),
        (State::NotManaged(path, reason), Change::Install | Change::Uninstall) => {
            Err(not_managed(path, *reason))
        }
        (State::CannotBeRead(path, error), Change::Install | Change::Uninstall) => Err(refused(
            &one_line(format!("{} cannot be read: {error}", path.display())),
        )),
    }
}

/// The one look at a place. Each type is checked before anything is opened, so that a pipe cannot
/// block the command.
fn look(place: &Place) -> State<'_> {
    let Place { dir, file, .. } = place;
    match std::fs::symlink_metadata(dir) {
        Ok(found) if found.is_symlink() => return State::NotManaged(dir, Reason::Link),
        Ok(found) if !found.is_dir() => return State::NotManaged(dir, Reason::NotAFolder),
        Ok(_) => {}
        Err(error) => return failed(Stage::Looking, dir, error),
    }
    match std::fs::symlink_metadata(file) {
        Ok(found) if found.is_symlink() => return State::NotManaged(file, Reason::Link),
        Ok(found) if !found.is_file() => {
            return State::NotManaged(file, Reason::NotAnOrdinaryFile);
        }
        Ok(_) => {}
        Err(error) => return failed(Stage::Looking, file, error),
    }
    let opened = match File::open(file) {
        Ok(opened) => opened,
        Err(error) => return failed(Stage::Opening, file, error),
    };
    match holds_the_skill(opened) {
        Ok(true) => State::Installed,
        Ok(false) => State::Differs(file),
        Err(error) => failed(Stage::Reading, file, error),
    }
}

/// "Not found" means that nothing is installed only while looking. From opening or reading it is an
/// error like any other, because the look had found a file.
fn failed(stage: Stage, path: &Path, error: std::io::Error) -> State<'_> {
    match (stage, error.kind()) {
        (Stage::Looking, ErrorKind::NotFound) => State::NotInstalled,
        (Stage::Looking | Stage::Opening | Stage::Reading, _) => State::CannotBeRead(path, error),
    }
}

/// Whether `found` holds the skill's text, with LF or CRLF line endings. It is closed before the
/// comparison.
fn holds_the_skill(found: impl Read) -> std::io::Result<bool> {
    let text = text();
    let mut bytes = Vec::new();
    found.take(limit(&text)).read_to_end(&mut bytes)?;
    let mut with_lf = Vec::with_capacity(bytes.len());
    for byte in bytes {
        // Only the CR of a CRLF pair goes: any other one is a difference.
        if byte == b'\n' && with_lf.last() == Some(&b'\r') {
            with_lf.pop();
        }
        with_lf.push(byte);
    }
    Ok(with_lf == text.as_bytes())
}

/// The most bytes a look reads: all of `text`, which has LF line endings, with CRLF ones instead,
/// and one more, so that a longer file is seen to be longer.
fn limit(text: &str) -> u64 {
    let with_crlf: u64 = text.bytes().map(|byte| 1 + u64::from(byte == b'\n')).sum();
    with_crlf + 1
}

fn differs(file: &Path, verb: &str) -> UpstrokeError {
    let file = one_line(file.display().to_string());
    UpstrokeError::Refused {
        message: format!(
            "{file} differs from the skill in this upstroke: it was edited, or another version \
             wrote it. Nothing was changed. Copy it first if you want to keep it, then add --force \
             to {verb} it"
        ),
    }
}

fn not_managed(path: &Path, reason: Reason) -> UpstrokeError {
    let path = one_line(path.display().to_string());
    let what = reason.text();
    let message = match reason {
        Reason::Link => format!(
            "{path} {what}, so upstroke leaves it and what it points to alone. Nothing was \
             changed. Delete the link yourself if you do not want it"
        ),
        Reason::NotAFolder | Reason::NotAnOrdinaryFile => format!(
            "{path} {what}, so upstroke leaves it alone. Nothing was changed. Move or delete it \
             yourself if you do not want it"
        ),
    };
    UpstrokeError::Refused { message }
}

fn refused(reason: &str) -> UpstrokeError {
    UpstrokeError::Refused {
        message: format!("{reason}. Nothing was changed"),
    }
}
