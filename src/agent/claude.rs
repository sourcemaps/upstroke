// LEGACY-EFFECT: this module is in the frozen legacy section of
// `effects/allowlist.toml`, which carries its justification.
#![allow(clippy::disallowed_methods, clippy::disallowed_macros)]

mod output;
mod probe;

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};

use self::output::{parse_auth_status, parse_output};
use self::probe::{checked_help, validate_help};
use super::bin::{self, Invocation};
use super::proc::ProcessOutput;
use super::{AgentAdapter, Caps, Discovery, TaskRun, probe_request};
use crate::error::UpstrokeError;
use crate::ir::{Effort, Outcome, PermissionMode, WorkerProfile};
use crate::runner::{CommandSpec, Runner};
use crate::util;

pub const ADAPTER_ID: &str = "claude-code";

const PROBE_TIMEOUT: Duration = Duration::from_secs(60);

mod probe_ordinal {
    pub const VERSION: u32 = 0;
    pub const HELP: u32 = 1;
    pub const AUTH_STATUS: u32 = 2;
    #[cfg(test)]
    pub const ALL: [u32; 3] = [VERSION, HELP, AUTH_STATUS];
}

pub struct ClaudeCodeAdapter;

impl AgentAdapter for ClaudeCodeAdapter {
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

        let help = runner.run_blocking(&probe_request(
            ADAPTER_ID,
            invocation.spec(&["--help".to_owned()])?,
            probe_ordinal::HELP,
            PROBE_TIMEOUT,
        )?)?;
        let help_text = checked_help(&invocation.display(), &help)?;
        validate_help(&version, &help_text)?;
        let has = |flag: &str| super::advertises_flag(&help_text, flag);
        Ok(Caps {
            version,
            json_output: has("--output-format"),
            session_resume: has("--resume"),
            cost_reporting: true,
            read_only_mode: true,
            acp: has("--acp"),
            model_list: has("--list-models"),
            models: None,
        })
    }

    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        cli().spec(&build_args(run))
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        Ok(parse_output(out))
    }

    fn discover(&self, runner: &dyn Runner, _caps: &Caps) -> Result<Discovery, UpstrokeError> {
        let invocation = cli();
        let args: Vec<String> = settings_isolation()
            .into_iter()
            .chain(["auth", "status", "--json"].map(str::to_owned))
            .collect();
        let out = runner
            .run_blocking(&probe_request(
                ADAPTER_ID,
                invocation.spec(&args)?,
                probe_ordinal::AUTH_STATUS,
                PROBE_TIMEOUT,
            )?)
            .map_err(|cause| {
                bin::boundary_refused(CLI, INSTALL_HINT, &UpstrokeError::from(cause))
            })?;
        let mut discovery = parse_auth_status(&out);
        discovery.notes.push(
            "this CLI offers no non-interactive model listing, so the roster for this agent is \
             the catalog shipped with upstroke, not something confirmed here"
                .to_owned(),
        );
        Ok(discovery)
    }

    fn materialize_permissions(
        &self,
        profile: &WorkerProfile,
        gate_cmds: &[String],
        dir: &std::path::Path,
        stem: &str,
    ) -> Result<Option<PathBuf>, UpstrokeError> {
        let path = dir.join(format!("{stem}.json"));
        util::write_json(&path, &permission_settings(profile, gate_cmds))?;
        Ok(Some(path))
    }
}

