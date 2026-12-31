// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause. `effect_site_inventory.mechanism` (2).
#![allow(clippy::disallowed_types)]
#![cfg_attr(
    not(test),
    forbid(clippy::disallowed_methods, clippy::disallowed_macros)
)]

use std::cell::Cell;
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, PoisonError};

use crate::agent::proc::{self, NoHooks, SpawnHooks};
use crate::agent::{ProcessOutput, claude, codex, copilot};
use crate::error::{ProcessFate, UpstrokeError};
use crate::gates::ShellKind;
use crate::runner::invocation::InvocationId;
use crate::runner::policy::{host_policy, runner_policy_sha256};
use crate::runner::{
    AgentId, CommandSpec, ExecutionRole, ProbeTarget, RunFuture, Runner, RunnerCall, RunnerError,
    RunnerRequest,
};
use crate::topology::effects::ProcessSite;
use crate::topology::events::RunnerPolicy;
use crate::workspace_manager::{
    COMMON_DIR, ComposedCommonDir, WORK_TREE_SELECTORS, keeps_common_dir,
};

mod probe;
pub use self::probe::{SHELL_PROBE_COMMAND, SHELL_PROBE_TIMEOUT, run_shell_probe};

mod environment;
pub use self::environment::{
    CONFIG_PARAMETERS, GitdirRule, HostEnvironment, KeyCase, ManagedRepository, ObjectGraph,
    RECORDED_OBJECTS_INCLUDE,
};

pub const RESERVED_ALWAYS: &[&str] = &["PATH", "HOME", "USERPROFILE"];

pub const CREDENTIAL_LOCATIONS: &[(&str, &str)] = &[
    (claude::ADAPTER_ID, "CLAUDE_CONFIG_DIR"),
    (copilot::ADAPTER_ID, "COPILOT_HOME"),
    (codex::ADAPTER_ID, "CODEX_HOME"),
];

#[must_use]
pub fn reserved_keys() -> Vec<&'static str> {
    let mut keys: Vec<&'static str> = RESERVED_ALWAYS.to_vec();
    keys.extend(CREDENTIAL_LOCATIONS.iter().map(|(_, key)| *key));
    keys
}

#[must_use]
pub fn credential_location(agent: &AgentId) -> Option<&'static str> {
    CREDENTIAL_LOCATIONS
        .iter()
        .find(|(id, _)| *id == agent.as_str())
        .map(|(_, key)| *key)
}

const fn supplies_credentials(role: &ExecutionRole) -> bool {
    match role {
        ExecutionRole::Implement
        | ExecutionRole::Review
        | ExecutionRole::Probe(ProbeTarget::Agent(_)) => true,
        ExecutionRole::Gate | ExecutionRole::Probe(ProbeTarget::Shell) => false,
    }
}

const fn starts_in_the_started_checkout(role: &ExecutionRole, worker_in_checkout: bool) -> bool {
    match role {
        ExecutionRole::Probe(_) => true,
        ExecutionRole::Implement => worker_in_checkout,
        ExecutionRole::Gate | ExecutionRole::Review => false,
    }
}

fn give_work_tree_context(
    composed: &mut Vec<(OsString, OsString)>,
    overlay: &[(String, String)],
    case: KeyCase,
    run_common_dir: Option<&Path>,
) -> Result<(), UpstrokeError> {
    let overlaid = |name: &OsStr| {
        overlay
            .iter()
            .any(|(key, _)| case.same_key(OsStr::new(key), name))
    };
    composed.retain(|(name, _)| {
        !WORK_TREE_SELECTORS
            .iter()
            .any(|selector| case.same_key(name, OsStr::new(selector)))
            || overlaid(name)
    });
    for (name, value) in composed.iter_mut() {
        if !case.same_key(name.as_os_str(), OsStr::new(COMMON_DIR))
            || overlaid(name.as_os_str())
            || keeps_common_dir(value.as_os_str())
        {
            continue;
        }
        let Some(common) = run_common_dir else {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "refusing to start a role in a work tree the engine made: the inherited \
                     `{COMMON_DIR}` is not an absolute path, so there it would name a directory \
                     beside the work tree rather than the started checkout's, and this runner \
                     holds no managed repository whose common directory it could give instead"
                ),
            });
        };
        *value = common.as_os_str().to_os_string();
    }
    Ok(())
}

// This runner owns both locks. `resolved` serializes each program lookup and
// caches its success or error before releasing the guard. Concurrent callers
// reuse that result. It is released before `hooks` is acquired; the locks never
// nest. `hooks` exists only when a runner-level observer was installed, and then
// gives one caller exclusive access to it during startup or an entire supervised
// run, so callers on one runner wait their turn. A call that carries its own
// observer, or a runner with none installed, takes no `hooks` guard, and its
// invocations run at once. Guards release on return or unwind. Poisoned locks
// retain their inner state; child cleanup during a run belongs to the process
// funnel's RAII owners.
pub struct HostRunner {
    policy: RunnerPolicy,
    digest: String,
    environment: HostEnvironment,
    worker_in_checkout: bool,
    hooks: Option<Mutex<Box<dyn SpawnHooks + Send>>>,
    resolved: Mutex<BTreeMap<ProgramQuestion, Result<PathBuf, String>>>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ProgramQuestion {
    program: String,
    path: Option<OsString>,
    pathext: Option<OsString>,
}

impl std::fmt::Debug for HostRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostRunner")
            .field("policy", &self.policy)
            .field("digest", &self.digest)
            .field("inherited_entries", &self.environment.base().len())
            .finish_non_exhaustive()
    }
}

