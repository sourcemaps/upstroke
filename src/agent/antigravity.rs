//! Adapter for the Antigravity CLI (`agy`), which runs Google's Gemini 4 and hosted Claude 5.5
//! models as upstroke agents.
#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

mod output;
mod probe;

use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{fs, io};

use serde::Serialize;

use self::output::parse_output;
use self::probe::{advertises_subcommand, check_completed, checked_help, validate_help};
use super::bin::{self, Invocation};
use super::proc::ProcessOutput;
use super::{AgentAdapter, Caps, Discovery, TaskRun, probe_request};
use crate::error::UpstrokeError;
use crate::ir::{Effort, Outcome, PermissionMode};
use crate::runner::{CommandSpec, Runner};

/// The agent id that selects this adapter: `AgentAdapter::id` returns it and `agent::by_id`
/// matches it.
pub const ADAPTER_ID: &str = "antigravity";

pub(crate) const CLI: &str = "agy";

const PROBE_TIMEOUT: Duration = Duration::from_secs(60);

const INSTALL_HINT: &str =
    "Install the Antigravity CLI (`agy`) there, or select a different agent.";

const OWNED_FLAGS: [&str; 29] = [
    "dangerously-skip-permissions",
    "settings",
    "mode",
    "sandbox",
    "add-dir",
    "agent",
    "project",
    "new-project",
    "remote-agent",
    "remote-control",
    "server",
    "hub",
    "hub-port",
    "model",
    "effort",
    "output-format",
    "input-format",
    "disable-slash-commands",
    "resume",
    "conversation",
    "continue",
    "print",
    "prompt",
    "prompt-interactive",
    "p",
    "r",
    "c",
    "i",
    "m",
];

/// The entries at the top of a checkout that the Antigravity CLI reads as folders naming programs
/// to start, in the order the check looks them up.
const PROGRAM_FOLDERS: [&str; 4] = [".agents", ".agent", "_agents", "_agent"];

/// The entries such a folder may hold: their texts reach the model, and they start nothing.
const PASSING_ENTRIES: [&str; 2] = ["skills", "rules"];

/// The folder at the top of a checkout whose `config.json` can name one more folder with programs
/// the CLI starts.
const CONFIG_FOLDER: &str = ".gemini";

/// The file at the top of a checkout that names its submodules and says how Git treats each. The
/// CLI runs Git there, and Git can start what a submodule's own configuration names.
const SUBMODULE_FILE: &str = ".gitmodules";

/// The files at the top of a checkout whose text the CLI sends to the model, through a link too.
const INSTRUCTION_FILES: [&str; 2] = ["AGENTS.md", "GEMINI.md"];

/// The entries at the top of a checkout that an edit run's file tools may not write: those that
/// name programs to the CLI or submodules to Git, and `.git`, which names the repository the CLI
/// runs Git in.
const CLOSED_ENTRIES: [&str; 7] = [
    ".agents",
    ".agent",
    "_agents",
    "_agent",
    CONFIG_FOLDER,
    ".git",
    SUBMODULE_FILE,
];

/// Where, below the user's home, the CLI makes the worktree of a sub-agent that gets one.
const SUBAGENT_WORKTREES: [&str; 3] = [".gemini", "antigravity-cli", "worktrees"];

/// What every command of this adapter tells the Git that the CLI starts by itself in a checkout:
/// to run no hook and no file system monitor, and to leave submodules out of `git diff`. A checkout
/// or a submodule's own configuration can name a program for each of the three.
const GIT_SETTINGS: [(&str, &str); 3] = [
    ("core.hooksPath", "/dev/null"),
    ("core.fsmonitor", "false"),
    ("diff.ignoreSubmodules", "all"),
];

/// What no attempt may do, whatever its mode: call a tool of the user's MCP servers, or act on a
/// web address. Only a deny rule wins over the `allow` rules that the user has saved below
/// `~/.gemini/config`, for a project or for every Antigravity program.
const CLOSED_TOOLS: [&str; 3] = ["mcp(*)", "read_url(*)", "execute_url(*)"];

