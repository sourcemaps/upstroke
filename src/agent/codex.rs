// LEGACY-EFFECT: this module is in the frozen legacy section of
// `effects/allowlist.toml`, which carries its justification.
#![allow(clippy::disallowed_methods, clippy::disallowed_macros)]

mod output;
mod probe;

use std::path::PathBuf;
use std::time::Duration;

use serde_json::json;

use self::output::{parse_login_status, parse_output};
use self::probe::{
    CONFIG_PROBE_SCHEMA_FILE, CONFIG_PROBE_UNKNOWN_KEY, ConfigProbeSurface, checked_help,
    checked_model_catalog, config_probe_args, parse_debug_models, validate_effort_config_probe,
    validate_probe_contract, validate_unknown_config_control,
};
use super::bin::{self, Invocation};
use super::proc::ProcessOutput;
use super::{AdapterSource, AgentAdapter, Caps, Discovery, TaskRun, probe_request};
use crate::error::UpstrokeError;
use crate::ir::{Effort, Outcome, PermissionMode, WorkerProfile};
use crate::runner::{CommandSpec, Runner};
use crate::util;

pub const ADAPTER_ID: &str = "codex";

/// What the warnings of `connect` and `capacity` say about catalogued models Codex does not list.
pub(crate) const UNLISTED_MODELS_ARE_REFUSED: &str = "A run that binds one of these models is \
     refused before it starts work — pin a model that `codex debug models` lists, or upgrade the \
     Codex CLI.";

const PROBE_TIMEOUT: Duration = Duration::from_secs(60);

mod probe_ordinal {
    pub const VERSION: u32 = 0;
    pub const EXEC_HELP: u32 = 1;
    pub const RESUME_HELP: u32 = 2;
    pub const CONFIG_BASE: u32 = 3;
    pub const CONFIG_PER_SURFACE: u32 = 3;
    pub const PROBE_MODELS: u32 = 9;
    pub const LOGIN_STATUS: u32 = 10;
    pub const DISCOVER_MODELS: u32 = 11;
    #[cfg(test)]
    pub const ALL: [u32; 12] = [
        VERSION,
        EXEC_HELP,
        RESUME_HELP,
        CONFIG_BASE,
        CONFIG_BASE + 1,
        CONFIG_BASE + 2,
        CONFIG_BASE + CONFIG_PER_SURFACE,
        CONFIG_BASE + CONFIG_PER_SURFACE + 1,
        CONFIG_BASE + CONFIG_PER_SURFACE + 2,
        PROBE_MODELS,
        LOGIN_STATUS,
        DISCOVER_MODELS,
    ];
}

pub struct CodexAdapter;

impl AgentAdapter for CodexAdapter {
    fn id(&self) -> &'static str {
        ADAPTER_ID
    }

    fn probe(&self, runner: &dyn Runner) -> Result<Caps, UpstrokeError> {
        let invocation = cli();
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
        if out.output_limited {
            return Err(UpstrokeError::Agent {
                message: format!(
                    "`{}` --version exceeded the output limit",
                    invocation.display()
                ),
            });
        }
        if out.timed_out {
            return Err(UpstrokeError::Agent {
                message: format!("`{}` --version timed out", invocation.display()),
            });
        }
        if out.code != Some(0) {
            return Err(UpstrokeError::Agent {
                message: format!(
                    "`{}` --version exited with {:?}: {}",
                    invocation.display(),
                    out.code,
                    out.stderr.trim()
                ),
            });
        }
        let version = bin::extract_version(&out.stdout);

        let fresh_help = runner.run_blocking(&probe_request(
            ADAPTER_ID,
            invocation.spec(&["exec".to_owned(), "--help".to_owned()])?,
            probe_ordinal::EXEC_HELP,
            PROBE_TIMEOUT,
        )?)?;
        let fresh_help = checked_help(&invocation.display(), "exec", &fresh_help)?;
        let resume_help = runner.run_blocking(&probe_request(
            ADAPTER_ID,
            invocation.spec(&["exec".to_owned(), "resume".to_owned(), "--help".to_owned()])?,
            probe_ordinal::RESUME_HELP,
            PROBE_TIMEOUT,
        )?)?;
        let resume_help = checked_help(&invocation.display(), "exec resume", &resume_help)?;
        validate_probe_contract(&version, &fresh_help, &resume_help)?;
        validate_effort_config_key(runner, &invocation, &version)?;

        let models = runner.run_blocking(&probe_request(
            ADAPTER_ID,
            invocation.spec(&["debug".to_owned(), "models".to_owned()])?,
            probe_ordinal::PROBE_MODELS,
            PROBE_TIMEOUT,
        )?)?;
        let models = checked_model_catalog(&invocation.display(), &models)?;
        let parsed = parse_debug_models(&models)?;

        Ok(Caps {
            version,
            json_output: true,
            session_resume: true,
            cost_reporting: false,
            read_only_mode: true,
            acp: false,
            model_list: true,
            models: Some(parsed.into_listed()),
        })
    }

    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        if let Some(refusal) = edit_refusal(&run.profile) {
            return Err(refusal);
        }
        cli().spec(&build_args(run)?)
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        Ok(parse_output(out))
    }

    fn discover(&self, runner: &dyn Runner, _caps: &Caps) -> Result<Discovery, UpstrokeError> {
        let invocation = cli();
        let out = runner
            .run_blocking(&probe_request(
                ADAPTER_ID,
                invocation.spec(&["login".to_owned(), "status".to_owned()])?,
                probe_ordinal::LOGIN_STATUS,
                PROBE_TIMEOUT,
            )?)
            .map_err(|cause| {
                bin::boundary_refused(CLI, INSTALL_HINT, &UpstrokeError::from(cause))
            })?;
        let mut discovery = parse_login_status(&out);
        let models = runner.run_blocking(&probe_request(
            ADAPTER_ID,
            invocation.spec(&["debug".to_owned(), "models".to_owned()])?,
            probe_ordinal::DISCOVER_MODELS,
            PROBE_TIMEOUT,
        )?)?;
        let models = checked_model_catalog(&invocation.display(), &models)?;
        discovery.models = parse_debug_models(&models)?
            .models
            .into_iter()
            .map(|model| model.slug)
            .collect();
        Ok(discovery.with_note(
            "model slugs and reasoning levels were only read from this CLI's local `debug models` \
             catalog",
        ))
    }

    fn materialize_permissions(
        &self,
        profile: &WorkerProfile,
        _gate_cmds: &[String],
        dir: &std::path::Path,
        stem: &str,
    ) -> Result<Option<PathBuf>, UpstrokeError> {
        let path = dir.join(format!("{stem}.json"));
        util::write_json(
            &path,
            &json!({
                "agent": ADAPTER_ID,
                "profile": profile.name,
                "permissions": profile.permissions,
                "note": "recorded for audit only; codex takes its sandbox as an argv flag",
                "sandbox": sandbox_mode(profile),
            }),
        )?;
        Ok(None)
    }
}

struct MissingOutputSchema {
    dir: PathBuf,
    path: PathBuf,
}

impl MissingOutputSchema {
    fn create() -> Result<Self, UpstrokeError> {
        let dir = std::env::temp_dir().join(format!(
            "upstroke-codex-config-probe-{}",
            crate::ulid::ulid()
        ));
        std::fs::create_dir(&dir).map_err(|source| UpstrokeError::Agent {
            message: format!(
                "could not create Codex configuration probe directory `{}`: {source}",
                dir.display()
            ),
        })?;
        let path = dir.join(CONFIG_PROBE_SCHEMA_FILE);
        Ok(Self { dir, path })
    }
}

impl Drop for MissingOutputSchema {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.dir);
    }
}

fn validate_effort_config_key(
    runner: &dyn Runner,
    invocation: &Invocation,
    version: &str,
) -> Result<(), UpstrokeError> {
    let schema = MissingOutputSchema::create()?;
    for surface in [ConfigProbeSurface::Fresh, ConfigProbeSurface::Resume] {
        let base = probe_ordinal::CONFIG_BASE + surface.index() * probe_ordinal::CONFIG_PER_SURFACE;
        let control = run_config_parser_probe(
            runner,
            invocation,
            surface,
            &format!("{CONFIG_PROBE_UNKNOWN_KEY}=true"),
            &schema.path,
            base,
        )?;
        validate_unknown_config_control(version, surface, &control)?;

        for (step, effort) in [Effort::XHigh, Effort::Max].into_iter().enumerate() {
            let assignment = format!("model_reasoning_effort={}", effort_flag(effort));
            let output = run_config_parser_probe(
                runner,
                invocation,
                surface,
                &assignment,
                &schema.path,
                base + 1 + u32::try_from(step).unwrap_or(u32::MAX),
            )?;
            validate_effort_config_probe(version, surface, effort, &output)?;
        }
    }
    Ok(())
}

fn run_config_parser_probe(
    runner: &dyn Runner,
    invocation: &Invocation,
    surface: ConfigProbeSurface,
    assignment: &str,
    schema_path: &std::path::Path,
    ordinal: u32,
) -> Result<ProcessOutput, UpstrokeError> {
    Ok(runner.run_blocking(&probe_request(
        ADAPTER_ID,
        invocation.spec(&config_probe_args(surface, assignment, schema_path))?,
        ordinal,
        PROBE_TIMEOUT,
    )?)?)
}

fn effort_flag(effort: Effort) -> &'static str {
    match effort {
        Effort::Low => "low",
        Effort::Medium => "medium",
        Effort::High => "high",
        Effort::XHigh => "xhigh",
        Effort::Max => "max",
    }
}

