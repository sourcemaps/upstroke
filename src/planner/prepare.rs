#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

mod output;

use std::fmt;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use crate::planner::{MAX_BRIEF_BYTES, request, visible};

const STATE: &str = ".upstroke";

/// What `prepare` is asked to check.
pub struct Options {
    pub output: PathBuf,
    pub brief: Brief,
}

/// The brief: the text itself, or a file to read it from.
pub enum Brief {
    Text(String),
    File(PathBuf),
}

/// What was true at one moment: the output's parent was an existing directory outside Upstroke's
/// state, and nothing was at the output's path. Nothing is reserved, so a later writer must check
/// again and must create the file only if it is still absent.
#[derive(Debug)]
pub struct Prepared {
    output: PathBuf,
    parent: PathBuf,
    prompt: String,
    brief_bytes: usize,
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

    /// The prompt built from the accepted brief.
    pub fn prompt(&self) -> &str {
        &self.prompt
    }

    /// The accepted brief's length in bytes.
    pub fn brief_bytes(&self) -> usize {
        self.brief_bytes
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
    BriefUnreadable(ErrorKind),
    BriefTooLarge,
    BriefNotUtf8,
    BriefBlank,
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
            Refusal::BriefUnreadable(kind) => format!("could not read the brief: {kind}"),
            Refusal::BriefTooLarge => format!("the brief exceeds {MAX_BRIEF_BYTES} bytes"),
            Refusal::BriefNotUtf8 => "the brief contains invalid UTF-8".to_string(),
            Refusal::BriefBlank => "the brief must contain non-whitespace text".to_string(),
        };
        let reason = visible(&reason);
        write!(formatter, "{reason}. Nothing was asked or spent.")
    }
}

impl std::error::Error for Refusal {}

/// Checks the output in four steps, in this order: the path as typed, the starting directory, the
/// parent outside every state directory, and nothing at the target. Only then is the brief read.
pub fn prepare(options: &Options) -> Result<Prepared, Refusal> {
    let name = output::typed_name(&options.output)?;
    if let Err(error) = std::env::current_dir() {
        return Err(Refusal::StartingDirectory(error.kind()));
    }
    let home = crate::rundir::default_private_root();
    let states = state_directories(&home, Path::new(STATE));
    let target = output::target(&options.output, name, &states)?;
    let brief = match &options.brief {
        Brief::Text(text) => accepted(text.as_bytes())?,
        // Opened once and read once, whatever its type: a pipe works, and a pipe that nobody
        // writes to makes the command wait, as `cat` does. That is intended, and the command
        // holds no lock while it waits.
        Brief::File(path) => match std::fs::File::open(path) {
            Ok(file) => accepted(file)?,
            Err(error) => return Err(Refusal::BriefUnreadable(error.kind())),
        },
    };
    Ok(Prepared {
        output: target.output,
        parent: target.parent,
        prompt: request::prompt(&brief),
        brief_bytes: brief.len(),
    })
}