/// The CLI versions the constants above and the effect of `SessionSettings` were measured with.
const MEASURED_VERSIONS: [&str; 2] = ["1.6.2", "1.6.3"];

/// Why no Antigravity worker may edit where another spelling can name one of `CLOSED_ENTRIES`.
const EDIT_REFUSAL: &str = "\
     an Antigravity worker cannot edit files here: this file system can take another spelling, such \
     as `.Agents`, for the same folder, so the rule that keeps the worker's file tools out of \
     `.agents` and the other folders its CLI starts programs from can be passed. Antigravity can \
     still review. Pin another agent for this tier (`[[pins]]`) and start a new run.";

/// Why no Antigravity worker may edit in a run where one path can stand for another; no period
/// ends it.
pub(crate) const OTHER_SPELLINGS: &str = "\
     an Antigravity worker cannot edit files here: on Windows, and where a run treats paths that \
     differ only in letter case as one, another spelling, such as `.Agents`, may name a folder that \
     the worker's file tools must stay out of. Antigravity can still review. Pin another agent for \
     this tier (`[[pins]]`) and start a new run";

const MAX_INLINE_SETTINGS_BYTES: usize = 8_192;

/// Each argument counts as its UTF-8 length plus 2. Windows quoting at most doubles that, which
/// leaves room for the program path in the 32,767 characters Windows allows a command line.
const MAX_ARGUMENT_BYTES: usize = 16_000;

mod probe_ordinal {
    pub const VERSION: u32 = 0;
    pub const HELP: u32 = 1;
}

/// The `AgentAdapter` for the Antigravity CLI (`agy`).
///
/// Probing runs `agy --version` and `agy --help`, and refuses the CLI unless both finish cleanly,
/// a version is printed, and the help advertises every flag and value this adapter passes and
/// every effort level. A built command carries the run's permissions inline as `--settings` JSON,
/// so no settings file is written, and the prompt goes on standard input. Its environment, like
/// that of both probes, carries `GIT_SETTINGS`. Parsing reads the `stream-json` events; discovery
/// starts no process.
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
                command(&invocation, &["--version".to_owned()])?,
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
            command(&invocation, &["--help".to_owned()])?,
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
        refuse_named_programs(&run.workspace)?;
        let args = build_args(run)?;
        if run.profile.permissions == PermissionMode::Edit {
            refuse_other_spellings(&run.workspace)?;
        }
        command(&cli(), &args)
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        Ok(parse_output(out))
    }

    fn discover(&self, _runner: &dyn Runner, caps: &Caps) -> Result<Discovery, UpstrokeError> {
        let mut discovery = Discovery::unknown().with_note(
            "auth state and the live model listing were not queried, because discovery for this \
             agent uses neither the network nor spend; the roster is the catalog shipped with \
             upstroke, not something confirmed here",
        );
        discovery.notes.extend(self.version_warning(caps));
        Ok(discovery)
    }

    fn version_warning(&self, caps: &Caps) -> Option<String> {
        (!MEASURED_VERSIONS.contains(&caps.version.as_str())).then(|| {
            format!(
                "the installed Antigravity CLI reports version {:?}, and what keeps its attempts \
                 from starting a checkout's programs and from running other commands was measured \
                 only with {}: this version may read other folders, follow other links or take \
                 its settings differently",
                caps.version,
                MEASURED_VERSIONS.join(" and ")
            )
        })
    }

    fn check_before_start(&self, workspace: &Path) -> Result<(), UpstrokeError> {
        refuse_named_programs(workspace)
    }
}

fn cli() -> Invocation {
    Invocation::named(CLI)
}

/// `invocation` with `args`, and with `GIT_SETTINGS` in the environment, where every Git below it
/// reads them after the configuration files.
fn command(invocation: &Invocation, args: &[String]) -> Result<CommandSpec, UpstrokeError> {
    let count = (
        "GIT_CONFIG_COUNT".to_owned(),
        GIT_SETTINGS.len().to_string(),
    );
    let settings = GIT_SETTINGS.iter().enumerate();
    let pairs = settings.flat_map(|(index, (key, value))| {
        [
            (format!("GIT_CONFIG_KEY_{index}"), (*key).to_owned()),
            (format!("GIT_CONFIG_VALUE_{index}"), (*value).to_owned()),
        ]
    });
    let spec = invocation.spec(args)?;
    let entries = std::iter::once(count).chain(pairs);
    Ok(entries.fold(spec, |spec, (name, value)| spec.env(name, value)))
}