fn sandbox_mode(profile: &WorkerProfile) -> &'static str {
    match profile.permissions {
        PermissionMode::Edit => "workspace-write",
        PermissionMode::ReadOnly => "read-only",
    }
}

fn edit_refusal(profile: &WorkerProfile) -> Option<UpstrokeError> {
    (cfg!(windows) && profile.permissions == PermissionMode::Edit)
        .then(|| refuse_edit_profile(profile))
}

fn refuse_edit_profile(profile: &WorkerProfile) -> UpstrokeError {
    UpstrokeError::Refused {
        message: format!(
            "codex cannot run `{}` as an implementer on Windows: this CLI's sandbox is an \
             external helper that does not exist here (`codex doctor` reports `linux helper: \
             none`), so `codex exec` degrades to read-only — it accepts `--sandbox \
             workspace-write` and then writes nothing, with no error. Its only writing mode \
             (`--approve-for-me`) auto-approves writes anywhere on the filesystem, including \
             outside the repository, which §14's rollback cannot undo. Run codex under Linux \
             where its sandbox is enforced, or route implementation to another agent and keep \
             codex as a reviewer — its read-only sandbox works everywhere, and its different \
             model family is the point (§11.3).",
            profile.name
        ),
    }
}

/// What every attempt turns off, unless an administrator's configuration turns it back on. Reaching
/// outside the sandbox: Codex's web tool, its image generation, which writes into the user's Codex
/// folder, its apps, and its plugins, which can bring an MCP server of their own. Its goals: Codex
/// can take up a goal the model set when the session is resumed. Its memories: notes from the
/// user's own sessions. Account history and notes tools reach outside the sandbox. Both switches
/// are needed because `context_management` can enable `token_budget` with notes. The list leaves
/// alone the MCP servers in the user's own Codex configuration.
///
/// `connectors` and `memory_tool` are older names of `apps` and `memories`. Codex applies the names
/// in alphabetical order, so a user's older name would win. `imagegenext`, the older name of
/// `image_generation`, needs no entry: Codex skips it once the current name is set.
const TURNED_OFF: [&str; 10] = [
    r#"web_search="disabled""#,
    "features.image_generation=false",
    "features.goals=false",
    "features.token_budget=false",
    "features.context_management=false",
    "features.apps=false",
    "features.connectors=false",
    "features.plugins=false",
    "features.memories=false",
    "features.memory_tool=false",
];

/// Returns the arguments `codex` runs `run` with; the prompt goes on stdin.
///
/// # Errors
///
/// Returns `UpstrokeError::Refused` when a profile passes what this adapter decides, and when the
/// checkout's path is not valid UTF-8, since Codex can only be told by that path, as text, to take
/// no settings from the checkout.
pub fn build_args(run: &TaskRun) -> Result<Vec<String>, UpstrokeError> {
    if let Some(owned) = owned_argument(&run.profile.extra_args) {
        return Err(UpstrokeError::Refused {
            message: format!("Codex extra_args rejected `{owned}`. Remove that argument."),
        });
    }
    let mut args = vec!["exec".to_owned()];
    // `--sandbox` belongs to `exec` and is refused after `resume`; without it a resumed
    // session takes its sandbox from Codex's own configuration.
    args.push("--sandbox".to_owned());
    args.push(sandbox_mode(&run.profile).to_owned());
    if let Some(session) = &run.resume_session {
        args.push("resume".to_owned());
        args.push(session.clone());
    }
    args.push("--json".to_owned());
    args.push("--model".to_owned());
    args.push(run.profile.model.clone());
    if let Some(effort) = run.profile.effort {
        args.push("-c".to_owned());
        args.push(format!("model_reasoning_effort={}", effort_flag(effort)));
    }
    args.push("-c".to_owned());
    args.push(untrusted_checkout(&run.workspace)?);
    args.push("-c".to_owned());
    args.push(r#"approval_policy="never""#.to_owned());
    // Where an administrator does not allow `never`, a command may be able to ask to leave the
    // sandbox. Unless a hook or an administrator's automatic reviewer answers first, `user` sends
    // the question to a person; `codex exec` has none and refuses. That reviewer could agree.
    args.push("-c".to_owned());
    args.push(r#"approvals_reviewer="user""#.to_owned());
    // When a rule of the user's or the repository's allows a command, Codex can run it outside the
    // sandbox named above. This leaves out all rules of both, those that forbid a command included.
    args.push("--ignore-rules".to_owned());
    // Where an administrator lists the allowed permission profiles, Codex does not count
    // `--sandbox` as a choice and can take a wider profile. This names the sandbox's own profile
    // too. The user's `[sandbox_workspace_write]` settings apply only without such a list, and
    // Codex no longer names their `writable_roots` to the model as workspace roots.
    args.push("-c".to_owned());
    args.push(
        match run.profile.permissions {
            PermissionMode::Edit => r#"default_permissions=":workspace""#,
            PermissionMode::ReadOnly => r#"default_permissions=":read-only""#,
        }
        .to_owned(),
    );
    // Codex lists the skills of an untrusted repository too, and tells the model to use one that
    // fits; this setting turns the whole list off, the user's own skills included.
    args.push("-c".to_owned());
    args.push("skills.include_instructions=false".to_owned());
    args.extend(run.profile.extra_args.iter().cloned());
    // Of two `-c` settings of one key Codex takes the last, so these follow the profile's
    // arguments. An `--enable` for one of the features there would still win; it is refused above.
    for setting in TURNED_OFF {
        args.push("-c".to_owned());
        args.push(setting.to_owned());
    }
    args.push("-".to_owned());
    Ok(args)
}

/// The options and settings a profile may not pass, besides the settings in `TURNED_OFF`.
const OWNED: &str = "--sandbox -s --model -m --json --experimental-json --ignore-rules --cd -C \
    --ask-for-approval -a --full-auto --approve-for-me --not-so-yolo --yolo \
    --dangerously-bypass-approvals-and-sandbox --search --last -- --trust \
    --dangerously-bypass-hook-trust --worktree --remote --cloud --add-dir model \
    model_reasoning_effort sandbox_mode approval_policy approvals_reviewer default_permissions \
    projects skills.include_instructions sandbox_workspace_write";
/// The other options of `codex exec` whose value can be the next argument.
const VALUED: &str = "-c --config --enable --disable -i --image -p --profile -o \
    --output-last-message --output-schema --color --local-provider --thread-source --env \
    --remote-auth-token-env --cyber-access-program";

/// Names the first of a profile's arguments that it may not pass, never a value. One that is no
/// option's value would be a command, a session or the prompt.
fn owned_argument(args: &[String]) -> Option<String> {
    let mut args = args.iter().map(String::as_str).peekable();
    while let Some(arg) = args.next() {
        if arg == "-" || !arg.starts_with('-') {
            return Some("positional argument".to_owned());
        }
        // A value is attached, after `=` or a short option's letter, or is the next argument.
        let equals = arg.find('=').unwrap_or(arg.len());
        let end = if arg.starts_with("--") { equals } else { 2 };
        let (option, attached) = arg.split_at_checked(end).unwrap_or((arg, ""));
        let open = attached.is_empty() && VALUED.split_whitespace().any(|known| known == option);
        let next = args.next_if(|next| open && (*next == "-" || !next.starts_with('-')));
        let value = next.unwrap_or(attached).trim_start_matches('=');
        let name = match option {
            "-c" | "--config" => value.to_owned(),
            "--enable" | "--disable" => {
                format!("features.{value}").replace("imagegenext", "image_generation")
            }
            _ => option.to_owned(),
        };
        if let Some(owned) = owned_name(&name) {
            return Some(owned);
        }
    }
    None
}

/// Names what `name` sets of the adapter's: a setting, or the table that holds one.
fn owned_name(name: &str) -> Option<String> {
    let dropped = |c: char| c.is_whitespace() || matches!(c, '"' | '\'');
    let name = name.split('=').next()?.replace(dropped, "");
    let turned_off = TURNED_OFF.iter().filter_map(|set| set.split('=').next());
    let mut owned = OWNED.split_whitespace().chain(turned_off);
    let owned = owned.find(|owned| owned.split('.').zip(name.split('.')).all(|(a, b)| a == b))?;
    Some(owned.get(..name.len()).unwrap_or(owned).to_owned())
}

/// Codex loads a trusted repository's own settings folder, which can start programs outside the
/// sandbox, and an entry for the checkout's own path wins over one for its repository. The entry
/// is an inline table because Codex splits a dotted key at every dot, those in the path included.
/// Codex compares resolved paths, so another spelling of the checkout does nothing.
fn untrusted_checkout(workspace: &std::path::Path) -> Result<String, UpstrokeError> {
    let path = workspace.to_str().ok_or_else(|| UpstrokeError::Refused {
        message: format!(
            "codex cannot run in {}: the path is not valid UTF-8, and codex has to be \
             told by that path, as text, to take no settings from the checkout. Put the \
             repository and the private root under paths that are valid UTF-8.",
            workspace.display()
        ),
    })?;
    let mut trust = toml::Table::new();
    trust.insert(
        "trust_level".to_owned(),
        toml::Value::String("untrusted".to_owned()),
    );
    let mut projects = toml::Table::new();
    projects.insert(path.to_owned(), toml::Value::Table(trust));
    Ok(format!("projects={}", toml::Value::Table(projects)))
}

pub(crate) const CLI: &str = "codex";

const INSTALL_HINT: &str = "Install the OpenAI Codex CLI there (`npm install -g @openai/codex`), or select a different \
     agent.";

fn cli() -> Invocation {
    Invocation::named(CLI)
}

impl AdapterSource for CodexAdapter {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        (id == ADAPTER_ID).then_some(self)
    }
}

#[cfg(test)]
#[cfg(unix)]
pub(crate) use tests::fixture;

#[cfg(test)]
use self::probe::CONFIG_PROBE_RESUME_ID;
#[cfg(test)]
use super::{AuthState, ListedModel, check_binding};
#[cfg(test)]
use crate::capacity::PoolKind;
#[cfg(test)]
use crate::catalog;
#[cfg(test)]
use crate::ir::OutcomeStatus;
#[cfg(test)]
use serde_json::Value;

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    pub(crate) mod fixture {
        use std::fmt::Write;
        use std::fs;
        use std::os::unix::ffi::OsStrExt;
        use std::path::{Path, PathBuf};

        use super::*;
        use crate::runner::{RunnerError, RunnerRequest};

        #[derive(Debug, Clone, Copy)]
        pub(crate) enum Roster {
            Full,
            Earlier,
            AddedEffortMissing,
            Astra63Missing,
            Astra63EffortMissing,
            EarlierModelMissing,
            EarlierEffortMissing,
            ReviewerMissing,
            ReviewerEffortMissing,
            ReviewerRetired,
            UnrelatedFailure,
            Malformed,
            Absent,
        }

        impl Roster {
            /// Short lists that hold `gpt-6-astra`, the independent reviewer, whole.
            pub(crate) const WITH_THE_REVIEWER: [Self; 6] = [
                Self::Earlier,
                Self::AddedEffortMissing,
                Self::Astra63Missing,
                Self::Astra63EffortMissing,
                Self::EarlierModelMissing,
                Self::EarlierEffortMissing,
            ];
            /// Short lists by which `gpt-6-astra` cannot review at `high`, a frontier review's
            /// default effort.
            pub(crate) const WITHOUT_THE_REVIEWER: [Self; 3] = [
                Self::ReviewerMissing,
                Self::ReviewerEffortMissing,
                Self::ReviewerRetired,
            ];
        }

        pub(crate) struct ConfiguredCodex {
            directory: PathBuf,
        }

        impl ConfiguredCodex {
            pub(crate) fn new(directory: &Path) -> Self {
                fs::create_dir_all(directory).expect("isolated Codex fixture");
                fs::write(
                    directory.join("cli.sh"),
                    r#"printf '%s\n' "$*" >> "$CODEX_FIXTURE/calls"
case "$*" in
  --version) echo 'codex-cli 0.147.0';;
  'exec --help') echo '--json --sandbox --model -c, --config';;
  'exec resume --help') echo '--json --model -c, --config';;
  *upstroke_probe_deliberately_unknown*)
    echo 'unknown key upstroke_probe_deliberately_unknown' >&2; exit 2;;
  *upstroke-output-schema-must-not-exist.json*)
    echo 'output schema upstroke-output-schema-must-not-exist.json does not exist' >&2; exit 2;;
  'debug models')
    if test -f "$CODEX_FIXTURE/failure"; then
      cat "$CODEX_FIXTURE/failure" >&2; exit 2
    fi
    cat "$CODEX_FIXTURE/models.json";;
  'login status') echo 'Logged in using ChatGPT';;
  exec*) cat >/dev/null; cat "$CODEX_FIXTURE/verdict.jsonl";;
  *) echo 'unexpected fixture command' >&2; exit 3;;
