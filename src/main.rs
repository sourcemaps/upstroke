#![forbid(non_local_definitions)]
// LEGACY-EFFECT: this module is in the frozen legacy section of
// `effects/allowlist.toml`, which carries its justification.
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types
)]
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "the CLI binary is the §13 output surface: stdout carries results, stderr carries diagnostics"
)]

use std::io::{BufRead, IsTerminal, Read, Write};
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context;
use clap::{Parser, Subcommand, ValueEnum};
use upstroke::amend;
use upstroke::answer::{self, Reply};
use upstroke::capacity;
use upstroke::capacity::protocol::{Answer, CloseAnswer};
use upstroke::capacity_serve::client::{
    AskRequestInput, CloseRequestInput, OrderedCandidateSpec, build_ask_request,
    build_close_request, merge_ordered_candidate_specs, resolve_socket_path,
};
use upstroke::capacity_serve::{self, ServeOptions, Unreached};
use upstroke::connect;
use upstroke::engine::{self, RunOutcome};
use upstroke::error::UpstrokeError;
use upstroke::export::{self, Format as ExportFormat};
use upstroke::interaction::{InteractionMode, RealSleeper};
use upstroke::planner::prepare;
use upstroke::skill;
use upstroke::status;
use upstroke::tracker;
use upstroke::util::terminal::{answer_resume_advice, one_line};
use upstroke::validate::{self, ValidateOptions};

const EXIT_PARKED: u8 = 2;

const EXIT_BUDGET: u8 = 3;

const EXIT_CAPACITY_WAIT: u8 = 3;

const EXIT_CAPACITY_DENY: u8 = 4;

#[derive(Parser)]
#[command(name = "upstroke", version, about = "Conductor for AI coding agents")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(about = "Discover installed agent CLIs and write ~/.upstroke/pools.toml")]
    Connect {
        #[arg(
            help = "Replace an existing pools file that differs from what this would write. Without it, connect prints the proposed file and refuses"
        )]
        #[arg(long)]
        force: bool,
        #[arg(help = "Pools file path (default: ~/.upstroke/pools.toml)")]
        #[arg(long)]
        pools: Option<PathBuf>,
    },
    #[command(
        about = "Show every pool: remaining estimate, resets, and what each strategy would do",
        args_conflicts_with_subcommands = true
    )]
    Capacity {
        #[arg(help = "Repo config path (default: ./upstroke.toml, optional)")]
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(help = "Pools file path (default: ~/.upstroke/pools.toml)")]
        #[arg(long)]
        pools: Option<PathBuf>,
        #[arg(
            help = "First ask each pool's usage_provider over HTTPS (through curl) and store what it reports. Its requests are the only network requests upstroke makes of its own; a request made under --windows is made by the Claude Code, Codex, or Antigravity it starts, as an agent's requests in a run are the agent's"
        )]
        #[arg(long)]
        refresh: bool,
        #[arg(
            help = "Ask each Claude Code, Codex, and Antigravity subscription pool's own CLI for its usage windows and print them as JSON in place of the report. No prompt is sent and upstroke stores nothing. A pool that is not asked carries the reason, and under a container runner none is asked. A pool's reading is of the login its credential directory held when the answer was made. Claude Code's answer carries one time for all its figures (as_of); Codex's and Antigravity's carry none, and their as_of is null"
        )]
        #[arg(long, conflicts_with_all = ["refresh", "scope"])]
        windows: bool,
        #[arg(
            help = "Which runs feed the estimates, overriding [capacity] scope: every run on this machine, or this repository's alone"
        )]
        #[arg(long, value_enum)]
        scope: Option<Scope>,
        #[command(subcommand)]
        action: Option<CapacityCommand>,
    },
    #[command(about = "Parse a plan, resolve routing, and print the task table (no execution)")]
    Validate {
        #[arg(help = "Path to the plan file (annotated or bare markdown)")]
        plan: PathBuf,
        #[arg(help = "Write plan.normalized.json (the IR) to the current directory")]
        #[arg(long)]
        emit_json: bool,
        #[arg(help = "Repo config path (default: ./upstroke.toml, optional)")]
        #[arg(long)]
        config: Option<PathBuf>,
    },
    #[command(
        about = "Execute a plan in isolated git worktrees: run branch, agent per task, verified merge"
    )]
    Run {
        #[arg(help = "Path to the plan file (annotated or bare markdown)")]
        plan: PathBuf,
        #[arg(
            help = "Everything except agents: parse, route, and print the preview at zero spend"
        )]
        #[arg(long)]
        dry_run: bool,
        #[arg(help = "Repo config path (default: ./upstroke.toml, optional)")]
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(
            help = "Override [interaction] mode; `never` is the CI setting — questions park their tasks and the run reports them instead of waiting"
        )]
        #[arg(long, value_enum)]
        interaction: Option<Interaction>,
        #[arg(
            help = "Ceiling on reported API-equivalent dollars, overriding [budgets] run_usd only (never task_usd). Stops starting new work once reported spend reaches the ceiling (exit 3); in-flight work and its reviews may exceed it"
        )]
        #[arg(long)]
        budget: Option<f64>,
    },
    #[command(about = "Continue a run that was interrupted, parked, or stopped at its budget")]
    Resume {
        #[arg(help = "Run id, or any unambiguous prefix of one")]
        run_id: String,
        #[arg(help = "Repo config path (default: the one the run recorded)")]
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(
            help = "Override [interaction] mode for this resume invocation only (not persisted from prior runs)"
        )]
        #[arg(long, value_enum)]
        interaction: Option<Interaction>,
        #[arg(
            help = "Override [budgets] run_usd for this resume invocation only (never changes task_usd; not persisted from prior runs)"
        )]
        #[arg(long)]
        budget: Option<f64>,
        #[arg(
            help = "Edit file to apply before anything is dispatched: one section per task in the plan's markdown grammar, each naming its task with id=. If the run's fold refuses it, the resume ends with nothing dispatched"
        )]
        #[arg(long, value_name = "FILE")]
        amend: Option<PathBuf>,
        #[arg(
            help = "Why the plan is amended, recorded with the amendment (needs --amend). The same basis and edits are applied to a run once; under another basis they are a new amendment, admitted only if every edit changes its task's text as it then stands"
        )]
        #[arg(long, value_name = "TEXT", requires = "amend")]
        basis: Option<String>,
    },
    #[command(about = "Show a run: what happened, what it cost, and what it is waiting for")]
    Status {
        #[arg(help = "Run id or prefix; omit for the most recent run")]
        run_id: Option<String>,
        #[arg(help = "Stream events as they are appended, ending when the run finishes")]
        #[arg(long)]
        follow: bool,
    },
    #[command(about = "Export one settled run's local routing decisions to stdout")]
    ExportDecisions {
        #[arg(help = "Run id, or any unambiguous prefix of one")]
        run_id: String,
        #[arg(help = "Output encoding (default: jsonl)")]
        #[arg(long, value_enum, default_value_t = ExportFormat::Jsonl)]
        format: ExportFormat,
    },
    #[command(about = "Inspect or answer a question a run is parked on")]
    Answer {
        #[arg(help = "Question id, or any unambiguous prefix of one")]
        question_id: String,
        #[arg(
            help = "Print the full question, context, and numbered options and exit without recording an answer"
        )]
        #[arg(long, conflicts_with_all = ["option", "text", "decline"])]
        show: bool,
        #[arg(help = "Pick one of the question's numbered options")]
        #[arg(long, conflicts_with_all = ["text", "decline"])]
        option: Option<usize>,
        #[arg(help = "Answer in your own words")]
        #[arg(long, conflicts_with = "decline")]
        text: Option<String>,
        #[arg(
            help = "Decline the task. Effect depends on [engine] on_task_failure: \"halt\" (default) halts the entire run (exit 1, non-resumable); \"continue\" fails the task, its dependents, and any unmerged merge-repair lineage"
        )]
        #[arg(long)]
        decline: bool,
    },
    #[command(
        about = "Ask whether a run would admit an edit to its tasks' text; resume --amend applies one"
    )]
    Amend {
        #[arg(help = "Run id, or any unambiguous prefix of one")]
        run_id: String,
        #[arg(
            help = "Edit file: one section per task in the plan's markdown grammar, each naming its task with id="
        )]
        file: PathBuf,
        #[arg(help = "Read the run and the file, print the answer, and append or write nothing")]
        #[arg(long)]
        dry_run: bool,
    },
    #[command(
        about = "Check what asking an agent to draft a plan would use (drafting is not built yet)",
        group(
            clap::ArgGroup::new("brief_source")
                .args(["prompt", "brief"])
                .required(true)
        )
    )]
    Plan {
        #[arg(help = "The brief, as text")]
        prompt: Option<String>,
        #[arg(help = "Read the brief from this file or pipe instead; at most 65536 bytes")]
        #[arg(long, value_name = "FILE")]
        brief: Option<PathBuf>,
        #[arg(
            help = "File the plan would be written to; its directory must exist and the file must not"
        )]
        #[arg(long, value_name = "FILE")]
        out: PathBuf,
        #[arg(help = "Repo config path (default: ./upstroke.toml, optional)")]
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(
            help = "Check the output, the brief and the configuration, print what would be used, and ask, write and spend nothing. Required: drafting and writing a plan are not built yet"
        )]
        #[arg(long)]
        dry_run: bool,
    },
    #[command(about = "Show, install or delete the skill that shows an agent how to use upstroke")]
    Skill {
        #[command(subcommand)]
        action: SkillCommand,
    },
}

#[derive(Subcommand)]
enum CapacityCommand {
    #[command(about = "Run the local capacity handler over a Unix socket until stopped")]
    Serve {
        #[arg(long, help = "Pools file path (default: ~/.upstroke/pools.toml)")]
        pools: Option<PathBuf>,
        #[arg(
            long,
            help = "Private handler state directory (default: ~/.upstroke/capacity/serve)"
        )]
        dir: Option<PathBuf>,
    },
    #[command(about = "Request a capacity permit from the local capacity handler")]
    Ask(Box<CapacityAskArgs>),
    #[command(about = "Close a capacity grant and report its outcome and usage")]
    Close(Box<CapacityCloseArgs>),
}

#[derive(Debug, Clone, PartialEq, Eq, clap::Args)]
#[command(
    group(
        clap::ArgGroup::new("candidate_source")
            .args(["agent", "candidate", "candidate_sha256"])
            .required(true)
            .multiple(true)
    ),
    group(
        clap::ArgGroup::new("single_model")
            .args(["model", "model_sha256"])
            .multiple(false)
    )
)]
struct RawCapacityAskArgs {
    #[arg(
        long,
        value_name = "TOKEN",
        help = "Work identifier token (Protocol v1 token; reused across repeats for the same work)"
    )]
    work: String,
    #[arg(
        long,
        value_name = "TOKEN",
        help = "Work class token (Protocol v1 token; may contain `/`)"
    )]
    class: String,
    #[arg(
        long,
        value_name = "AGENT",
        requires = "single_model",
        conflicts_with_all = ["candidate", "candidate_sha256"],
        help = "Single-candidate agent token; requires --model or --model-sha256 (escape hatch when <AGENT> contains `:`)"
    )]
    agent: Option<String>,
    #[arg(
        long,
        value_name = "MODEL",
        requires = "agent",
        conflicts_with_all = ["model_sha256", "candidate", "candidate_sha256"],
        help = "Single-candidate model name (requires --agent)"
    )]
    model: Option<String>,
    #[arg(
        long,
        value_name = "HEX",
        requires = "agent",
        conflicts_with_all = ["model", "candidate", "candidate_sha256"],
        help = "Single-candidate 64-character lowercase SHA-256 model digest (requires --agent)"
    )]
    model_sha256: Option<String>,
    #[arg(
        long,
        action = clap::ArgAction::Append,
        value_name = "AGENT:MODEL",
        conflicts_with_all = ["agent", "model", "model_sha256"],
        help = "Offered candidate as <AGENT>:<MODEL> (repeatable; order breaks ties only). Splits on the first `:` so colons inside <MODEL> are preserved; if <AGENT> contains `:`, use single-candidate --agent <AGENT> --model <MODEL> instead"
    )]
    candidate: Vec<String>,
    #[arg(
        long,
        action = clap::ArgAction::Append,
        value_name = "AGENT:HEX",
        conflicts_with_all = ["agent", "model", "model_sha256"],
        help = "Offered candidate as <AGENT>:<HEX> with a 64-character lowercase SHA-256 model digest (repeatable; order breaks ties only). Splits on the first `:`; if <AGENT> contains `:`, use single-candidate --agent <AGENT> --model-sha256 <HEX> instead"
    )]
    candidate_sha256: Vec<String>,
    #[arg(
        long,
        value_name = "U64",
        help = "Optional grant-local API-equivalent cost forecast hint in whole micro-dollars (integer only, 0..=1000000000000)"
    )]
    expected_usd_micros: Option<u64>,
    #[arg(
        long,
        value_name = "NAME",
        conflicts_with = "session_sha256",
        help = "Existing agent session name to resume (requires exactly one candidate)"
    )]
    session: Option<String>,
    #[arg(
        long,
        value_name = "HEX",
        conflicts_with = "session",
        help = "64-character lowercase SHA-256 digest of an existing agent session to resume (requires exactly one candidate)"
    )]
    session_sha256: Option<String>,
    #[arg(
        long,
        value_name = "PATH",
        conflicts_with = "dir",
        help = "Capacity handler Unix socket path (default: <dir>/serve.sock)"
    )]
    socket: Option<PathBuf>,
    #[arg(
        long,
        value_name = "PATH",
        conflicts_with = "socket",
        help = "Capacity handler state directory containing serve.sock (default: ~/.upstroke/capacity/serve)"
    )]
    dir: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CapacityAskArgs {
    work: String,
    class: String,
    agent: Option<String>,
    model: Option<String>,
    model_sha256: Option<String>,
    candidates: Vec<OrderedCandidateSpec>,
    expected_usd_micros: Option<u64>,
    session: Option<String>,
    session_sha256: Option<String>,
    socket: Option<PathBuf>,
    dir: Option<PathBuf>,
}

