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
use upstroke::capacity_serve::{self, ServeOptions};
use upstroke::connect;
use upstroke::engine::{self, RunOutcome};
use upstroke::error::UpstrokeError;
use upstroke::export::{self, Format as ExportFormat};
use upstroke::interaction::{InteractionMode, RealSleeper};
use upstroke::skill;
use upstroke::status;
use upstroke::tracker;
use upstroke::util::terminal::{answer_resume_advice, one_line};
use upstroke::validate::{self, ValidateOptions};

const EXIT_PARKED: u8 = 2;

const EXIT_BUDGET: u8 = 3;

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
            help = "Replace an existing pools file that differs from what this would write. Without it, connect prints the difference and refuses"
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
    #[command(about = "Execute a plan sequentially: run branch, agent per task, commit per task")]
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
            help = "Ceiling on api-equivalent dollars, overriding [budgets] run_usd. The run stops (exit 3) before the attempt that would cross it"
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
        #[arg(long, value_enum)]
        interaction: Option<Interaction>,
        #[arg(
            help = "Raise the ceiling and continue. Budgets are re-derived at resume rather than inherited from the stopped run"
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
    #[command(about = "Answer a question a run is parked on (§12)")]
    Answer {
        #[arg(help = "Question id, or any unambiguous prefix of one")]
        question_id: String,
        #[arg(help = "Pick one of the question's numbered options")]
        #[arg(long, conflicts_with_all = ["text", "decline"])]
        option: Option<usize>,
        #[arg(help = "Answer in your own words")]
        #[arg(long, conflicts_with = "decline")]
        text: Option<String>,
        #[arg(help = "Give up on the task; its dependents will be blocked")]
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
        about = "Manage the opt-in upstroke agent skill for Claude Code, Codex, and Antigravity"
    )]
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
}

