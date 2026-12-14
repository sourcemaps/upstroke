//! Extended notes: `docs/internals/agent/antigravity.md`
#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::PathBuf;
use std::time::Duration;

use serde::Serialize;

use super::bin::{self, Invocation};
use super::proc::ProcessOutput;
use super::{AgentAdapter, Caps, Discovery, TaskRun, probe_request};
use crate::error::UpstrokeError;
use crate::ir::{Effort, Outcome, OutcomeStatus, PermissionMode};
use crate::runner::{CommandSpec, Runner};

pub const ADAPTER_ID: &str = "antigravity";

const CLI: &str = "agy";

const PROBE_TIMEOUT: Duration = Duration::from_secs(60);

const INSTALL_HINT: &str =
    "Install the Antigravity CLI (`agy`) there, or select a different agent.";

const REQUIRED_FLAGS: [&str; 7] = [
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

mod probe_ordinal {
    pub const VERSION: u32 = 0;
    pub const HELP: u32 = 1;
}

pub struct AntigravityAdapter;

impl AgentAdapter for AntigravityAdapter {
    fn id(&self) -> &'static str {
        ADAPTER_ID
    }

    fn probe(&self, runner: &dyn Runner) -> Result<Caps, UpstrokeError> {
        let invocation = cli();
        let program = invocation.display();
        let out = runner
            .run_blocking(&probe_request(
                ADAPTER_ID,
                invocation.spec(&["--version".to_owned()])?,
                probe_ordinal::VERSION,
                PROBE_TIMEOUT,
            )?)
            .map_err(|cause| {
                bin::boundary_refused(CLI, INSTALL_HINT, &UpstrokeError::from(cause))
            })?;
        check_completed(&program, "--version", &out)?;
        let version = bin::extract_version(&out.stdout);
        if version.is_empty() {
            return Err(UpstrokeError::Agent {
                message: format!("`{program}` --version printed no version"),
            });
        }

        let help = runner.run_blocking(&probe_request(
            ADAPTER_ID,
            invocation.spec(&["--help".to_owned()])?,
            probe_ordinal::HELP,
            PROBE_TIMEOUT,
        )?)?;
        let help_text = checked_help(&program, &help)?;
        validate_help(&version, &help_text)?;
        Ok(Caps {
            version,
            json_output: true,
            session_resume: true,
            cost_reporting: false,
            read_only_mode: true,
            acp: advertises_subcommand(&help_text, "acp"),
            model_list: advertises_subcommand(&help_text, "models"),
        })
    }

    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        cli().spec(&build_args(run)?)
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        Ok(parse_output(out))
    }

    fn discover(&self, _runner: &dyn Runner, _caps: &Caps) -> Result<Discovery, UpstrokeError> {
        Ok(Discovery::unknown().with_note(
            "auth state and the live model listing were not queried, because discovery for this \
             agent uses neither the network nor spend; the roster is the catalog shipped with \
             upstroke, not something confirmed here",
        ))
    }
}

fn cli() -> Invocation {
    Invocation::named(CLI)
}