impl Default for HostRunner {
    fn default() -> Self {
        Self::new()
    }
}

impl HostRunner {
    #[must_use]
    pub fn new() -> Self {
        let policy = host_policy();
        let digest = runner_policy_sha256(&policy);
        Self {
            policy,
            digest,
            environment: HostEnvironment::from_process(),
            worker_in_checkout: false,
            hooks: None,
            resolved: Mutex::new(BTreeMap::new()),
        }
    }

    #[must_use]
    pub fn for_legacy_workspace(repository: ManagedRepository) -> Self {
        Self {
            worker_in_checkout: true,
            ..Self::new().with_environment(
                HostEnvironment::from_process().reading(ObjectGraph::RecordedIn(repository)),
            )
        }
    }

    #[must_use]
    pub fn with_environment(mut self, environment: HostEnvironment) -> Self {
        self.environment = environment;
        self
    }

    #[must_use]
    pub fn with_hooks(self, hooks: Box<dyn SpawnHooks + Send>) -> Self {
        Self {
            hooks: Some(Mutex::new(hooks)),
            ..self
        }
    }

    #[must_use]
    pub const fn policy(&self) -> &RunnerPolicy {
        &self.policy
    }

    #[must_use]
    pub fn policy_digest(&self) -> &str {
        &self.digest
    }

    #[must_use]
    pub const fn environment(&self) -> &HostEnvironment {
        &self.environment
    }

    pub fn start_write_command(&self) -> Result<Contained, UpstrokeError> {
        match &self.hooks {
            Some(hooks) => {
                let mut hooks = hooks.lock().unwrap_or_else(PoisonError::into_inner);
                contain_write_command(&mut **hooks)
            }
            None => contain_write_command(&mut NoHooks),
        }
    }

    pub fn shell_probe(
        &self,
        shell: ShellKind,
        workspace: &Path,
        invocation: InvocationId,
    ) -> Result<(), UpstrokeError> {
        run_shell_probe(self, shell, workspace.to_path_buf(), invocation)
    }

    fn program_for(
        &self,
        program: &str,
        composed: &[(OsString, OsString)],
    ) -> Result<PathBuf, UpstrokeError> {
        RESOLUTIONS.with(|count| count.set(count.get() + 1));
        let case = self.environment.case();
        let question = ProgramQuestion {
            program: program.to_owned(),
            path: composed_value(composed, case, "PATH").map(OsStr::to_os_string),
            pathext: composed_value(composed, case, "PATHEXT").map(OsStr::to_os_string),
        };
        let mut resolved = self.resolved.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(answer) = resolved.get(&question) {
            return answer
                .clone()
                .map_err(|message| UpstrokeError::Refused { message });
        }
        let answer = resolve_program(program, composed, case, ProgramNaming::current());
        resolved.insert(
            question,
            match &answer {
                Ok(file) => Ok(file.clone()),
                Err(error) => Err(error.to_string()),
            },
        );
        answer
    }
}

impl Runner for HostRunner {
    fn run<'a>(&'a self, request: &'a RunnerRequest, call: RunnerCall<'a>) -> RunFuture<'a> {
        Box::pin(async move { self.supervise(request, call) })
    }

    fn composed_common_dir(&self, request: &RunnerRequest) -> ComposedCommonDir {
        let Ok(composed) = self.child_environment(request) else {
            return ComposedCommonDir::Unknown;
        };
        composed
            .into_iter()
            .rfind(|(name, _)| KeyCase::current().same_key(name, OsStr::new(COMMON_DIR)))
            .map_or(ComposedCommonDir::Absent, |(_, value)| {
                ComposedCommonDir::Present(value)
            })
    }
}

impl HostRunner {
    fn child_environment(
        &self,
        request: &RunnerRequest,
    ) -> Result<Vec<(OsString, OsString)>, UpstrokeError> {
        let mut composed = self.environment.compose(
            &request.role,
            request.agent.as_ref(),
            request.credential_profile.as_deref(),
            &request.command.env,
        )?;
        if !starts_in_the_started_checkout(&request.role, self.worker_in_checkout) {
            let run_common_dir = match self.environment.objects() {
                ObjectGraph::RecordedIn(repository) => Some(repository.common_dir()),
                ObjectGraph::Recorded | ObjectGraph::AsReplaced => None,
            };
            give_work_tree_context(
                &mut composed,
                &request.command.env,
                self.environment.case(),
                run_common_dir,
            )?;
        }
        Ok(composed)
    }