#[derive(Subcommand)]
enum SkillCommand {
    #[command(about = "Install the bundled upstroke SKILL.md for the chosen agent(s)")]
    Install {
        #[arg(
            long,
            value_enum,
            help = "Target agent(s) to install the skill for (required: claude, codex, antigravity, or all). Under --scope project, codex and antigravity share .agents/skills/upstroke/SKILL.md"
        )]
        agent: SkillAgent,
        #[arg(
            long,
            value_enum,
            default_value_t = SkillScope::User,
            help = "Where to install: user home directory or current working directory (--scope project). Under --scope project, codex and antigravity share .agents/skills/upstroke/SKILL.md"
        )]
        scope: SkillScope,
        #[arg(
            long,
            help = "Inspect target paths and print what would be installed without writing any files"
        )]
        dry_run: bool,
        #[arg(
            long,
            help = "Replace an existing regular file that differs from this binary's bundled SKILL.md (including local edits or another upstroke version). Never overrides symlink, reparse-point, or non-regular file refusals"
        )]
        force: bool,
    },
    #[command(about = "Inspect whether the bundled upstroke SKILL.md is installed (read-only)")]
    Status {
        #[arg(
            long,
            value_enum,
            default_value_t = SkillAgent::All,
            help = "Target agent(s) to inspect (default: all). Under --scope project, codex and antigravity share .agents/skills/upstroke/SKILL.md"
        )]
        agent: SkillAgent,
        #[arg(
            long,
            value_enum,
            default_value_t = SkillScope::User,
            help = "Where to inspect: user home directory or current working directory (--scope project). Under --scope project, codex and antigravity share .agents/skills/upstroke/SKILL.md"
        )]
        scope: SkillScope,
    },
    #[command(about = "Remove the installed upstroke SKILL.md and its empty upstroke directory")]
    Uninstall {
        #[arg(
            long,
            value_enum,
            help = "Target agent(s) to remove the skill for (required: claude, codex, antigravity, or all). Under --scope project, codex and antigravity share .agents/skills/upstroke/SKILL.md"
        )]
        agent: SkillAgent,
        #[arg(
            long,
            value_enum,
            default_value_t = SkillScope::User,
            help = "Where to remove from: user home directory or current working directory (--scope project). Under --scope project, codex and antigravity share .agents/skills/upstroke/SKILL.md"
        )]
        scope: SkillScope,
        #[arg(
            long,
            help = "Inspect target paths and print what would be removed without deleting any files"
        )]
        dry_run: bool,
        #[arg(
            long,
            help = "Remove an existing regular file that differs from this binary's bundled SKILL.md (including local edits or another upstroke version). Never overrides symlink, reparse-point, or non-regular file refusals"
        )]
        force: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum SkillAgent {
    Claude,
    Codex,
    Antigravity,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum SkillScope {
    User,
    Project,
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
        | Command::Capacity { action: None, .. }
        | Command::Validate { .. }
        | Command::Status { .. }
        | Command::ExportDecisions { .. }
        | Command::Amend { .. }
        | Command::Answer { .. }
        | Command::Skill { .. } => CommandClass::ReadOnly,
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

fn print_report_output(out: &mut dyn std::io::Write, text: &str) -> anyhow::Result<()> {
    out.write_all(text.as_bytes())
        .context("printing the skill report")?;
    out.flush().context("printing the skill report")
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

fn write_serve_warning(err: &mut dyn std::io::Write, warning: &str) {
    let _ = writeln!(err, "{}", one_line(format!("warning: {warning}")));
    let _ = err.flush();
}

fn validate_options(plan: PathBuf, config: Option<PathBuf>) -> anyhow::Result<ValidateOptions> {
    Ok(ValidateOptions {
        plan_path: plan,
        config_path: config,
        config_root: std::env::current_dir().context("resolving current directory")?,
        pools_path: None,
        engine_limits: upstroke::config::EngineLimits::Topology,
    })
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
                let report = validate::run(&validate_options(plan, config)?)?;
                print!("{}", report.render());
                if let Some(budget) = budget {
                    println!(
                        "budget: ${budget:.2} would cap this run; nothing is spent in a dry run"
                    );
                }
                println!("dry run: no agents executed, nothing spent");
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
            for warning in loaded.warnings {
                eprintln!("warning: {warning}");
            }
            export::write(&loaded.rows, format, &mut std::io::stdout())?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Answer {
            question_id,
            option,
            text,
            decline,
        } => {
            let repo_root = std::env::current_dir().context("resolving current directory")?;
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
        Command::Skill { action } => {
            let resolve_scope = |scope: SkillScope| match scope {
                SkillScope::User => skill::SkillScope::User,
                SkillScope::Project => skill::SkillScope::Project,
            };
            let resolve_agent = |agent: SkillAgent| match agent {
                SkillAgent::Claude => skill::AgentSelection::Claude,
                SkillAgent::Codex => skill::AgentSelection::Codex,
                SkillAgent::Antigravity => skill::AgentSelection::Antigravity,
                SkillAgent::All => skill::AgentSelection::All,
            };
            let resolve_locations = |scope: SkillScope| -> anyhow::Result<skill::SkillLocations> {
                let project_dir = match scope {
                    SkillScope::Project => {
                        std::env::current_dir().context("resolving current directory")?
                    }
                    SkillScope::User => PathBuf::new(),
                };
                Ok(skill::SkillLocations {
                    home_dir: resolve_home_dir(),
                    project_dir,
                })
            };
            let report = match action {
                SkillCommand::Install {
                    agent,
                    scope,
                    dry_run,
                    force,
                } => skill::install(&skill::InstallOptions {
                    agent: resolve_agent(agent),
                    scope: resolve_scope(scope),
                    dry_run,
                    force,
                    locations: resolve_locations(scope)?,
                }),
                SkillCommand::Status { agent, scope } => skill::status(&skill::StatusOptions {
                    agent: resolve_agent(agent),
                    scope: resolve_scope(scope),
                    locations: resolve_locations(scope)?,
                })
                .map_err(|error| skill::SkillCommandError {
                    partial_report: None,
                    error,
                }),
                SkillCommand::Uninstall {
                    agent,
                    scope,
                    dry_run,
                    force,
                } => skill::uninstall(&skill::UninstallOptions {
                    agent: resolve_agent(agent),
                    scope: resolve_scope(scope),
                    dry_run,
                    force,
                    locations: resolve_locations(scope)?,
                }),
            };
            let (report_to_print, command_error) = match report {
                Ok(report) => (Some(report), None),
                Err(skill::SkillCommandError {
                    partial_report,
                    error,
                }) => (
                    partial_report.filter(|partial| !partial.targets.is_empty()),
                    Some(error),
                ),
            };
            let write_result = if let Some(report) = report_to_print.as_ref() {
                let text = skill::render_report(report);
                print_report_output(&mut std::io::stdout().lock(), &text)
            } else {
                Ok(())
            };
            match (write_result, command_error) {
                (Ok(()), Some(error)) => return Err(error.into()),
                (Err(io_err), Some(primary)) => {
                    return Err(anyhow::Error::from(primary).context(format!("{io_err:#}")));
                }
                (Err(io_err), None) => return Err(io_err),
                (Ok(()), None) => {}
            }
            if report_to_print.as_ref().is_some_and(|report| {
                report.operation != skill::OperationKind::Status && skill::report_refused(report)
            }) {
                return Ok(ExitCode::FAILURE);
            }
            Ok(ExitCode::SUCCESS)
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

fn resolve_home_from_platform(
    is_windows: bool,
    lookup: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    let (first, second) = if is_windows {
        ("USERPROFILE", "HOME")
    } else {
        ("HOME", "USERPROFILE")
    };
    lookup(first)
        .filter(|v| !v.is_empty())
        .or_else(|| lookup(second).filter(|v| !v.is_empty()))
        .map(PathBuf::from)
}

fn resolve_home_from(lookup: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    resolve_home_from_platform(cfg!(windows), lookup)
}

fn resolve_home_dir() -> Option<PathBuf> {
    resolve_home_from(&|key| std::env::var_os(key))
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

    #[test]
    fn skill_cli_parses_all_subcommands_enforces_required_agent_and_is_read_only() {
        let install_default =
            Cli::try_parse_from(["upstroke", "skill", "install", "--agent", "claude"])
                .expect("install with required --agent parses")
                .command;
        assert_eq!(command_class(&install_default), CommandClass::ReadOnly);
        let Command::Skill {
            action:
                SkillCommand::Install {
                    agent: SkillAgent::Claude,
                    scope: SkillScope::User,
                    dry_run: false,
                    force: false,
                },
        } = install_default
        else {
            panic!("`skill install --agent claude` did not parse with default user scope");
        };

        let install_flags = Cli::try_parse_from([
            "upstroke",
            "skill",
            "install",
            "--agent",
            "codex",
            "--scope",
            "project",
            "--dry-run",
            "--force",
        ])
        .expect("install with all flags parses")
        .command;
        assert_eq!(command_class(&install_flags), CommandClass::ReadOnly);
        let Command::Skill {
            action:
                SkillCommand::Install {
                    agent: SkillAgent::Codex,
                    scope: SkillScope::Project,
                    dry_run: true,
                    force: true,
                },
        } = install_flags
        else {
            panic!("`skill install` flags did not parse as expected");
        };

        for (agent_str, expected_agent) in [
            ("claude", SkillAgent::Claude),
            ("codex", SkillAgent::Codex),
            ("antigravity", SkillAgent::Antigravity),
            ("all", SkillAgent::All),
        ] {
            let parsed = Cli::try_parse_from([
                "upstroke", "skill", "install", "--agent", agent_str, "--scope", "user",
            ])
            .expect("valid install agent parses")
            .command;
            assert_eq!(command_class(&parsed), CommandClass::ReadOnly);
            let Command::Skill {
                action:
                    SkillCommand::Install {
                        agent,
                        scope: SkillScope::User,
                        dry_run: false,
                        force: false,
                    },
            } = parsed
            else {
                panic!("install with --agent {agent_str} did not match");
            };
            assert_eq!(agent, expected_agent);
        }

        let status_default = Cli::try_parse_from(["upstroke", "skill", "status"])
            .expect("bare `skill status` parses")
            .command;
        assert_eq!(command_class(&status_default), CommandClass::ReadOnly);
        let Command::Skill {
            action:
                SkillCommand::Status {
                    agent: SkillAgent::All,
                    scope: SkillScope::User,
                },
        } = status_default
        else {
            panic!("`skill status` did not default to --agent all --scope user");
        };

        let status_scoped = Cli::try_parse_from([
            "upstroke",
            "skill",
            "status",
            "--agent",
            "antigravity",
            "--scope",
            "project",
        ])
        .expect("scoped `skill status` parses")
        .command;
        assert_eq!(command_class(&status_scoped), CommandClass::ReadOnly);
        let Command::Skill {
            action:
                SkillCommand::Status {
                    agent: SkillAgent::Antigravity,
                    scope: SkillScope::Project,
                },
        } = status_scoped
        else {
            panic!("`skill status --agent antigravity --scope project` did not match");
        };

        let uninstall_default =
            Cli::try_parse_from(["upstroke", "skill", "uninstall", "--agent", "all"])
                .expect("uninstall with required --agent parses")
                .command;
        assert_eq!(command_class(&uninstall_default), CommandClass::ReadOnly);
        let Command::Skill {
            action:
                SkillCommand::Uninstall {
                    agent: SkillAgent::All,
                    scope: SkillScope::User,
                    dry_run: false,
                    force: false,
                },
        } = uninstall_default
        else {
            panic!("`skill uninstall --agent all` did not parse with default user scope");
        };

        let uninstall_flags = Cli::try_parse_from([
            "upstroke",
            "skill",
            "uninstall",
            "--agent",
            "antigravity",
            "--scope",
            "project",
            "--dry-run",
            "--force",
        ])
        .expect("uninstall with all flags parses")
        .command;
        assert_eq!(command_class(&uninstall_flags), CommandClass::ReadOnly);
        let Command::Skill {
            action:
                SkillCommand::Uninstall {
                    agent: SkillAgent::Antigravity,
                    scope: SkillScope::Project,
                    dry_run: true,
                    force: true,
                },
        } = uninstall_flags
        else {
            panic!("`skill uninstall` flags did not parse as expected");
        };

        for missing_agent in [
            vec!["upstroke", "skill", "install"],
            vec!["upstroke", "skill", "install", "--scope", "project"],
            vec!["upstroke", "skill", "uninstall"],
            vec!["upstroke", "skill", "uninstall", "--scope", "user"],
        ] {
            let err = Cli::try_parse_from(&missing_agent)
                .err()
                .unwrap_or_else(|| panic!("{missing_agent:?} must refuse missing --agent"));
            assert_eq!(
                err.kind(),
                clap::error::ErrorKind::MissingRequiredArgument,
                "{missing_agent:?} must fail with MissingRequiredArgument: {err}"
            );
        }

        for invalid_value in [
            vec!["upstroke", "skill", "install", "--agent", "copilot"],
            vec!["upstroke", "skill", "status", "--agent", "gemini"],
            vec!["upstroke", "skill", "uninstall", "--agent", "unknown"],
            vec![
                "upstroke", "skill", "install", "--agent", "claude", "--scope", "machine",
            ],
            vec!["upstroke", "skill", "status", "--scope", "repo"],
            vec![
                "upstroke",
                "skill",
                "uninstall",
                "--agent",
                "all",
                "--scope",
                "global",
            ],
        ] {
            let err = Cli::try_parse_from(&invalid_value)
                .err()
                .unwrap_or_else(|| panic!("{invalid_value:?} must refuse invalid enum value"));
            assert_eq!(
                err.kind(),
                clap::error::ErrorKind::InvalidValue,
                "{invalid_value:?} must fail with InvalidValue: {err}"
            );
        }

        for unknown_flag in [
            vec!["upstroke", "skill", "status", "--dry-run"],
            vec!["upstroke", "skill", "status", "--force"],
        ] {
            let err = Cli::try_parse_from(&unknown_flag)
                .err()
                .unwrap_or_else(|| panic!("{unknown_flag:?} must refuse unknown flag"));
            assert_eq!(
                err.kind(),
                clap::error::ErrorKind::UnknownArgument,
                "{unknown_flag:?} must fail with UnknownArgument: {err}"
            );
        }
    }

    #[test]
    fn resolve_home_dir_matches_platform_order_and_ignores_agent_config_env_vars() {
        use std::cell::RefCell;
        use std::ffi::OsString;

        let both = |key: &str| match key {
            "HOME" => Some(OsString::from("/unix-home")),
            "USERPROFILE" => Some(OsString::from("/win-profile")),
            "CLAUDE_CONFIG_DIR" => Some(OsString::from("/ignored-claude")),
            "CODEX_HOME" => Some(OsString::from("/ignored-codex")),
            "XDG_CONFIG_HOME" => Some(OsString::from("/ignored-xdg")),
            _ => None,
        };
        let expected_native = if cfg!(windows) {
            PathBuf::from("/win-profile")
        } else {
            PathBuf::from("/unix-home")
        };
        assert_eq!(resolve_home_from(&both), Some(expected_native));
        assert_eq!(
            resolve_home_from_platform(false, &both),
            Some(PathBuf::from("/unix-home"))
        );
        assert_eq!(
            resolve_home_from_platform(true, &both),
            Some(PathBuf::from("/win-profile"))
        );

        let empty_primary_unix = |key: &str| match key {
            "HOME" => Some(OsString::from("")),
            "USERPROFILE" => Some(OsString::from("/fallback-profile")),
            _ => None,
        };
        assert_eq!(
            resolve_home_from_platform(false, &empty_primary_unix),
            Some(PathBuf::from("/fallback-profile"))
        );
        assert_eq!(
            resolve_home_from(&empty_primary_unix),
            Some(PathBuf::from("/fallback-profile"))
        );

        let empty_primary_windows = |key: &str| match key {
            "USERPROFILE" => Some(OsString::from("")),
            "HOME" => Some(OsString::from("/fallback-home")),
            _ => None,
        };
        assert_eq!(
            resolve_home_from_platform(true, &empty_primary_windows),
            Some(PathBuf::from("/fallback-home"))
        );
        assert_eq!(
            resolve_home_from(&empty_primary_windows),
            Some(PathBuf::from("/fallback-home"))
        );

        let absent_both = |_key: &str| -> Option<OsString> { None };
        assert_eq!(resolve_home_from(&absent_both), None);
        assert_eq!(resolve_home_from_platform(false, &absent_both), None);
        assert_eq!(resolve_home_from_platform(true, &absent_both), None);

        let empty_both = |key: &str| match key {
            "HOME" | "USERPROFILE" => Some(OsString::from("")),
            _ => None,
        };
        assert_eq!(resolve_home_from(&empty_both), None);
        assert_eq!(resolve_home_from_platform(false, &empty_both), None);
        assert_eq!(resolve_home_from_platform(true, &empty_both), None);

        let only_agent_config_vars = |key: &str| match key {
            "HOME" | "USERPROFILE" => Some(OsString::from("")),
            "CLAUDE_CONFIG_DIR" => Some(OsString::from("/custom/claude")),
            "CODEX_HOME" => Some(OsString::from("/custom/codex")),
            "XDG_CONFIG_HOME" => Some(OsString::from("/custom/xdg")),
            _ => None,
        };
        assert_eq!(resolve_home_from(&only_agent_config_vars), None);

        let queried = RefCell::new(Vec::<String>::new());
        let recording_env = |key: &str| {
            queried.borrow_mut().push(key.to_owned());
            match key {
                "CLAUDE_CONFIG_DIR" => Some(OsString::from("/custom/claude")),
                "CODEX_HOME" => Some(OsString::from("/custom/codex")),
                "XDG_CONFIG_HOME" => Some(OsString::from("/custom/xdg")),
                _ => None,
            }
        };
        assert_eq!(resolve_home_from(&recording_env), None);
        let keys = queried.into_inner();
        let expected_keys = if cfg!(windows) {
            vec!["USERPROFILE".to_owned(), "HOME".to_owned()]
        } else {
            vec!["HOME".to_owned(), "USERPROFILE".to_owned()]
        };
        assert_eq!(
            keys, expected_keys,
            "resolve_home_from must inspect only HOME/USERPROFILE in platform order"
        );
    }

    fn matching_brace_close(code: &str, open: usize) -> Option<usize> {
        let mut depth = 0_usize;
        for (offset, byte) in code.get(open..)?.bytes().enumerate() {
            if byte == b'{' {
                depth += 1;
            } else if byte == b'}' {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
        }
        None
    }

    fn skill_arm_range(code: &str) -> Option<(usize, usize)> {
        let (exec_open, exec_close) = fn_body_range(
            code,
            "fn execute(command: Command, _contained: Contained) -> anyhow::Result<ExitCode> {",
        )?;
        let exec_body = code.get(exec_open..=exec_close)?;
        let match_head = "match command {";
        let match_rel = exec_body.find(match_head)?;
        let match_open = exec_open + match_rel + match_head.len() - 1;
        let match_close = matching_brace_close(code, match_open)?;
        let match_body = code.get(match_open..=match_close)?;

        let arm_head = "Command::Skill {";
        let mut matches = match_body.match_indices(arm_head);
        let (arm_rel, _) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        let arm_start = match_open + arm_rel;
        let prev_non_ws = code
            .get(match_open + 1..arm_start)?
            .trim_end()
            .chars()
            .next_back();
        if !matches!(prev_non_ws, None | Some('}' | ',')) {
            return None;
        }
        let pat_open = arm_start + arm_head.len() - 1;
        let pat_close = matching_brace_close(code, pat_open)?;
        let after_pat = code.get(pat_close + 1..=match_close)?;
        let after_arrow = after_pat.trim_start().strip_prefix("=>")?.trim_start();
        if !after_arrow.starts_with('{') {
            return None;
        }
        let body_open = (pat_close + 1) + (after_pat.len() - after_arrow.len());
        let arm_close = matching_brace_close(code, body_open)?;
        if arm_close >= match_close {
            return None;
        }

        let mut depth = 0_usize;
        for byte in code.get(match_open..arm_start)?.bytes() {
            if byte == b'{' {
                depth += 1;
            } else if byte == b'}' {
                depth = depth.checked_sub(1)?;
            }
        }
        if depth != 1 {
            return None;
        }

        Some((arm_start, arm_close))
    }

    fn skill_reaches_only_skill_arm(source: &str) -> bool {
        let code = upstroke::effects::production_code(source);
        let Some((exec_open, _)) = fn_body_range(
            &code,
            "fn execute(command: Command, _contained: Contained) -> anyhow::Result<ExitCode> {",
        ) else {
            return false;
        };
        let Some((arm_start, arm_close)) = skill_arm_range(&code) else {
            return false;
        };
        let Some(arm) = code.get(arm_start..=arm_close) else {
            return false;
        };

        for required in [
            "skill::install(",
            "skill::status(",
            "skill::uninstall(",
            "skill::render_report(",
        ] {
            if arm.matches(required).count() != 1 {
                return false;
            }
        }
        let is_ident = |ch: char| ch.is_alphanumeric() || ch == '_';
        let command_arms = arm
            .match_indices("Command::")
            .filter(|(at, _)| {
                !arm.get(..*at)
                    .and_then(|s| s.chars().next_back())
                    .is_some_and(is_ident)
            })
            .count();
        if command_arms != 1 {
            return false;
        }

        let mut path_count = 0_usize;
        for (at, _) in code.match_indices("skill::") {
            path_count += 1;
            if !(arm_start..=arm_close).contains(&at) {
                return false;
            }
        }
        if path_count == 0 {
            return false;
        }

        let mut import_count = 0_usize;
        for (at, _) in code.match_indices("skill") {
            let before = code.get(..at).and_then(|s| s.chars().next_back());
            let after = code
                .get(at + "skill".len()..)
                .and_then(|s| s.chars().next());
            if before.is_some_and(is_ident) || after.is_some_and(is_ident) {
                continue;
            }
            if (arm_start..=arm_close).contains(&at) {
                continue;
            }
            let line_start = code
                .get(..at)
                .and_then(|s| s.rfind('\n'))
                .map_or(0, |idx| idx + 1);
            let line_end = code
                .get(at..)
                .and_then(|s| s.find('\n'))
                .map_or(code.len(), |rel| at + rel);
            let line = code.get(line_start..line_end).unwrap_or_default().trim();
            if at < exec_open && line == "use upstroke::skill;" {
                import_count += 1;
            } else {
                return false;
            }
        }

        import_count == 1
    }

    #[test]
    fn only_the_skill_arm_reaches_the_skill_installer() {
        let source = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("src")
                .join("main.rs"),
        )
        .expect("read this file");
        let source = source.replace("\r\n", "\n");
        assert!(
            skill_reaches_only_skill_arm(&source),
            "src/main.rs reaches skill:: outside the Command::Skill arm of execute()"
        );

        let arms = [
            (
                "Command::Connect",
                "        Command::Connect { force, pools } => {\n",
            ),
            (
                "Command::Run",
                "            let report = engine::run(&opts)?;\n",
            ),
            (
                "Command::Resume",
                "            let report = engine::resume(&opts)?;\n",
            ),
            (
                "Command::Validate",
                "            let report = validate::run(&validate_options(plan, config)?)?;\n",
            ),
        ];
        let symbols = [
            "skill::install",
            "skill::status",
            "skill::uninstall",
            "upstroke::skill::install",
        ];
        for (arm_name, anchor) in arms {
            for symbol in symbols {
                let what = format!("{symbol} injected into {arm_name}");
                let replacement = format!("{anchor}            let _ = {symbol};\n");
                let injected = source.replacen(anchor, &replacement, 1);
                assert_ne!(injected, source, "nothing was injected for {what}");
                assert!(
                    !skill_reaches_only_skill_arm(&injected),
                    "{what} went unseen"
                );
            }
        }

        for (anchor, replacement, what) in [
            (
                "fn finish(report: &engine::RunReport) -> anyhow::Result<ExitCode> {\n",
                "fn finish(report: &engine::RunReport) -> anyhow::Result<ExitCode> {\n    let _ = skill::status;\n",
                "skill::status injected into top-level helper finish()",
            ),
            (
                "use upstroke::skill;\n",
                "use upstroke::skill;\nuse upstroke::skill as s;\n",
                "aliased top-level import of upstroke::skill",
            ),
        ] {
            let injected = source.replacen(anchor, replacement, 1);
            assert_ne!(injected, source, "nothing was injected for {what}");
            assert!(
                !skill_reaches_only_skill_arm(&injected),
                "{what} went unseen"
            );
        }

        let prose_only = source.replacen(
            "            let report = engine::run(&opts)?;\n",
            "            // skill::install prose comment\n            let report = engine::run(&opts)?;\n",
            1,
        );
        assert_ne!(prose_only, source, "prose comment was not planted");
        assert!(
            skill_reaches_only_skill_arm(&prose_only),
            "a comment mentioning skill::install should be ignored by production_code"
        );
    }

    #[test]
    fn print_report_output_writes_all_and_propagates_write_and_flush_errors() {
        use std::io;

        struct OneByte(Vec<u8>);

        impl io::Write for OneByte {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                let Some(&byte) = buf.first() else {
                    return Ok(0);
                };
                self.0.push(byte);
                Ok(1)
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        struct Fails {
            on_flush: bool,
        }

        impl io::Write for Fails {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                if self.on_flush {
                    Ok(buf.len())
                } else {
                    Err(io::Error::other("report reader went away"))
                }
            }

            fn flush(&mut self) -> io::Result<()> {
                if self.on_flush {
                    Err(io::Error::other("report reader went away"))
                } else {
                    Ok(())
                }
            }
        }

        let text = "claude: SKILL.md — installed\n";
        let mut buffer = Vec::new();
        print_report_output(&mut buffer, text).expect("write the report into a buffer");
        assert_eq!(buffer, text.as_bytes());
        let mut one_byte = OneByte(Vec::new());
        print_report_output(&mut one_byte, text).expect("write the report one byte at a time");
        assert_eq!(one_byte.0, text.as_bytes());
        for on_flush in [false, true] {
            let error = print_report_output(&mut Fails { on_flush }, text)
                .expect_err("report output must propagate the error");
            assert_eq!(
                error_text(&error),
                "error: printing the skill report: report reader went away",
                "on_flush = {on_flush}"
            );
        }

        #[cfg(target_os = "linux")]
        if std::path::Path::new("/dev/full").exists() {
            let mut out = std::fs::File::create("/dev/full").expect("open /dev/full for writing");
            let error = print_report_output(&mut out, text).expect_err("/dev/full refuses writes");
            let message = error_text(&error);
            assert!(message.starts_with("error: printing the skill report: "));
            assert_eq!(message.lines().count(), 1);
        }
    }

    #[test]
    fn the_skill_arm_prints_its_report_through_print_report_output() {
        fn prints_through_helper(source: &str) -> bool {
            use upstroke::effects::is_rustc_whitespace;

            // The production scanner blanks line and nested block comments,
            // literals, and normalizes the non-ASCII Rust whitespace characters.
            let code = upstroke::effects::production_code(source);
            let Some((start, end)) = skill_arm_range(&code) else {
                return false;
            };
            let Some(arm) = code.get(start..=end) else {
                return false;
            };
            let helper_calls = arm
                .matches("print_report_output(&mut std::io::stdout().lock(),")
                .count();
            helper_calls == 1
                && !arm.match_indices("print").any(|(at, name)| {
                    if arm
                        .get(..at)
                        .and_then(|prefix| prefix.chars().next_back())
                        .is_some_and(|ch| ch.is_alphanumeric() || ch == '_')
                    {
                        return false;
                    }
                    let tail = arm.get(at + name.len()..).unwrap_or_default();
                    let tail = tail.strip_prefix("ln").unwrap_or(tail);
                    tail.trim_start_matches(is_rustc_whitespace)
                        .strip_prefix('!')
                        .is_some_and(|after_bang| {
                            after_bang
                                .trim_start_matches(is_rustc_whitespace)
                                .starts_with(['(', '[', '{'])
                        })
                })
        }

        let source = include_str!("main.rs");
        assert!(prints_through_helper(source));
        let anchor = "                let text = skill::render_report(report);";
        assert!(source.contains(anchor), "missing macro injection point");
        let gaps = [
            "",
            "\t",
            "\n",
            "\x0B",
            "\x0C",
            "\r",
            " ",
            "\u{0085}",
            "\u{200E}",
            "\u{200F}",
            "\u{2028}",
            "\u{2029}",
            "// comment\n",
            "/* outer /* nested */ outer */",
        ];
        for name in ["print", "println"] {
            for (open, close) in [('(', ')'), ('[', ']'), ('{', '}')] {
                for gap in gaps {
                    for (before_bang, after_bang) in [(gap, ""), ("", gap)] {
                        let invocation =
                            format!("{name}{before_bang}!{after_bang}{open}\"unexpected\"{close};");
                        let injected =
                            source.replacen(anchor, &format!("{anchor}\n{invocation}"), 1);
                        assert!(!prints_through_helper(&injected), "missed {invocation:?}");
                    }
                }
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn skill_error_text_keeps_multiline_paths_on_a_single_line() {
        use std::fs;
        use std::os::unix::fs::PermissionsExt as _;

        struct ScratchProject(PathBuf);

        impl Drop for ScratchProject {
            fn drop(&mut self) {
                fs::set_permissions(self.0.join("two\nlines"), fs::Permissions::from_mode(0o755))
                    .expect("restore scratch project permissions");
                fs::remove_dir_all(&self.0).expect("remove scratch project");
            }
        }

        let root =
            std::env::temp_dir().join(format!("upstroke-skill-cli-{}", upstroke::ulid::ulid()));
        fs::create_dir(&root).expect("create unique scratch directory");
        let project = root.join("two\nlines");
        fs::create_dir(&project).expect("create scratch project with a newline in its path");
        let _restore = ScratchProject(root);
        fs::set_permissions(&project, fs::Permissions::from_mode(0o555))
            .expect("make the scratch project read-only");
        let probe = project.join("creation-probe");
        let (project_dir, enforces_permissions) = match fs::create_dir(&probe) {
            Ok(()) => {
                fs::remove_dir(&probe).expect("remove successful permission probe");
                // A privileged run can still check a real install error with this path.
                (project.join("missing"), false)
            }
            Err(error) => {
                assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
                (project, true)
            }
        };
        let err = skill::install(&skill::InstallOptions {
            agent: skill::AgentSelection::Claude,
            scope: skill::SkillScope::Project,
            dry_run: false,
            force: false,
            locations: skill::SkillLocations {
                home_dir: None,
                project_dir,
            },
        })
        .expect_err("install fails with a path containing a newline");
        assert!(err.partial_report.is_none());
        if enforces_permissions {
            assert!(
                matches!(&err.error, UpstrokeError::Filesystem { source, .. }
                if source.kind() == std::io::ErrorKind::PermissionDenied)
            );
        }
        let message = error_text(&err.error.into());
        assert_eq!(message.lines().count(), 1, "{message:?}");
        assert!(!message.chars().any(char::is_control), "{message:?}");
    }
}
