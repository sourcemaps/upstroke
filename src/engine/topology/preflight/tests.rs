use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use super::sign_in::CLAUDE_CODE_OAUTH_TOKEN;
use super::*;
use crate::agent::{AgentAdapter, ProcessOutput};
use crate::capacity::PoolKind;
use crate::engine::topology::identity::is_slotted;
use crate::gates::ShellKind;
use crate::ir::Outcome;
use crate::runner::invocation::AttemptRole;
use crate::runner::{
    AgentId, Cancellation, CommandSpec, InvocationId, ProbeTarget, RunFuture, RunnerCall,
    RunnerRequest,
};
use crate::topology::events::{
    AttemptNumber, GenerationId, ImageIdentity, RunnerContract, RunnerKind,
};
use crate::topology::registry::TaskKey;
use crate::workspace_manager::ComposedCommonDir;

#[cfg(test)]
mod limits;
#[cfg(test)]
mod probes;
#[cfg(test)]
mod profiles;
#[cfg(test)]
mod sign_in;

const AGENT: &str = "claude-code";
const OTHER: &str = "copilot";

#[derive(Debug, Default)]
struct Recording {
    seen: Mutex<Vec<RunnerRequest>>,
    failing: Option<String>,
    refuses: bool,
}

impl Recording {
    fn failing(program: &str) -> Self {
        Self {
            failing: Some(program.to_owned()),
            ..Self::default()
        }
    }

    fn refusing() -> Self {
        Self {
            refuses: true,
            ..Self::default()
        }
    }

    fn programs(&self) -> Vec<String> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|request| request.command.program.clone())
            .collect()
    }

    fn requests(&self) -> Vec<RunnerRequest> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl crate::runner::contract::tests::InlineRunner for Recording {
    fn run_inline(
        &self,
        request: &RunnerRequest,
    ) -> Result<ProcessOutput, crate::runner::RunnerError> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(request.clone());
        if self.refuses {
            return Err(crate::runner::RunnerError::never_started(
                &request.invocation,
                UpstrokeError::Refused {
                    message: "the boundary refused to start this process".to_owned(),
                },
            ));
        }
        Ok(ProcessOutput {
            code: Some(
                if self.failing.as_deref() == Some(request.command.program.as_str()) {
                    127
                } else {
                    0
                },
            ),
            stdout: "9.9.9".to_owned(),
            stderr: String::new(),
            duration: Duration::from_millis(1),
            timed_out: false,
            output_limited: false,
        })
    }
}

#[derive(Debug)]
struct Stub(&'static str);

impl AgentAdapter for Stub {
    fn id(&self) -> &'static str {
        self.0
    }

    fn probe(&self, runner: &dyn Runner) -> Result<Caps, UpstrokeError> {
        let request = crate::agent::probe_request(
            self.0,
            CommandSpec::new(self.0).arg("--version"),
            0,
            Duration::from_secs(10),
        )?;
        let output = runner.run_blocking(&request)?;
        if output.code != Some(0) {
            return Err(UpstrokeError::Agent {
                message: format!("`{} --version` exited {:?}", self.0, output.code),
            });
        }
        Ok(Caps {
            version: output.stdout.trim().to_owned(),
            json_output: true,
            session_resume: false,
            cost_reporting: false,
            read_only_mode: false,
            acp: false,
            model_list: false,
            models: None,
        })
    }

    fn build(&self, _run: &crate::agent::TaskRun) -> Result<CommandSpec, UpstrokeError> {
        Ok(CommandSpec::new(self.0))
    }

    fn parse(&self, _out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        Err(UpstrokeError::Agent {
            message: "the fixture adapter runs no attempt".to_owned(),
        })
    }
}

struct Registry;

impl AdapterSource for Registry {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        match id {
            AGENT => Some(&Stub(AGENT) as &dyn AgentAdapter),
            OTHER => Some(&Stub(OTHER) as &dyn AgentAdapter),
            _ => None,
        }
    }
}