fn settings_isolation() -> [String; 2] {
    ["--setting-sources".to_owned(), String::new()]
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

pub fn build_args(run: &TaskRun) -> Vec<String> {
    let mut args = vec![
        "-p".to_owned(),
        "--output-format".to_owned(),
        "json".to_owned(),
        "--model".to_owned(),
        run.profile.model.clone(),
        "--permission-mode".to_owned(),
        "dontAsk".to_owned(),
    ];
    args.extend(settings_isolation());
    if let Some(effort) = run.profile.effort {
        args.push("--effort".to_owned());
        args.push(effort_flag(effort).to_owned());
    }
    if let Some(turns) = run.profile.max_turns {
        args.push("--max-turns".to_owned());
        args.push(turns.to_string());
    }
    if let Some(session) = &run.resume_session {
        args.push("--resume".to_owned());
        args.push(session.clone());
    }
    if let Some(settings) = &run.settings_path {
        args.push("--settings".to_owned());
        args.push(settings.to_string_lossy().into_owned());
    }
    args.extend(run.profile.extra_args.iter().cloned());
    args
}

pub fn permission_settings(profile: &WorkerProfile, gate_cmds: &[String]) -> Value {
    let mut allow: Vec<String> = match profile.permissions {
        PermissionMode::Edit => ["Read", "Glob", "Grep", "Edit", "Write", "NotebookEdit"]
            .map(str::to_owned)
            .to_vec(),
        PermissionMode::ReadOnly => ["Read", "Glob", "Grep"].map(str::to_owned).to_vec(),
    };
    if profile.permissions == PermissionMode::Edit {
        for gate in gate_cmds {
            allow.push(format!("Bash({gate})"));
        }
    }
    json!({
        "permissions": {
            "allow": allow,
            "deny": [
                "WebFetch",
                "WebSearch",
                "Bash(curl:*)",
                "Bash(wget:*)",
                "Write(.claude/**)",
                "Edit(.claude/**)",
                "Write(**/.claude/**)",
                "Edit(**/.claude/**)",
                "Write(.git/**)",
                "Edit(.git/**)",
                "Write(.upstroke/**)",
                "Edit(.upstroke/**)",
                "Write(**/.upstroke/**)",
                "Edit(**/.upstroke/**)",
                "Read(.upstroke/**)",
                "Read(**/.upstroke/**)",
            ],
        },
        "autoMemoryEnabled": false,
        "env": {
            "CLAUDE_CODE_DISABLE_AUTO_MEMORY": "1",
        },
    })
}

pub(crate) const CLI: &str = "claude";

const INSTALL_HINT: &str = "Install Claude Code there, or select a different agent.";

fn cli() -> Invocation {
    Invocation::named(CLI)
}

#[cfg(test)]
use super::AuthState;
#[cfg(test)]
use crate::capacity::PoolKind;
#[cfg(test)]
use crate::ir::OutcomeStatus;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::PermissionMode;

    fn profile(permissions: PermissionMode) -> WorkerProfile {
        WorkerProfile {
            name: "impl-mid".to_owned(),
            agent: ADAPTER_ID.to_owned(),
            model: "claude-sonnet-5".to_owned(),
            pool: "claude-max".to_owned(),
            permissions,
            effort: Some(crate::ir::Effort::Medium),
            max_turns: Some(30),
            extra_args: Vec::new(),
        }
    }

    fn task_run() -> TaskRun {
        TaskRun {
            prompt: "Do the thing.".to_owned(),
            profile: profile(PermissionMode::Edit),
            workspace: PathBuf::from("."),
            gate_cmds: Vec::new(),
            resume_session: None,
            settings_path: None,
        }
    }

    fn output(code: Option<i32>, stdout: &str, stderr: &str) -> ProcessOutput {
        ProcessOutput {
            code,
            stdout: stdout.to_owned(),
            stderr: stderr.to_owned(),
            duration: Duration::from_secs(1),
            timed_out: false,
            output_limited: false,
        }
    }

    #[test]
    fn build_args_cover_the_headless_contract() {
        let args = build_args(&task_run());
        let joined = args.join(" ");
        assert!(joined.starts_with("-p --output-format json --model claude-sonnet-5"));
        assert!(joined.contains("--effort medium"));
        assert!(joined.contains("--max-turns 30"));
        assert!(!joined.contains("--resume"));
        assert!(!joined.contains("dangerously"), "never the skip-all flag");
    }

    #[test]
    fn every_effort_has_the_exact_cli_spelling_in_build_args() {
        let expected = [
            (Effort::Low, "low"),
            (Effort::Medium, "medium"),
            (Effort::High, "high"),
            (Effort::XHigh, "xhigh"),
            (Effort::Max, "max"),
        ];
        for (effort, spelling) in expected {
            assert_eq!(effort_flag(effort), spelling);
            let mut run = task_run();
            run.profile.effort = Some(effort);
            let args = build_args(&run);
            let at = args
                .iter()
                .position(|arg| arg == "--effort")
                .expect("effort flag");
            assert_eq!(args.get(at + 1).map(String::as_str), Some(spelling));
        }
    }

    #[test]
    fn help_validation_requires_every_shared_effort_level() {
        let help = "-p --output-format --model --settings --setting-sources \
                    --permission-mode\n  --effort <level> (low, medium, high, xhigh, max)\n";
        validate_help("2.1.226", help).expect("full shared vocabulary");

        let no_print = "--output-format --model --settings --setting-sources \
                        --permission-mode\n  --effort <level> (low, medium, high, xhigh, max)\n";
        let error = validate_help("2.1.226", no_print)
            .expect_err("--permission-mode must not masquerade as -p")
            .to_string();
        assert!(error.contains("-p"), "{error}");

        for (missing, narrowed) in [
            ("xhigh", "low, medium, high, max"),
            ("max", "low, medium, high, xhigh"),
        ] {
            let help = format!(
                "-p --output-format --model --settings --setting-sources --permission-mode\n  \
                 --effort <level> ({narrowed})\n"
            );
            let error = validate_help("2.1.226", &help).expect_err("narrow enum must refuse");
            let message = error.to_string();
            assert!(message.contains(missing), "{message}");
            assert!(message.contains("2.1.226"), "{message}");
        }
    }

    #[test]
    fn unreadable_help_is_a_preflight_refusal() {
        let mut timed_out = output(Some(0), "full help", "");
        timed_out.timed_out = true;
        assert!(
            checked_help("claude", &timed_out)
                .expect_err("timeout")
                .to_string()
                .contains("could not be verified")
        );

        let failed = output(Some(2), "", "bad option");
        assert!(
            checked_help("claude", &failed)
                .expect_err("nonzero")
                .to_string()
                .contains("bad option")
        );

        let empty = output(Some(0), "", "");
        assert!(
            checked_help("claude", &empty)
                .expect_err("empty")
                .to_string()
                .contains("no output")
        );
    }

    #[test]
    fn resume_settings_and_extra_args_are_appended() {
        let mut run = task_run();
        run.resume_session = Some("sess-123".to_owned());
        run.settings_path = Some(PathBuf::from("run-settings.json"));
        run.profile.extra_args = vec!["--verbose".to_owned()];
        let joined = build_args(&run).join(" ");
        assert!(joined.contains("--resume sess-123"));
        assert!(joined.contains("--settings run-settings.json"));
        assert!(joined.ends_with("--verbose"));
    }

    #[test]
    fn edit_settings_allow_file_tools_and_exact_gates_only() {
        let gates = vec![
            "cargo check --all-targets".to_owned(),
            "cargo test".to_owned(),
        ];
        let settings = permission_settings(&profile(PermissionMode::Edit), &gates);
        let allow = settings["permissions"]["allow"]
            .as_array()
            .expect("allow list");
        let allow: Vec<&str> = allow.iter().filter_map(Value::as_str).collect();
        assert!(allow.contains(&"Edit"));
        assert!(allow.contains(&"Bash(cargo test)"));
        assert!(!allow.iter().any(|a| a == &"Bash"), "no blanket shell");
        let deny = settings["permissions"]["deny"].to_string();
        assert!(deny.contains("WebFetch"), "no network tools: {deny}");
    }

    #[test]
    fn no_profile_may_write_to_the_run_record() {
        for permissions in [PermissionMode::Edit, PermissionMode::ReadOnly] {
            let settings = permission_settings(&profile(permissions), &["cargo test".to_owned()]);
            let deny = settings["permissions"]["deny"].to_string();
            for rule in [
                "Write(.upstroke/**)",
                "Edit(.upstroke/**)",
                "Write(**/.upstroke/**)",
                "Edit(**/.upstroke/**)",
            ] {
                assert!(
                    deny.contains(rule),
                    "{permissions:?} is missing {rule}: {deny}"
                );
            }
            assert!(deny.contains("Read(.upstroke/**)"), "{deny}");
        }
    }

    #[test]
    fn readonly_settings_have_no_edit_or_bash() {
        let gates = vec!["cargo test".to_owned()];
        let settings = permission_settings(&profile(PermissionMode::ReadOnly), &gates);
        let rendered = settings["permissions"]["allow"].to_string();
        assert!(rendered.contains("Read"));
        assert!(!rendered.contains("Edit"));
        assert!(
            !rendered.contains("Bash"),
            "reviewers run nothing: {rendered}"
        );
    }

    #[test]
    fn successful_json_parses_to_completed() {
        let stdout = r#"{"type":"result","subtype":"success","is_error":false,
            "result":"done","session_id":"abc-123","total_cost_usd":0.42,
            "num_turns":6,"usage":{"input_tokens":1200,"output_tokens":300,
            "cache_read_input_tokens":9000}}"#;
        let out = output(Some(0), stdout, "");
        let outcome = parse_output(&out);
        assert_eq!(outcome.status, OutcomeStatus::Completed);
        assert_eq!(outcome.duration, out.duration);
        assert_eq!(outcome.session_id.as_deref(), Some("abc-123"));
        assert_eq!(outcome.cost_usd, Some(0.42));
        let usage = outcome.usage.expect("usage");
        assert_eq!(usage.input_tokens, Some(1200));
        assert_eq!(usage.cache_read_input_tokens, Some(9000));
        assert_eq!(usage.num_turns, Some(6));
        assert!(outcome.diff.is_empty(), "diff is engine-owned");
        assert_eq!(
            outcome.detail.as_deref(),
            Some("done"),
            "the final message must survive on the success path — the reviewer's \
             verdict travels in it"
        );
    }

    #[test]
    fn error_json_and_garbage_degrade_to_agent_error() {
        let stdout =
            r#"{"type":"result","subtype":"error_max_turns","is_error":true,"session_id":"s1"}"#;
        let outcome = parse_output(&output(Some(0), stdout, ""));
        assert_eq!(outcome.status, OutcomeStatus::AgentError);
        assert_eq!(
            outcome.session_id.as_deref(),
            Some("s1"),
            "session survives for resume"
        );

        let outcome = parse_output(&output(Some(0), "not json at all", ""));
        assert_eq!(outcome.status, OutcomeStatus::AgentError);

        let outcome = parse_output(&output(Some(2), "", "boom"));
        assert_eq!(outcome.status, OutcomeStatus::AgentError);
    }

    #[test]
    fn rate_limit_signals_win_over_exit_codes() {
        let outcome = parse_output(&output(Some(1), "", "Claude AI usage limit reached|1723"));
        assert_eq!(outcome.status, OutcomeStatus::RateLimited);

        let stdout = r#"{"type":"result","is_error":true,"result":"5-hour rate limit hit"}"#;
        let outcome = parse_output(&output(Some(0), stdout, ""));
        assert_eq!(outcome.status, OutcomeStatus::RateLimited);
    }

    #[test]
    fn shipped_subscription_limit_phrasings_are_detected() {
        for phrase in [
            "5-hour limit reached ∙ resets 6pm",
            "Weekly limit reached",
            "Session limit reached",
            "API error: rate_limit_error",
            "quota exceeded",
        ] {
            let stdout = format!(
                r#"{{"type":"result","is_error":true,"result":"{}"}}"#,
                phrase.replace('"', "")
            );
            assert_eq!(
                parse_output(&output(Some(1), &stdout, "")).status,
                OutcomeStatus::RateLimited,
                "phrase should signal a rate limit: {phrase}"
            );
        }
    }

    #[test]
    fn a_successful_task_about_rate_limits_is_not_rate_limited() {
        let stdout = r#"{"type":"result","subtype":"success","is_error":false,
            "result":"Added backoff handling for HTTP 429 rate limit responses.",
            "session_id":"s1","total_cost_usd":0.2}"#;
        let outcome = parse_output(&output(Some(0), stdout, ""));
        assert_eq!(outcome.status, OutcomeStatus::Completed);
    }

    #[test]
    fn a_failed_attempt_whose_result_says_you_hit_your_limit_is_rate_limited() {
        let stdout = r#"{"type":"result","is_error":true,
            "result":"You've hit your 5-hour limit · resets 5:30am (UTC)","session_id":"s1"}"#;
        let outcome = parse_output(&output(Some(1), stdout, ""));
        assert_eq!(outcome.status, OutcomeStatus::RateLimited);
        assert_eq!(
            outcome.detail.as_deref(),
            Some("You've hit your 5-hour limit · resets 5:30am (UTC)")
        );
    }

    #[test]
    fn you_hit_your_limit_on_stderr_is_rate_limited() {
        let stderr = "You've hit your 5-hour limit · resets 5:30am (UTC)";
        let outcome = parse_output(&output(Some(1), "", stderr));
        assert_eq!(outcome.status, OutcomeStatus::RateLimited);
    }

    #[test]
    fn a_failed_attempt_whose_result_says_you_hit_your_context_window_limit_is_an_agent_error() {
        let stdout = r#"{"type":"result","is_error":true,
            "result":"You've hit your context-window limit; shorten the prompt","session_id":"s1"}"#;
        let outcome = parse_output(&output(Some(1), stdout, ""));
        assert_eq!(outcome.status, OutcomeStatus::AgentError);
        assert_eq!(
            outcome.detail.as_deref(),
            Some("You've hit your context-window limit; shorten the prompt")
        );
    }

    #[test]
    fn a_successful_task_about_hitting_a_limit_is_not_rate_limited() {
        let stdout = r#"{"type":"result","subtype":"success","is_error":false,
            "result":"Handled the case where you've hit your 5-hour limit.",
            "session_id":"s1","total_cost_usd":0.2}"#;
        let outcome = parse_output(&output(Some(0), stdout, ""));
        assert_eq!(outcome.status, OutcomeStatus::Completed);
    }

    #[test]
    fn json_error_failures_carry_a_reportable_detail() {
        let stdout = r#"{"type":"result","subtype":"error_max_turns","is_error":true,
            "session_id":"s1","result":"Reached the maximum number of turns."}"#;
        let outcome = parse_output(&output(Some(0), stdout, ""));
        assert_eq!(outcome.status, OutcomeStatus::AgentError);
        assert_eq!(
            outcome.detail.as_deref(),
            Some("Reached the maximum number of turns."),
            "the engine has something to show without opening the transcript"
        );

        let stdout = r#"{"is_error":true,"subtype":"error_during_execution"}"#;
        let outcome = parse_output(&output(Some(0), stdout, ""));
        assert_eq!(outcome.detail.as_deref(), Some("error_during_execution"));
        let outcome = parse_output(&output(Some(2), "", "spawn failed"));
        assert_eq!(outcome.detail.as_deref(), Some("spawn failed"));
    }

    #[test]
    fn headless_args_pin_the_sandbox() {
        let joined = build_args(&task_run()).join(" ");
        assert!(
            joined.contains("--permission-mode dontAsk"),
            "unattended runs must deny rather than wait: {joined}"
        );
        assert!(
            joined.contains("--setting-sources "),
            "external settings must not widen the sandbox: {joined}"
        );
        let args = build_args(&task_run());
        let index = args
            .iter()
            .position(|a| a == "--setting-sources")
            .expect("flag");
        assert_eq!(args[index + 1], "", "empty list loads no external sources");
    }

    struct AuthStatusRecorder {
        seen: std::sync::Mutex<Vec<crate::runner::RunnerRequest>>,
    }

    impl crate::runner::contract::tests::InlineRunner for AuthStatusRecorder {
        fn run_inline(
            &self,
            request: &crate::runner::RunnerRequest,
        ) -> Result<ProcessOutput, crate::runner::RunnerError> {
            self.seen
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(request.clone());
            Ok(output(
                Some(0),
                r#"{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty"}"#,
                "",
            ))
        }
    }

    #[test]
    fn discovery_asks_with_exactly_the_settings_arguments_a_worker_is_given() {
        let caps = Caps {
            version: "2.1.226".to_owned(),
            json_output: true,
            session_resume: true,
            cost_reporting: true,
            read_only_mode: true,
            acp: false,
            model_list: false,
            models: None,
        };
        for permissions in [PermissionMode::Edit, PermissionMode::ReadOnly] {
            let mut run = task_run();
            run.profile = profile(permissions);
            run.settings_path = Some(PathBuf::from("run-settings.json"));
            let worker = build_args(&run);
            let at = worker
                .iter()
                .position(|arg| arg == "--setting-sources")
                .expect("the worker's settings-sources flag");
            let isolation = worker.get(at..at + 2).expect("the flag and its value");

            let recorder = AuthStatusRecorder {
                seen: std::sync::Mutex::new(Vec::new()),
            };
            ClaudeCodeAdapter
                .discover(&recorder, &caps)
                .expect("a discovery that answered");
            let seen = recorder
                .seen
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            assert_eq!(seen.len(), 1, "one process: {seen:?}");
            let asked = &seen[0].command.args;
            assert!(
                asked.starts_with(isolation),
                "{permissions:?}: discovery begins with the worker's {isolation:?}: {asked:?}"
            );
            assert_eq!(
                asked[isolation.len()..],
                ["auth", "status", "--json"],
                "{permissions:?}: then the subcommand, and nothing else: {asked:?}"
            );
            assert!(
                worker.iter().any(|arg| arg == "--settings")
                    && !asked.iter().any(|arg| arg == "--settings"),
                "{permissions:?}: the worker's per-run `--settings` is not passed: {asked:?}"
            );
        }
    }

    #[test]
    fn permission_settings_carry_no_top_level_key_but_these_three() {
        for permissions in [PermissionMode::Edit, PermissionMode::ReadOnly] {
            let settings = permission_settings(&profile(permissions), &["cargo test".to_owned()]);
            let mut keys: Vec<&str> = settings
                .as_object()
                .expect("a settings object")
                .keys()
                .map(String::as_str)
                .collect();
            keys.sort_unstable();
            assert_eq!(
                keys,
                ["autoMemoryEnabled", "env", "permissions"],
                "{permissions:?}: the per-run settings carry no credential: {settings}"
            );
            assert_eq!(
                settings["env"],
                json!({"CLAUDE_CODE_DISABLE_AUTO_MEMORY": "1"}),
                "{permissions:?}: the per-run settings set this one variable and no other: \
                 {settings}"
            );
        }
    }

    #[test]
    fn no_attempt_shares_claude_codes_auto_memory_with_another() {
        let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "claude-memory")
            .expect("a scratch directory for the settings files");
        let mut failures: Vec<String> = Vec::new();
        for (role, permissions, gates) in [
            (
                "worker",
                PermissionMode::Edit,
                vec!["cargo test".to_owned()],
            ),
            ("reviewer", PermissionMode::ReadOnly, Vec::new()),
        ] {
            let profile = profile(permissions);
            let path = ClaudeCodeAdapter
                .materialize_permissions(&profile, &gates, tree.path(), role)
                .expect("the settings file is written")
                .expect("this adapter has a settings file");
            let text = std::fs::read_to_string(&path).expect("read the settings file");
            let written: Value = serde_json::from_str(&text).expect("the settings file is JSON");
            if written["autoMemoryEnabled"] != json!(false) {
                failures.push(format!(
                    "{role}: `autoMemoryEnabled` is not false: {written}"
                ));
            }
            if written["env"]["CLAUDE_CODE_DISABLE_AUTO_MEMORY"] != json!("1") {
                failures.push(format!(
                    "{role}: `CLAUDE_CODE_DISABLE_AUTO_MEMORY` is not the string 1, so an \
                     exported 0 turns the memory back on: {written}"
                ));
            }

            let expected = path.to_string_lossy().into_owned();
            for (start, resume_session) in [("fresh", None), ("resumed", Some("sess-123"))] {
                let mut run = task_run();
                run.profile = profile.clone();
                run.gate_cmds = gates.clone();
                run.resume_session = resume_session.map(str::to_owned);
                run.settings_path = Some(path.clone());
                let args = ClaudeCodeAdapter.build(&run).expect("a command").args;
                let passed: Vec<Option<&String>> = args
                    .iter()
                    .enumerate()
                    .filter(|(_, arg)| *arg == "--settings")
                    .map(|(at, _)| args.get(at + 1))
                    .collect();
                if passed != [Some(&expected)] {
                    failures.push(format!(
                        "{role}, {start}: `--settings {expected}` is not passed exactly once: \
                         {args:?}"
                    ));
                }
            }
        }
        assert!(
            failures.is_empty(),
            "Claude Code's auto memory is on for these attempts, so a note a worker saves is \
             given to the reviewer of its change, outside the diff:\n{}",
            failures.join("\n")
        );
    }

    #[test]
    fn permission_settings_protect_the_permission_files_themselves() {
        let deny = permission_settings(&profile(PermissionMode::Edit), &[])["permissions"]["deny"]
            .to_string();
        assert!(
            deny.contains(".claude/**"),
            "cannot widen its own sandbox: {deny}"
        );
        assert!(
            deny.contains(".git/**"),
            "cannot rewrite git config: {deny}"
        );
    }

    #[test]
    fn timeout_maps_to_timeout_status() {
        let mut out = output(None, "", "");
        out.timed_out = true;
        assert_eq!(parse_output(&out).status, OutcomeStatus::Timeout);
    }

    #[test]
    fn every_preflight_process_has_its_own_ordinal() {
        use std::collections::BTreeSet;

        let ordinals: BTreeSet<u32> = probe_ordinal::ALL.into_iter().collect();
        assert_eq!(
            ordinals.len(),
            3,
            "`--version`, `--help`, `auth status --json` — 3 processes, 3 identities"
        );
        assert_eq!(probe_ordinal::ALL.len(), 3);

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
        assert_eq!(ids.len(), 3);
        assert!(
            ids.iter().all(|id| id.starts_with("p.agent-claude-code.o")),
            "the probe form, naming this agent: {ids:?}"
        );
    }
    #[test]
    fn probe_against_real_binary_when_present() {
        if crate::util::find_program(CLI).is_none() {
            eprintln!("claude not on PATH; skipping live probe");
            return;
        }
        let caps = ClaudeCodeAdapter
            .probe(&crate::runner::host::HostRunner::new())
            .expect("probe should succeed");
        assert!(caps.json_output);
        assert!(!caps.version.is_empty());
    }

    #[test]
    fn auth_status_reads_the_signed_in_shape_including_the_plan() {
        let signed_in = output(
            Some(0),
            r#"{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty",
                "email":"dev@example.com","orgId":"00000000-0000-0000-0000-000000000000",
                "orgName":"dev's Organization","subscriptionType":"max"}"#,
            "",
        );
        let discovery = parse_auth_status(&signed_in);
        assert_eq!(discovery.auth, AuthState::Authenticated);
        assert_eq!(discovery.shape, Some(PoolKind::SubscriptionWindow));
        assert!(
            discovery.notes.iter().any(|n| n.contains("plan `max`")),
            "the plan is worth telling the operator: {:?}",
            discovery.notes
        );

        let sso = output(
            Some(0),
            r#"{"loggedIn":true,"authMethod":"corp-sso","apiProvider":"firstParty",
                "subscriptionType":"enterprise"}"#,
            "",
        );
        assert_eq!(
            parse_auth_status(&sso).shape,
            Some(PoolKind::SubscriptionWindow)
        );

        let signed_out = output(
            Some(1),
            r#"{"loggedIn":false,"authMethod":"none","apiProvider":"firstParty"}"#,
            "",
        );
        let discovery = parse_auth_status(&signed_out);
        assert_eq!(discovery.auth, AuthState::NotAuthenticated);
        assert_eq!(discovery.shape, None);
    }
}