esac
"#,
                )
                .expect("fixture CLI");
                let verdict = json!({
                    "type": "item.completed",
                    "item": {"type": "agent_message", "text":
                        "```json\n{\"pass\":true,\"reasons\":[\"accepted\"],\"required_changes\":[]}\n```"}
                });
                fs::write(
                    directory.join("verdict.jsonl"),
                    format!("{verdict}\n{{\"type\":\"turn.completed\"}}\n"),
                )
                .expect("fixture verdict");
                let stub = Self {
                    directory: directory.to_path_buf(),
                };
                stub.roster(Roster::Full);
                stub
            }

            pub(crate) fn roster(&self, roster: Roster) {
                let failure = self.directory.join("failure");
                if failure.exists() {
                    fs::remove_file(&failure).expect("clear the scripted failure");
                }
                let absent = self.directory.join("absent");
                if absent.exists() {
                    fs::remove_file(&absent).expect("restore the configured CLI");
                }
                match roster {
                    Roster::Absent => fs::write(absent, "absent").expect("absent CLI mode"),
                    Roster::UnrelatedFailure => fs::write(
                        failure,
                        "codex roster upgrade: local model catalog does not contain gpt-6.2-sol",
                    )
                    .expect("stderr that must not classify the failure"),
                    _ => {}
                }
                let models: Vec<_> = catalog::known_models(ADAPTER_ID)
                    .into_iter()
                    .filter(|slug| match roster {
                        Roster::Earlier => ["gpt-6-astra", "gpt-5.6-sol"].contains(slug),
                        Roster::Astra63Missing => *slug != "gpt-6.3-astra",
                        Roster::EarlierModelMissing => *slug != "gpt-5.6-sol",
                        Roster::ReviewerMissing => *slug != "gpt-6-astra",
                        _ => true,
                    })
                    .map(|slug| {
                        let unlisted = match roster {
                            Roster::AddedEffortMissing => Some(("gpt-6.2-astra", Effort::Max)),
                            Roster::Astra63EffortMissing => Some(("gpt-6.3-astra", Effort::Max)),
                            Roster::EarlierEffortMissing => Some(("gpt-5.6-sol", Effort::Max)),
                            Roster::ReviewerEffortMissing => Some(("gpt-6-astra", Effort::High)),
                            _ => None,
                        };
                        let levels: Vec<_> = Effort::ALL
                            .into_iter()
                            .filter(|effort| unlisted != Some((slug, *effort)))
                            .map(|effort| json!({"effort": effort.to_string()}))
                            .collect();
                        let mut model = json!({"slug": slug, "supported_reasoning_levels": levels});
                        if matches!(roster, Roster::ReviewerRetired) && slug == "gpt-6-astra" {
                            model["upgrade"] = json!({
                                "model": "gpt-6.3-astra",
                                "retirement_at": "2020-01-01T00:00:00Z",
                            });
                        }
                        model
                    })
                    .collect();
                let text = if matches!(roster, Roster::Malformed) {
                    "not JSON".to_owned()
                } else {
                    json!({"models": models}).to_string()
                };
                fs::write(self.directory.join("models.json"), text)
                    .expect("configured local roster");
            }

            pub(crate) fn calls(&self) -> String {
                fs::read_to_string(self.directory.join("calls")).expect("CLI calls")
            }

            fn command(&self, mut spec: CommandSpec) -> CommandSpec {
                assert_eq!(spec.program, "codex");
                let mut directory = String::new();
                for byte in self.directory.as_os_str().as_bytes() {
                    write!(directory, "\\0{byte:03o}").expect("octal fixture directory");
                }
                let mode = if self.directory.join("absent").exists() {
                    "absent"
                } else {
                    "present"
                };
                spec.program = "sh".to_owned();
                let mut args = vec![
                    "-c".to_owned(),
                    r#"CODEX_FIXTURE=$(printf '%b_' "$1")
CODEX_FIXTURE=${CODEX_FIXTURE%_}
export CODEX_FIXTURE
mode=$2
shift 2
if test "$mode" = absent; then
  exec "$CODEX_FIXTURE/missing-cli" "$@"
fi
exec sh "$CODEX_FIXTURE/cli.sh" "$@"
"#
                    .to_owned(),
                    "codex-fixture".to_owned(),
                    directory,
                    mode.to_owned(),
                ];
                args.append(&mut spec.args);
                spec.args = args;
                spec
            }
        }

        struct ConfiguredRunner<'a> {
            cli: &'a ConfiguredCodex,
            runner: &'a dyn Runner,
        }

        impl crate::runner::contract::tests::InlineRunner for ConfiguredRunner<'_> {
            fn run_inline(&self, request: &RunnerRequest) -> Result<ProcessOutput, RunnerError> {
                let mut configured = request.clone();
                configured.command = self.cli.command(configured.command);
                self.runner.run_blocking(&configured)
            }
        }

        impl AgentAdapter for ConfiguredCodex {
            fn id(&self) -> &'static str {
                ADAPTER_ID
            }

            fn probe(&self, runner: &dyn Runner) -> Result<Caps, UpstrokeError> {
                CodexAdapter.probe(&ConfiguredRunner { cli: self, runner })
            }

            fn discover(
                &self,
                runner: &dyn Runner,
                caps: &Caps,
            ) -> Result<Discovery, UpstrokeError> {
                CodexAdapter.discover(&ConfiguredRunner { cli: self, runner }, caps)
            }

            fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
                CodexAdapter.build(run).map(|spec| self.command(spec))
            }

            fn parse(&self, output: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
                CodexAdapter.parse(output)
            }
        }

        impl AdapterSource for ConfiguredCodex {
            fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
                (id == ADAPTER_ID).then_some(self)
            }
        }

        #[test]
        #[cfg(target_os = "linux")]
        fn configured_fixture_preserves_directory_bytes_through_the_runner() {
            use crate::runner::invocation::AttemptRole;
            use crate::runner::{AgentId, InvocationId, worker_request};
            use crate::topology::events::{AttemptNumber, GenerationId};
            use crate::topology::registry::TaskKey;

            let tree =
                crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "codex-fixture-bytes")
                    .expect("isolated fixture tree");
            let directory = tree.path().join(std::ffi::OsStr::from_bytes(
                b"codex-\xff '\"\\$(exit 19);`exit 23`\n\n",
            ));
            assert!(directory.to_str().is_none());
            let codex = ConfiguredCodex::new(&directory);
            let runner = crate::runner::host::HostRunner::new();
            let caps = codex
                .probe(&runner)
                .expect("probe in a byte-valued directory");
            assert_eq!(caps.version, "0.147.0");
            let discovery = codex
                .discover(&runner, &caps)
                .expect("discovery in a byte-valued directory");
            assert_eq!(discovery.auth, AuthState::Authenticated);
            assert_eq!(discovery.models, catalog::known_models(ADAPTER_ID));

            let mut command = codex
                .build(&run(PermissionMode::ReadOnly, None))
                .expect("configured execution command");
            command.stdin = b"offline fixture prompt".to_vec();
            let request = worker_request(
                command,
                directory,
                AgentId::new(ADAPTER_ID),
                Duration::from_secs(60),
                InvocationId::attempt(
                    TaskKey(0),
                    GenerationId(0),
                    AttemptNumber(1),
                    AttemptRole::Worker,
                    0,
                ),
            );
            let output = runner
                .run_blocking(&request)
                .expect("execute the local stub");
            assert_eq!(output.code, Some(0), "{output:?}");
            let outcome = codex.parse(&output).expect("parse the fixture verdict");
            assert_eq!(outcome.status, OutcomeStatus::Completed);
            assert!(
                outcome
                    .detail
                    .expect("fixture verdict")
                    .contains("accepted")
            );

            let calls = codex.calls();
            assert!(calls.lines().any(|call| call == "--version"), "{calls}");
            assert!(calls.lines().any(|call| call == "debug models"), "{calls}");
            assert!(calls.lines().any(|call| call == "login status"), "{calls}");
            codex.roster(Roster::Absent);
            let error = codex.probe(&runner).expect_err("missing local executable");
            assert!(matches!(error, UpstrokeError::Agent { .. }), "{error}");
            assert_eq!(codex.calls(), calls, "absence must not enter the stub");
            codex.roster(Roster::Full);
            codex.probe(&runner).expect("restored local executable");
        }
    }

    use std::collections::BTreeSet;

    use super::*;
    use crate::ir::WorkerProfile;

    const FORBIDDEN: [&str; 4] = [
        "--dangerously-bypass-approvals-and-sandbox",
        "--dangerously-bypass-hook-trust",
        "danger-full-access",
        "--ephemeral",
    ];

    fn profile(permissions: PermissionMode) -> WorkerProfile {
        WorkerProfile {
            name: "small-gpt-5.6-sol".to_owned(),
            agent: ADAPTER_ID.to_owned(),
            model: "gpt-5.6-sol".to_owned(),
            pool: String::new(),
            permissions,
            effort: Some(Effort::Medium),
            max_turns: None,
            extra_args: Vec::new(),
        }
    }

    fn run(permissions: PermissionMode, resume: Option<&str>) -> TaskRun {
        TaskRun {
            prompt: "do the thing".to_owned(),
            profile: profile(permissions),
            workspace: PathBuf::from("/repo"),
            gate_cmds: vec!["cargo test".to_owned()],
            resume_session: resume.map(str::to_owned),
            settings_path: None,
        }
    }

    fn output(code: i32, stdout: &str, stderr: &str) -> ProcessOutput {
        ProcessOutput {
            code: Some(code),
            stdout: stdout.to_owned(),
            stderr: stderr.to_owned(),
            timed_out: false,
            output_limited: false,
            duration: Duration::from_secs(1),
        }
    }

    fn model_json(slug: &str, levels: &[&str]) -> Value {
        json!({
            "slug": slug,
            "supported_reasoning_levels": levels
                .iter()
                .map(|effort| json!({ "effort": effort }))
                .collect::<Vec<_>>(),
        })
    }

    fn catalog_json(models: Vec<Value>) -> String {
        json!({ "models": models }).to_string()
    }

    fn debug_models_json(levels: &[&str]) -> String {
        catalog_json(
            catalog::known_models(ADAPTER_ID)
                .into_iter()
                .map(|slug| model_json(slug, levels))
                .collect(),
        )
    }

    #[test]
    fn probe_contract_requires_reasoning_config_on_fresh_and_resume() {
        let fresh = "--json --sandbox --model -c, --config";
        let resumed = "--json --model -c, --config";
        validate_probe_contract("0.147.0", fresh, resumed).expect("complete surfaces");

        let error = validate_probe_contract(
            "0.147.0",
            "--json --sandbox --model --configuration",
            resumed,
        )
        .expect_err("fresh must carry reasoning config")
        .to_string();
        assert!(error.contains("`exec`"), "{error}");
        assert!(error.contains("--config"), "{error}");
        assert!(error.contains("-c"), "{error}");

        let error = validate_probe_contract("0.147.0", fresh, "--json --model --configuration")
            .expect_err("resume must carry reasoning config")
            .to_string();
        assert!(error.contains("`exec resume`"), "{error}");
        assert!(error.contains("--config"), "{error}");
        assert!(error.contains("-c"), "{error}");
    }

    #[test]
    fn exact_key_probe_uses_strict_local_guards_on_both_cli_surfaces() {
        let schema = std::path::Path::new(r"C:\missing\upstroke-output-schema-must-not-exist.json");
        for surface in [ConfigProbeSurface::Fresh, ConfigProbeSurface::Resume] {
            let args = config_probe_args(surface, "model_reasoning_effort=xhigh", schema);
            assert!(
                args.contains(&"--ignore-user-config".to_owned()),
                "{args:?}"
            );
            assert!(args.contains(&"--strict-config".to_owned()), "{args:?}");
            assert!(args.contains(&"--output-schema".to_owned()), "{args:?}");
            assert!(
                args.windows(2).any(|pair| {
                    pair == ["-c".to_owned(), "model_reasoning_effort=xhigh".to_owned()]
                }),
                "the exact provider key must reach argv: {args:?}"
            );
            assert!(
                !args.contains(&"--help".to_owned()),
                "help skips config parsing"
            );
            match surface {
                ConfigProbeSurface::Fresh => {
                    assert_eq!(args.first().map(String::as_str), Some("exec"));
                    assert!(!args.contains(&"resume".to_owned()), "{args:?}");
                }
                ConfigProbeSurface::Resume => assert_eq!(
                    &args[..3],
                    ["exec", "resume", CONFIG_PROBE_RESUME_ID],
                    "the resumed surface must be exercised independently"
                ),
            }
        }
    }

    #[test]
    fn strict_config_control_must_fail_before_the_missing_schema_guard() {
        let rejected = output(
            1,
            "",
            "error: unknown configuration key `upstroke_probe_deliberately_unknown`",
        );
        validate_unknown_config_control("0.147.0", ConfigProbeSurface::Fresh, &rejected)
            .expect("strict parsing is active");

        let skipped = output(
            1,
            "",
            "failed to read output schema upstroke-output-schema-must-not-exist.json",
        );
        let error =
            validate_unknown_config_control("0.147.0", ConfigProbeSurface::Resume, &skipped)
                .expect_err("an ignored unknown key proves nothing")
                .to_string();
        assert!(error.contains("strict-config control"), "{error}");
    }

    #[test]
    fn strict_config_evidence_rejects_output_limited_transcript() {
        let mut truncated = output(
            1,
            "",
            "error: unknown configuration key `upstroke_probe_deliberately_unknown`",
        );
        truncated.output_limited = true;
        let error =
            validate_unknown_config_control("0.147.0", ConfigProbeSurface::Fresh, &truncated)
                .expect_err("truncated parser evidence must fail closed")
                .to_string();
        assert!(error.contains("output limit"), "{error}");
        assert!(error.contains("truncated output"), "{error}");
    }

    #[test]
    fn exact_effort_key_must_reach_the_zero_spend_schema_guard() {
        let accepted = output(
            1,
            "",
            "error reading output schema C:\\missing\\upstroke-output-schema-must-not-exist.json",
        );
        for surface in [ConfigProbeSurface::Fresh, ConfigProbeSurface::Resume] {
            for effort in [Effort::XHigh, Effort::Max] {
                validate_effort_config_probe("0.147.0", surface, effort, &accepted)
                    .expect("the exact key and value passed strict local parsing");
            }
        }

        let unknown = output(
            1,
            "",
            "error: unknown configuration key `model_reasoning_effort`",
        );
        let error = validate_effort_config_probe(
            "0.147.0",
            ConfigProbeSurface::Fresh,
            Effort::XHigh,
            &unknown,
        )
        .expect_err("a renamed key must refuse before spend")
        .to_string();
        assert!(error.contains("model_reasoning_effort=xhigh"), "{error}");

        let mut timed_out = accepted;
        timed_out.timed_out = true;
        assert!(
            validate_effort_config_probe(
                "0.147.0",
                ConfigProbeSurface::Resume,
                Effort::Max,
                &timed_out,
            )
            .is_err(),
            "a timeout cannot be mistaken for parser evidence"
        );
    }

    #[test]
    fn effort_config_evidence_rejects_output_limited_transcript() {
        let mut truncated = output(
            1,
            "",
            "error reading output schema upstroke-output-schema-must-not-exist.json",
        );
        truncated.output_limited = true;
        let error = validate_effort_config_probe(
            "0.147.0",
            ConfigProbeSurface::Resume,
            Effort::Max,
            &truncated,
        )
        .expect_err("truncated reasoning-key evidence must fail closed")
        .to_string();
        assert!(error.contains("output limit"), "{error}");
        assert!(error.contains("model_reasoning_effort=max"), "{error}");
    }

    #[test]
    fn unreadable_fresh_or_resume_help_is_a_preflight_refusal() {
        let mut timed_out = output(0, "full help", "");
        timed_out.timed_out = true;
        let error = checked_help("codex", "exec", &timed_out)
            .expect_err("fresh timeout")
            .to_string();
        assert!(error.contains("exec --help"), "{error}");
        assert!(error.contains("could not be verified"), "{error}");

        let failed = output(2, "", "resume help failed");
        let error = checked_help("codex", "exec resume", &failed)
            .expect_err("resume nonzero")
            .to_string();
        assert!(error.contains("exec resume --help"), "{error}");
        assert!(error.contains("resume help failed"), "{error}");

        let empty = output(0, "", "");
        assert!(
            checked_help("codex", "exec resume", &empty)
                .expect_err("empty")
                .to_string()
                .contains("no output")
        );
    }

    #[test]
    fn model_catalog_requires_every_effort_for_each_known_codex_model() {
        let known = catalog::known_models(ADAPTER_ID);
        for slug in [
            "gpt-6-astra",
            "gpt-5.6-sol",
            "gpt-6.2-sol",
            "gpt-6.2-astra",
            "gpt-6.3-astra",
        ] {
            assert!(known.contains(&slug), "`{slug}` is checked: {known:?}");
        }
        let pairs: Vec<(&str, Effort)> = known
            .iter()
            .flat_map(|slug| Effort::ALL.map(|effort| (*slug, effort)))
            .collect();
        let required: Vec<String> = Effort::ALL.into_iter().map(|e| e.to_string()).collect();
        let every: Vec<&str> = required.iter().map(String::as_str).collect();
        let refused = |list: String| -> Vec<(&str, Effort)> {
            let caps = CodexAdapter
                .probe(&ListingRunner {
                    list,
                    cut_off: false,
                })
                .expect("the probe demands no named model");
            let now = util::unix_seconds_now();
            pairs
                .iter()
                .copied()
                .filter(|(slug, effort)| {
                    check_binding(ADAPTER_ID, Some(&caps), slug, *effort, now).is_err()
                })
                .collect()
        };

        let complete = debug_models_json(&["low", "medium", "high", "xhigh", "max", "ultra"]);
        assert_eq!(refused(complete), [], "all Upstroke levels are present");

        for slug in &known {
            for missing in Effort::ALL {
                let models: Vec<Value> = known
                    .iter()
                    .map(|listed| {
                        let levels: Vec<&str> = every
                            .iter()
                            .copied()
                            .filter(|level| listed != slug || *level != missing.to_string())
                            .collect();
                        model_json(listed, &levels)
                    })
                    .collect();
                assert_eq!(
                    refused(catalog_json(models)),
                    [(*slug, missing)],
                    "only `{slug}` at {missing} is refused"
                );
            }

            for stand_in in [None, Some(format!("{slug}-preview"))] {
                let models: Vec<Value> = known
                    .iter()
                    .filter_map(|listed| {
                        if listed == slug {
                            stand_in.as_deref().map(|wrong| model_json(wrong, &every))
                        } else {
                            Some(model_json(listed, &every))
                        }
                    })
                    .collect();
                assert_eq!(
                    refused(catalog_json(models)),
                    Effort::ALL.map(|effort| (*slug, effort)),
                    "only `{slug}` is refused with the stand-in {stand_in:?}"
                );
            }
        }

        let unrelated = catalog_json(vec![model_json("not-the-configured-model", &every)]);
        assert_eq!(
            refused(unrelated),
            pairs,
            "another slug cannot satisfy a configured model"
        );
    }

    #[test]
    fn unreadable_model_catalog_is_a_preflight_refusal() {
        let mut timed_out = output(0, "{}", "");
        timed_out.timed_out = true;
        assert!(
            checked_model_catalog("codex", &timed_out)
                .expect_err("timeout")
                .to_string()
                .contains("could not be verified")
        );

        let failed = output(2, "", "not available");
        assert!(
            checked_model_catalog("codex", &failed)
                .expect_err("nonzero")
                .to_string()
                .contains("not available")
        );

        let empty = output(0, "", "");
        assert!(
            checked_model_catalog("codex", &empty)
                .expect_err("empty")
                .to_string()
                .contains("no catalog")
        );

        let malformed = checked_model_catalog("codex", &output(0, "not-json", ""))
            .and_then(|text| parse_debug_models(&text))
            .expect_err("malformed catalog")
            .to_string();
        assert!(malformed.contains("unreadable catalog"), "{malformed}");
    }

    #[test]
    fn every_attempt_names_its_own_confinement_fresh_or_resumed() {
        let attempts = [
            ("fresh Edit", PermissionMode::Edit, None),
            ("fresh ReadOnly", PermissionMode::ReadOnly, None),
            ("resumed Edit", PermissionMode::Edit, Some("019ff122-4d61")),
            (
                "resumed ReadOnly",
                PermissionMode::ReadOnly,
                Some("019ff122-4d61"),
            ),
        ];
        let named: Vec<(&str, Vec<String>)> = attempts
            .into_iter()
            .map(|(label, permissions, resume)| {
                let mut task = run(permissions, resume);
                task.profile.extra_args =
                    vec!["-c".to_owned(), r#"model_verbosity="low""#.to_owned()];
                (label, build_args(&task).expect("valid fixture"))
            })
            .collect();
        let before = [
            "--json",
            "--model",
            "gpt-5.6-sol",
            "-c",
            "model_reasoning_effort=medium",
            "-c",
            r#"projects={ "/repo" = { trust_level = "untrusted" } }"#,
            "-c",
            r#"approval_policy="never""#,
            "-c",
            r#"approvals_reviewer="user""#,
            "--ignore-rules",
        ];
        let edit = ["-c", r#"default_permissions=":workspace""#];
        let read_only = ["-c", r#"default_permissions=":read-only""#];
        let after = [
            "-c",
            "skills.include_instructions=false",
            "-c",
            r#"model_verbosity="low""#,
            "-c",
            r#"web_search="disabled""#,
            "-c",
            "features.image_generation=false",
            "-c",
            "features.goals=false",
            "-c",
            "features.token_budget=false",
            "-c",
            "features.context_management=false",
            "-c",
            "features.apps=false",
            "-c",
            "features.connectors=false",
            "-c",
            "features.plugins=false",
            "-c",
            "features.memories=false",
            "-c",
            "features.memory_tool=false",
            "-",
        ];
        let list = |head: &[&str], profile: &[&str]| -> Vec<String> {
            [head, &before, profile, &after]
                .concat()
                .into_iter()
                .map(str::to_owned)
                .collect()
        };
        let expected = vec![
            (
                "fresh Edit",
                list(&["exec", "--sandbox", "workspace-write"], &edit),
            ),
            (
                "fresh ReadOnly",
                list(&["exec", "--sandbox", "read-only"], &read_only),
            ),
            (
                "resumed Edit",
                list(
                    &[
                        "exec",
                        "--sandbox",
                        "workspace-write",
                        "resume",
                        "019ff122-4d61",
                    ],
                    &edit,
                ),
            ),
            (
                "resumed ReadOnly",
                list(
                    &["exec", "--sandbox", "read-only", "resume", "019ff122-4d61"],
                    &read_only,
                ),
            ),
        ];
        assert_eq!(
            named, expected,
            "every attempt must name its own sandbox and Codex's profile for it, its checkout, \
             approval policy and approvals reviewer, take no command rules of the user's, list no \
             skills, and turn off the web tool, image generation, goals, the account's history and \
             notes tools, the account's apps, the plugins and the memories"
        );
    }

    #[test]
    fn a_profile_cannot_pass_what_the_adapter_decides() {
        let options = "--sandbox -s --model -m --json --experimental-json --ignore-rules --cd -C \
            --ask-for-approval -a --full-auto --approve-for-me --not-so-yolo --yolo \
            --dangerously-bypass-approvals-and-sandbox --search --last -- --trust \
            --dangerously-bypass-hook-trust --worktree --remote --cloud --add-dir";
        let features = "image_generation goals token_budget context_management apps connectors \
            plugins memories memory_tool";
        let keys = "model model_reasoning_effort sandbox_mode approval_policy approvals_reviewer \
            default_permissions projects skills.include_instructions skills web_search features \
            sandbox_workspace_write";
        // Each case is what the refusal names and then the arguments, with `|` between them.
        let mut refused = String::from(
            "features.image_generation|--enable|imagegenext\n\
             features.image_generation|--disable=imagegenext\n\
             projects|-c|projects.\"/secret\".trust_level=\"trusted\"\n\
             positional argument|resume\npositional argument|-\n\
             positional argument|-i|a.png|secret\npositional argument|--color=never|secret",
        );
        for option in options.split_whitespace() {
            refused += &format!("\n{option}|{option}|secret\n{option}|--oss|{option}=secret");
        }
        for short in ["-s", "-m", "-C", "-a"] {
            refused += &format!("\n{short}|{short}secret");
        }
        for name in features.split_whitespace() {
            for option in ["--enable|", "--enable=", "--disable|", "--disable="] {
                refused += &format!("\nfeatures.{name}|{option}{name}");
            }
        }
        let below = features.replace(' ', " features.");
        for key in format!("{keys} features.{below}").split_whitespace() {
            let quoted = key.replace('.', "\".\"");
            for option in ["-c|", "-c", "-c=", "--config|", "--config="] {
                refused += &format!("\n{key}|{option}{key}=secret");
                refused += &format!("\n{key}|-i|a.png|{option}\t\"{quoted}\" = {{ secret = 1 }}");
            }
        }
        let split = |args: &str| args.split('|').map(str::to_owned).collect::<Vec<_>>();
        let unrelated = "-c|features.unified_exec=false|-cmodel_verbosity=\"low\"|--enable|\
            unified_exec|-c|skills.config=[]|--output-schema|-|--ephemeral";
        for permissions in [PermissionMode::Edit, PermissionMode::ReadOnly] {
            for resume in [None, Some("019ff122-4d61")] {
                let mut task = run(permissions, resume);
                let plain = build_args(&task).expect("no arguments").join("|");
                let last = "skills.include_instructions=false";
                task.profile.extra_args = split(unrelated);
                let expected = plain.replace(last, &format!("{last}|{unrelated}"));
                assert_eq!(build_args(&task).expect("unrelated"), split(&expected));
                for case in refused.lines() {
                    let (named, args) = case.split_once('|').expect("a case");
                    task.profile.extra_args = split(args);
                    let expected =
                        format!("Codex extra_args rejected `{named}`. Remove that argument.");
                    let Err(UpstrokeError::Refused { message }) = build_args(&task) else {
                        panic!("passed: {args}");
                    };
                    assert_eq!(message, expected, "{args}");
                }
            }
        }
    }

    #[test]
    fn a_checkout_is_named_exactly_whatever_its_path_holds() {
        let paths = [
            "/srv/checkout",
            "/srv/check\"out",
            "/srv/check'out",
            "/srv/check'\"out",
            "/srv/check\\out",
            "/srv/.upstroke/check.out",
            "/srv/check=out",
            "/srv/check}out",
            "/srv/check out",
            "/srv/check\nout",
            "/srv/checké",
        ];
        let entry = |key: &str, value| toml::Table::from_iter([(key.to_owned(), value)]);
        for path in paths {
            let mut task = run(PermissionMode::ReadOnly, None);
            task.workspace = PathBuf::from(path);
            let named: Vec<_> = build_args(&task)
                .expect("valid fixture")
                .iter()
                .filter(|arg| arg.starts_with("projects="))
                .map(|arg| {
                    arg.parse::<toml::Table>()
                        .map_err(|error| error.to_string())
                })
                .collect();
            let trust = entry("trust_level", toml::Value::String("untrusted".to_owned()));
            let projects = entry(path, toml::Value::Table(trust));
            let document = entry("projects", toml::Value::Table(projects));
            assert_eq!(
                named,
                [Ok(document)],
                "{path:?}: the checkout must be the one key"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_checkout_whose_path_is_not_utf8_is_refused() {
        use std::os::unix::ffi::OsStrExt;

        let workspace = PathBuf::from(std::ffi::OsStr::from_bytes(b"/srv/check\xffout"));
        for permissions in [PermissionMode::Edit, PermissionMode::ReadOnly] {
            for resume in [None, Some("019ff122-4d61")] {
                let mut task = run(permissions, resume);
                task.workspace = workspace.clone();
                let error = CodexAdapter
                    .build(&task)
                    .expect_err("a checkout no argument can name must be refused")
                    .to_string();
                assert!(error.contains("not valid UTF-8"), "{resume:?}: {error}");
                let error = build_args(&task)
                    .expect_err("build_args must refuse a checkout it cannot name")
                    .to_string();
                assert!(error.contains("not valid UTF-8"), "{resume:?}: {error}");
            }
        }
    }

    #[test]
    fn astra_6_3_keeps_the_exact_model_and_effort_when_resuming() {
        for resume in [None, Some("019ff122-4d61")] {
            let mut task = run(PermissionMode::Edit, resume);
            task.profile.model = "gpt-6.3-astra".to_owned();
            task.profile.effort = Some(Effort::XHigh);
            let mut expected = vec!["exec", "--sandbox", "workspace-write"];
            if let Some(session) = resume {
                expected.extend(["resume", session]);
            }
            expected.extend([
                "--json",
                "--model",
                "gpt-6.3-astra",
                "-c",
                "model_reasoning_effort=xhigh",
                "-c",
                r#"projects={ "/repo" = { trust_level = "untrusted" } }"#,
                "-c",
                r#"approval_policy="never""#,
                "-c",
                r#"approvals_reviewer="user""#,
                "--ignore-rules",
                "-c",
                r#"default_permissions=":workspace""#,
                "-c",
                "skills.include_instructions=false",
                "-c",
                r#"web_search="disabled""#,
                "-c",
                "features.image_generation=false",
                "-c",
                "features.goals=false",
                "-c",
                "features.token_budget=false",
                "-c",
                "features.context_management=false",
                "-c",
                "features.apps=false",
                "-c",
                "features.connectors=false",
                "-c",
                "features.plugins=false",
                "-c",
                "features.memories=false",
                "-c",
                "features.memory_tool=false",
                "-",
            ]);
            let args = build_args(&task).expect("valid fixture");
            assert_eq!(args, expected, "{resume:?}");
        }
    }

    #[test]
    fn every_effort_has_the_exact_config_spelling_on_fresh_and_resumed_attempts() {
        let expected = [
            (Effort::Low, "low"),
            (Effort::Medium, "medium"),
            (Effort::High, "high"),
            (Effort::XHigh, "xhigh"),
            (Effort::Max, "max"),
        ];
        for (effort, spelling) in expected {
            assert_eq!(effort_flag(effort), spelling);
            for resume in [None, Some("019ff122-4d61")] {
                let mut task = run(PermissionMode::Edit, resume);
                task.profile.effort = Some(effort);
                let args = build_args(&task).expect("valid fixture");
                let expected = format!("model_reasoning_effort={spelling}");
                assert!(
                    args.windows(2)
                        .any(|window| window[0] == "-c" && window[1] == expected),
                    "{effort} must reach {:?} argv exactly: {args:?}",
                    resume
                );
            }
        }
    }

    #[test]
    fn a_profile_without_an_effort_passes_none_rather_than_guessing() {
        let mut run = run(PermissionMode::Edit, None);
        run.profile.effort = None;
        let args = build_args(&run).expect("valid fixture");
        assert!(
            !args
                .iter()
                .any(|arg| arg.contains("model_reasoning_effort")),
            "{args:?}"
        );
    }

    #[test]
    fn the_prompt_is_the_last_argument_and_it_is_stdin() {
        for resume in [None, Some("sess")] {
            let args = build_args(&run(PermissionMode::ReadOnly, resume)).expect("valid fixture");
            assert_eq!(args.last().map(String::as_str), Some("-"), "{args:?}");
        }
        let run = run(PermissionMode::Edit, None);
        assert_eq!(CodexAdapter.stdin_payload(&run), "do the thing");
    }

    #[cfg(windows)]
    #[test]
    fn an_implementer_is_refused_where_no_sandbox_can_enforce_it() {
        let err = edit_refusal(&profile(PermissionMode::Edit))
            .expect("an implementer profile must be refused on Windows");
        let text = err.to_string();
        assert!(text.contains("cannot run"), "{text}");
        assert!(
            text.contains("--approve-for-me"),
            "the refusal has to say which door was tried and why it is shut: {text}"
        );
        assert!(text.contains("Linux"), "{text}");
        assert!(text.contains("reviewer"), "{text}");
    }

    #[cfg(not(windows))]
    #[test]
    fn an_implementer_is_allowed_where_the_sandbox_is_real() {
        assert!(
            edit_refusal(&profile(PermissionMode::Edit)).is_none(),
            "an implementer is fine where the sandbox is enforced"
        );
    }

    #[test]
    fn a_reviewer_is_read_only_and_nothing_is_ever_given_the_machine() {
        assert!(edit_refusal(&profile(PermissionMode::ReadOnly)).is_none());
        let args = build_args(&run(PermissionMode::ReadOnly, None)).expect("valid fixture");
        assert!(args.contains(&"read-only".to_owned()), "{args:?}");
        for permissions in [PermissionMode::Edit, PermissionMode::ReadOnly] {
            for resume in [None, Some("sess")] {
                let args = build_args(&run(permissions, resume))
                    .expect("valid fixture")
                    .join(" ");
                for flag in FORBIDDEN {
                    assert!(
                        !args.contains(flag),
                        "`{flag}` must never be passed: {args}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_successful_run_yields_its_session_message_and_tokens() {
        let stdout = r#"{"type":"thread.started","thread_id":"019ff122-4d61-7323-a217-843ddfe5932c"}
{"type":"turn.started"}
{"type":"item.started","item":{"id":"item_0","type":"command_execution"}}
{"type":"item.completed","item":{"id":"item_0","type":"command_execution"}}
{"type":"item.completed","item":{"id":"item_1","type":"agent_message","text":"hi"}}
{"type":"turn.completed","usage":{"input_tokens":27707,"cached_input_tokens":22016,"cache_write_input_tokens":0,"output_tokens":102,"reasoning_output_tokens":0}}"#;
        let out = output(0, stdout, "some tracing noise");
        let outcome = parse_output(&out);

        assert_eq!(outcome.status, OutcomeStatus::Completed);
        assert_eq!(outcome.duration, out.duration);
        assert_eq!(
            outcome.session_id.as_deref(),
            Some("019ff122-4d61-7323-a217-843ddfe5932c"),
            "the thread id is what `exec resume` takes"
        );
        assert_eq!(outcome.detail.as_deref(), Some("hi"));

        let usage = outcome.usage.expect("usage");
        assert_eq!(usage.input_tokens, Some(27707));
        assert_eq!(usage.output_tokens, Some(102));
        assert_eq!(usage.cache_read_input_tokens, Some(22016));
        assert_eq!(usage.num_turns, Some(1));
        assert_eq!(outcome.cost_usd, None);
    }

    #[test]
    fn several_turns_are_summed_rather_than_last_wins() {
        let stdout = r#"{"type":"turn.completed","usage":{"input_tokens":10,"output_tokens":2,"reasoning_output_tokens":1}}
{"type":"turn.completed","usage":{"input_tokens":30,"output_tokens":5,"reasoning_output_tokens":4}}"#;
        let usage = parse_output(&output(0, stdout, "")).usage.expect("usage");
        assert_eq!(usage.input_tokens, Some(40));
        assert_eq!(usage.output_tokens, Some(7));
        assert_eq!(usage.reasoning_output_tokens, Some(5));
        assert_eq!(usage.num_turns, Some(2));
    }

    #[test]
    fn an_unauthenticated_run_is_an_agent_error_not_an_exhausted_pool() {
        let stdout = r#"{"type":"thread.started","thread_id":"t1"}
{"type":"error","message":"Reconnecting... 2/5 (unexpected status 401 Unauthorized: Missing bearer or basic authentication in header)"}"#;
        let outcome = parse_output(&output(101, stdout, "ERROR codex_api::endpoint: 401"));
        assert_eq!(outcome.status, OutcomeStatus::AgentError);
        assert!(
            outcome.detail.as_deref().is_some_and(|d| d.contains("401")),
            "{:?}",
            outcome.detail
        );
    }

    #[test]
    fn a_rate_limited_failure_is_told_apart_from_an_ordinary_one() {
        let stdout =
            r#"{"type":"error","message":"You have hit your usage limit for this window"}"#;
        assert_eq!(
            parse_output(&output(1, stdout, "")).status,
            OutcomeStatus::RateLimited
        );
        let stdout = r#"{"type":"error","message":"the file could not be written"}"#;
        assert_eq!(
            parse_output(&output(1, stdout, "")).status,
            OutcomeStatus::AgentError
        );
    }

    #[test]
    fn junk_on_stdout_never_fails_an_attempt() {
        let stdout = "Reading additional input from stdin...\n\
                      {\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"ok\"}}\n\
                      {not json at all";
        let outcome = parse_output(&output(0, stdout, ""));
        assert_eq!(outcome.status, OutcomeStatus::Completed);
        assert_eq!(outcome.detail.as_deref(), Some("ok"));
    }

    #[test]
    fn a_notice_about_an_older_switch_name_changes_no_outcome() {
        let notices = r#"{"type":"item.completed","item":{"id":"item_0","type":"error","message":"`[features].connectors` is deprecated. Use `[features].apps` instead."}}
{"type":"item.completed","item":{"id":"item_1","type":"error","message":"`[features].memory_tool` is deprecated. Use `[features].memories` instead."}}"#;
        let message = r#"{"type":"item.completed","item":{"id":"item_2","type":"agent_message","text":"ok"}}"#;
        let outcome = parse_output(&output(0, &format!("{notices}\n{message}"), ""));
        assert_eq!(outcome.status, OutcomeStatus::Completed);
        assert_eq!(outcome.detail.as_deref(), Some("ok"));

        let failure = r#"{"type":"error","message":"the file could not be written"}"#;
        let outcome = parse_output(&output(1, &format!("{notices}\n{failure}"), ""));
        assert_eq!(outcome.status, OutcomeStatus::AgentError);
        assert_eq!(
            outcome.detail.as_deref(),
            Some("the file could not be written")
        );
    }

    const API_KEY_LOGIN: &str = "Logged in using an API key - sk-***\n";

    #[test]
    fn signed_out_is_never_read_as_signed_in() {
        let signed_out = parse_login_status(&output(0, "Not logged in\n", ""));
        assert_eq!(signed_out.auth, AuthState::NotAuthenticated);
        assert_eq!(signed_out.shape, None);

        let signed_in = parse_login_status(&output(0, "Logged in using ChatGPT\n", ""));
        assert_eq!(signed_in.auth, AuthState::Authenticated);
        assert_eq!(
            signed_in.shape,
            Some(PoolKind::SubscriptionWindow),
            "a ChatGPT plan is a window, not metered dollars"
        );

        let by_key = parse_login_status(&output(0, API_KEY_LOGIN, ""));
        assert_eq!(by_key.auth, AuthState::Authenticated);
        assert_eq!(
            by_key.shape,
            Some(PoolKind::ApiKey),
            "an API key is metered dollars, not a window"
        );
        assert!(
            !by_key
                .notes
                .iter()
                .any(|note| note.contains("default") || note.contains("sk-")),
            "the kind was detected, and no note repeats the key: {:?}",
            by_key.notes
        );

        let unnamed = parse_login_status(&output(0, "Logged in\n", ""));
        assert_eq!(unnamed.auth, AuthState::Authenticated);
        assert_eq!(unnamed.shape, None, "no way to pay was named");

        let odd = parse_login_status(&output(0, "something new entirely\n", ""));
        assert_eq!(odd.auth, AuthState::Unknown);
        assert!(!odd.notes.is_empty());
    }

    struct RecordingRunner {
        seen: std::sync::Mutex<Vec<crate::runner::RunnerRequest>>,
    }

    impl RecordingRunner {
        fn new() -> Self {
            Self {
                seen: std::sync::Mutex::new(Vec::new()),
            }
        }

        fn programs(&self) -> Vec<String> {
            self.seen()
                .iter()
                .map(|request| request.command.program.clone())
                .collect()
        }

        fn seen(&self) -> Vec<crate::runner::RunnerRequest> {
            self.seen
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        }

        fn identities(&self) -> Vec<String> {
            self.seen()
                .iter()
                .map(|request| request.invocation.render())
                .collect()
        }
    }

    impl crate::runner::contract::tests::InlineRunner for RecordingRunner {
        fn run_inline(
            &self,
            request: &crate::runner::RunnerRequest,
        ) -> Result<ProcessOutput, crate::runner::RunnerError> {
            self.seen
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(request.clone());
            let args = request.command.args.join(" ");
            if args.contains(CONFIG_PROBE_UNKNOWN_KEY) {
                return Ok(output(
                    2,
                    "",
                    &format!("error: unknown key `{CONFIG_PROBE_UNKNOWN_KEY}` in -c override"),
                ));
            }
            if args.contains("model_reasoning_effort=") {
                return Ok(output(
                    2,
                    "",
                    &format!("error: output schema `{CONFIG_PROBE_SCHEMA_FILE}` does not exist"),
                ));
            }
            if args.contains("--version") {
                return Ok(output(0, "codex-cli 0.9.9\n", ""));
            }
            if args == "exec --help" {
                return Ok(output(0, "--json --sandbox --model -c, --config", ""));
            }
            if args == "exec resume --help" {
                return Ok(output(0, "--json --model -c, --config", ""));
            }
            if args == "debug models" {
                let models: Vec<_> = catalog::known_models(ADAPTER_ID)
                    .into_iter()
                    .map(|slug| {
                        json!({
                            "slug": slug,
                            "supported_reasoning_levels": Effort::ALL
                                .into_iter()
                                .map(|effort| json!({ "effort": effort.to_string() }))
                                .collect::<Vec<_>>(),
                        })
                    })
                    .collect();
                return Ok(output(0, &json!({ "models": models }).to_string(), ""));
            }
            if args == "login status" {
                return Ok(output(0, "Logged in using ChatGPT\n", ""));
            }
            Ok(output(0, "", ""))
        }
    }

    #[test]
    fn the_six_config_parser_probes_are_six_distinct_identities() {
        let runner = RecordingRunner::new();
        let invocation = Invocation::at(if cfg!(windows) {
            r"C:\nowhere\codex.cmd"
        } else {
            "/nowhere/codex"
        });
        validate_effort_config_key(&runner, &invocation, "0.9.9")
            .expect("the scripted CLI satisfies every strict-config validator");

        let identities = runner.identities();
        assert_eq!(
            identities.len(),
            6,
            "two surfaces x {{control, xhigh, max}}: {identities:?}"
        );
        let distinct: BTreeSet<&String> = identities.iter().collect();
        assert_eq!(
            distinct.len(),
            6,
            "six processes carrying {} identities: {identities:?}",
            distinct.len()
        );
        assert!(
            identities
                .iter()
                .all(|id| id.starts_with("p.agent-codex.o")),
            "{identities:?}"
        );

        let resumed = runner
            .seen()
            .iter()
            .filter(|request| request.command.args.iter().any(|arg| arg == "resume"))
            .count();
        assert_eq!(resumed, 3, "three of the six probe the resumed surface");

        let declared: BTreeSet<u32> = probe_ordinal::ALL.into_iter().collect();
        let computed: BTreeSet<u32> = identities
            .iter()
            .map(|id| {
                id.rsplit_once(".o")
                    .and_then(|(_, ordinal)| ordinal.parse::<u32>().ok())
                    .expect("a probe identity ends in its ordinal")
            })
            .collect();
        assert_eq!(computed.len(), 6);
        assert!(
            computed.iter().all(|ordinal| declared.contains(ordinal)),
            "the six computed ordinals must be the six the table reserves: \
             computed {computed:?}, declared {declared:?}"
        );
    }

    #[test]
    fn preflight_starts_exactly_the_processes_the_ordinal_table_declares() {
        let runner = RecordingRunner::new();
        let caps = CodexAdapter
            .probe(&runner)
            .expect("the scripted boundary satisfies every pre-flight validator");
        assert_eq!(runner.identities().len(), 10, "probe's ten processes");
        CodexAdapter
            .discover(&runner, &caps)
            .expect("the scripted boundary answers discovery too");

        let identities = runner.identities();
        assert_eq!(
            identities.len(),
            12,
            "probe's ten and discovery's two: {identities:?}"
        );
        let distinct: BTreeSet<&String> = identities.iter().collect();
        assert_eq!(
            distinct.len(),
            identities.len(),
            "two pre-flight processes shared one identity: {identities:?}"
        );

        let declared: BTreeSet<u32> = probe_ordinal::ALL.into_iter().collect();
        let used: BTreeSet<u32> = identities
            .iter()
            .map(|id| {
                id.rsplit_once(".o")
                    .and_then(|(_, ordinal)| ordinal.parse().ok())
                    .expect("a probe identity ends in its ordinal")
            })
            .collect();
        assert_eq!(
            used, declared,
            "the ordinals pre-flight used and the ordinals the table declares differ"
        );
    }

    #[test]
    fn every_preflight_process_names_the_cli_at_whichever_boundary_is_asked() {
        let first = RecordingRunner::new();
        let second = RecordingRunner::new();
        let caps = CodexAdapter.probe(&first).expect("first boundary");
        CodexAdapter
            .discover(&first, &caps)
            .expect("first boundary discovery");
        let caps = CodexAdapter.probe(&second).expect("second boundary");
        CodexAdapter
            .discover(&second, &caps)
            .expect("second boundary discovery");

        let programs = first.programs();
        assert_eq!(programs.len(), 12);
        assert!(
            programs.iter().all(|program| program == "codex"),
            "a pre-flight process carried something other than the bare CLI name: {programs:?}"
        );
        assert_eq!(
            programs,
            second.programs(),
            "the second boundary in this process was asked something different from the first"
        );
    }

    struct ApiKeyRunner(RecordingRunner);

    impl crate::runner::contract::tests::InlineRunner for ApiKeyRunner {
        fn run_inline(
            &self,
            request: &crate::runner::RunnerRequest,
        ) -> Result<ProcessOutput, crate::runner::RunnerError> {
            if request.command.args == ["login", "status"] {
                return Ok(output(0, API_KEY_LOGIN, ""));
            }
            crate::runner::contract::tests::InlineRunner::run_inline(&self.0, request)
        }
    }

    struct ApiKeyCodex(ApiKeyRunner);

    impl AgentAdapter for ApiKeyCodex {
        fn id(&self) -> &'static str {
            CodexAdapter.id()
        }

        fn probe(&self, _runner: &dyn Runner) -> Result<Caps, UpstrokeError> {
            CodexAdapter.probe(&self.0)
        }

        fn discover(&self, _runner: &dyn Runner, caps: &Caps) -> Result<Discovery, UpstrokeError> {
            CodexAdapter.discover(&self.0, caps)
        }

        fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
            CodexAdapter.build(run)
        }

        fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
            CodexAdapter.parse(out)
        }
    }

    impl AdapterSource for ApiKeyCodex {
        fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
            (id == ADAPTER_ID).then_some(self)
        }
    }

    struct ListingRunner {
        list: String,
        cut_off: bool,
    }

    impl crate::runner::contract::tests::InlineRunner for ListingRunner {
        fn run_inline(
            &self,
            request: &crate::runner::RunnerRequest,
        ) -> Result<ProcessOutput, crate::runner::RunnerError> {
            if request.command.args == ["debug", "models"] {
                let mut listed = output(0, &self.list, "");
                listed.output_limited = self.cut_off;
                return Ok(listed);
            }
            crate::runner::contract::tests::InlineRunner::run_inline(
                &RecordingRunner::new(),
                request,
            )
        }
    }

    const EVERY_LEVEL: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

    #[test]
    fn the_probe_reports_every_listed_model_with_its_efforts_and_retirement() {
        let upgraded = |slug: &str, upgrade: Value| {
            let mut model = model_json(slug, &["high"]);
            model["upgrade"] = upgrade;
            model
        };
        let mut hidden = model_json("gpt-5.4-hidden", &["medium"]);
        hidden["visibility"] = json!("hide");

        let mut models: Vec<Value> = catalog::known_models(ADAPTER_ID)
            .into_iter()
            .map(|slug| model_json(slug, &EVERY_LEVEL))
            .collect();
        models.extend([
            hidden,
            model_json("GPT-5.4.Levels", &["low", "ultra", "high", "low"]),
            upgraded(
                "gpt-5.4-retired",
                json!({
                    "model": "gpt-6-astra",
                    "retirement_at": "2026-12-01T02:00:00+02:00",
                }),
            ),
            upgraded("gpt-5.4-no-time", json!({ "model": "gpt-6-astra" })),
            upgraded("gpt-5.4-null", Value::Null),
            upgraded("gpt-5.4-other-form", json!("gpt-6-astra")),
            model_json("gpt-5.4-hidden", &[]),
        ]);
        let list = json!({ "models": models, "fetched_by": "an unknown field" }).to_string();

        let entry = |name: &str, efforts: &[Effort], retirement_at: Option<&str>| ListedModel {
            name: name.to_owned(),
            efforts: efforts.to_vec(),
            retirement_at: retirement_at.map(str::to_owned),
        };
        let mut expected: Vec<ListedModel> = catalog::known_models(ADAPTER_ID)
            .into_iter()
            .map(|slug| entry(slug, &Effort::ALL, None))
            .collect();
        expected.extend([
            entry("gpt-5.4-hidden", &[Effort::Medium], None),
            entry("GPT-5.4.Levels", &[Effort::Low, Effort::High], None),
            entry(
                "gpt-5.4-retired",
                &[Effort::High],
                Some("2026-12-01T02:00:00+02:00"),
            ),
            entry("gpt-5.4-no-time", &[Effort::High], None),
            entry("gpt-5.4-null", &[Effort::High], None),
            entry("gpt-5.4-other-form", &[Effort::High], None),
            entry("gpt-5.4-hidden", &[], None),
        ]);

        let caps = CodexAdapter
            .probe(&ListingRunner {
                list,
                cut_off: false,
            })
            .expect("a list that can be read passes the probe");
        assert_eq!(caps.models, Some(expected));
    }

    #[test]
    fn a_cut_off_or_malformed_model_list_is_no_evidence() {
        let probe =
            |list: String, cut_off: bool| CodexAdapter.probe(&ListingRunner { list, cut_off });
        let whole = debug_models_json(&EVERY_LEVEL);
        probe(whole.clone(), false).expect("the whole list passes the probe");

        let error = probe(whole.clone(), true)
            .expect_err("a list cut off at the size limit proves nothing about a missing model")
            .to_string();
        assert!(error.contains("debug models"), "{error}");
        assert!(error.contains("output limit"), "{error}");

        let half = whole
            .get(..whole.len() / 2)
            .expect("the list is ASCII")
            .to_owned();
        let mut nameless: Vec<Value> = catalog::known_models(ADAPTER_ID)
            .into_iter()
            .map(|slug| model_json(slug, &EVERY_LEVEL))
            .collect();
        nameless.push(json!({ "supported_reasoning_levels": [] }));
        for (defect, list) in [
            ("cut in the middle", half),
            ("no `models`", json!({ "data": [] }).to_string()),
            ("an entry without a name", catalog_json(nameless)),
        ] {
            let error = probe(list, false).expect_err(defect).to_string();
            assert!(error.contains("unreadable catalog"), "{defect}: {error}");
        }
    }

    #[test]
    fn connect_writes_the_kind_api_key_for_a_codex_login_by_api_key() {
        let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "codex-api-key")
            .expect("acquire an isolated pools directory");
        let path = tree.path().join("pools.toml");
        let report = crate::connect::run_with(
            &crate::connect::ConnectOptions {
                pools_path: Some(path.clone()),
                force: false,
            },
            &ApiKeyCodex(ApiKeyRunner(RecordingRunner::new())),
            [ADAPTER_ID],
        )
        .expect("connect runs");
        assert_eq!(report.outcome, crate::connect::Wrote::Written);

        let written = std::fs::read_to_string(&path).expect("the written pools file");
        let parsed: toml::Table = toml::from_str(&written).expect("the written file parses");
        let kind = parsed
            .get("pools")
            .and_then(|pools| pools.get("codex"))
            .and_then(|pool| pool.get("kind"))
            .and_then(toml::Value::as_str);
        assert_eq!(kind, Some("api-key"), "{written}");
        for wrong in ["subscription-window", "kind below is a default"] {
            assert!(!written.contains(wrong), "{wrong:?} in:\n{written}");
        }
    }

    #[test]
    fn every_preflight_process_has_its_own_ordinal() {
        use std::collections::BTreeSet;

        let ordinals: BTreeSet<u32> = probe_ordinal::ALL.into_iter().collect();
        assert_eq!(
            ordinals.len(),
            12,
            "`--version`, two `--help` surfaces, six strict-config parser probes, `debug models`, `login status`, and discovery's `debug models` — 12 processes, 12 identities"
        );
        assert_eq!(probe_ordinal::ALL.len(), 12);

        let ids: BTreeSet<String> = probe_ordinal::ALL
            .into_iter()
            .map(|ordinal| {
                crate::runner::InvocationId::probe(
                    crate::runner::ProbeTarget::Agent(crate::runner::AgentId::new(ADAPTER_ID)),
                    ordinal,
                )
                .expect("the adapter id survives an invocation identity")
                .render()
            })
            .collect();
        assert_eq!(ids.len(), 12);
        assert!(
            ids.iter().all(|id| id.starts_with("p.agent-codex.o")),
            "the probe form, naming this agent: {ids:?}"
        );
    }
    #[test]
    fn probe_against_real_binary_when_present() {
        if crate::util::find_program(CLI).is_none() {
            eprintln!("codex not on PATH; skipping live probe");
            return;
        }
        let caps = CodexAdapter
            .probe(&crate::runner::host::HostRunner::new())
            .expect("probe should succeed");
        assert!(caps.json_output);
        assert!(caps.session_resume);
        assert!(caps.model_list);
        assert!(!caps.version.is_empty());
    }
}