fn container_policy() -> RunnerPolicy {
    RunnerPolicy {
        kind: RunnerKind::Container,
        policy: RunnerContract::ContainerV1,
        image: Some(ImageIdentity {
            reference: "ghcr.io/example/runner:2".to_owned(),
            id: "sha256:abc".to_owned(),
            digest: None,
        }),
        credential_volumes: Some(Default::default()),
        mounts: Vec::new(),
    }
}

fn host_policy() -> RunnerPolicy {
    RunnerPolicy {
        kind: RunnerKind::Host,
        policy: RunnerContract::HostV1,
        image: None,
        credential_volumes: None,
        mounts: Vec::new(),
    }
}

fn preflight<'a>(
    runner: &'a dyn Runner,
    adapters: &'a Registry,
    agents: &[&str],
) -> RunPreflight<'a> {
    RunPreflight::new(
        runner,
        adapters,
        ShellKind::Bash,
        Path::new("."),
        agents.iter().map(|agent| (*agent).to_owned()).collect(),
    )
}

const EXISTING_DIRECTORY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
const A_FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
const MISSING: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/no-such-credential-profile");
const TOKEN: &str = "sk-ant-oat01-fixture-token-value";

fn no_token(_key: &str) -> Option<OsString> {
    None
}

fn token_set(key: &str) -> Option<OsString> {
    (key == CLAUDE_CODE_OAUTH_TOKEN).then(|| OsString::from(TOKEN))
}

fn pool(name: &str, agent: &str, profile: Option<&str>) -> Pool {
    let mut pool = Pool::discovered(name, PoolKind::SubscriptionWindow, agent, Vec::new());
    pool.profile = profile.map(str::to_owned);
    pool
}

fn profiled_preflight<'a>(
    runner: &'a dyn Runner,
    adapters: &'a Registry,
    pools: &[Pool],
    environment: fn(&str) -> Option<OsString>,
) -> RunPreflight<'a> {
    preflight(runner, adapters, &[AGENT])
        .with_pools(pools)
        .reading_environment(environment)
}

const PROFILE_REFUSAL_CLOSING: &str = concat!(
    ". No agent CLI was started and no event was appended; ",
    "correct the pools file or the environment and run the same command again"
);

const SECOND_DIRECTORY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/agent");
const THIRD_DIRECTORY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/engine");

const CLAUDE_HELP: &str = concat!(
    "-p --output-format --model --settings --setting-sources --permission-mode\n",
    "  --effort <level> (low, medium, high, xhigh, max)\n"
);

const LOGGED_IN: &str = concat!(
    r#"{"loggedIn": true, "authMethod": "claude.ai", "apiProvider": "firstParty", "#,
    r#""subscriptionType": "max"}"#
);

const LOGGED_OUT: &str = concat!(
    r#"{"loggedIn": false, "authMethod": "none", "#,
    r#""apiProvider": "firstParty"}"#
);

fn answered(code: i32, stdout: &str) -> ProcessOutput {
    ProcessOutput {
        code: Some(code),
        stdout: stdout.to_owned(),
        stderr: String::new(),
        duration: Duration::from_millis(1),
        timed_out: false,
        output_limited: false,
    }
}

fn answers_signed_in(_profile: Option<&Path>) -> ProcessOutput {
    answered(0, LOGGED_IN)
}

fn answers_signed_out(_profile: Option<&Path>) -> ProcessOutput {
    answered(1, LOGGED_OUT)
}

fn answers_signed_in_under_the_first_profile_only(profile: Option<&Path>) -> ProcessOutput {
    if profile == Some(Path::new(EXISTING_DIRECTORY)) {
        answers_signed_in(profile)
    } else {
        answers_signed_out(profile)
    }
}

fn answers_signed_in_under_a_profile_only(profile: Option<&Path>) -> ProcessOutput {
    if profile.is_some() {
        answers_signed_in(profile)
    } else {
        answers_signed_out(profile)
    }
}

