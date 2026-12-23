//! The skill that ships with upstroke: its text, and the folder each agent reads it from.
#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::error::UpstrokeError;
use crate::util::terminal::one_line;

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
#[derive(Clone, Copy)]
enum Folder {
    Claude,
    Shared,
    Antigravity,
}

impl Folder {
    const fn parts(self) -> &'static [&'static str] {
        match self {
            Self::Claude => &[".claude", "skills"],
            Self::Shared => &[".agents", "skills"],
            Self::Antigravity => &[".gemini", "config", "skills"],
        }
    }
}

#[expect(dead_code, reason = "nothing reports on the folders yet")]
impl Folder {
    /// The folders in the order a report lists them.
    const ALL: [Self; 3] = [Self::Claude, Self::Shared, Self::Antigravity];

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
        let mut dir = self.0.clone();
        // One part at a time, so that Windows shows one kind of separator.
        dir.extend(agent.folder().parts());
        dir.push("upstroke");
        let file = dir.join("SKILL.md");
        Place { dir, file }
    }
}

/// The skill's directory and file in one folder of one home.
#[derive(Debug, PartialEq, Eq)]
pub struct Place {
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
}

fn refused(reason: &str) -> UpstrokeError {
    UpstrokeError::Refused {
        message: format!("{reason}. Nothing was changed"),
    }
}
