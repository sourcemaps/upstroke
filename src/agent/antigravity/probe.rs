use super::CLI;
use crate::agent::proc::ProcessOutput;
use crate::error::UpstrokeError;
use crate::ir::Effort;

pub(super) const REQUIRED_FLAGS: [&str; 7] = [
    "--output-format",
    "--input-format",
    "--disable-slash-commands",
    "--model",
    "--effort",
    "--settings",
    "--resume",
];

const REQUIRED_VALUES: [(&str, &str); 2] = [
    ("--output-format", "stream-json"),
    ("--input-format", "text"),
];

pub(super) fn check_completed(
    program: &str,
    flag: &str,
    out: &ProcessOutput,
) -> Result<(), UpstrokeError> {
    let failure = if out.output_limited {
        "exceeded the output limit".to_owned()
    } else if out.timed_out {
        "timed out".to_owned()
    } else if out.code != Some(0) {
        format!("exited with {:?}: {}", out.code, out.stderr.trim())
    } else {
        return Ok(());
    };
    Err(UpstrokeError::Agent {
        message: format!("`{program}` {flag} {failure}"),
    })
}

pub(super) fn checked_help(program: &str, help: &ProcessOutput) -> Result<String, UpstrokeError> {
    check_completed(program, "--help", help)?;
    [&help.stdout, &help.stderr]
        .into_iter()
        .find(|stream| !stream.trim().is_empty())
        .cloned()
        .ok_or_else(|| UpstrokeError::Agent {
            message: format!("`{program}` --help printed nothing on stdout or stderr"),
        })
}

pub(super) fn validate_help(version: &str, help: &str) -> Result<(), UpstrokeError> {
    let column = option_column(help);
    let flags = REQUIRED_FLAGS
        .into_iter()
        .filter(|flag| !help.lines().any(|line| declares(line, column, flag)))
        .map(str::to_owned);
    let values = REQUIRED_VALUES
        .into_iter()
        .filter(|(flag, value)| !option_advertises(help, flag, value))
        .map(|(flag, value)| format!("{flag} {value}"));
    let efforts = Effort::ALL
        .into_iter()
        .map(|effort| effort.to_string())
        .filter(|level| !option_advertises(help, "--effort", level))
        .map(|level| format!("--effort {level}"));
    let missing: Vec<String> = flags.chain(values).chain(efforts).collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(UpstrokeError::Agent {
        message: format!(
            "{CLI} {version} does not advertise what this adapter requires: {}. Refusing before \
             spend, because known-good behavior is pinned per version — upgrade upstroke or pin \
             an older {CLI}.",
            missing.join(", ")
        ),
    })
}

/// Whether `value` is a whole item of the first parenthesised list in the entry that declares
/// `flag`. The prose around that list and any later list can name a value the option rejects.
fn option_advertises(help: &str, flag: &str, value: &str) -> bool {
    let column = option_column(help);
    let mut lines = help
        .lines()
        .skip_while(|line| !declares(line, column, flag));
    let declaration = lines.next();
    let continuation =
        lines.take_while(|line| indent(line) > column && !line.trim_start().starts_with('-'));
    let entry: Vec<&str> = declaration.into_iter().chain(continuation).collect();
    entry
        .join(" ")
        .split_once('(')
        .and_then(|(_, rest)| rest.split_once(')'))
        .is_some_and(|(choices, _)| choices.split([',', '|']).any(|item| item.trim() == value))
}

fn option_column(help: &str) -> usize {
    help.lines()
        .filter(|line| line.trim_start().starts_with('-'))
        .map(indent)
        .min()
        .unwrap_or_default()
}

/// Whether `line` opens an option's entry and `flag` is one of its names: the dash words,
/// separated by commas, that the entry starts with.
fn declares(line: &str, column: usize, flag: &str) -> bool {
    if indent(line) != column {
        return false;
    }
    for word in line.split(',').map(str::trim_start) {
        let name = word
            .split(|character: char| character.is_whitespace() || matches!(character, '=' | ':'))
            .next();
        if name == Some(flag) {
            return true;
        }
        // Another name follows only where a comma ends this one.
        if !word.starts_with('-') || name != Some(word) {
            return false;
        }
    }
    false
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

pub(super) fn advertises_subcommand(help: &str, name: &str) -> bool {
    help.lines()
        .skip_while(|line| line.trim() != "Available subcommands:")
        .skip(1)
        .take_while(|line| line.starts_with(char::is_whitespace))
        .any(|line| line.split_whitespace().next() == Some(name))
}