struct ClaudeCli {
    seen: Mutex<Vec<RunnerRequest>>,
    auth_status: fn(Option<&Path>) -> ProcessOutput,
}

impl ClaudeCli {
    fn answering(auth_status: fn(Option<&Path>) -> ProcessOutput) -> Self {
        Self {
            seen: Mutex::new(Vec::new()),
            auth_status,
        }
    }

    fn requests(&self) -> Vec<RunnerRequest> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn discoveries(&self) -> Vec<(String, Option<PathBuf>)> {
        self.requests()
            .into_iter()
            .filter(|request| {
                request.command.args == ["--setting-sources", "", "auth", "status", "--json"]
            })
            .map(|request| (request.invocation.render(), request.credential_profile))
            .collect()
    }
}

impl crate::runner::contract::tests::InlineRunner for ClaudeCli {
    fn run_inline(
        &self,
        request: &RunnerRequest,
    ) -> Result<ProcessOutput, crate::runner::RunnerError> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(request.clone());
        if request.command.program != "claude" {
            return Ok(answered(0, ""));
        }
        let args: Vec<&str> = request.command.args.iter().map(String::as_str).collect();
        Ok(match args.as_slice() {
            ["--version"] => answered(0, "2.1.226 (Claude Code)\n"),
            ["--help"] => answered(0, CLAUDE_HELP),
            ["--setting-sources", "", "auth", "status", "--json"] => {
                (self.auth_status)(request.credential_profile.as_deref())
            }
            _ => answered(2, ""),
        })
    }
}

fn claude_code_preflight<'a>(runner: &'a dyn Runner, pools: &[Pool]) -> RunPreflight<'a> {
    RunPreflight::new(
        runner,
        &crate::agent::BuiltinAdapters,
        ShellKind::Bash,
        Path::new("."),
        vec![AGENT.to_owned()],
    )
    .with_pools(pools)
    .reading_environment(no_token)
}

fn profiled_over(cli: &Arc<ClaudeCli>, pools: &[Pool]) -> Arc<dyn Runner> {
    crate::engine::topology::profiled::profiled(Arc::clone(cli) as Arc<dyn Runner>, pools)
}

fn two_profiled_pools() -> [Pool; 2] {
    [
        pool("max", AGENT, Some(EXISTING_DIRECTORY)),
        pool("spare", AGENT, Some(SECOND_DIRECTORY)),
    ]
}

const SIGN_IN_REFUSAL_CLOSING: &str = concat!(
    ". Nothing was spawned for the run and no event was appended; ",
    "run the same command again once that account is signed in ("
);

fn a_sign_in_refusal(error: &UpstrokeError) -> String {
    let text = error.to_string();
    assert!(
        matches!(error, UpstrokeError::Refused { .. }),
        "a refusal, not some other failure: {text}"
    );
    assert!(
        text.starts_with(&format!(
            "pre-flight: agent `{AGENT}` is not signed in under "
        )),
        "the refusal shape, naming the agent: {text}"
    );
    assert_eq!(
        text.matches(SIGN_IN_REFUSAL_CLOSING).count(),
        1,
        "a sign-in refusal ends in its own closing sentence, once: {text}"
    );
    assert!(
        text.ends_with(')') && !text.ends_with('.'),
        "and ends with how to sign in, with no full stop: {text}"
    );
    assert!(
        !text.contains("resumable") && !text.contains("probed inside"),
        "with nothing of the probe refusal's closing, which is false on a fresh run: {text}"
    );
    text
}

fn a_default_pool_then_a_profiled_spare() -> [Pool; 2] {
    [
        pool("max", AGENT, None),
        pool("spare", AGENT, Some(SECOND_DIRECTORY)),
    ]
}

const MAX_DEFAULT_ACCOUNT: &str = concat!(
    "pool `max`'s account, as `max` names no credential profile, ",
    "so it runs under the agent's default account"
);