fn extract_ordered_candidates(
    matches: &clap::ArgMatches,
    named: Vec<String>,
    sha256: Vec<String>,
) -> Vec<OrderedCandidateSpec> {
    let named_with_indices = matches
        .indices_of("candidate")
        .into_iter()
        .flatten()
        .zip(named);
    let sha256_with_indices = matches
        .indices_of("candidate_sha256")
        .into_iter()
        .flatten()
        .zip(sha256);
    merge_ordered_candidate_specs(named_with_indices, sha256_with_indices)
}

impl clap::Args for CapacityAskArgs {
    fn augment_args(cmd: clap::Command) -> clap::Command {
        <RawCapacityAskArgs as clap::Args>::augment_args(cmd)
    }

    fn augment_args_for_update(cmd: clap::Command) -> clap::Command {
        <RawCapacityAskArgs as clap::Args>::augment_args_for_update(cmd)
    }
}

impl clap::FromArgMatches for CapacityAskArgs {
    fn from_arg_matches(matches: &clap::ArgMatches) -> Result<Self, clap::Error> {
        let raw = <RawCapacityAskArgs as clap::FromArgMatches>::from_arg_matches(matches)?;
        let candidates = extract_ordered_candidates(matches, raw.candidate, raw.candidate_sha256);
        Ok(Self {
            work: raw.work,
            class: raw.class,
            agent: raw.agent,
            model: raw.model,
            model_sha256: raw.model_sha256,
            candidates,
            expected_usd_micros: raw.expected_usd_micros,
            session: raw.session,
            session_sha256: raw.session_sha256,
            socket: raw.socket,
            dir: raw.dir,
        })
    }

    fn update_from_arg_matches(&mut self, matches: &clap::ArgMatches) -> Result<(), clap::Error> {
        *self = Self::from_arg_matches(matches)?;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum CloseOutcomeArg {
    Held,
    NotHeld,
    Limited,
    NotStarted,
    Unknown,
}

impl CloseOutcomeArg {
    const fn into_outcome(self) -> &'static str {
        match self {
            Self::Held => "held",
            Self::NotHeld => "not-held",
            Self::Limited => "limited",
            Self::NotStarted => "not-started",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, clap::Args)]
struct CapacityCloseArgs {
    #[arg(
        long,
        value_name = "TOKEN",
        help = "Grant identifier token being closed"
    )]
    grant: String,
    #[arg(
        long,
        value_enum,
        help = "How the work under the grant ended: held, not-held, limited, not-started, or unknown"
    )]
    outcome: CloseOutcomeArg,
    #[arg(
        long,
        value_name = "U64",
        help = "Optional grant-local API-equivalent cost in whole micro-dollars (integer only, 0..=1000000000000); report only this grant's increment, never a cumulative session total"
    )]
    cost_usd_micros: Option<u64>,
    #[arg(
        long,
        value_name = "U64",
        help = "Optional grant-local input token count (0..=1000000000000)"
    )]
    input_tokens: Option<u64>,
    #[arg(
        long,
        value_name = "U64",
        help = "Optional grant-local output token count (0..=1000000000000)"
    )]
    output_tokens: Option<u64>,
    #[arg(
        long,
        value_name = "U64",
        help = "Optional grant-local cache-creation input token count (0..=1000000000000)"
    )]
    cache_creation_input_tokens: Option<u64>,
    #[arg(
        long,
        value_name = "U64",
        help = "Optional grant-local cache-read input token count (0..=1000000000000)"
    )]
    cache_read_input_tokens: Option<u64>,
    #[arg(
        long,
        value_name = "U64",
        help = "Optional informational reasoning subset of output tokens (must not exceed --output-tokens when both are given)"
    )]
    reasoning_output_tokens: Option<u64>,
    #[arg(
        long,
        value_name = "NAME",
        conflicts_with = "session_sha256",
        help = "Optional resulting agent session name (disallowed when --outcome is not-started)"
    )]
    session: Option<String>,
    #[arg(
        long,
        value_name = "HEX",
        conflicts_with = "session",
        help = "Optional 64-character lowercase SHA-256 digest of the resulting agent session (disallowed when --outcome is not-started)"
    )]
    session_sha256: Option<String>,
    #[arg(
        long,
        value_name = "RFC3339|EPOCH",
        help = "Optional pool reset time as an RFC 3339 timestamp or Unix epoch seconds (allowed only when --outcome is limited)"
    )]
    resets_at: Option<String>,
    #[arg(
        long,
        value_name = "PATH",
        conflicts_with = "dir",
        help = "Capacity handler Unix socket path (default: <dir>/serve.sock)"
    )]
    socket: Option<PathBuf>,
    #[arg(
        long,
        value_name = "PATH",
        conflicts_with = "socket",
        help = "Capacity handler state directory containing serve.sock (default: ~/.upstroke/capacity/serve)"
    )]
    dir: Option<PathBuf>,
}

#[derive(Clone, Copy, ValueEnum)]
enum Interaction {
    Never,
    OnBlock,
    OnMilestone,
}

#[derive(Clone, Copy, ValueEnum)]
enum Scope {
    Machine,
    Repo,
}

impl Scope {
    const fn chosen(self) -> capacity::Scope {
        match self {
            Self::Machine => capacity::Scope::Machine,
            Self::Repo => capacity::Scope::Repo,
        }
    }
}