fn check_completed(program: &str, flag: &str, out: &ProcessOutput) -> Result<(), UpstrokeError> {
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

fn checked_help(program: &str, help: &ProcessOutput) -> Result<String, UpstrokeError> {
    check_completed(program, "--help", help)?;
    [&help.stdout, &help.stderr]
        .into_iter()
        .find(|stream| !stream.trim().is_empty())
        .cloned()
        .ok_or_else(|| UpstrokeError::Agent {
            message: format!("`{program}` --help printed nothing on stdout or stderr"),
        })
}

fn validate_help(version: &str, help: &str) -> Result<(), UpstrokeError> {
    let flags = REQUIRED_FLAGS
        .into_iter()
        .filter(|flag| !super::advertises_flag(help, flag))
        .map(str::to_owned);
    let values = REQUIRED_VALUES
        .into_iter()
        .filter(|(flag, value)| !option_advertises(help, flag, value))
        .map(|(flag, value)| format!("{flag} {value}"));
    let efforts = super::missing_effort_levels(help)
        .into_iter()
        .map(|effort| format!("--effort {effort}"));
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

fn option_advertises(help: &str, flag: &str, value: &str) -> bool {
    let declarations = help.lines().filter(|line| declares(line, flag));
    let Some(column) = declarations.map(indent).min() else {
        return false;
    };
    let mut in_block = false;
    help.lines().any(|line| {
        if indent(line) <= column || line.trim_start().starts_with('-') {
            in_block = indent(line) == column && declares(line, flag);
        }
        in_block && names_value(line, value)
    })
}

fn declares(line: &str, flag: &str) -> bool {
    let mut names = line.trim_start().split([' ', '\t', ',', '=', ':']);
    names.next() == Some(flag)
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn names_value(line: &str, value: &str) -> bool {
    line.split(|character: char| !character.is_ascii_alphanumeric() && character != '-')
        .any(|token| token == value)
}

fn advertises_subcommand(help: &str, name: &str) -> bool {
    help.lines()
        .skip_while(|line| line.trim() != "Available subcommands:")
        .skip(1)
        .take_while(|line| line.starts_with(char::is_whitespace))
        .any(|line| line.split_whitespace().next() == Some(name))
}

pub fn build_args(run: &TaskRun) -> Result<Vec<String>, UpstrokeError> {
    let profile = &run.profile;
    let effort = resolve_effort(&profile.model, profile.effort)?;
    let mut args = vec![
        "--output-format".to_owned(),
        "stream-json".to_owned(),
        "--input-format".to_owned(),
        "text".to_owned(),
        "--disable-slash-commands".to_owned(),
        "--model".to_owned(),
        profile.model.clone(),
    ];
    if let Some(effort) = effort {
        args.push("--effort".to_owned());
        args.push(effort.to_string());
    }
    args.push("--settings".to_owned());
    args.push(session_settings(run)?);
    if let Some(session) = &run.resume_session {
        args.push("--resume".to_owned());
        args.push(session.clone());
    }
    args.extend(profile.extra_args.iter().cloned());
    Ok(args)
}

fn resolve_effort(model: &str, effort: Option<Effort>) -> Result<Option<Effort>, UpstrokeError> {
    let (base, pinned) = match pinned_effort(model) {
        Some((base, pinned)) => (base, Some(pinned)),
        None => (model, None),
    };
    let Some(supported) = supported_efforts(base) else {
        return Ok(effort);
    };
    let requested = pinned.or(effort);
    if let Some(level) = requested.filter(|level| !supported.contains(level)) {
        return Err(UpstrokeError::Refused {
            message: format!(
                "antigravity model `{model}` does not support effort `{level}`; supported levels: \
                 {}. Pin `{base}` with effort {} instead.",
                join_levels(supported.iter(), ", "),
                join_levels(supported.iter().rev().take(2), " or ")
            ),
        });
    }
    match (pinned, effort) {
        (Some(pinned), Some(asked)) if pinned != asked => Err(UpstrokeError::Refused {
            message: format!(
                "antigravity model `{model}` fixes effort `{pinned}`, which conflicts with the \
                 requested effort `{asked}`. Pin the unsuffixed base model `{base}` instead and \
                 choose the effort separately; supported levels: {}.",
                join_levels(supported.iter(), ", ")
            ),
        }),
        (Some(_), _) => Ok(None),
        (None, _) => Ok(effort),
    }
}

fn pinned_effort(model: &str) -> Option<(&str, Effort)> {
    let (base, suffix) = model.rsplit_once('-')?;
    supported_efforts(base)?;
    let pinned = Effort::ALL
        .into_iter()
        .find(|effort| effort.to_string() == suffix)?;
    Some((base, pinned))
}

fn supported_efforts(base: &str) -> Option<&'static [Effort]> {
    match base {
        "gemini-4-neon" | "gemini-4-hydrogen" => {
            Some(&[Effort::Low, Effort::Medium, Effort::High, Effort::XHigh])
        }
        "gemini-4-carbon" => Some(&[Effort::Low, Effort::Medium, Effort::High]),
        _ => None,
    }
}

fn join_levels<'a>(levels: impl Iterator<Item = &'a Effort>, separator: &str) -> String {
    levels
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(separator)
}

#[derive(Serialize)]
struct SessionSettings {
    #[serde(rename = "toolPermission")]
    tool_permission: &'static str,
    permissions: Permissions,
}

#[derive(Serialize)]
struct Permissions {
    #[serde(skip_serializing_if = "Option::is_none")]
    allow: Option<Vec<String>>,
    deny: [&'static str; 2],
}

fn session_settings(run: &TaskRun) -> Result<String, UpstrokeError> {
    let gates = run.gate_cmds.iter();
    let permissions = match run.profile.permissions {
        PermissionMode::ReadOnly => Permissions {
            allow: None,
            deny: ["write_file(*)", "command(*)"],
        },
        PermissionMode::Edit => Permissions {
            allow: Some(gates.map(|gate| format!("command({gate})")).collect()),
            deny: ["command(curl)", "command(wget)"],
        },
    };
    let settings = SessionSettings {
        tool_permission: "request-review",
        permissions,
    };
    serde_json::to_string(&settings).map_err(|error| UpstrokeError::Agent {
        message: format!("the `{CLI}` session settings could not be serialized: {error}"),
    })
}

fn parse_output(out: &ProcessOutput) -> Outcome {
    Outcome {
        status: OutcomeStatus::AgentError,
        diff: String::new(),
        detail: None,
        session_id: None,
        usage: None,
        cost_usd: None,
        transcript_path: PathBuf::new(),
        duration: out.duration,
    }
}