/// Refuses a checkout with an entry the CLI would act on outside the limits upstroke sets, in a
/// read-only attempt too; no flag or setting found turns all of that off:
/// - one of `PROGRAM_FOLDERS` that is anything but a folder holding only `PASSING_ENTRIES`: the
///   CLI starts the hooks, MCP servers and plugins such a folder names, as the user;
/// - a `CONFIG_FOLDER` that is not a folder or holds `config.json`, whatever the file says;
/// - a `SUBMODULE_FILE`, whatever it is and says;
/// - one of `INSTRUCTION_FILES` that is a link to a file outside the checkout.
///
/// The check is made when the command is built and again right before its process starts, so an
/// entry that appears while the attempt waits for its slot is refused too.
fn refuse_named_programs(checkout: &Path) -> Result<(), UpstrokeError> {
    type LookUp = fn(&Path, &str) -> io::Result<Option<PathBuf>>;
    let folders = PROGRAM_FOLDERS.map(|name| {
        (
            name,
            refusing_entry as LookUp,
            "",
            "starts the programs such a folder names, outside the limits upstroke sets",
        )
    });
    let files: [(_, LookUp, _, _); 2] = [
        (
            CONFIG_FOLDER,
            naming_config,
            "",
            "starts the programs of the folder such a file names, outside the limits upstroke sets",
        ),
        (
            SUBMODULE_FILE,
            entry_itself,
            "",
            "runs Git in a checkout, and Git can then start programs that a submodule's own \
             configuration names, outside the limits upstroke sets",
        ),
    ];
    let links = INSTRUCTION_FILES.map(|name| {
        (
            name,
            outward_link as LookUp,
            ", a link that does not lead to a file inside it",
            "sends the model the text such a link leads to",
        )
    });
    for (name, look_up, which, does) in folders.into_iter().chain(files).chain(links) {
        let found = look_up(checkout, name).map_err(|cause| UpstrokeError::Refused {
            message: format!(
                "A worker must not add or remove the entry named here unless its task says so. \
                 The checkout's {name:?} cannot be read ({cause}). The Antigravity CLI {does}. The \
                 person running upstroke can remove it from the repository, or select a different \
                 agent."
            ),
        })?;
        if let Some(entry) = found {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "A worker must not add or remove the entry named here unless its task says \
                     so. The checkout holds {:?}{which}. The Antigravity CLI {does}. The person \
                     running upstroke can remove it from the repository, or select a different \
                     agent.",
                    entry.as_path()
                ),
            });
        }
    }
    Ok(())
}

/// The entry, relative to `checkout`, that its `name` refuses it for: `name` itself unless it is a
/// real folder, else the first thing that folder holds other than `PASSING_ENTRIES`; `None` if no
/// entry is found.
fn refusing_entry(checkout: &Path, name: &str) -> io::Result<Option<PathBuf>> {
    let folder = checkout.join(name);
    let Some(metadata) = looked_up(&folder)? else {
        return Ok(None);
    };
    if !metadata.is_dir() {
        return Ok(Some(Path::new(name).to_path_buf()));
    }
    for entry in fs::read_dir(&folder)? {
        let entry = entry?.file_name();
        if !PASSING_ENTRIES.iter().any(|passing| entry == *passing) {
            return Ok(Some(Path::new(name).join(entry)));
        }
    }
    Ok(None)
}

/// `name` itself unless it is a real folder, else the `config.json` in it; `None` without either.
/// The file is not read: a worker's next one could say something else.
fn naming_config(checkout: &Path, name: &str) -> io::Result<Option<PathBuf>> {
    let Some(metadata) = looked_up(&checkout.join(name))? else {
        return Ok(None);
    };
    if !metadata.is_dir() {
        return Ok(Some(Path::new(name).to_path_buf()));
    }
    let config = Path::new(name).join("config.json");
    Ok(looked_up(&checkout.join(&config))?.map(|_| config))
}

