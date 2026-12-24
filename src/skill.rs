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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Error;

    fn package() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
    }

    fn with_crlf() -> String {
        text().replace('\n', "\r\n")
    }

    fn same(found: impl AsRef<[u8]>) -> bool {
        holds_the_skill(found.as_ref()).expect("reading from memory succeeds")
    }

    /// The message of a refusal. Anything else fails the test.
    fn refusal<T: std::fmt::Debug>(result: Result<T, UpstrokeError>) -> String {
        match result {
            Err(UpstrokeError::Refused { message }) => message,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn every_agent_name_is_an_adapter_id() {
        for agent in Agent::ALL {
            let id = agent.id();
            assert!(
                crate::agent::ADAPTERS
                    .iter()
                    .any(|adapter| adapter.id() == id),
                "{id} is no adapter's id"
            );
        }
        for agent in [
            Agent::ClaudeCode,
            Agent::Codex,
            Agent::Copilot,
            Agent::Antigravity,
        ] {
            let times = Agent::ALL.iter().filter(|each| **each == agent).count();
            assert_eq!(times, 1, "{agent:?}");
        }
        assert_eq!(
            Agent::ALL.map(Agent::id),
            ["claude-code", "codex", "copilot", "antigravity"]
        );
    }

    #[test]
    fn each_agent_has_its_folder_and_codex_shares_one_with_copilot() {
        let home = Home(PathBuf::from("home"));
        let claude: PathBuf = ["home", ".claude", "skills", "upstroke"].iter().collect();
        let shared: PathBuf = ["home", ".agents", "skills", "upstroke"].iter().collect();
        let antigravity: PathBuf = ["home", ".gemini", "config", "skills", "upstroke"]
            .iter()
            .collect();
        for (agent, dir) in [
            (Agent::ClaudeCode, &claude),
            (Agent::Codex, &shared),
            (Agent::Copilot, &shared),
            (Agent::Antigravity, &antigravity),
        ] {
            let place = home.place(agent);
            assert_eq!(place.dir(), dir, "{agent:?}");
            assert_eq!(place.file(), dir.join("SKILL.md"), "{agent:?}");
        }
        assert_eq!(home.place(Agent::Codex), home.place(Agent::Copilot));
        assert_ne!(home.place(Agent::ClaudeCode), home.place(Agent::Codex));
        assert_ne!(home.place(Agent::Antigravity), home.place(Agent::Codex));
        assert_ne!(
            home.place(Agent::ClaudeCode),
            home.place(Agent::Antigravity)
        );
    }

    #[test]
    fn line_endings_do_not_count_and_everything_else_does() {
        let lf = text();
        let crlf = with_crlf();
        assert!(!lf.contains('\r'));
        assert!(same(&lf), "LF");
        assert!(same(&crlf), "CRLF");
        assert!(same(lf.replacen('\n', "\r\n", 3)), "both mixed");

        for (what, form) in [("LF", &lf), ("CRLF", &crlf)] {
            let lone_cr = form.replacen("name: ", "name:\r ", 1);
            assert_eq!(lone_cr.len(), form.len() + 1);
            assert!(!same(lone_cr), "{what} with a lone CR inside a line");

            let changed = form.replacen("name: ", "Name: ", 1);
            assert_ne!(&changed, form);
            assert!(!same(changed), "{what} with one byte changed");

            let (_, shorter) = form.as_bytes().split_last().expect("the skill has text");
            assert!(!same(shorter), "{what} with the last byte missing");

            assert!(!same(format!("{form}x")), "{what} with one byte more");
        }
        assert!(
            !same(crlf.replacen("\r\n", "\r\r\n", 1)),
            "a lone CR before a CRLF pair"
        );
        assert!(!same(""), "empty");
    }

    /// Gives bytes without end, and an error once more than `allowed` were asked for in all.
    struct Endless {
        allowed: usize,
    }

    impl Read for Endless {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            self.allowed = self
                .allowed
                .checked_sub(buffer.len())
                .ok_or_else(|| Error::other("asked for more than the limit"))?;
            buffer.fill(b'x');
            Ok(buffer.len())
        }
    }

    #[test]
    fn the_comparison_stops_at_the_limit() {
        // The limit is worked out here, so that a larger one in the code is an error.
        let allowed = with_crlf().len() + 1;
        let answer = holds_the_skill(Endless { allowed });
        assert!(!answer.expect("nothing is read past the limit"));
    }

    #[test]
    fn the_full_crlf_form_fits_inside_the_limit() {
        let crlf = with_crlf();
        let length = u64::try_from(crlf.len()).expect("the length fits");
        assert_eq!(length + 1, limit(&text()));
        assert!(same(crlf));
    }

    #[test]
    fn each_state_leads_to_the_documented_step() {
        let path = Path::new("SKILL.md");
        let denied = Error::from(ErrorKind::PermissionDenied);
        // `None` is a refusal. The cells are install, install with force, uninstall, and uninstall
        // with force.
        let table = [
            (
                State::NotInstalled,
                [
                    Some(Step::Write),
                    Some(Step::Write),
                    Some(Step::Nothing),
                    Some(Step::Nothing),
                ],
            ),
            (
                State::Installed,
                [
                    Some(Step::Nothing),
                    Some(Step::Nothing),
                    Some(Step::Delete),
                    Some(Step::Delete),
                ],
            ),
            (
                State::Differs(path),
                [None, Some(Step::Write), None, Some(Step::Delete)],
            ),
            (
                State::NotManaged(path, Reason::Link),
                [None, None, None, None],
            ),
            (State::CannotBeRead(path, denied), [None, None, None, None]),
        ];
        let asked = [
            (Change::Install, false),
            (Change::Install, true),
            (Change::Uninstall, false),
            (Change::Uninstall, true),
        ];
        for (state, cells) in &table {
            for ((change, force), wanted) in asked.into_iter().zip(cells) {
                let what = format!("{state:?}, {change:?}, force {force}");
                let decided = decide(change, state, force);
                match wanted {
                    Some(step) => assert_eq!(&decided.expect(&what), step, "{what}"),
                    None => assert!(
                        matches!(decided, Err(UpstrokeError::Refused { .. })),
                        "{what}: {decided:?}"
                    ),
                }
            }
        }
    }

    #[test]
    fn only_a_look_that_finds_nothing_counts_as_nothing() {
        let path = Path::new("SKILL.md");
        let mut unreadable = 0;
        for stage in [Stage::Looking, Stage::Opening, Stage::Reading] {
            for kind in [
                ErrorKind::NotFound,
                ErrorKind::PermissionDenied,
                ErrorKind::NotADirectory,
                ErrorKind::Other,
            ] {
                let what = format!("{stage:?}, {kind:?}");
                let state = failed(stage, path, Error::from(kind));
                if matches!(stage, Stage::Looking) && kind == ErrorKind::NotFound {
                    assert!(matches!(state, State::NotInstalled), "{what}: {state:?}");
                    continue;
                }
                match &state {
                    State::CannotBeRead(named, error) => {
                        assert_eq!((*named, error.kind()), (path, kind), "{what}");
                    }
                    other => panic!("{what}: {other:?}"),
                }
                for force in [false, true] {
                    let message = refusal(decide(Change::Install, &state, force));
                    assert!(
                        message.starts_with("SKILL.md cannot be read: "),
                        "{what}, force {force}: {message}"
                    );
                }
                unreadable += 1;
            }
        }
        assert_eq!(unreadable, 11);
    }

    #[test]
    fn an_unusable_home_is_refused() {
        let missing = package().join(crate::ulid::ulid());
        let file = package().join("Cargo.toml");
        let missing_shown = missing.display().to_string();
        let file_shown = file.display().to_string();
        for (home, reason) in [
            (None, "no home directory is known".to_owned()),
            (
                Some(PathBuf::new()),
                "the home directory \"\" is not an absolute path".to_owned(),
            ),
            (
                Some(PathBuf::from("src")),
                "the home directory \"src\" is not an absolute path".to_owned(),
            ),
            (
                Some(missing),
                format!("the home directory \"{missing_shown}\" does not exist"),
            ),
            (
                Some(file),
                format!("the home directory \"{file_shown}\" is not a directory"),
            ),
        ] {
            assert_eq!(
                refusal(Home::check(home)),
                format!("{reason}. Nothing was changed")
            );
        }
    }

    /// Every text is compared whole with one written out here, which holds the home as [`SHOWN`]:
    /// that settles the number of lines and leaves no room for a control character.
    #[test]
    fn a_path_cannot_add_a_line_to_the_report() {
        const RAW: &str = "ho\nme\x1b[2J";
        const SHOWN: &str = r"ho me\u{1b}[2J";
        let shown = |parts: &[&str]| {
            let mut path = PathBuf::from(SHOWN);
            path.extend(parts);
            path.display().to_string()
        };
        let home = Home(PathBuf::from(RAW));

        let shared = shown(&[".agents", "skills"]);
        for (agent, file, readers, after_deleting) in [
            (
                Agent::ClaudeCode,
                shown(&[".claude", "skills", "upstroke", "SKILL.md"]),
                "Claude Code",
                "it was read by Claude Code".to_owned(),
            ),
            (
                Agent::Codex,
                shown(&[".agents", "skills", "upstroke", "SKILL.md"]),
                "Codex, GitHub Copilot and Antigravity",
                "it was read by Codex, GitHub Copilot and Antigravity".to_owned(),
            ),
            (
                Agent::Antigravity,
                shown(&[".gemini", "config", "skills", "upstroke", "SKILL.md"]),
                "Antigravity",
                format!(
                    "Antigravity also reads {shared}; `upstroke skill status` shows whether the \
                     skill is there"
                ),
            ),
        ] {
            let place = home.place(agent);
            assert_eq!(place.shown(), file);
            assert_eq!(
                report(&place, Change::Install, Step::Write),
                format!("installed {file}\n  read by {readers}\n")
            );
            assert_eq!(
                report(&place, Change::Install, Step::Nothing),
                format!("already installed: {file}\n  read by {readers}\n")
            );
            assert_eq!(
                report(&place, Change::Uninstall, Step::Delete),
                format!("deleted {file}\n  {after_deleting}\n")
            );
            assert_eq!(
                report(&place, Change::Uninstall, Step::Nothing),
                format!("not installed: {file}\n  nothing to delete\n")
            );
        }

        let place = home.place(Agent::ClaudeCode);
        let dir = shown(&[".claude", "skills", "upstroke"]);
        let file = shown(&[".claude", "skills", "upstroke", "SKILL.md"]);
        for (change, verb) in [(Change::Install, "replace"), (Change::Uninstall, "delete")] {
            assert_eq!(
                refusal(decide(change, &State::Differs(place.file()), false)),
                format!(
                    "{file} differs from the skill in this upstroke: it was edited, or another \
                     version wrote it. Nothing was changed. Copy it first if you want to keep it, \
                     then add --force to {verb} it"
                )
            );
        }
        for (state, message) in [
            (
                State::NotManaged(place.dir(), Reason::Link),
                format!(
                    "{dir} is a link, so upstroke leaves it and what it points to alone. Nothing \
                     was changed. Delete the link yourself if you do not want it"
                ),
            ),
            (
                State::NotManaged(place.dir(), Reason::NotAFolder),
                format!(
                    "{dir} is not a folder, so upstroke leaves it alone. Nothing was changed. \
                     Move or delete it yourself if you do not want it"
                ),
            ),
            (
                State::NotManaged(place.file(), Reason::NotAnOrdinaryFile),
                format!(
                    "{file} is not an ordinary file, so upstroke leaves it alone. Nothing was \
                     changed. Move or delete it yourself if you do not want it"
                ),
            ),
            (
                State::CannotBeRead(place.file(), Error::other("bad\nnews\x1b")),
                format!(r"{file} cannot be read: bad news\u{{1b}}. Nothing was changed"),
            ),
        ] {
            for change in [Change::Install, Change::Uninstall] {
                for force in [false, true] {
                    assert_eq!(refusal(decide(change, &state, force)), message);
                }
            }
        }
        // The home is a relative path, so this refusal is the same on every system.
        assert_eq!(
            refusal(Home::check(Some(PathBuf::from(RAW)))),
            format!("the home directory \"{SHOWN}\" is not an absolute path. Nothing was changed")
        );
    }

    #[test]
    fn the_status_report_names_each_folder_its_state_and_its_readers() {
        let src = package().join("src");
        let file = |parts: &[&str]| {
            let mut path = src.clone();
            path.extend(parts);
            path.join("upstroke").join("SKILL.md").display().to_string()
        };
        let claude = file(&[".claude", "skills"]);
        let shared = file(&[".agents", "skills"]);
        let antigravity = file(&[".gemini", "config", "skills"]);
        let wanted = format!(
            "{claude}: not installed\n  \
             read by Claude Code (--agent claude-code)\n\
             {shared}: not installed\n  \
             read by Codex, GitHub Copilot and Antigravity (--agent codex or copilot)\n\
             {antigravity}: not installed\n  \
             read by Antigravity (--agent antigravity)\n"
        );
        let home = Home::check(Some(src)).expect("the package has a src directory");
        assert_eq!(status(&home), wanted);
    }
}