#[derive(Subcommand)]
enum SkillCommand {
    #[command(about = "Show where the skill is installed for each agent; changes nothing")]
    Status,
    #[command(about = "Write the skill into one agent's skill folder")]
    Install {
        #[arg(help = "Agent whose skill folder to use")]
        #[arg(long, value_enum)]
        agent: SkillAgent,
        #[arg(help = "Replace a SKILL.md that differs from the one this upstroke writes")]
        #[arg(long)]
        force: bool,
    },
    #[command(about = "Delete the skill from one agent's skill folder")]
    Uninstall {
        #[arg(help = "Agent whose skill folder to use")]
        #[arg(long, value_enum)]
        agent: SkillAgent,
        #[arg(help = "Delete a SKILL.md that differs from the one this upstroke writes")]
        #[arg(long)]
        force: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum SkillAgent {
    ClaudeCode,
    Codex,
    Copilot,
    Antigravity,
}

impl SkillAgent {
    const fn chosen(self) -> skill::Agent {
        match self {
            Self::ClaudeCode => skill::Agent::ClaudeCode,
            Self::Codex => skill::Agent::Codex,
            Self::Copilot => skill::Agent::Copilot,
            Self::Antigravity => skill::Agent::Antigravity,
        }
    }
}

impl From<Interaction> for InteractionMode {
    fn from(value: Interaction) -> Self {
        match value {
            Interaction::Never => Self::Never,
            Interaction::OnBlock => Self::OnBlock,
            Interaction::OnMilestone => Self::OnMilestone,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommandClass {
    Write,
    ReadOnly,
}

const fn command_class(command: &Command) -> CommandClass {
    match command {
        Command::Run { .. }
        | Command::Resume { .. }
        | Command::Capacity {
            action: Some(CapacityCommand::Serve { .. }),
            ..
        } => CommandClass::Write,
        Command::Connect { .. }
        | Command::Capacity {
            action: None | Some(CapacityCommand::Ask(_) | CapacityCommand::Close(_)),
            ..
        }
        | Command::Validate { .. }
        | Command::Status { .. }
        | Command::ExportDecisions { .. }
        | Command::Amend { .. }
        | Command::Plan { .. }
        | Command::Skill { .. }
        | Command::Answer { .. } => CommandClass::ReadOnly,
    }
}

mod containment {
    use super::{Command, CommandClass, command_class};
    use upstroke::error::UpstrokeError;

    pub struct Contained(());

    pub fn establish(
        command: &Command,
        join_ambient_job: impl FnOnce() -> Result<(), UpstrokeError>,
    ) -> anyhow::Result<Contained> {
        match command_class(command) {
            CommandClass::Write => join_ambient_job()?,
            CommandClass::ReadOnly => {}
        }
        Ok(Contained(()))
    }
}

use containment::Contained;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ExitCode(u8);

impl ExitCode {
    const SUCCESS: Self = Self(0);
    const FAILURE: Self = Self(1);

    const fn of(code: u8) -> Self {
        Self(code)
    }

    const fn code(self) -> u8 {
        self.0
    }
}

fn main() -> std::process::ExitCode {
    std::process::ExitCode::from(report_exit(run()).code())
}

fn report_exit(outcome: anyhow::Result<ExitCode>) -> ExitCode {
    match outcome {
        Ok(code) => code,
        Err(error) => {
            let _ = writeln!(std::io::stderr(), "{}", error_text(&error));
            ExitCode::FAILURE
        }
    }
}

fn error_text(error: &anyhow::Error) -> String {
    let mut text = String::new();
    for (at, line) in format!("{error:#}").split('\n').enumerate() {
        if at == 0 {
            text.push_str(&one_line(format!("error: {line}")));
        } else {
            text.push('\n');
            text.push_str(&one_line(format!("  {line}")));
        }
    }
    text
}

fn print_offer(out: &mut dyn std::io::Write, text: &str) -> anyhow::Result<()> {
    out.write_all(text.as_bytes())
        .context("printing the offer")?;
    out.flush().context("printing the offer")
}

fn print_plan_report(out: &mut dyn std::io::Write, text: &str) -> anyhow::Result<()> {
    out.write_all(text.as_bytes())
        .context("printing the plan report")?;
    out.flush().context("printing the plan report")
}

fn print_windows(
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
    read: &tracker::WindowsRead,
) -> anyhow::Result<()> {
    for warning in &read.warnings {
        let mut line = one_line(format!("warning: {warning}"));
        line.push('\n');
        err.write_all(line.as_bytes())
            .context("printing the window reader's warnings")?;
    }
    let text = read
        .document
        .render_json()
        .context("rendering the window document")?;
    out.write_all(text.as_bytes())
        .context("printing the window document")?;
    out.flush().context("printing the window document")
}

fn print_export_warnings(err: &mut dyn std::io::Write, warnings: &[String]) -> anyhow::Result<()> {
    for warning in warnings {
        let mut line = one_line(format!("warning: {warning}"));
        line.push('\n');
        err.write_all(line.as_bytes())
            .context("printing the export's warnings")?;
    }
    err.flush().context("printing the export's warnings")
}

fn write_serve_warning(err: &mut dyn std::io::Write, warning: &str) {
    let _ = writeln!(err, "{}", one_line(format!("warning: {warning}")));
    let _ = err.flush();
}

fn print_protocol_line(out: &mut dyn std::io::Write, line: &str) -> anyhow::Result<()> {
    out.write_all(line.as_bytes())
        .context("printing capacity protocol answer")?;
    out.write_all(b"\n")
        .context("printing capacity protocol answer")?;
    out.flush().context("printing capacity protocol answer")
}

fn finish_ask(
    out: &mut dyn std::io::Write,
    result: Result<Answer, Unreached>,
) -> anyhow::Result<ExitCode> {
    match result {
        Ok(answer) => {
            let line = answer.render();
            let exit = match &answer {
                Answer::Grant(_) => ExitCode::SUCCESS,
                Answer::Wait(_) => ExitCode::of(EXIT_CAPACITY_WAIT),
                Answer::Deny(_) => ExitCode::of(EXIT_CAPACITY_DENY),
            };
            print_protocol_line(out, &line)?;
            Ok(exit)
        }
        Err(Unreached::UnsupportedPlatform) => Err(UpstrokeError::Refused {
            message: "capacity ask is supported on Unix (Linux and macOS) only; Windows \
                      named-pipe support is not built yet. Nothing was requested"
                .to_owned(),
        }
        .into()),
        Err(unreached) => Err(UpstrokeError::Refused {
            message: format!("capacity ask failed: {unreached}"),
        }
        .into()),
    }
}

fn finish_close(
    out: &mut dyn std::io::Write,
    result: Result<CloseAnswer, Unreached>,
) -> anyhow::Result<ExitCode> {
    match result {
        Ok(answer) => {
            let line = answer.render();
            let exit = match &answer {
                CloseAnswer::Closed(_) => ExitCode::SUCCESS,
                CloseAnswer::Deny(_) => ExitCode::of(EXIT_CAPACITY_DENY),
            };
            print_protocol_line(out, &line)?;
            Ok(exit)
        }
        Err(Unreached::UnsupportedPlatform) => Err(UpstrokeError::Refused {
            message: "capacity close is supported on Unix (Linux and macOS) only; Windows \
                      named-pipe support is not built yet. Nothing was closed"
                .to_owned(),
        }
        .into()),
        Err(unreached) => Err(UpstrokeError::Refused {
            message: format!("capacity close failed: {unreached}"),
        }
        .into()),
    }
}

/// Looks once at the skill's place in `home`, makes the one change that is needed, and prints what
/// was done.
fn run_skill(
    out: &mut dyn std::io::Write,
    action: SkillCommand,
    home: Option<PathBuf>,
) -> anyhow::Result<ExitCode> {
    let home = skill::Home::check(home)?;
    let (agent, change, force) = match action {
        SkillCommand::Status => {
            print_skill(out, &skill::status(&home), None)?;
            return Ok(ExitCode::SUCCESS);
        }
        SkillCommand::Install { agent, force } => (agent, skill::Change::Install, force),
        SkillCommand::Uninstall { agent, force } => (agent, skill::Change::Uninstall, force),
    };
    let place = home.place(agent.chosen());
    let step = skill::next_step(&place, change, force)?;
    let done = match step {
        skill::Step::Write => {
            write_skill(&place, |file| file.write_all(skill::text().as_bytes()))?;
            Some(format!("installed {}", place.shown()))
        }
        skill::Step::Delete => {
            delete_skill(place.file())?;
            Some(format!("deleted {}", place.shown()))
        }
        skill::Step::Nothing => None,
    };
    print_skill(out, &skill::report(&place, change, step), done.as_deref())?;
    Ok(ExitCode::SUCCESS)
}

/// Fills a new file beside SKILL.md, syncs and closes it, and renames it over that name, so that
/// the name never holds half a text. On an error SKILL.md is as it was.
fn write_skill(
    place: &skill::Place,
    fill: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> anyhow::Result<()> {
    let shown = place.shown();
    let failed = |what: &str, error: &std::io::Error| {
        format!("{what} {shown} failed: {error}. SKILL.md was not changed")
    };
    std::fs::create_dir_all(place.dir())
        .map_err(|error| anyhow::Error::msg(failed("making the folder of", &error)))?;
    let staged = place
        .dir()
        .join(format!(".staged-{}.tmp", upstroke::ulid::ulid()));
    let mut file = std::fs::File::create_new(&staged)
        .map_err(|error| anyhow::Error::msg(failed("making a new file beside", &error)))?;
    // A late write error is reported by the sync, not by the close.
    let filled = fill(&mut file).and_then(|()| file.sync_all());
    drop(file);
    let problem = match filled {
        Ok(()) => match std::fs::rename(&staged, place.file()) {
            Ok(()) => return Ok(()),
            Err(error) => failed("renaming the new file to", &error) + "; run it again",
        },
        Err(error) => failed("writing the new file beside", &error),
    };
    match std::fs::remove_file(&staged) {
        Ok(()) => anyhow::bail!("{problem}"),
        Err(error) => anyhow::bail!(
            "{problem}. The new file {} could not be deleted either: {error}",
            one_line(staged.display().to_string())
        ),
    }
}

/// Deletes `file` and leaves its directory. A look had found the file, so that it is gone is an
/// error too.
fn delete_skill(file: &std::path::Path) -> anyhow::Result<()> {
    std::fs::remove_file(file).map_err(|error| {
        let shown = one_line(file.display().to_string());
        anyhow::anyhow!("deleting {shown} failed: {error}. Nothing was changed")
    })
}

/// Prints `text`. `done` names a change that was made before: it stays when the printing fails, so
/// the error begins with it.
fn print_skill(out: &mut dyn std::io::Write, text: &str, done: Option<&str>) -> anyhow::Result<()> {
    out.write_all(text.as_bytes())
        .and_then(|()| out.flush())
        .with_context(|| match done {
            Some(done) => format!("{done}, but the report could not be printed"),
            None => "printing the skill report".to_owned(),
        })
}

fn validate_options(plan: PathBuf, config: Option<PathBuf>) -> anyhow::Result<ValidateOptions> {
    Ok(ValidateOptions {
        plan_path: plan,
        config_path: config,
        config_root: std::env::current_dir().context("resolving current directory")?,
        pools_path: None,
        engine_limits: upstroke::config::EngineLimits::Topology,
        budget_usd: None,
    })
}

fn render_dry_run(opts: &ValidateOptions) -> Result<String, UpstrokeError> {
    let report = validate::run(opts)?;
    let mut out = report.render();
    out.push_str("dry run: no agents executed, nothing spent\n");
    Ok(out)
}

fn run() -> anyhow::Result<ExitCode> {
    run_wired(Cli::parse().command, &mut upstroke::agent::proc::NoHooks)
}

fn run_wired(
    command: Command,
    hooks: &mut dyn upstroke::agent::proc::SpawnHooks,
) -> anyhow::Result<ExitCode> {
    dispatch(command, || {
        upstroke::runner::host::start_write_command(hooks)
    })
}

fn dispatch(
    command: Command,
    join_ambient_job: impl FnOnce() -> Result<(), UpstrokeError>,
) -> anyhow::Result<ExitCode> {
    let contained = containment::establish(&command, join_ambient_job)?;
    execute(command, contained)
}

fn execute(command: Command, _contained: Contained) -> anyhow::Result<ExitCode> {
    match command {
        Command::Connect { force, pools } => {
            let report = connect::run(&connect::ConnectOptions {
                pools_path: pools,
                force,
            })?;
            print!("{}", connect::render_report(&report));
            if report.refused() {
                return Ok(ExitCode::FAILURE);
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Capacity {
            action: Some(action),
            ..
        } => match action {
            CapacityCommand::Serve { pools, dir } => {
                capacity_serve::serve(
                    &ServeOptions {
                        pools_path: pools,
                        dir,
                    },
                    |warning| write_serve_warning(&mut std::io::stderr(), warning),
                )?;
                Ok(ExitCode::SUCCESS)
            }
            CapacityCommand::Ask(args) => {
                let args = *args;
                let request = build_ask_request(AskRequestInput {
                    work: args.work,
                    class: args.class,
                    agent: args.agent,
                    model: args.model,
                    model_sha256: args.model_sha256,
                    candidates: args.candidates,
                    expected_usd_micros: args.expected_usd_micros,
                    session: args.session,
                    session_sha256: args.session_sha256,
                })?;
                let result = if cfg!(unix) {
                    let socket = resolve_socket_path(
                        args.socket.as_deref(),
                        args.dir.as_deref(),
                        capacity_serve::default_socket_path,
                    )?;
                    capacity_serve::ask(&socket, &request)
                } else {
                    capacity_serve::ask(std::path::Path::new(""), &request)
                };
                finish_ask(&mut std::io::stdout(), result)
            }
            CapacityCommand::Close(args) => {
                let args = *args;
                let close = build_close_request(CloseRequestInput {
                    grant: args.grant,
                    outcome: args.outcome.into_outcome().to_owned(),
                    cost_usd_micros: args.cost_usd_micros,
                    tokens_input: args.input_tokens,
                    tokens_output: args.output_tokens,
                    tokens_cache_creation_input: args.cache_creation_input_tokens,
                    tokens_cache_read_input: args.cache_read_input_tokens,
                    tokens_reasoning_output: args.reasoning_output_tokens,
                    session: args.session,
                    session_sha256: args.session_sha256,
                    resets_at: args.resets_at,
                })?;
                let result = if cfg!(unix) {
                    let socket = resolve_socket_path(
                        args.socket.as_deref(),
                        args.dir.as_deref(),
                        capacity_serve::default_socket_path,
                    )?;
                    capacity_serve::close(&socket, &close)
                } else {
                    capacity_serve::close(std::path::Path::new(""), &close)
                };
                finish_close(&mut std::io::stdout(), result)
            }
        },
        Command::Capacity {
            config,
            pools,
            refresh,
            windows,
            scope,
            action: None,
        } => {
            let repo_root = std::env::current_dir().context("resolving current directory")?;
            if windows {
                let read = tracker::read_windows(
                    &tracker::WindowsOptions {
                        config_path: config,
                        pools_path: pools,
                        repo_root,
                    },
                    || std::env::vars_os().collect(),
                    tracker::windows::host_runner,
                    None,
                )?;
                print_windows(&mut std::io::stdout(), &mut std::io::stderr(), &read)?;
                return Ok(ExitCode::SUCCESS);
            }
            if refresh {
                let refreshed = tracker::refresh(
                    &tracker::RefreshOptions {
                        config_path: config.clone(),
                        pools_path: pools.clone(),
                        repo_root: repo_root.clone(),
                        now_unix: None,
                    },
                    &tracker::CurlTransport::from_snapshot(std::env::vars_os().collect()),
                    &|variable| std::env::var(variable).ok(),
                )?;
                print!("{}", refreshed.render());
            }
            let report = capacity::report(
                &capacity::CapacityOptions {
                    config_path: config,
                    pools_path: pools,
                    repo_root,
                    scope: scope.map(Scope::chosen),
                    now_unix: None,
                },
                &engine::BuiltinAdapters,
            )?;
            print!("{}", report.render());
            Ok(ExitCode::SUCCESS)
        }
        Command::Validate {
            plan,
            emit_json,
            config,
        } => {
            let report = validate::run(&validate_options(plan, config)?)?;
            if emit_json {
                let path = PathBuf::from("plan.normalized.json");
                report
                    .write_normalized_json(&path)
                    .with_context(|| format!("writing {}", path.display()))?;
                println!("wrote {}", path.display());
            }
            print!("{}", report.render());
            Ok(ExitCode::SUCCESS)
        }
        Command::Run {
            plan,
            dry_run,
            config,
            interaction,
            budget,
        } => {
            if dry_run {
                let mut opts = validate_options(plan, config)?;
                opts.budget_usd = budget;
                print!("{}", render_dry_run(&opts)?);
                return Ok(ExitCode::SUCCESS);
            }
            let repo_root = std::env::current_dir().context("resolving current directory")?;
            let mut opts = engine::RunOptions::new(plan, repo_root);
            opts.config_path = config;
            opts.interaction = interaction.map(Into::into);
            opts.budget_usd = budget;
            let report = engine::run(&opts)?;
            finish(&report)
        }
        Command::Resume {
            run_id,
            config,
            interaction,
            budget,
            amend: edit_file,
            basis,
        } => {
            let repo_root = std::env::current_dir().context("resolving current directory")?;
            let mut opts = engine::ResumeOptions::new(run_id, repo_root);
            opts.config_path = config;
            opts.interaction = interaction.map(Into::into);
            opts.budget_usd = budget;
            if let Some(file) = edit_file {
                let offer = amend::offer(&opts.repo_root, &opts.run_id, &file)?;
                print_offer(&mut std::io::stdout(), &offer.render())?;
                if !offer.apply_to(basis.unwrap_or_default(), &mut opts)? {
                    return Ok(ExitCode::FAILURE);
                }
            }
            let report = engine::resume(&opts)?;
            finish(&report)
        }
        Command::Status { run_id, follow } => {
            let repo_root = std::env::current_dir().context("resolving current directory")?;
            let run = status::load(&repo_root, run_id.as_deref())?;
            if follow {
                status::follow(
                    &run,
                    &RealSleeper,
                    Duration::from_millis(500),
                    IDLE_POLLS_BEFORE_GIVING_UP,
                    &mut std::io::stdout(),
                )?;
                let followed = match &run {
                    status::Status::Legacy(legacy) => legacy.run_id.clone(),
                    status::Status::Topology(topology) => topology.run_id.clone(),
                };
                let settled = status::load(&repo_root, Some(&followed))?;
                print!("{}", status::render(&settled));
            } else {
                print!("{}", status::render(&run));
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::ExportDecisions { run_id, format } => {
            let repo_root = std::env::current_dir().context("resolving current directory")?;
            let loaded = export::load(&repo_root, &run_id)?;
            print_export_warnings(&mut std::io::stderr(), &loaded.warnings)?;
            let format = match format {
                export::Format::Csv if std::io::stdout().is_terminal() => {
                    export::Format::CsvOnTerminal
                }
                format => format,
            };
            export::write(&loaded.rows, format, &mut std::io::stdout())
                .context("exporting the decisions")?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Answer {
            question_id,
            show,
            option,
            text,
            decline,
        } => {
            let repo_root = std::env::current_dir().context("resolving current directory")?;
            if show {
                print!("{}", answer::show(&repo_root, &question_id)?);
                return Ok(ExitCode::SUCCESS);
            }
            let reply = match (option, text, decline) {
                (_, _, true) => Reply::Decline,
                (Some(choice), _, _) => Reply::Option(choice),
                (_, Some(text), _) => Reply::Text(text),
                (None, None, false) => Reply::Text(prompt_for_answer(&repo_root, &question_id)?),
            };
            let recorded = answer::answer(&repo_root, &question_id, reply)?;
            println!("{}", format_answer_output(&recorded));
            Ok(ExitCode::SUCCESS)
        }
        Command::Amend {
            run_id,
            file,
            dry_run,
        } => {
            if !dry_run {
                anyhow::bail!(
                    "`upstroke amend` applies nothing: it asks, with --dry-run, and upstroke resume <RUN_ID> --amend <FILE> applies an edit. Nothing was read or written"
                );
            }
            let repo_root = std::env::current_dir().context("resolving current directory")?;
            let report = amend::dry_run(&repo_root, &run_id, &file)?;
            print!("{}", report.render());
            if !report.admitted() {
                return Ok(ExitCode::FAILURE);
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Plan {
            prompt,
            brief,
            out,
            config,
            dry_run,
        } => {
            if !dry_run {
                anyhow::bail!(
                    "upstroke plan requires --dry-run: drafting and writing a plan are not built yet. Nothing was asked or spent."
                );
            }
            let brief = match brief {
                Some(file) => prepare::Brief::File(file),
                None => prepare::Brief::Text(prompt.unwrap_or_default()),
            };
            let prepared = prepare::prepare(&prepare::Options {
                output: out,
                brief,
                config,
                pools: None,
            })?;
            print_plan_report(&mut std::io::stdout(), &prepared.report())?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Skill { action } => {
            let home = upstroke::util::user_upstroke_dir()
                .and_then(|dir| dir.parent().map(std::path::Path::to_path_buf));
            run_skill(&mut std::io::stdout(), action, home)
        }
    }
}

const IDLE_POLLS_BEFORE_GIVING_UP: u32 = 240;

fn finish(report: &engine::RunReport) -> anyhow::Result<ExitCode> {
    print!("{}", report.render());
    match report.outcome() {
        RunOutcome::Complete => Ok(ExitCode::SUCCESS),
        RunOutcome::Parked => Ok(ExitCode::of(EXIT_PARKED)),
        RunOutcome::BudgetExceeded => Ok(ExitCode::of(EXIT_BUDGET)),
        RunOutcome::Halted => anyhow::bail!(
            "run halted at task `{}`",
            report.halted_at.as_deref().unwrap_or("?")
        ),
    }
}

fn prompt_for_answer(repo_root: &std::path::Path, question_id: &str) -> anyhow::Result<String> {
    eprint!("{}", answer::show(repo_root, question_id)?);
    let stdin = std::io::stdin();
    let mut line = String::new();
    if stdin.is_terminal() {
        eprint!("answer (a number picks an option, empty aborts): ");
        stdin
            .lock()
            .read_line(&mut line)
            .context("reading an answer from stdin")?;
    } else {
        stdin
            .lock()
            .take(64 * 1024)
            .read_to_string(&mut line)
            .context("reading an answer from stdin")?;
    }
    Ok(line)
}

fn format_answer_id(id: &str) -> String {
    if !id.is_empty()
        && id.chars().all(|c| {
            !c.is_control()
                && !c.is_whitespace()
                && !matches!(c, '\u{2028}' | '\u{2029}' | '\\' | '"')
        })
    {
        id.to_owned()
    } else {
        format!("{id:?}")
    }
}

fn format_answer_output(recorded: &answer::Answered) -> String {
    let receipt = format!(
        "recorded an answer to {} on run {}",
        format_answer_id(&recorded.question_id),
        format_answer_id(&recorded.run_id),
    );
    let follow_up = if recorded.run_is_live {
        "that run is live; it will pick this up and un-park the task".to_owned()
    } else {
        answer_resume_advice(&recorded.run_id)
    };
    format!("{receipt}\n{follow_up}")
}

#[cfg(test)]
mod main_tests;

// Inline tests that directly call governed effects (`std::fs::write`,
// `std::process::Command`, `std::fs::OpenOptions`, `std::fs::DirBuilder`,
// `UnixStream`, `libc::*`, etc.) or reference `tracker::` (restricted to
// `src/main.rs` by `tracker::tests::only_the_cli_reaches_the_tracker`)
// remain in this frozen-legacy allowlisted binary crate root so
// `src/main_tests.rs` and its submodules stay `#![forbid(...)]` without
// pass-through wrappers or allowlist edits.
#[cfg(test)]
mod tests {
    #[cfg(windows)]
    use super::main_tests::ABSENT_PLAN;
    use super::*;

    #[cfg(windows)]
    const AMBIENT_LATCH_RECORD: &str = "UPSTROKE_PR4_CLI_LATCH_RECORD";

    #[cfg(windows)]
    #[test]
    #[ignore = "subprocess helper"]
    fn cli_ambient_latch_helper() {
        fn note(stage: &str, record: &std::path::Path, observed: &mut Vec<String>) {
            observed.push(format!(
                "{stage} {}",
                i32::from(upstroke::agent::proc::ambient_job_established())
            ));
            std::fs::write(record, observed.join("\n")).expect("record the observation");
        }

        let Some(record) = std::env::var_os(AMBIENT_LATCH_RECORD) else {
            return;
        };
        let record = PathBuf::from(record);
        let mut observed = Vec::new();
        note("start", &record, &mut observed);

        let read_only = Cli::try_parse_from(["upstroke", "validate", ABSENT_PLAN])
            .expect("parse")
            .command;
        let _ = run_wired(read_only, &mut upstroke::agent::proc::NoHooks);
        note("read-only", &record, &mut observed);

        let write = Cli::try_parse_from(["upstroke", "run", ABSENT_PLAN, "--dry-run"])
            .expect("parse")
            .command;
        let _ = run_wired(write, &mut upstroke::agent::proc::NoHooks);
        note("write", &record, &mut observed);
    }

    #[cfg(windows)]
    #[test]
    fn a_write_command_establishes_the_ambient_job_and_a_read_only_command_does_not() {
        let record = std::env::temp_dir().join(format!(
            "upstroke-pr4-cli-ambient-latch-{}",
            upstroke::ulid::ulid()
        ));
        let status = std::process::Command::new(std::env::current_exe().expect("test executable"))
            .args(["cli_ambient_latch_helper", "--ignored", "--nocapture"])
            .env(AMBIENT_LATCH_RECORD, &record)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .expect("spawn the ambient-latch helper");
        let written = std::fs::read_to_string(&record).ok();
        let _ = std::fs::remove_file(&record);
        assert!(
            status.success(),
            "the ambient-latch helper died; it had recorded {written:?}"
        );
        let written = written.unwrap_or_else(|| {
            panic!(
                "the helper wrote nothing to {}: it exited 0 without running, which is what a \
                 libtest filter that matches no test does",
                record.display()
            )
        });
        let observed: Vec<&str> = written.lines().collect();
        assert_eq!(
            observed,
            vec!["start 0", "read-only 0", "write 1"],
            "the child's latch at three points: `start 0` or this test's premise is gone and the \
             rest of it says nothing; `read-only 0` or a read-only command established the \
             coordinator's ambient job; `write 1` or a write command ran without joining it \
             (INV-18)"
        );
    }

    /// A writer that fails on writing, or takes everything and fails on flushing.
    struct Fails {
        on_flush: bool,
    }

    impl std::io::Write for Fails {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.on_flush {
                Ok(buf.len())
            } else {
                Err(std::io::Error::other("the reader went away"))
            }
        }

        fn flush(&mut self) -> std::io::Result<()> {
            if self.on_flush {
                Err(std::io::Error::other("the reader went away"))
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn print_windows_writes_the_warnings_then_the_whole_document_and_fails_when_a_write_or_the_flush_fails()
     {
        struct OneByte(Vec<u8>);

        impl std::io::Write for OneByte {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                match buf.first() {
                    Some(byte) => {
                        self.0.push(*byte);
                        Ok(1)
                    }
                    None => Ok(0),
                }
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let read = tracker::WindowsRead {
            document: tracker::windows::Document {
                asked_at: 0,
                pools: Vec::new(),
            },
            warnings: vec![
                "unknown key profiel".to_owned(),
                "line one\nline two".to_owned(),
            ],
        };
        let warning_lines = "warning: unknown key profiel\nwarning: line one line two\n";
        let document = read.document.render_json().expect("renders");

        let mut out = OneByte(Vec::new());
        let mut err = OneByte(Vec::new());
        print_windows(&mut out, &mut err, &read).expect("one byte a call takes it all");
        assert_eq!(err.0, warning_lines.as_bytes());
        assert_eq!(out.0, document.as_bytes());

        for on_flush in [false, true] {
            let mut taken: Vec<u8> = Vec::new();
            let error = print_windows(&mut Fails { on_flush }, &mut taken, &read)
                .expect_err("a document that cannot be printed is an error");
            assert_eq!(
                error_text(&error),
                "error: printing the window document: the reader went away",
                "on_flush {on_flush}"
            );
            assert_eq!(taken, warning_lines.as_bytes(), "on_flush {on_flush}");
        }

        let mut printed: Vec<u8> = Vec::new();
        let error = print_windows(&mut printed, &mut Fails { on_flush: false }, &read)
            .expect_err("a warning that cannot be printed is an error");
        assert_eq!(
            error_text(&error),
            "error: printing the window reader's warnings: the reader went away"
        );
        assert!(printed.is_empty(), "the document went out first");
    }

    #[test]
    fn print_windows_writes_an_escaped_warning_byte_for_byte() {
        let warning = r"[pools.a\u0009b] [pools.c\\d]";
        assert_eq!(warning.chars().count(), 29);
        let read = tracker::WindowsRead {
            document: tracker::windows::Document {
                asked_at: 0,
                pools: Vec::new(),
            },
            warnings: vec![warning.to_owned()],
        };
        let mut out: Vec<u8> = Vec::new();
        let mut err: Vec<u8> = Vec::new();
        print_windows(&mut out, &mut err, &read).expect("an in-memory writer takes it all");
        assert_eq!(err, format!("warning: {warning}\n").as_bytes());
        let document = read.document.render_json().expect("renders");
        assert_eq!(out, document.as_bytes());
    }

    #[test]
    fn print_export_warnings_writes_one_line_a_warning_and_fails_when_a_write_or_the_flush_fails() {
        let warnings = [
            "a torn tail".to_owned(),
            "line one\nline two\u{1b}[2J".to_owned(),
        ];
        let mut taken: Vec<u8> = Vec::new();
        print_export_warnings(&mut taken, &warnings).expect("an in-memory writer takes it all");
        assert_eq!(
            String::from_utf8(taken).expect("utf8"),
            "warning: a torn tail\nwarning: line one line two\\u{1b}[2J\n"
        );

        for on_flush in [false, true] {
            let error = print_export_warnings(&mut Fails { on_flush }, &warnings)
                .expect_err("a warning that cannot be printed is an error");
            assert_eq!(
                error_text(&error),
                "error: printing the export's warnings: the reader went away",
                "on_flush {on_flush}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn cli_detached_wait_exits_failure_instead_of_panicking_when_stderr_closes() {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
        use std::path::Path;
        use std::process::{Command as ProcessCommand, Stdio};
        use std::time::Instant;

        const CHILD_MODE: &str = "PR576_CLI_DETACHED_STDERR_CHILD";
        const CHILD_REPO: &str = "PR576_CLI_DETACHED_STDERR_REPO";

        if std::env::var_os(CHILD_MODE).is_some() {
            // Wait until the parent has arranged the stderr pipe (kept open or closed)
            // so the closed-pipe case has no scheduling race against wait_on_block_secs.
            std::io::stdin()
                .read_exact(&mut [0])
                .expect("parent ready signal");
            let repo = PathBuf::from(std::env::var_os(CHILD_REPO).expect("child repo"));
            std::env::set_current_dir(&repo).expect("chdir repo");
            let cli = Cli::try_parse_from(["upstroke", "run", "plan.md"]).expect("parse cli");
            let code = report_exit(run_wired(cli.command, &mut upstroke::agent::proc::NoHooks));
            std::process::exit(i32::from(code.code()));
        }

        fn open_owned_dir(path: &Path) -> std::io::Result<std::fs::File> {
            std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                .open(path)
        }

        struct OwnedTempDir {
            path: PathBuf,
            handle: std::fs::File,
        }

        impl OwnedTempDir {
            fn create_in(parent: &Path, prefix: &str) -> std::io::Result<Self> {
                let path = parent.join(format!("{prefix}-{}", upstroke::ulid::ulid()));
                std::fs::create_dir(&path)?;
                let handle = open_owned_dir(&path)?;
                Ok(Self { path, handle })
            }
        }

        impl Drop for OwnedTempDir {
            fn drop(&mut self) {
                let Ok(orig) = self.handle.metadata() else {
                    return;
                };
                let Ok(current) = open_owned_dir(&self.path) else {
                    return;
                };
                let Ok(cur) = current.metadata() else {
                    return;
                };
                if orig.dev() == cur.dev() && orig.ino() == cur.ino() {
                    let _ = std::fs::remove_dir_all(&self.path);
                }
            }
        }

        fn create_colon_free_bin_dir(prefix: &str) -> OwnedTempDir {
            let candidates = [
                std::env::temp_dir(),
                PathBuf::from("/tmp"),
                PathBuf::from("/var/tmp"),
            ];
            for base in candidates {
                if base.as_os_str().as_encoded_bytes().contains(&b':') {
                    continue;
                }
                if let Ok(dir) = OwnedTempDir::create_in(&base, prefix) {
                    return dir;
                }
            }
            panic!("could not create a colon-free directory for the stub claude binary");
        }

        for close in [false, true] {
            let label = if close { "closed" } else { "open" };
            let work = OwnedTempDir::create_in(
                &std::env::temp_dir(),
                &format!("upstroke-pr576-cli-stderr-{label}"),
            )
            .expect("create owned fixture directory");
            let stub_dir = create_colon_free_bin_dir(&format!("upstroke-pr576-bin-{label}"));
            let root = &work.path;
            let repo = root.join("repo");
            let home = root.join("home");
            std::fs::create_dir(&repo).expect("create repo");
            std::fs::create_dir(&home).expect("create home");

            let stub = stub_dir.path.join("claude");
            std::fs::write(
                &stub,
                "#!/bin/sh\n\
                 case \"$*\" in\n\
                   --version) echo '2.1.0' ;;\n\
                   --help) echo '-p --output-format --model --settings --setting-sources --permission-mode --effort low medium high xhigh max' ;;\n\
                   *'auth status'*) echo '{\"loggedIn\":true}' ;;\n\
                   *) echo '{\"result\":\"UPSTROKE-QUESTION: Which widget?\"}' ;;\n\
                 esac\n",
            )
            .expect("write stub claude");
            std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755))
                .expect("chmod stub");

            std::fs::write(
                repo.join("plan.md"),
                "## Implement widget\n<!-- upstroke: id=t1 kind=implement depends= -->\nImplement it.\n",
            )
            .expect("write plan");
            std::fs::write(
                repo.join("upstroke.toml"),
                "[routing]\nimplement = { chain = [\"mid\"] }\nreview = { enabled = false }\n\
                 [[pins]]\ntier = \"mid\"\nagent = \"claude-code\"\nmodel = \"claude-sonnet-5\"\n\
                 [interaction]\nwait_on_block_secs = 1\n",
            )
            .expect("write config");

            let mut path_entries = vec![stub_dir.path.clone()];
            for entry in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
                if !entry.as_os_str().is_empty()
                    && !entry.as_os_str().as_encoded_bytes().contains(&b':')
                {
                    path_entries.push(entry);
                }
            }
            for fallback in [Path::new("/usr/bin"), Path::new("/bin")] {
                if !path_entries.iter().any(|p| p == fallback) {
                    path_entries.push(fallback.to_path_buf());
                }
            }
            let path_env = std::env::join_paths(&path_entries).expect("join colon-free PATH");

            for args in [
                &["init", "-qb", "main"][..],
                &["config", "user.name", "Test"],
                &["config", "user.email", "test@example.test"],
                &["add", "."],
                &["commit", "-qm", "seed"],
            ] {
                let st = ProcessCommand::new("git")
                    .args(args)
                    .current_dir(&repo)
                    .env_clear()
                    .env("PATH", &path_env)
                    .env("HOME", &home)
                    .env("TMPDIR", root)
                    .env("LC_ALL", "C")
                    .env("GIT_CONFIG_NOSYSTEM", "1")
                    .env("GIT_CONFIG_GLOBAL", "/dev/null")
                    .status()
                    .expect("run git");
                assert!(st.success(), "git {args:?} failed: {st}");
            }

            let mut child = ProcessCommand::new(std::env::current_exe().expect("test binary"))
                .args([
                    "--exact",
                    "tests::cli_detached_wait_exits_failure_instead_of_panicking_when_stderr_closes",
                    "--nocapture",
                ])
                .env_clear()
                .env("PATH", &path_env)
                .env("HOME", &home)
                .env("XDG_DATA_HOME", &home)
                .env("TMPDIR", root)
                .env("LC_ALL", "C")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env(CHILD_MODE, label)
                .env(CHILD_REPO, &repo)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .expect("spawn child");

            let stderr_reader = if close {
                drop(child.stderr.take());
                None
            } else {
                let mut stderr = child.stderr.take().expect("child stderr");
                Some(std::thread::spawn(move || {
                    let mut buf = String::new();
                    let _ = stderr.read_to_string(&mut buf);
                    buf
                }))
            };

            let mut stdin = child.stdin.take().expect("child stdin");
            stdin.write_all(b"g").expect("release child");
            drop(stdin);

            let deadline = Instant::now() + Duration::from_secs(25);
            let status = loop {
                if let Some(st) = child.try_wait().expect("try_wait") {
                    break st;
                }
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let captured = stderr_reader
                        .and_then(|h| h.join().ok())
                        .unwrap_or_default();
                    panic!("child did not exit before deadline (close={close}):\n{captured}");
                }
                std::thread::sleep(Duration::from_millis(20));
            };
            let captured = stderr_reader
                .and_then(|h| h.join().ok())
                .unwrap_or_default();
            if !close {
                assert!(
                    captured.contains("Nobody is attached to this run")
                        && captured.contains("no answer arrived for"),
                    "open-stderr control missed detached wait messages:\n{captured}"
                );
            }
            assert_eq!(
                status.code(),
                Some(if close { 1 } else { i32::from(EXIT_PARKED) }),
                "unexpected exit code (close={close}):\n{captured}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn capacity_serve_unix_subprocess_streams_warnings_enforces_cross_process_lock_and_handles_signals()
     {
        use std::ffi::OsString;
        use std::io::BufReader;
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
        use std::os::unix::net::UnixStream;
        use std::path::Path;
        use std::process::{Child, Command as ProcessCommand, ExitStatus, Stdio};
        use std::sync::mpsc::{self, RecvTimeoutError};
        use std::time::Instant;

        use upstroke::capacity::protocol;

        const CHILD_MODE: &str = "UPSTROKE_CAPACITY_SERVE_SUBPROC_MODE";
        const CHILD_POOLS: &str = "UPSTROKE_CAPACITY_SERVE_SUBPROC_POOLS";
        const CHILD_DIR: &str = "UPSTROKE_CAPACITY_SERVE_SUBPROC_DIR";
        const MODE_SERVE: &str = "serve";
        const MODE_DOT_DIR: &str = "dot-dir";
        const TEST_EXACT_NAME: &str = "tests::capacity_serve_unix_subprocess_streams_warnings_enforces_cross_process_lock_and_handles_signals";
        const TORN_LOG_TAIL: &[u8] = br#"{"log_version":1,"kind":"asked","torn""#;

        fn query_sigaction(sig: libc::c_int) -> libc::sigaction {
            // SAFETY: `libc::sigaction` is a C POD struct; zero-initialization is valid
            // before passing it as the output buffer to `libc::sigaction`.
            let mut current: libc::sigaction = unsafe { std::mem::zeroed() };
            // SAFETY: passing a null new-action pointer queries the current disposition
            // without modifying it, writing into the aligned stack `current` struct.
            let rc = unsafe { libc::sigaction(sig, std::ptr::null(), &mut current) };
            assert_eq!(
                rc,
                0,
                "querying sigaction for signal {sig} failed: {}",
                std::io::Error::last_os_error()
            );
            current
        }

        fn install_sig_ign(sig: libc::c_int) {
            // SAFETY: `libc::sigaction` is a C POD struct; zero-initialization is valid
            // before initializing `sa_sigaction` and `sa_mask`.
            let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
            action.sa_sigaction = libc::SIG_IGN;
            // SAFETY: `action.sa_mask` is a valid aligned stack-owned `libc::sigset_t`.
            let empty_rc = unsafe { libc::sigemptyset(std::ptr::from_mut(&mut action.sa_mask)) };
            assert_eq!(
                empty_rc,
                0,
                "sigemptyset failed: {}",
                std::io::Error::last_os_error()
            );
            // SAFETY: `action` carries `SIG_IGN` with an initialized empty signal mask.
            let rc = unsafe { libc::sigaction(sig, &action, std::ptr::null_mut()) };
            assert_eq!(
                rc,
                0,
                "installing SIG_IGN on signal {sig} failed: {}",
                std::io::Error::last_os_error()
            );
        }

        if let Some(mode) = std::env::var_os(CHILD_MODE) {
            if mode == MODE_SERVE {
                install_sig_ign(libc::SIGINT);
                install_sig_ign(libc::SIGTERM);
                let before_int = query_sigaction(libc::SIGINT);
                let before_term = query_sigaction(libc::SIGTERM);
                assert_eq!(before_int.sa_sigaction, libc::SIG_IGN);
                assert_eq!(before_term.sa_sigaction, libc::SIG_IGN);

                let pools = std::env::var_os(CHILD_POOLS).expect("child pools env");
                let serve_dir = std::env::var_os(CHILD_DIR).expect("child dir env");
                let cli = Cli::try_parse_from([
                    OsString::from("upstroke"),
                    OsString::from("capacity"),
                    OsString::from("serve"),
                    OsString::from("--pools"),
                    pools,
                    OsString::from("--dir"),
                    serve_dir,
                ])
                .expect("parse capacity serve cli");
                let code = dispatch(cli.command, || Ok(()))
                    .expect("production capacity serve dispatch must exit cleanly on signal");
                assert_eq!(code, ExitCode::SUCCESS);

                let after_int = query_sigaction(libc::SIGINT);
                let after_term = query_sigaction(libc::SIGTERM);
                assert_eq!(
                    after_int.sa_sigaction, before_int.sa_sigaction,
                    "capacity serve must restore prior SIGINT handler on exit"
                );
                assert_eq!(
                    after_term.sa_sigaction, before_term.sa_sigaction,
                    "capacity serve must restore prior SIGTERM handler on exit"
                );
                std::process::exit(0);
            }
            if mode == MODE_DOT_DIR {
                let pools = std::env::var_os(CHILD_POOLS).expect("child pools env");
                let cli = Cli::try_parse_from([
                    OsString::from("upstroke"),
                    OsString::from("capacity"),
                    OsString::from("serve"),
                    OsString::from("--pools"),
                    pools,
                    OsString::from("--dir"),
                    OsString::from("."),
                ])
                .expect("parse capacity serve dot-dir cli");
                let code = report_exit(dispatch(cli.command, || Ok(())));
                std::process::exit(i32::from(code.code()));
            }
            panic!("unexpected {CHILD_MODE} value: {mode:?}");
        }

        fn lock_type(kind: impl Into<libc::c_int>) -> libc::c_short {
            kind.into() as libc::c_short
        }

        fn open_owned_dir(path: &Path) -> std::io::Result<std::fs::File> {
            std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
                .open(path)
        }

        struct OwnedTempDir {
            path: PathBuf,
            handle: std::fs::File,
        }

        impl OwnedTempDir {
            fn create_short_private() -> Self {
                let pid = std::process::id();
                let candidates = [PathBuf::from("/tmp"), std::env::temp_dir()];
                let mut last_error: Option<std::io::Error> = None;
                for base in candidates {
                    for _ in 0..8 {
                        let id = upstroke::ulid::ulid();
                        let suffix = id.get(id.len().saturating_sub(8)..).unwrap_or(id.as_str());
                        let path = base.join(format!("cs-{pid}-{suffix}"));
                        let mut builder = std::fs::DirBuilder::new();
                        builder.mode(0o700);
                        match builder.create(&path) {
                            Ok(()) => {}
                            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                                last_error = Some(err);
                                continue;
                            }
                            Err(err) => {
                                last_error = Some(err);
                                break;
                            }
                        }
                        let handle = match open_owned_dir(&path) {
                            Ok(handle) => handle,
                            Err(err) => {
                                let _ = std::fs::remove_dir(&path);
                                last_error = Some(err);
                                break;
                            }
                        };
                        if let Err(err) =
                            handle.set_permissions(std::fs::Permissions::from_mode(0o700))
                        {
                            drop(handle);
                            let _ = std::fs::remove_dir(&path);
                            last_error = Some(err);
                            break;
                        }
                        let mode = handle
                            .metadata()
                            .expect("stat newly created scratch root")
                            .mode()
                            & 0o7777;
                        assert_eq!(
                            mode,
                            0o700,
                            "scratch root {} must have exact mode 0700 after chmod",
                            path.display()
                        );
                        return Self { path, handle };
                    }
                }
                panic!("failed to create short private scratch directory: {last_error:?}");
            }
        }

        impl Drop for OwnedTempDir {
            fn drop(&mut self) {
                let Ok(orig) = self.handle.metadata() else {
                    return;
                };
                let Ok(current) = open_owned_dir(&self.path) else {
                    return;
                };
                let Ok(cur) = current.metadata() else {
                    return;
                };
                if orig.dev() == cur.dev() && orig.ino() == cur.ino() {
                    let _ = std::fs::remove_dir_all(&self.path);
                }
            }
        }

        struct ChildGuard(Option<Child>);

        impl ChildGuard {
            fn new(child: Child) -> Self {
                Self(Some(child))
            }

            fn id(&self) -> u32 {
                self.0.as_ref().expect("live child guard").id()
            }

            fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
                self.0.as_mut().expect("live child guard").try_wait()
            }

            fn kill_and_wait(&mut self) {
                if let Some(mut child) = self.0.take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }

            fn mark_exited(&mut self) {
                let _ = self.0.take();
            }
        }

        impl Drop for ChildGuard {
            fn drop(&mut self) {
                self.kill_and_wait();
            }
        }

        fn drain_lines(rx: &mpsc::Receiver<String>, into: &mut Vec<String>) {
            while let Ok(line) = rx.try_recv() {
                into.push(line);
            }
        }

        fn wait_for_exit(
            child: &mut ChildGuard,
            timeout: Duration,
            label: &str,
            rx: &mpsc::Receiver<String>,
            observed: &mut Vec<String>,
        ) -> ExitStatus {
            let deadline = Instant::now() + timeout;
            loop {
                if let Some(status) = child.try_wait().expect("try_wait") {
                    child.mark_exited();
                    return status;
                }
                if Instant::now() >= deadline {
                    child.kill_and_wait();
                    drain_lines(rx, observed);
                    panic!(
                        "child timed out waiting to exit ({label}); stderr:\n{}",
                        observed.concat()
                    );
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        fn write_torn_log(log_path: &Path) {
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
                .open(log_path)
                .expect("open torn serve.log");
            file.set_permissions(std::fs::Permissions::from_mode(0o600))
                .expect("chmod 0600 on serve.log");
            file.write_all(TORN_LOG_TAIL)
                .expect("write torn trailing line");
            file.flush().expect("flush torn serve.log");
        }

        let scratch = OwnedTempDir::create_short_private();
        let pools_path = scratch.path.join("p.toml");
        std::fs::write(
            &pools_path,
            "[pools.main]\nkind = \"subscription-window\"\nagent = \"claude-code\"\n",
        )
        .expect("write pools.toml");

        let serve_dir = scratch.path.join("s");
        let mut serve_dir_builder = std::fs::DirBuilder::new();
        serve_dir_builder.mode(0o700);
        serve_dir_builder
            .create(&serve_dir)
            .expect("create serve_dir");
        std::fs::set_permissions(&serve_dir, std::fs::Permissions::from_mode(0o700))
            .expect("chmod 0700 on serve_dir");
        assert_eq!(
            std::fs::metadata(&serve_dir)
                .expect("stat serve_dir")
                .mode()
                & 0o7777,
            0o700
        );

        let socket_path = serve_dir.join(capacity_serve::SOCKET_FILE_NAME);
        assert!(
            socket_path.as_os_str().as_encoded_bytes().len() <= 103,
            "socket path `{}` ({} bytes) must fit macOS sun_path <= 103 bytes",
            socket_path.display(),
            socket_path.as_os_str().as_encoded_bytes().len()
        );
        let log_path = serve_dir.join("serve.log");
        let test_exe = std::env::current_exe().expect("test binary path");

        for (label, sig, work_id) in [
            ("SIGTERM", libc::SIGTERM, "probe-term"),
            ("SIGINT", libc::SIGINT, "probe-int"),
        ] {
            write_torn_log(&log_path);

            let mut spawned = ProcessCommand::new(&test_exe)
                .args(["--exact", TEST_EXACT_NAME, "--nocapture"])
                .env(CHILD_MODE, MODE_SERVE)
                .env(CHILD_POOLS, &pools_path)
                .env(CHILD_DIR, &serve_dir)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .expect("spawn capacity serve child");
            let stderr = spawned.stderr.take().expect("piped child stderr");
            let mut child = ChildGuard::new(spawned);
            let child_pid_u32 = child.id();
            assert_ne!(
                child_pid_u32,
                std::process::id(),
                "child must run in a distinct OS process"
            );

            let (stderr_tx, stderr_rx) = mpsc::channel::<String>();
            let stderr_reader = std::thread::spawn(move || {
                let mut reader = BufReader::new(stderr);
                loop {
                    let mut line = String::new();
                    match reader.read_line(&mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            if stderr_tx.send(line).is_err() {
                                break;
                            }
                        }
                    }
                }
            });

            let mut observed_stderr = Vec::new();
            let connect_deadline = Instant::now() + Duration::from_secs(10);
            let mut stream = loop {
                if let Some(status) = child.try_wait().expect("try_wait") {
                    child.mark_exited();
                    let _ = stderr_reader.join();
                    drain_lines(&stderr_rx, &mut observed_stderr);
                    panic!(
                        "capacity serve child exited early before socket became ready ({label}, \
                         status={status}):\n{}",
                        observed_stderr.concat()
                    );
                }
                match UnixStream::connect(&socket_path) {
                    Ok(stream) => break stream,
                    Err(_) if Instant::now() < connect_deadline => {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    Err(err) => {
                        child.kill_and_wait();
                        let _ = stderr_reader.join();
                        drain_lines(&stderr_rx, &mut observed_stderr);
                        panic!(
                            "timed out waiting for capacity serve socket {} ({label}): {err}\n{}",
                            socket_path.display(),
                            observed_stderr.concat()
                        );
                    }
                }
            };

            // Completing one protocol round-trip proves `serve.sock` is live and
            // actively serving inside the poll loop, strictly after
            // `install_signal_handlers` has armed SIGINT and SIGTERM.
            let probe_req = protocol::Request::new(
                protocol::Token::new(work_id).expect("valid work token"),
                protocol::Token::new("implement").expect("valid class token"),
                protocol::Candidates::new(vec![protocol::Candidate {
                    agent: protocol::Token::new("claude-code").expect("valid agent token"),
                    model: protocol::Name::of("claude-sonnet-5"),
                }])
                .expect("valid candidates"),
                None,
                None,
            )
            .expect("valid probe request");
            let mut wire = probe_req.render();
            wire.push('\n');
            stream
                .set_write_timeout(Some(Duration::from_secs(5)))
                .expect("set probe write timeout");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("set probe read timeout");
            if let Err(err) = stream
                .write_all(wire.as_bytes())
                .and_then(|()| stream.flush())
            {
                child.kill_and_wait();
                let _ = stderr_reader.join();
                drain_lines(&stderr_rx, &mut observed_stderr);
                panic!(
                    "failed writing probe request on {label}: {err}\n{}",
                    observed_stderr.concat()
                );
            }
            let mut reply = String::new();
            let read_res = BufReader::new(&stream).read_line(&mut reply);
            drop(stream);
            let bytes_read = match read_res {
                Ok(n) => n,
                Err(err) => {
                    child.kill_and_wait();
                    let _ = stderr_reader.join();
                    drain_lines(&stderr_rx, &mut observed_stderr);
                    panic!(
                        "failed reading probe reply on {label}: {err}\n{}",
                        observed_stderr.concat()
                    );
                }
            };
            assert!(
                bytes_read > 0 && reply.ends_with('\n'),
                "expected newline-terminated reply from live server ({label}), got {reply:?}"
            );
            let answer = protocol::parse_answer(reply.trim_end_matches('\n').as_bytes())
                .expect("parse probe answer");
            assert!(
                matches!(answer, protocol::Answer::Grant(_)),
                "expected Grant reply from live server ({label}), got {answer:?}"
            );

            // End-to-end Finding #3 witness: live stderr warning arrives BEFORE any signal.
            assert!(
                child.try_wait().expect("try_wait").is_none(),
                "child must still be running before warning check ({label})"
            );
            let warning_deadline = Instant::now() + Duration::from_secs(5);
            let mut saw_torn_warning = false;
            while !saw_torn_warning {
                let remaining = warning_deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                match stderr_rx.recv_timeout(remaining) {
                    Ok(line) => {
                        if line.contains("warning:")
                            && line.contains("truncated torn trailing line")
                        {
                            saw_torn_warning = true;
                        }
                        observed_stderr.push(line);
                    }
                    Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
                }
            }
            assert!(
                child.try_wait().expect("try_wait").is_none(),
                "child must still be running when torn-tail warning is observed ({label}); stderr:\n{}",
                observed_stderr.concat()
            );
            assert!(
                saw_torn_warning,
                "expected live stderr warning for truncated torn trailing line before sending \
                 {label}; captured:\n{}",
                observed_stderr.concat()
            );

            // Cross-process fcntl(F_SETLK) + query_lock_holder_pid (F_GETLK) witness.
            let contention = capacity_serve::serve(
                &ServeOptions {
                    pools_path: Some(pools_path.clone()),
                    dir: Some(serve_dir.clone()),
                },
                |_| {},
            )
            .expect_err("second OS process must be refused while child holds serve.lock");
            let expected_holder = format!("(held by pid {child_pid_u32})");
            match contention {
                UpstrokeError::Refused { message } => {
                    assert!(
                        message.contains(&expected_holder),
                        "expected cross-process lock refusal naming `{expected_holder}` ({label}), \
                         got: {message}"
                    );
                }
                other => {
                    panic!(
                        "expected UpstrokeError::Refused naming `{expected_holder}` ({label}), \
                         got: {other:?}"
                    );
                }
            }

            // Deliver real OS signal and verify clean exit + socket removal.
            let child_pid = libc::pid_t::try_from(child_pid_u32).expect("child pid fits pid_t");
            // SAFETY: `child_pid` is the live PID of our unreaped child process and `sig`
            // is a valid POSIX termination signal (`SIGTERM` or `SIGINT`).
            let rc = unsafe { libc::kill(child_pid, sig) };
            assert_eq!(
                rc,
                0,
                "libc::kill({child_pid}, {label}) failed: {}",
                std::io::Error::last_os_error()
            );

            let status = wait_for_exit(
                &mut child,
                Duration::from_secs(10),
                label,
                &stderr_rx,
                &mut observed_stderr,
            );
            let _ = stderr_reader.join();
            drain_lines(&stderr_rx, &mut observed_stderr);
            assert!(
                status.success(),
                "capacity serve child must exit 0 on {label} (got {status}); stderr:\n{}",
                observed_stderr.concat()
            );
            assert!(
                !socket_path.exists(),
                "serve.sock must be removed on clean {label} shutdown"
            );
        }

        // After Pass 2 (SIGINT), verify serve.lock is released in the kernel.
        let lock_path = serve_dir.join("serve.lock");
        let lock_file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&lock_path)
            .expect("open serve.lock after SIGINT shutdown");
        let mut getlk = libc::flock {
            l_type: lock_type(libc::F_WRLCK),
            l_whence: libc::SEEK_SET as libc::c_short,
            l_start: 0,
            l_len: 0,
            l_pid: 0,
        };
        // SAFETY: `lock_file` owns a live file descriptor and `getlk` is an initialized
        // `libc::flock` passed by mutable pointer to query lock state via `F_GETLK`.
        let get_rc = unsafe { libc::fcntl(lock_file.as_raw_fd(), libc::F_GETLK, &mut getlk) };
        assert_eq!(
            get_rc,
            0,
            "fcntl(F_GETLK) on serve.lock failed: {}",
            std::io::Error::last_os_error()
        );
        assert_eq!(
            getlk.l_type,
            lock_type(libc::F_UNLCK),
            "serve.lock must report F_UNLCK after SIGINT shutdown"
        );
        let setlk = libc::flock {
            l_type: lock_type(libc::F_WRLCK),
            l_whence: libc::SEEK_SET as libc::c_short,
            l_start: 0,
            l_len: 0,
            l_pid: 0,
        };
        // SAFETY: `lock_file` owns a live file descriptor and `setlk` is an initialized
        // `libc::flock` passed by pointer for non-blocking `F_SETLK`.
        let set_rc = unsafe { libc::fcntl(lock_file.as_raw_fd(), libc::F_SETLK, &setlk) };
        assert_eq!(
            set_rc,
            0,
            "non-blocking F_SETLK write lock on serve.lock must succeed after SIGINT shutdown: {}",
            std::io::Error::last_os_error()
        );
        drop(lock_file);

        // Subprocess child mode 2: end-to-end `--dir .` inside 0777 non-sticky parent.
        let world_dir = scratch.path.join("w");
        std::fs::create_dir(&world_dir).expect("create world_dir");
        std::fs::set_permissions(&world_dir, std::fs::Permissions::from_mode(0o777))
            .expect("chmod 0777 on world_dir");
        assert_eq!(
            std::fs::metadata(&world_dir)
                .expect("stat world_dir")
                .mode()
                & 0o7777,
            0o777,
            "world_dir must be 0777 non-sticky"
        );
        let world_serve_dir = world_dir.join("s");
        let mut world_serve_builder = std::fs::DirBuilder::new();
        world_serve_builder.mode(0o700);
        world_serve_builder
            .create(&world_serve_dir)
            .expect("create world_dir/s");
        std::fs::set_permissions(&world_serve_dir, std::fs::Permissions::from_mode(0o700))
            .expect("chmod 0700 on world_dir/s");
        assert_eq!(
            std::fs::metadata(&world_serve_dir)
                .expect("stat world_dir/s")
                .mode()
                & 0o7777,
            0o700
        );

        let mut dot_spawned = ProcessCommand::new(&test_exe)
            .args(["--exact", TEST_EXACT_NAME, "--nocapture"])
            .current_dir(&world_serve_dir)
            .env(CHILD_MODE, MODE_DOT_DIR)
            .env(CHILD_POOLS, &pools_path)
            .env_remove(CHILD_DIR)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn dot-dir refusal child");
        let dot_stderr = dot_spawned.stderr.take().expect("piped dot-dir stderr");
        let mut dot_child = ChildGuard::new(dot_spawned);
        let (dot_tx, dot_rx) = mpsc::channel::<String>();
        let dot_reader = std::thread::spawn(move || {
            let mut reader = BufReader::new(dot_stderr);
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if dot_tx.send(line).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        let mut dot_observed = Vec::new();
        let dot_status = wait_for_exit(
            &mut dot_child,
            Duration::from_secs(10),
            "dot-dir refusal",
            &dot_rx,
            &mut dot_observed,
        );
        let _ = dot_reader.join();
        drain_lines(&dot_rx, &mut dot_observed);
        let dot_stderr_text = dot_observed.concat();
        assert!(
            !dot_status.success(),
            "`capacity serve --dir .` inside 0777 non-sticky parent must exit non-zero; stderr:\n{dot_stderr_text}"
        );
        assert!(
            dot_stderr_text.contains("error:") && dot_stderr_text.contains("Nothing was started"),
            "expected refusal diagnostic on stderr for `--dir .`, got:\n{dot_stderr_text}"
        );
        assert!(
            dot_stderr_text.contains("`.` or `..`")
                || dot_stderr_text.contains("unsafe permissions"),
            "expected dot-component or unsafe-parent refusal reason on stderr, got:\n{dot_stderr_text}"
        );
        assert!(
            !world_serve_dir
                .join(capacity_serve::SOCKET_FILE_NAME)
                .exists(),
            "refused `--dir .` invocation must not create serve.sock"
        );
    }

    /// A fresh folder with an empty home in it, deleted on drop.
    struct Scratch {
        root: PathBuf,
        home: PathBuf,
    }

    impl Scratch {
        fn new() -> Self {
            let name = format!("upstroke-skill-{}", upstroke::ulid::ulid());
            let root = std::env::temp_dir().join(name);
            std::fs::create_dir(&root).expect("create the scratch folder");
            let home = root.join("home");
            std::fs::create_dir(&home).expect("create the home");
            Self { root, home }
        }

        fn place(&self, agent: SkillAgent) -> skill::Place {
            skill::Home::check(Some(self.home.clone()))
                .expect("the home is a directory")
                .place(agent.chosen())
        }

        /// Runs `action` in this home. Gives the report of a success.
        fn run(&self, action: SkillCommand) -> anyhow::Result<String> {
            let mut out = Vec::new();
            let code = run_skill(&mut out, action, Some(self.home.clone()))?;
            assert_eq!(code, ExitCode::SUCCESS);
            Ok(String::from_utf8(out).expect("the report is UTF-8"))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[derive(Debug, PartialEq, Eq)]
    enum Kind {
        Folder,
        File(Vec<u8>),
        Link(PathBuf),
        Other,
    }

    /// Everything under `root`, sorted by path. Links are listed with their target and not followed.
    fn listing(root: &std::path::Path) -> Vec<(PathBuf, Kind)> {
        let mut found = Vec::new();
        let mut folders = vec![root.to_path_buf()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).expect("list a folder") {
                let path = entry.expect("read an entry").path();
                let looked = std::fs::symlink_metadata(&path).expect("look at an entry");
                let kind = if looked.is_symlink() {
                    Kind::Link(std::fs::read_link(&path).expect("read a link"))
                } else if looked.is_dir() {
                    folders.push(path.clone());
                    Kind::Folder
                } else if looked.is_file() {
                    Kind::File(std::fs::read(&path).expect("read a file"))
                } else {
                    Kind::Other
                };
                found.push((path, kind));
            }
        }
        found.sort_by(|(left, _), (right, _)| left.cmp(right));
        found
    }

    /// What a listing of the skill's directory gives when it holds SKILL.md with `bytes` alone.
    fn only_the_skill(place: &skill::Place, bytes: &[u8]) -> Vec<(PathBuf, Kind)> {
        vec![(place.file().to_path_buf(), Kind::File(bytes.to_vec()))]
    }

    /// Puts `bytes` at SKILL.md as a user would, not through the code under test.
    fn put(place: &skill::Place, bytes: &[u8]) {
        std::fs::create_dir_all(place.dir()).expect("create the skill's directory");
        std::fs::write(place.file(), bytes).expect("write SKILL.md");
    }

    fn edited_skill() -> Vec<u8> {
        format!("{}One line more.\n", skill::text()).into_bytes()
    }

    const fn install(force: bool) -> SkillCommand {
        SkillCommand::Install {
            agent: SkillAgent::ClaudeCode,
            force,
        }
    }

    const fn uninstall(force: bool) -> SkillCommand {
        SkillCommand::Uninstall {
            agent: SkillAgent::ClaudeCode,
            force,
        }
    }

    /// Install and uninstall, each without and with force.
    const fn all_four_changes() -> [(&'static str, SkillCommand); 4] {
        [
            ("install", install(false)),
            ("install --force", install(true)),
            ("uninstall", uninstall(false)),
            ("uninstall --force", uninstall(true)),
        ]
    }

    /// Makes a link at `link`: a symbolic link on Unix, and on Windows a junction, which needs no
    /// privilege but leads to a folder only.
    fn make_link(link: &std::path::Path, target: &std::path::Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).expect("make a symbolic link");
        #[cfg(windows)]
        {
            let output = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output()
                .expect("run mklink");
            assert!(
                output.status.success(),
                "making a junction failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let made = std::fs::symlink_metadata(link).expect("look at the link");
        assert!(made.is_symlink());
    }

    /// Checks that `status` says "not managed" because of `problem`, that all four changes refuse
    /// and name it, and that none of the five changes anything. `problem` is a path and what is
    /// wrong with it.
    fn assert_left_alone(scratch: &Scratch, problem: &str) {
        let shown = scratch.place(SkillAgent::ClaudeCode).shown();
        let before = listing(&scratch.root);
        let report = scratch
            .run(SkillCommand::Status)
            .expect("status reports what it finds");
        assert!(
            report.contains(&format!("{shown}: not managed: {problem}\n")),
            "{report}"
        );
        assert_eq!(listing(&scratch.root), before, "status");

        for (what, action) in all_four_changes() {
            let error = scratch.run(action).expect_err(what);
            let text = error_text(&error);
            assert!(
                text.starts_with(&format!("error: {problem}, so upstroke leaves it")),
                "{what}: {text}"
            );
            assert_eq!(listing(&scratch.root), before, "{what}");
        }
    }

    #[test]
    fn installing_writes_the_whole_text_and_installing_again_changes_nothing() {
        for &agent in SkillAgent::value_variants() {
            let scratch = Scratch::new();
            let place = scratch.place(agent);
            let shown = place.shown();
            assert!(place.file().starts_with(&scratch.home), "{shown}");
            let force = false;

            let report = scratch
                .run(SkillCommand::Install { agent, force })
                .expect("an empty home takes the skill");
            assert!(
                report.starts_with(&format!("installed {shown}\n")),
                "{report}"
            );
            assert_eq!(
                listing(place.dir()),
                only_the_skill(&place, skill::text().as_bytes())
            );

            let before = listing(&scratch.root);
            let report = scratch
                .run(SkillCommand::Install { agent, force })
                .expect("an installed skill is a success");
            assert!(
                report.starts_with(&format!("already installed: {shown}\n")),
                "{report}"
            );
            assert_eq!(listing(&scratch.root), before);
        }
    }

    #[test]
    fn an_edited_skill_is_replaced_only_with_force() {
        let scratch = Scratch::new();
        let place = scratch.place(SkillAgent::ClaudeCode);
        let shown = place.shown();
        put(&place, &edited_skill());

        let before = listing(&scratch.root);
        let error = scratch
            .run(install(false))
            .expect_err("an edited skill is not replaced unasked");
        let text = error_text(&error);
        assert!(
            text.starts_with(&format!("error: {shown} differs from the skill")),
            "{text}"
        );
        assert!(text.ends_with("add --force to replace it"), "{text}");
        assert_eq!(listing(&scratch.root), before);

        let report = scratch.run(install(true)).expect("force replaces it");
        assert!(
            report.starts_with(&format!("installed {shown}\n")),
            "{report}"
        );
        assert_eq!(
            listing(place.dir()),
            only_the_skill(&place, skill::text().as_bytes())
        );
    }

    #[test]
    fn uninstalling_deletes_a_match_and_an_edited_file_only_with_force() {
        let scratch = Scratch::new();
        let place = scratch.place(SkillAgent::ClaudeCode);
        let shown = place.shown();

        // Missing, first with no directory and then with one that holds a file of the user's.
        let absent = format!("not installed: {shown}\n");
        let empty = listing(&scratch.root);
        let report = scratch.run(uninstall(false)).expect("nothing to delete");
        assert!(report.starts_with(&absent), "{report}");
        assert_eq!(listing(&scratch.root), empty);

        std::fs::create_dir_all(place.dir()).expect("create the skill's directory");
        std::fs::write(place.dir().join("notes.md"), "mine\n").expect("write the user's file");
        let kept = listing(&scratch.root);
        let report = scratch.run(uninstall(false)).expect("nothing to delete");
        assert!(report.starts_with(&absent), "{report}");
        assert_eq!(listing(&scratch.root), kept);

        let deleted = format!("deleted {shown}\n");
        put(&place, skill::text().as_bytes());
        let report = scratch.run(uninstall(false)).expect("a match is deleted");
        assert!(report.starts_with(&deleted), "{report}");
        assert_eq!(listing(&scratch.root), kept);

        put(&place, &edited_skill());
        let before = listing(&scratch.root);
        let error = scratch
            .run(uninstall(false))
            .expect_err("an edited skill is not deleted unasked");
        let text = error_text(&error);
        assert!(
            text.starts_with(&format!("error: {shown} differs from the skill")),
            "{text}"
        );
        assert!(text.ends_with("add --force to delete it"), "{text}");
        assert_eq!(listing(&scratch.root), before);

        let report = scratch.run(uninstall(true)).expect("force deletes it");
        assert!(report.starts_with(&deleted), "{report}");
        assert_eq!(listing(&scratch.root), kept);
    }

    #[test]
    fn a_copy_with_windows_line_endings_counts_as_installed() {
        let scratch = Scratch::new();
        let place = scratch.place(SkillAgent::ClaudeCode);
        let shown = place.shown();
        put(&place, skill::text().replace('\n', "\r\n").as_bytes());

        let before = listing(&scratch.root);
        let report = scratch.run(install(false)).expect("it is installed");
        assert!(
            report.starts_with(&format!("already installed: {shown}\n")),
            "{report}"
        );
        assert_eq!(listing(&scratch.root), before);

        let report = scratch.run(uninstall(false)).expect("it is a match");
        assert!(
            report.starts_with(&format!("deleted {shown}\n")),
            "{report}"
        );
        assert!(listing(place.dir()).is_empty());
    }

    #[test]
    fn a_write_that_fails_halfway_leaves_the_old_state_and_no_staged_file() {
        fn half(file: &mut std::fs::File) -> std::io::Result<()> {
            let text = skill::text();
            let (half, _) = text.as_bytes().split_at(text.len() / 2);
            file.write_all(half)?;
            Err(std::io::Error::other("the disk went away"))
        }

        let scratch = Scratch::new();
        let place = scratch.place(SkillAgent::ClaudeCode);
        let message = format!(
            "writing the new file beside {} failed: the disk went away. SKILL.md was not changed",
            place.shown()
        );

        let error = write_skill(&place, half).expect_err("the write failed");
        assert_eq!(error.to_string(), message);
        assert!(listing(place.dir()).is_empty());

        put(&place, &edited_skill());
        let before = listing(&scratch.root);
        let error = write_skill(&place, half).expect_err("the write failed");
        assert_eq!(error.to_string(), message);
        assert_eq!(listing(&scratch.root), before);
    }

    #[test]
    fn a_refused_rename_leaves_the_old_state_and_no_staged_file() {
        let scratch = Scratch::new();
        let place = scratch.place(SkillAgent::ClaudeCode);
        std::fs::create_dir_all(place.file()).expect("create a folder at SKILL.md");
        std::fs::write(place.file().join("notes.md"), "mine\n").expect("write the user's file");

        let before = listing(&scratch.root);
        let error = write_skill(&place, |file| file.write_all(skill::text().as_bytes()))
            .expect_err("a file cannot take the place of a folder that holds one");
        let text = error.to_string();
        assert!(
            text.starts_with(&format!(
                "renaming the new file to {} failed: ",
                place.shown()
            )),
            "{text}"
        );
        assert!(
            text.ends_with(". SKILL.md was not changed; run it again"),
            "{text}"
        );
        assert_eq!(listing(&scratch.root), before);
    }

    // Unix only: Windows does not let the action delete the staged file while it is open.
    #[cfg(unix)]
    #[test]
    fn both_errors_are_named_when_the_staged_file_cannot_be_deleted() {
        let scratch = Scratch::new();
        let place = scratch.place(SkillAgent::ClaudeCode);
        let mut staged = PathBuf::new();
        let error = write_skill(&place, |_| {
            let mut entries = std::fs::read_dir(place.dir())?;
            staged = entries.next().expect("the staged file is there")?.path();
            std::fs::remove_file(&staged)?;
            std::fs::create_dir(&staged)?;
            std::fs::write(staged.join("notes.md"), "in the way\n")?;
            Err(std::io::Error::other("the disk went away"))
        })
        .expect_err("the write failed");

        let second = std::fs::remove_file(&staged).expect_err("a folder is not deleted as a file");
        assert_eq!(
            error.to_string(),
            format!(
                "writing the new file beside {} failed: the disk went away. SKILL.md was not \
                 changed. The new file {} could not be deleted either: {second}",
                place.shown(),
                one_line(staged.display().to_string())
            )
        );
        assert!(!place.file().exists());
    }

    #[test]
    fn the_last_of_two_installs_stays_whole() {
        let scratch = Scratch::new();
        let place = scratch.place(SkillAgent::ClaudeCode);
        let last = b"the bytes of the install that ends last\n";
        write_skill(&place, |file| {
            scratch
                .run(install(false))
                .expect("a whole install in between");
            assert_eq!(std::fs::read(place.file())?, skill::text().as_bytes());
            file.write_all(last)
        })
        .expect("the outer install ends well too");
        assert_eq!(listing(place.dir()), only_the_skill(&place, last));
    }

    #[test]
    fn deleting_a_file_that_is_gone_is_an_error() {
        let scratch = Scratch::new();
        let place = scratch.place(SkillAgent::ClaudeCode);
        std::fs::create_dir_all(place.dir()).expect("create the skill's directory");

        let before = listing(&scratch.root);
        let error = delete_skill(place.file()).expect_err("there is no file to delete");
        let text = error.to_string();
        assert!(
            text.starts_with(&format!("deleting {} failed: ", place.shown())),
            "{text}"
        );
        assert!(text.ends_with(". Nothing was changed"), "{text}");
        assert_eq!(listing(&scratch.root), before);
    }

    #[test]
    fn a_report_that_cannot_be_printed_says_what_was_changed() {
        let unchanged = "error: printing the skill report: the reader went away";
        for on_flush in [false, true] {
            let scratch = Scratch::new();
            let place = scratch.place(SkillAgent::ClaudeCode);
            let shown = place.shown();
            let fails = |action| {
                let home = Some(scratch.home.clone());
                let error = run_skill(&mut Fails { on_flush }, action, home)
                    .expect_err("a report that cannot be printed is an error");
                error_text(&error)
            };

            assert_eq!(
                fails(install(false)),
                format!(
                    "error: installed {shown}, but the report could not be printed: the reader \
                     went away"
                ),
                "on_flush {on_flush}"
            );
            let installed = only_the_skill(&place, skill::text().as_bytes());
            assert_eq!(listing(place.dir()), installed, "on_flush {on_flush}");

            for action in [SkillCommand::Status, install(false)] {
                assert_eq!(fails(action), unchanged, "on_flush {on_flush}");
                assert_eq!(listing(place.dir()), installed, "on_flush {on_flush}");
            }

            assert_eq!(
                fails(uninstall(false)),
                format!(
                    "error: deleted {shown}, but the report could not be printed: the reader \
                     went away"
                ),
                "on_flush {on_flush}"
            );
            assert!(listing(place.dir()).is_empty(), "on_flush {on_flush}");

            assert_eq!(fails(uninstall(false)), unchanged, "on_flush {on_flush}");
            assert!(listing(place.dir()).is_empty(), "on_flush {on_flush}");
        }
    }

    #[test]
    fn the_skill_command_does_its_work_in_a_home_of_its_own() {
        const CHILD_ARGS: &str = "UPSTROKE_SKILL_CHILD_ARGS";

        if let Ok(args) = std::env::var(CHILD_ARGS) {
            let words = ["upstroke", "skill"]
                .into_iter()
                .chain(args.split_whitespace());
            let cli = Cli::try_parse_from(words).expect("parse the skill command");
            let code = report_exit(run_wired(cli.command, &mut upstroke::agent::proc::NoHooks));
            std::process::exit(i32::from(code.code()));
        }

        let scratch = Scratch::new();
        // The exit code, standard output and standard error. The test harness of the child prints
        // to standard output too, so that text is searched and not compared whole.
        let child = |args: &str| {
            let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
                .args([
                    "--exact",
                    "tests::the_skill_command_does_its_work_in_a_home_of_its_own",
                    "--nocapture",
                ])
                .env(CHILD_ARGS, args)
                .env("HOME", &scratch.home)
                .env("USERPROFILE", &scratch.home)
                .current_dir(&scratch.root)
                .stdin(std::process::Stdio::null())
                .output()
                .expect("run the child");
            (
                output.status.code(),
                String::from_utf8_lossy(&output.stdout).into_owned(),
                String::from_utf8_lossy(&output.stderr).into_owned(),
            )
        };
        let place = scratch.place(SkillAgent::ClaudeCode);
        let shown = place.shown();
        let others = [SkillAgent::Codex, SkillAgent::Antigravity].map(|agent| scratch.place(agent));
        let status_names = |state: &str| {
            let (code, out, err) = child("status");
            assert_eq!(code, Some(0), "{out}{err}");
            assert!(out.contains(&format!("{shown}: {state}\n")), "{out}");
            for other in &others {
                let line = format!("{}: not installed\n", other.shown());
                assert!(out.contains(&line), "{out}");
            }
        };

        status_names("not installed");

        let (code, out, err) = child("install --agent claude-code");
        assert_eq!(code, Some(0), "{out}{err}");
        assert!(out.contains(&format!("installed {shown}\n")), "{out}");
        assert_eq!(
            listing(place.dir()),
            only_the_skill(&place, skill::text().as_bytes())
        );
        status_names("installed");

        put(&place, &edited_skill());
        let before = listing(&scratch.root);
        let (code, out, err) = child("install --agent claude-code");
        assert_eq!(code, Some(1), "{out}{err}");
        assert!(
            err.contains(&format!("error: {shown} differs from the skill")),
            "{err}"
        );
        assert_eq!(listing(&scratch.root), before);

        let (code, out, err) = child("uninstall --agent claude-code --force");
        assert_eq!(code, Some(0), "{out}{err}");
        assert!(out.contains(&format!("deleted {shown}\n")), "{out}");
        assert!(listing(place.dir()).is_empty());
        status_names("not installed");
    }

    #[test]
    fn a_link_at_the_skill_folder_is_left_alone() {
        let scratch = Scratch::new();
        let place = scratch.place(SkillAgent::ClaudeCode);
        let target = scratch.root.join("target");
        std::fs::create_dir(&target).expect("create the link's target");
        std::fs::write(target.join("SKILL.md"), skill::text()).expect("write the exact text");
        let skills = place.dir().parent().expect("a folder of skills");
        std::fs::create_dir_all(skills).expect("create the folder of skills");
        make_link(place.dir(), &target);

        let dir = one_line(place.dir().display().to_string());
        assert_left_alone(&scratch, &format!("{dir} is a link"));
    }

    #[test]
    fn a_link_at_the_skill_file_is_left_alone() {
        let scratch = Scratch::new();
        let place = scratch.place(SkillAgent::ClaudeCode);
        let problem = format!("{} is a link", place.shown());
        let target = scratch.root.join("target");
        #[cfg(unix)]
        std::fs::write(&target, skill::text()).expect("write the exact text");
        #[cfg(windows)]
        std::fs::create_dir(&target).expect("create the junction's target");
        std::fs::create_dir_all(place.dir()).expect("create the skill's directory");
        make_link(place.file(), &target);
        assert_left_alone(&scratch, &problem);

        #[cfg(unix)]
        {
            std::fs::remove_file(&target).expect("delete the link's target");
            assert_left_alone(&scratch, &problem);
        }
    }

    #[test]
    fn a_folder_at_the_file_and_a_file_at_the_folder_are_left_alone() {
        let scratch = Scratch::new();
        let place = scratch.place(SkillAgent::ClaudeCode);
        std::fs::create_dir_all(place.file()).expect("create a folder at SKILL.md");
        let shown = place.shown();
        assert_left_alone(&scratch, &format!("{shown} is not an ordinary file"));

        let scratch = Scratch::new();
        let place = scratch.place(SkillAgent::ClaudeCode);
        let skills = place.dir().parent().expect("a folder of skills");
        std::fs::create_dir_all(skills).expect("create the folder of skills");
        std::fs::write(place.dir(), "mine\n").expect("write a file at the folder's name");
        let dir = one_line(place.dir().display().to_string());
        assert_left_alone(&scratch, &format!("{dir} is not a folder"));
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_at_the_skill_file_does_not_block() {
        use std::os::unix::ffi::OsStrExt;
        use std::sync::mpsc::{self, RecvTimeoutError};

        let scratch = Scratch::new();
        let place = scratch.place(SkillAgent::ClaudeCode);
        std::fs::create_dir_all(place.dir()).expect("create the skill's directory");
        let path = std::ffi::CString::new(place.file().as_os_str().as_bytes())
            .expect("the path holds no NUL");
        // SAFETY: `path` is a live NUL-terminated string, and `mkfifo` only reads it.
        let made = unsafe { libc::mkfifo(path.as_ptr(), 0o600) };
        assert_eq!(made, 0, "mkfifo: {}", std::io::Error::last_os_error());

        let problem = format!("{} is not an ordinary file", place.shown());
        let (done, answer) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            assert_left_alone(&scratch, &problem);
            let _ = done.send(());
        });
        // A failed check in the thread closes the channel, and the join then reports it.
        let waited = answer.recv_timeout(Duration::from_secs(30));
        assert_ne!(
            waited,
            Err(RecvTimeoutError::Timeout),
            "a command blocked on the pipe"
        );
        worker.join().expect("the pipe is left alone");
    }

    #[test]
    fn a_linked_parent_is_followed() {
        let scratch = Scratch::new();
        let place = scratch.place(SkillAgent::ClaudeCode);
        let shown = place.shown();
        let target = scratch.root.join("target");
        std::fs::create_dir(&target).expect("create the link's target");
        let link = scratch.home.join(".claude");
        make_link(&link, &target);

        let report = scratch.run(install(false)).expect("the link is followed");
        assert!(
            report.starts_with(&format!("installed {shown}\n")),
            "{report}"
        );
        let landed = target.join("skills").join("upstroke");
        assert_eq!(
            listing(&landed),
            [(
                landed.join("SKILL.md"),
                Kind::File(skill::text().into_bytes())
            )]
        );

        let report = scratch.run(SkillCommand::Status).expect("status reports");
        assert!(
            report.contains(&format!("{shown}: installed\n")),
            "{report}"
        );

        let report = scratch.run(uninstall(false)).expect("a match is deleted");
        assert!(
            report.starts_with(&format!("deleted {shown}\n")),
            "{report}"
        );
        assert!(listing(&landed).is_empty());
        let kept = std::fs::symlink_metadata(&link).expect("the link is still there");
        assert!(kept.is_symlink());
    }

    #[test]
    fn an_unusable_home_stops_every_skill_command_and_makes_nothing() {
        let scratch = Scratch::new();
        let missing = scratch.root.join("missing");
        let file = scratch.root.join("file");
        std::fs::write(&file, "mine\n").expect("write a file");
        let before = listing(&scratch.root);

        for (home, problem) in [(missing, "does not exist"), (file, "is not a directory")] {
            let shown = one_line(home.display().to_string());
            let message =
                format!("error: the home directory \"{shown}\" {problem}. Nothing was changed");
            let status = [("status", SkillCommand::Status)];
            for (what, action) in status.into_iter().chain(all_four_changes()) {
                let mut out = Vec::new();
                let outcome = run_skill(&mut out, action, Some(home.clone()));
                assert_eq!(error_text(outcome.as_ref().expect_err(what)), message);
                assert_eq!(report_exit(outcome).code(), 1, "{what}: {message}");
                assert!(out.is_empty(), "{what}: {message}");
                assert_eq!(listing(&scratch.root), before, "{what}: {message}");
            }
        }
    }

    #[test]
    fn a_parent_that_is_a_file_stops_the_install() {
        let scratch = Scratch::new();
        let place = scratch.place(SkillAgent::ClaudeCode);
        let shown = place.shown();
        std::fs::write(scratch.home.join(".claude"), "mine\n").expect("write a file");
        // Windows reports a path through a file as "not found", so the look finds nothing there.
        #[cfg(unix)]
        let (state, problem) = (
            "cannot be read: ",
            format!(
                "{} cannot be read: ",
                one_line(place.dir().display().to_string())
            ),
        );
        #[cfg(windows)]
        let (state, problem) = (
            "not installed\n",
            format!("making the folder of {shown} failed: "),
        );

        let before = listing(&scratch.root);
        let report = scratch.run(SkillCommand::Status).expect("status reports");
        assert!(report.contains(&format!("{shown}: {state}")), "{report}");
        assert_eq!(listing(&scratch.root), before);

        for force in [false, true] {
            let error = scratch
                .run(install(force))
                .expect_err("there is no folder to install into");
            let text = error_text(&error);
            assert!(
                text.starts_with(&format!("error: {problem}")),
                "force {force}: {text}"
            );
            assert_eq!(listing(&scratch.root), before, "force {force}");
        }
    }

    #[test]
    fn dry_run_budget_override_is_validated_and_rendered_without_contradiction() {
        struct TempDir(PathBuf);
        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let root = std::env::temp_dir().join(format!(
            "upstroke-dry-run-budget-{}-{}",
            std::process::id(),
            upstroke::ulid::ulid()
        ));
        std::fs::create_dir_all(&root).expect("create temp dir");
        let _guard = TempDir(root.clone());
        let plan_path = root.join("plan.md");
        let pools_path = root.join("pools.toml");
        std::fs::write(
            &plan_path,
            "## Implement a widget\n<!-- upstroke: id=widget kind=implement depends= -->\n",
        )
        .expect("write plan");
        std::fs::write(&pools_path, "# no pools\n").expect("write pools");

        let base_opts = ValidateOptions {
            plan_path,
            config_path: None,
            config_root: root,
            pools_path: Some(pools_path),
            engine_limits: upstroke::config::EngineLimits::Topology,
            budget_usd: None,
        };

        let uncapped = render_dry_run(&base_opts).expect("uncapped dry run");
        assert!(
            uncapped.contains("budgets: no budget caps (unlimited spend)\n"),
            "expected uncapped budgets line:\n{uncapped}"
        );
        assert!(uncapped.ends_with("dry run: no agents executed, nothing spent\n"));

        let mut capped_opts = base_opts.clone();
        capped_opts.budget_usd = Some(25.0);
        let capped = render_dry_run(&capped_opts).expect("capped dry run");
        assert!(
            capped.contains(
                "budgets: run_usd=$25.00 [from --budget], task_usd=none (no task ceiling)\n"
            ),
            "expected resolved --budget line:\n{capped}"
        );
        assert!(
            !capped.contains("unlimited spend"),
            "dry run with --budget must not contradict itself with unlimited spend:\n{capped}"
        );
        assert!(
            !capped.contains("\nbudget:"),
            "dry run must not emit a second duplicate budget line:\n{capped}"
        );
        assert!(capped.ends_with("dry run: no agents executed, nothing spent\n"));

        for bad in [0.0, -5.0, f64::NAN, f64::INFINITY] {
            let mut invalid_opts = base_opts.clone();
            invalid_opts.budget_usd = Some(bad);
            let err = render_dry_run(&invalid_opts)
                .expect_err("non-positive or non-finite --budget must be refused on dry run");
            assert!(
                matches!(err, UpstrokeError::Refused { .. }),
                "bad={bad}: expected Refused, got {err:?}"
            );
            assert!(
                err.to_string().contains("--budget"),
                "bad={bad}: error should name --budget: {err}"
            );
        }
    }
}