/// `name` itself if the checkout has an entry of that name, whatever it is.
fn entry_itself(checkout: &Path, name: &str) -> io::Result<Option<PathBuf>> {
    let found = looked_up(&checkout.join(name))?;
    Ok(found.map(|_| Path::new(name).to_path_buf()))
}

/// `name` if it is a link that does not lead to something inside `checkout`; a link that leads
/// nowhere counts, because what it names can appear later.
fn outward_link(checkout: &Path, name: &str) -> io::Result<Option<PathBuf>> {
    let link = checkout.join(name);
    if !looked_up(&link)?.is_some_and(|metadata| metadata.is_symlink()) {
        return Ok(None);
    }
    let inside = fs::canonicalize(checkout)?;
    let leads_in = fs::canonicalize(&link).is_ok_and(|target| target.starts_with(&inside));
    Ok((!leads_in).then(|| Path::new(name).to_path_buf()))
}

/// What `path` itself is, without following a link; `None` if nothing is there.
fn looked_up(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        found => found.map(Some),
    }
}

/// Refuses `checkout` for an edit attempt unless its file system names one of `CLOSED_ENTRIES` by
/// that spelling alone, because the deny rules of the settings list exact names. The checkout's
/// own `.git` tells: another spelling is taken if `.GIT`, or `.git` with a full-width letter, finds
/// it. Without a `.git` nothing tells, and Windows takes more spellings than two lookups show, so
/// both are refused.
fn refuse_other_spellings(checkout: &Path) -> Result<(), UpstrokeError> {
    let unknown = |name: &str, why: &str| UpstrokeError::Refused {
        message: format!(
            "an Antigravity worker cannot edit files here: whether this file system takes another \
             spelling for the same folder is unknown, because {name:?} could not be looked up in \
             the checkout ({why}). Antigravity can still review. Pin another agent for this tier \
             (`[[pins]]`) and start a new run."
        ),
    };
    let found = |name: &str| {
        looked_up(&checkout.join(name)).map_err(|cause| unknown(name, &cause.to_string()))
    };
    if !cfg!(windows) {
        if found(".git")?.is_none() {
            return Err(unknown(".git", "there is none"));
        }
        if found(".GIT")?.is_none() && found(".\u{FF47}it")?.is_none() {
            return Ok(());
        }
    }
    Err(UpstrokeError::Refused {
        message: EDIT_REFUSAL.to_owned(),
    })
}