/// The brief's text, by the same rules for both forms, in this order: more than `MAX_BRIEF_BYTES`
/// is refused, then bytes that are not UTF-8, then text that is empty or only whitespace. At most
/// one byte more than the limit is taken from the source, in one pass.
fn accepted(source: impl Read) -> Result<String, Refusal> {
    let mut bytes = Vec::new();
    let most = MAX_BRIEF_BYTES as u64 + 1;
    if let Err(error) = source.take(most).read_to_end(&mut bytes) {
        return Err(Refusal::BriefUnreadable(error.kind()));
    }
    if bytes.len() > MAX_BRIEF_BYTES {
        return Err(Refusal::BriefTooLarge);
    }
    let Ok(text) = String::from_utf8(bytes) else {
        return Err(Refusal::BriefNotUtf8);
    };
    if text.trim().is_empty() {
        return Err(Refusal::BriefBlank);
    }
    Ok(text)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace_manager::fixture::{scratch, write_file};

    /// An absent output in the scratch tree, and the brief.
    fn options(tree: &Path, brief: Brief) -> Options {
        Options {
            output: tree.join("plan.md"),
            brief,
        }
    }

    /// A refusal's whole line for `reason`.
    fn told(reason: &str) -> String {
        format!("{reason}. Nothing was asked or spent.")
    }

    /// A source that never ends, counting the bytes taken from it.
    struct Endless {
        taken: usize,
    }

    impl Read for Endless {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            buf.fill(b'a');
            self.taken += buf.len();
            Ok(buf.len())
        }
    }

    /// A source that hands out its bytes one at a time.
    struct Trickle<'a>(&'a [u8]);

    impl Read for Trickle<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            match (self.0.split_first(), buf.first_mut()) {
                (Some((&byte, rest)), Some(slot)) => {
                    *slot = byte;
                    self.0 = rest;
                    Ok(1)
                }
                _ => Ok(0),
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_brief_that_is_not_a_regular_file_is_read_like_any_other() {
        let tree = scratch("prepare-brief-device");
        let brief = Brief::File(PathBuf::from("/dev/null"));
        let refused = prepare(&options(tree.path(), brief)).err();
        assert_eq!(refused, Some(Refusal::BriefBlank));
    }

    #[test]
    fn a_brief_is_read_in_one_pass_of_at_most_one_byte_over_the_limit() {
        let mut endless = Endless { taken: 0 };
        assert_eq!(accepted(&mut endless), Err(Refusal::BriefTooLarge));
        let taken = endless.taken;
        assert!(taken <= MAX_BRIEF_BYTES + 1, "{taken} bytes were taken");

        let text = "plan \u{e9} \u{2713}\n".repeat(1_000);
        let read = accepted(Trickle(text.as_bytes()));
        assert_eq!(read, Ok(text));
        let over = "a".repeat(MAX_BRIEF_BYTES + 1);
        let read = accepted(Trickle(over.as_bytes()));
        assert_eq!(read, Err(Refusal::BriefTooLarge));
    }

    #[test]
    fn a_brief_of_exactly_the_limit_is_accepted_as_text_and_as_a_file() {
        let tree = scratch("prepare-brief-limit");
        let file = tree.path().join("brief.md");
        let at_limit = "a".repeat(MAX_BRIEF_BYTES);
        write_file(&file, at_limit.as_bytes());
        for brief in [Brief::Text(at_limit.clone()), Brief::File(file.clone())] {
            let prepared = prepare(&options(tree.path(), brief)).expect("the limit is accepted");
            assert_eq!(prepared.brief_bytes(), MAX_BRIEF_BYTES);
            assert_eq!(prepared.prompt(), request::prompt(&at_limit));
        }

        let over = format!("{at_limit}a");
        write_file(&file, over.as_bytes());
        for brief in [Brief::Text(over), Brief::File(file)] {
            let refused = prepare(&options(tree.path(), brief)).err();
            assert_eq!(refused, Some(Refusal::BriefTooLarge));
        }
    }

    #[test]
    fn an_unusable_brief_is_refused_without_its_text_or_file_name() {
        let tree = scratch("prepare-brief-unusable");
        let invalid = tree.path().join("secret-invalid.md");
        write_file(&invalid, b"secret text \xff\xfe");
        let blank = tree.path().join("secret-blank.md");
        write_file(&blank, b" \t\r\n \n");
        let absent = tree.path().join("secret-absent.md");
        let kind = ErrorKind::NotFound;
        let cases = [
            (Brief::File(invalid), Refusal::BriefNotUtf8),
            (Brief::Text(" \t\r\n ".to_string()), Refusal::BriefBlank),
            (Brief::File(blank), Refusal::BriefBlank),
            (Brief::File(absent), Refusal::BriefUnreadable(kind)),
        ];
        for (brief, refusal) in cases {
            let shown = refusal.to_string();
            assert_eq!(prepare(&options(tree.path(), brief)).err(), Some(refusal));
            assert!(!shown.contains("secret"), "{shown}");
        }

        let shown = [
            Refusal::BriefNotUtf8.to_string(),
            Refusal::BriefBlank.to_string(),
            Refusal::BriefUnreadable(kind).to_string(),
        ];
        let expected = [
            told("the brief contains invalid UTF-8"),
            told("the brief must contain non-whitespace text"),
            told(&format!("could not read the brief: {kind}")),
        ];
        assert_eq!(shown, expected);
    }
}