    fn supervise(
        &self,
        request: &RunnerRequest,
        call: RunnerCall<'_>,
    ) -> Result<ProcessOutput, RunnerError> {
        let parts = call.into_parts();
        let cancellation = parts.cancellation;
        if cancellation.is_cancelled() {
            return Err(RunnerError::cancelled(
                &request.invocation,
                ProcessFate::NeverStarted,
            ));
        }
        if let ObjectGraph::RecordedIn(repository) = self.environment.objects() {
            repository
                .verify_include()
                .map_err(|error| RunnerError::never_started(&request.invocation, error))?;
        }
        let composed = self
            .child_environment(request)
            .map_err(|error| RunnerError::never_started(&request.invocation, error))?;
        let program = self
            .program_for(&request.command.program, &composed)
            .map_err(|error| RunnerError::never_started(&request.invocation, error))?;
        let mut command = build_command_at(&request.command, &program);
        command.current_dir(&request.workspace);
        command.env_clear();
        command.envs(composed);
        let stopped = Cell::new(false);
        let stop = || {
            let requested = cancellation.is_cancelled();
            if requested {
                stopped.set(true);
            }
            requested
        };
        let leases = parts.leases;
        let supervised = |hooks: &mut dyn SpawnHooks| {
            proc::run_with_timeout_classified(
                ProcessSite::Spawn,
                ProcessSite::Terminate,
                command,
                &request.command.stdin,
                parts.input_marker,
                request.timeout,
                leases,
                &stop,
                hooks,
            )
        };
        let outcome = match (parts.spawn, &self.hooks) {
            (Some(observer), _) => supervised(observer),
            (None, Some(hooks)) => {
                let mut hooks = hooks.lock().unwrap_or_else(PoisonError::into_inner);
                supervised(&mut **hooks)
            }
            (None, None) => supervised(&mut NoHooks),
        };
        // A signal's own kill, which this invocation's cancellation need not name.
        let signalled = |output: &proc::ProcessOutput| {
            let limited = output.timed_out || output.output_limited;
            output.code.is_none() && !limited && proc::stop::requested()
        };
        match outcome {
            Ok(output) if stopped.get() || signalled(&output) => Err(RunnerError::cancelled(
                &request.invocation,
                ProcessFate::Gone,
            )),
            Ok(output) => Ok(output),
            Err(failure) => Err(RunnerError::new(
                &request.invocation,
                failure.fate,
                failure.error,
            )),
        }
    }
}

fn build_command_at(spec: &CommandSpec, program: &Path) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    if let Some(switch) = cmd_switch_index(program, spec) {
        use std::os::windows::process::CommandExt;

        for arg in &spec.args[..=switch] {
            command.arg(arg);
        }
        let tail = spec.args[switch + 1..].join(" ");
        if !tail.is_empty() {
            command.raw_arg(tail);
        }
        return command;
    }
    command.args(&spec.args);
    command
}

#[cfg(windows)]
fn cmd_switch_index(program: &Path, spec: &CommandSpec) -> Option<usize> {
    let stem = program
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !stem.eq_ignore_ascii_case("cmd") {
        return None;
    }
    spec.args
        .iter()
        .position(|arg| arg.eq_ignore_ascii_case("/c") || arg.eq_ignore_ascii_case("/k"))
}

mod naming;
use self::naming::{ProgramNaming, composed_value, resolve_program};

mod counters;
use self::counters::{ESTABLISHMENTS, RESOLUTIONS, SEARCHES};

#[must_use]
pub fn program_resolutions() -> u64 {
    RESOLUTIONS.with(std::cell::Cell::get)
}

#[must_use]
pub fn program_searches() -> u64 {
    SEARCHES.with(std::cell::Cell::get)
}

mod proof {
    use super::ESTABLISHMENTS;
    use crate::agent::proc::{self, SpawnHooks};
    use crate::error::UpstrokeError;

    #[derive(Debug)]
    pub struct Contained(());

    impl Contained {
        fn new() -> Self {
            ESTABLISHMENTS.with(|count| count.set(count.get() + 1));
            Self(())
        }
    }

    pub fn contain_write_command(hooks: &mut dyn SpawnHooks) -> Result<Contained, UpstrokeError> {
        proc::join_ambient_job(hooks).map(|()| Contained::new())
    }
}

pub use self::proof::{Contained, contain_write_command};

#[must_use]
pub fn containment_establishments() -> u64 {
    ESTABLISHMENTS.with(std::cell::Cell::get)
}

pub fn start_write_command(hooks: &mut dyn SpawnHooks) -> Result<(), UpstrokeError> {
    contain_write_command(hooks).map(|_contained| ())
}

#[must_use]
pub fn shell_probe_request(
    shell: ShellKind,
    workspace: PathBuf,
    invocation: InvocationId,
) -> RunnerRequest {
    RunnerRequest {
        command: shell.spec(SHELL_PROBE_COMMAND),
        workspace,
        role: ExecutionRole::Probe(ProbeTarget::Shell),
        timeout: SHELL_PROBE_TIMEOUT,
        agent: None,
        invocation,
        credential_profile: None,
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    pub(crate) fn build_command(spec: &CommandSpec) -> Command {
        build_command_at(spec, Path::new(&spec.program))
    }
}

#[cfg(test)]
pub(crate) mod tests;