/// Builds the arguments `agy` runs with for `run`; neither the program name nor the prompt is
/// among them.
///
/// In order: `--output-format stream-json`, `--input-format text`, `--disable-slash-commands`,
/// `--model` with the profile's model, `--effort` when the profile asks for one and the model's
/// name does not fix it, `--settings` with the session settings as inline JSON, `--resume` for a
/// resumed session, and last the profile's `extra_args` as given. The settings set
/// `toolPermission` to `request-review`, `agentMode` to `accept-edits` for an edit run and to the
/// CLI's default mode for a read-only one, and `allowNonWorkspaceAccess` to `false`; they deny a
/// read-only run every file write and command, and allow an edit run exactly its gate commands
/// while denying `curl`, `wget` and every write of its file tools to:
/// - `.agents`, `.agent`, `_agents`, `_agent`, `.gemini`, `.git` and `.gitmodules` of the checkout,
///   by relative and by full path, because a relative rule counts from each session's own folder
///   and a sub-agent can have another one;
/// - `.gemini/antigravity-cli/worktrees` in the user's home, where the CLI makes such a folder;
/// - the system's temporary folder, and `/tmp` on Unix.
///
/// # Errors
///
/// Returns `UpstrokeError::Refused` when:
/// - `validate_effort` refuses the profile's model and effort;
/// - an `extra_args` entry names a flag this adapter reserves, such as `--model`, `--settings`,
///   `--resume` or `-p`, with one dash or two and with or without `=value`;
/// - an edit run has a gate command that is blank or contains `*`, `)`, a carriage return or a
///   line feed;
/// - an edit run's checkout, the user's home or the temporary folder has a path that is not
///   absolute or not UTF-8, or no home folder is set;
/// - the session settings are longer than 8,192 bytes;
/// - the arguments come to more than 16,000 bytes, each counted as its UTF-8 length plus 2; the
///   program path is not counted, and the bound is checked on every system so that Windows quoting
///   leaves room for it.
///
/// Returns `UpstrokeError::Agent` if the session settings cannot be serialized.
pub fn build_args(run: &TaskRun) -> Result<Vec<String>, UpstrokeError> {
    let profile = &run.profile;
    validate_effort(&profile.model, profile.effort)?;
    if let Some(flag) = profile.extra_args.iter().find_map(|arg| owned_flag(arg)) {
        return Err(UpstrokeError::Refused {
            message: format!(
                "profile `{}` passes `{flag}` in `extra_args`, but the antigravity adapter alone \
                 decides a run's permissions, mode, sandbox, folders, agent, project, model, \
                 effort, formats, session and prompt. Remove that argument.",
                profile.name
            ),
        });
    }
    let mut args = vec![
        "--output-format".to_owned(),
        "stream-json".to_owned(),
        "--input-format".to_owned(),
        "text".to_owned(),
        "--disable-slash-commands".to_owned(),
        "--model".to_owned(),
        profile.model.clone(),
    ];
    if let Some(effort) = resolve_effort(&profile.model, profile.effort)? {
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
    let total: usize = args.iter().map(|arg| arg.len().saturating_add(2)).sum();
    if total > MAX_ARGUMENT_BYTES {
        return Err(UpstrokeError::Refused {
            message: format!(
                "the `{CLI}` arguments come to {total} bytes, each counted as its length plus 2, \
                 and at most {MAX_ARGUMENT_BYTES} are passed. The bound applies on every system, \
                 so that Windows quoting leaves room for the program path. Shorten the gate \
                 commands or `extra_args`, or select a different agent."
            ),
        });
    }
    Ok(args)
}

fn owned_flag(arg: &str) -> Option<&str> {
    let flag = arg.split('=').next()?;
    let name = flag.strip_prefix("--").or_else(|| flag.strip_prefix('-'))?;
    OWNED_FLAGS.contains(&name).then_some(flag)
}

/// Checks that `model` can run at `effort` on the Antigravity CLI: the check `build_args` makes
/// first, available without a `TaskRun`.
///
/// Only the five catalogued bases `gemini-4-neon`, `gemini-4-hydrogen`, `gemini-4-carbon`,
/// `claude-opus-5-5`, and `claude-sonnet-5-5` are checked. Their names may fix an effort with a
/// suffix such as `-high`; every other model accepts any effort, and `None` asks for none.
///
/// # Errors
///
/// Returns `UpstrokeError::Refused` when:
/// - the effort the name fixes or, without a suffix, the requested `effort` is one the base does
///   not support: `gemini-4-neon` and `gemini-4-hydrogen` support `low`, `medium`, `high`, and
///   `xhigh`, while `gemini-4-carbon`, `claude-opus-5-5`, and `claude-sonnet-5-5` support `low`,
///   `medium`, and `high`;
/// - the name fixes one effort and `effort` requests a different one.
pub(crate) fn validate_effort(model: &str, effort: Option<Effort>) -> Result<(), UpstrokeError> {
    resolve_effort(model, effort).map(|_| ())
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
                 {}. Set a supported effort in `[routing.effort]` or `[[pins]]` for `{base}`; if \
                 both set an effort, `[routing.effort]` wins.",
                join_levels(supported)
            ),
        });
    }
    match (pinned, effort) {
        (Some(pinned), Some(asked)) if pinned != asked => Err(UpstrokeError::Refused {
            message: format!(
                "antigravity model `{model}` fixes effort `{pinned}`, which conflicts with the \
                 requested effort `{asked}`. Pin the unsuffixed base model `{base}` instead and \
                 choose the effort separately; supported levels: {}.",
                join_levels(supported)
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
        "gemini-4-carbon" | "claude-opus-5-5" | "claude-sonnet-5-5" => {
            Some(&[Effort::Low, Effort::Medium, Effort::High])
        }
        _ => None,
    }
}

fn join_levels(levels: &[Effort]) -> String {
    levels
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

#[derive(Serialize)]
struct SessionSettings {
    #[serde(rename = "toolPermission")]
    tool_permission: &'static str,
    /// Named in both modes: a session without it starts in the CLI's `auto` mode wherever that is
    /// offered, and there the CLI runs commands no rule allows.
    #[serde(rename = "agentMode")]
    agent_mode: &'static str,
    /// Named because the user's own settings can turn it on.
    #[serde(rename = "allowNonWorkspaceAccess")]
    allow_non_workspace_access: bool,
    permissions: Permissions,
}

#[derive(Serialize)]
struct Permissions {
    /// Written even when empty: only then does it take the place of the user's own list.
    allow: Vec<String>,
    deny: Vec<String>,
}

fn session_settings(run: &TaskRun) -> Result<String, UpstrokeError> {
    let rules = run
        .gate_cmds
        .iter()
        .map(|gate| gate_rule(gate).map_err(no_rule));
    let home = crate::util::user_upstroke_dir();
    let (agent_mode, permissions) = match run.profile.permissions {
        PermissionMode::ReadOnly => (
            "",
            Permissions {
                allow: Vec::new(),
                deny: ["write_file(*)", "command(*)"]
                    .into_iter()
                    .chain(CLOSED_TOOLS)
                    .map(str::to_owned)
                    .collect(),
            },
        ),
        PermissionMode::Edit => (
            "accept-edits",
            Permissions {
                allow: rules.collect::<Result<_, _>>()?,
                deny: edit_denials(
                    &run.workspace,
                    home.as_deref().and_then(Path::parent),
                    &std::env::temp_dir(),
                )?,
            },
        ),
    };
    let settings = SessionSettings {
        tool_permission: "request-review",
        agent_mode,
        allow_non_workspace_access: false,
        permissions,
    };
    let text = serde_json::to_string(&settings).map_err(|error| UpstrokeError::Agent {
        message: format!("the `{CLI}` session settings could not be serialized: {error}"),
    })?;
    if text.len() > MAX_INLINE_SETTINGS_BYTES {
        return Err(UpstrokeError::Refused {
            message: format!(
                "the `{CLI}` session settings are {} bytes long, and at most \
                 {MAX_INLINE_SETTINGS_BYTES} are passed on a command line. Shorten the gate \
                 commands or the path of the checkout, or select a different agent.",
                text.len()
            ),
        });
    }
    Ok(text)
}

/// What an edit run may not do whatever else allows it; a rule that names a folder covers
/// everything below it.
///
/// The CLI, or the Git it runs, reads `CLOSED_ENTRIES` when a conversation starts or gets a
/// worktree, and a sub-agent is a new conversation, so the run's own file tools may put nothing
/// there. A sub-agent can work in a worktree of its own: it and its parent can write in each
/// other's folder, and there a relative rule does not count for the other one. So the checkout's
/// entries are named by their full path too, and the folder with those worktrees is closed.
fn edit_denials(
    checkout: &Path,
    home: Option<&Path>,
    temporary: &Path,
) -> Result<Vec<String>, UpstrokeError> {
    let commands = ["curl", "wget"].map(|program| format!("command({program})"));
    let entries = CLOSED_ENTRIES.map(|name| format!("write_file({name})"));
    let tools = CLOSED_TOOLS.map(str::to_owned);
    let mut denied = [&commands[..], &tools[..], &entries[..]].concat();
    let in_checkout = CLOSED_ENTRIES.map(|name| checkout.join(name));
    for path in in_checkout
        .into_iter()
        .chain(outer_folders(home, temporary))
    {
        let rule = path_rule(&path).map_err(no_rule)?;
        if !denied.contains(&rule) {
            denied.push(rule);
        }
    }
    Ok(denied)
}

/// The folders outside a checkout that an edit run's file tools may not write to: the one where the
/// CLI makes the worktrees of sub-agents, and the temporary ones, which the CLI alone leaves open
/// to writing.
fn outer_folders(home: Option<&Path>, temporary: &Path) -> Vec<PathBuf> {
    let worktrees: PathBuf = SUBAGENT_WORKTREES.iter().collect();
    let mut folders = vec![
        home.unwrap_or(Path::new("")).join(worktrees),
        temporary.to_path_buf(),
    ];
    if cfg!(unix) {
        folders.push(PathBuf::from("/tmp"));
    }
    folders
}

/// Why an Antigravity worker could not edit in a checkout below `root`, whatever the checkout
/// holds, or `None`: `root` lies in a folder that the settings close, or no rule can name it or one
/// of those folders. Where `root` lies counts only `on_the_host`: in a container the settings' full
/// paths match nothing, but each still needs its rule. No period ends the text. Links are followed
/// where the paths exist.
pub(crate) fn closed_to_workers(root: &Path, on_the_host: bool) -> Option<String> {
    let home = crate::util::user_upstroke_dir();
    closed_below(
        root,
        home.as_deref().and_then(Path::parent),
        &std::env::temp_dir(),
        on_the_host,
    )
}

fn closed_below(
    root: &Path,
    home: Option<&Path>,
    temporary: &Path,
    on_the_host: bool,
) -> Option<String> {
    let resolved = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let folders = outer_folders(home, temporary);
    let place = resolved(root);
    let around = folders
        .iter()
        .find(|folder| on_the_host && folder.is_absolute() && place.starts_with(resolved(folder)));
    if let Some(folder) = around {
        let folder = folder.display();
        return Some(format!(
            "an Antigravity worker cannot edit files here: its checkout would lie in `{folder}`, \
             which its file tools may not write to. upstroke keeps its checkouts in \
             `~/.upstroke`, or in the system's temporary folder if no home folder is set. Set \
             `HOME` to a folder outside `{folder}`, or pin another agent for this tier \
             (`[[pins]]`), and start a new run"
        ));
    }
    let named = folders.iter().map(PathBuf::as_path).chain([root]);
    named.map(path_rule).find_map(Result::err)
}

/// The rule that names `path`, without a separator at its end, or why there is none. No character
/// of a path was found to break such a rule.
fn path_rule(path: &Path) -> Result<String, String> {
    let tidy: PathBuf = path.components().collect();
    match tidy.to_str() {
        Some(text) if tidy.is_absolute() => Ok(format!("write_file({text})")),
        _ => Err(format!(
            "an Antigravity worker cannot edit files here: its file tools must stay out of \
             {path:?}, and no rule can name that path, because it is not absolute or not UTF-8. \
             Antigravity can still review. Change the path (`HOME` and `TMPDIR` set two of \
             these), or pin another agent for this tier (`[[pins]]`), and start a new run"
        )),
    }
}

/// The rule that allows the gate command `gate`, or why there is none; no period ends that text.
pub(crate) fn gate_rule(gate: &str) -> Result<String, String> {
    if gate.trim().is_empty() || gate.contains(['*', ')', '\r', '\n']) {
        return Err(format!(
            "the gate command {gate:?} cannot be allowed to an antigravity agent: a blank one, or \
             one that holds `*`, `)` or a line break, changes what its rule `command(<gate>)` \
             allows. Change it, for example by moving it into a script, or select a different agent"
        ));
    }
    Ok(format!("command({gate})"))
}

/// The refusal of an attempt for which `gate_rule` or `path_rule` says `why` there is no rule.
fn no_rule(why: String) -> UpstrokeError {
    UpstrokeError::Refused {
        message: format!("{why}."),
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
use self::probe::REQUIRED_FLAGS;
#[cfg(test)]
use super::looks_rate_limited;
#[cfg(test)]
use crate::ir::{OutcomeStatus, Usage};
