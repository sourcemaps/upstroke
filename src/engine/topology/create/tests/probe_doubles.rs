#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::sync::{Mutex, PoisonError};

use super::*;

#[derive(Debug, Default)]
pub(in super::super) struct RecordingRunner {
    requests: Mutex<Vec<crate::runner::RunnerRequest>>,
}

impl RecordingRunner {
    pub(in super::super) fn requests(&self) -> Vec<crate::runner::RunnerRequest> {
        self.requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl crate::runner::contract::tests::InlineRunner for RecordingRunner {
    fn run_inline(
        &self,
        request: &crate::runner::RunnerRequest,
    ) -> Result<crate::agent::proc::ProcessOutput, crate::runner::RunnerError> {
        self.requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(request.clone());
        Ok(crate::agent::proc::ProcessOutput {
            code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
            duration: std::time::Duration::from_millis(1),
            timed_out: false,
            output_limited: false,
        })
    }
}

#[derive(Debug, Default)]
pub(in super::super) struct FailsTheSecondRequest {
    seen: Mutex<Vec<String>>,
}

impl crate::runner::contract::tests::InlineRunner for FailsTheSecondRequest {
    fn run_inline(
        &self,
        request: &crate::runner::RunnerRequest,
    ) -> Result<crate::agent::proc::ProcessOutput, crate::runner::RunnerError> {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.push(request.invocation.to_string());
        if seen.len() >= 2 {
            return Err(crate::runner::RunnerError::gone(
                &request.invocation,
                UpstrokeError::Agent {
                    message: "the help probe did not answer".to_owned(),
                },
            ));
        }
        Ok(crate::agent::proc::ProcessOutput {
            code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
            duration: std::time::Duration::from_millis(1),
            timed_out: false,
            output_limited: false,
        })
    }
}

#[derive(Debug, Default)]
pub(in super::super) struct TwoRequestAdapter;

impl crate::agent::AgentAdapter for TwoRequestAdapter {
    fn id(&self) -> &'static str {
        AGENT
    }

    fn probe(
        &self,
        runner: &dyn crate::runner::Runner,
    ) -> Result<crate::agent::Caps, UpstrokeError> {
        for ordinal in 0..2 {
            let request = crate::agent::probe_request(
                AGENT,
                crate::runner::CommandSpec::new(AGENT),
                ordinal,
                std::time::Duration::from_secs(5),
            )?;
            runner.run_blocking(&request)?;
        }
        Ok(crate::agent::Caps {
            version: "1.0".to_owned(),
            json_output: true,
            session_resume: false,
            cost_reporting: false,
            read_only_mode: false,
            acp: false,
            model_list: false,
            models: None,
        })
    }

    fn build(
        &self,
        _run: &crate::agent::TaskRun,
    ) -> Result<crate::runner::CommandSpec, UpstrokeError> {
        Ok(crate::runner::CommandSpec::new(AGENT))
    }

    fn parse(
        &self,
        _out: &crate::agent::proc::ProcessOutput,
    ) -> Result<crate::ir::Outcome, UpstrokeError> {
        Err(UpstrokeError::Agent {
            message: "this adapter exists to be probed".to_owned(),
        })
    }
}

#[derive(Debug, Default)]
pub(in super::super) struct TwoRequestSource {
    adapter: TwoRequestAdapter,
}

impl crate::agent::AdapterSource for TwoRequestSource {
    fn get(&self, id: &str) -> Option<&dyn crate::agent::AgentAdapter> {
        (id == AGENT).then_some(&self.adapter as &dyn crate::agent::AgentAdapter)
    }
}

#[derive(Debug, Default)]
pub(in super::super) struct OneAdapter {
    pub(in super::super) probed: Mutex<u32>,
}

impl crate::agent::AgentAdapter for OneAdapter {
    fn id(&self) -> &'static str {
        AGENT
    }

    fn probe(
        &self,
        runner: &dyn crate::runner::Runner,
    ) -> Result<crate::agent::Caps, UpstrokeError> {
        *self.probed.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        let request = crate::agent::probe_request(
            AGENT,
            crate::runner::CommandSpec::new(AGENT),
            0,
            std::time::Duration::from_secs(5),
        )?;
        runner.run_blocking(&request)?;
        Ok(crate::agent::Caps {
            version: "1.0".to_owned(),
            json_output: true,
            session_resume: false,
            cost_reporting: false,
            read_only_mode: false,
            acp: false,
            model_list: false,
            models: None,
        })
    }

    fn build(
        &self,
        _run: &crate::agent::TaskRun,
    ) -> Result<crate::runner::CommandSpec, UpstrokeError> {
        Ok(crate::runner::CommandSpec::new(AGENT))
    }

    fn parse(
        &self,
        _out: &crate::agent::proc::ProcessOutput,
    ) -> Result<crate::ir::Outcome, UpstrokeError> {
        Err(UpstrokeError::Agent {
            message: "this adapter exists to be probed".to_owned(),
        })
    }
}

#[derive(Debug, Default)]
pub(in super::super) struct OneSource {
    pub(in super::super) adapter: OneAdapter,
}

impl crate::agent::AdapterSource for OneSource {
    fn get(&self, id: &str) -> Option<&dyn crate::agent::AgentAdapter> {
        (id == AGENT).then_some(&self.adapter as &dyn crate::agent::AgentAdapter)
    }
}

pub(in super::super) struct RunsThroughWhatItIsHanded {
    digest: String,
    pub(in super::super) shell_result: Mutex<Option<Result<(), String>>>,
    pub(in super::super) agent_result: Mutex<Option<Result<(), String>>>,
    cross_the_paths: bool,
}

impl RunsThroughWhatItIsHanded {
    pub(in super::super) fn new(cross_the_paths: bool) -> Self {
        Self {
            digest: host_digest(),
            shell_result: Mutex::new(None),
            agent_result: Mutex::new(None),
            cross_the_paths,
        }
    }

    pub(in super::super) fn taken(slot: &Mutex<Option<Result<(), String>>>) -> Result<(), String> {
        slot.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .expect("the probe ran")
    }
}

pub(in super::super) fn probe_request_for(
    id: InvocationId,
    agent: Option<&str>,
) -> crate::runner::RunnerRequest {
    crate::runner::RunnerRequest {
        command: crate::runner::CommandSpec {
            program: "true".to_owned(),
            args: Vec::new(),
            env: Vec::new(),
            stdin: Vec::new(),
            settings_file: None,
        },
        workspace: std::env::temp_dir(),
        role: match agent {
            Some(name) => crate::runner::ExecutionRole::Probe(crate::runner::ProbeTarget::Agent(
                crate::runner::AgentId::new(name),
            )),
            None => crate::runner::ExecutionRole::Probe(crate::runner::ProbeTarget::Shell),
        },
        timeout: std::time::Duration::from_secs(1),
        agent: agent.map(crate::runner::AgentId::new),
        invocation: id,
        credential_profile: None,
    }
}

impl crate::engine::topology::create::sealed::Sealed for RunsThroughWhatItIsHanded {}

impl Probes for RunsThroughWhatItIsHanded {
    fn policy_digest(&self) -> &str {
        &self.digest
    }

    fn shell(
        &self,
        invocation: InvocationId,
        through: &ShellProbe<'_>,
    ) -> Result<(), UpstrokeError> {
        let request = if self.cross_the_paths {
            probe_request_for(
                PreflightIdentities::agent(AGENT, 0).expect("an agent identity"),
                Some(AGENT),
            )
        } else {
            probe_request_for(invocation, None)
        };
        let outcome = through
            .run_blocking(&request)
            .map(|_| ())
            .map_err(UpstrokeError::from)
            .map_err(|e| e.to_string());
        *self
            .shell_result
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(outcome.clone());
        outcome.map_err(|message| UpstrokeError::Refused { message })
    }

    fn agent(&self, agent: &str, through: &AgentProbe<'_>) -> Result<(), UpstrokeError> {
        let request = if self.cross_the_paths {
            probe_request_for(
                PreflightIdentities::shell(1).expect("a shell identity"),
                None,
            )
        } else {
            probe_request_for(
                PreflightIdentities::agent(agent, 0).expect("an agent identity"),
                Some(agent),
            )
        };
        let outcome = through
            .run_blocking(&request)
            .map(|_| ())
            .map_err(UpstrokeError::from)
            .map_err(|e| e.to_string());
        *self
            .agent_result
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(outcome.clone());
        outcome.map_err(|message| UpstrokeError::Refused { message })
    }
}

pub(in super::super) struct IgnoresTheCapability {
    digest: String,
    ignore_shell: bool,
    ignore_agent: Option<Option<String>>,
    pub(in super::super) elsewhere: RecordingRunner,
}

impl IgnoresTheCapability {
    pub(in super::super) fn shell_only() -> Self {
        Self {
            digest: host_digest(),
            ignore_shell: true,
            ignore_agent: None,
            elsewhere: RecordingRunner::default(),
        }
    }

    pub(in super::super) fn agent_only() -> Self {
        Self {
            digest: host_digest(),
            ignore_shell: false,
            ignore_agent: Some(None),
            elsewhere: RecordingRunner::default(),
        }
    }

    pub(in super::super) fn only_the_agent(agent: &str) -> Self {
        Self {
            digest: host_digest(),
            ignore_shell: false,
            ignore_agent: Some(Some(agent.to_owned())),
            elsewhere: RecordingRunner::default(),
        }
    }

    fn substitutes(&self, agent: &str) -> bool {
        match &self.ignore_agent {
            None => false,
            Some(None) => true,
            Some(Some(named)) => named == agent,
        }
    }
}

impl crate::engine::topology::create::sealed::Sealed for IgnoresTheCapability {}

impl Probes for IgnoresTheCapability {
    fn policy_digest(&self) -> &str {
        &self.digest
    }

    fn shell(
        &self,
        invocation: InvocationId,
        through: &ShellProbe<'_>,
    ) -> Result<(), UpstrokeError> {
        let request = probe_request_for(invocation, None);
        if self.ignore_shell {
            self.elsewhere
                .run_blocking(&request)
                .map(|_| ())
                .map_err(UpstrokeError::from)
        } else {
            through
                .run_blocking(&request)
                .map(|_| ())
                .map_err(UpstrokeError::from)
        }
    }

    fn agent(&self, agent: &str, through: &AgentProbe<'_>) -> Result<(), UpstrokeError> {
        let request = probe_request_for(
            PreflightIdentities::agent(agent, 0).expect("an agent identity"),
            Some(agent),
        );
        if self.substitutes(agent) {
            self.elsewhere
                .run_blocking(&request)
                .map(|_| ())
                .map_err(UpstrokeError::from)
        } else {
            through
                .run_blocking(&request)
                .map(|_| ())
                .map_err(UpstrokeError::from)
        }
    }
}

#[derive(Debug, Default)]
pub(in super::super) struct RefusesEveryRequest {
    pub(in super::super) seen: Mutex<usize>,
}

impl crate::runner::contract::tests::InlineRunner for RefusesEveryRequest {
    fn run_inline(
        &self,
        request: &crate::runner::RunnerRequest,
    ) -> Result<crate::agent::proc::ProcessOutput, crate::runner::RunnerError> {
        *self.seen.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        Err(crate::runner::RunnerError::gone(
            &request.invocation,
            UpstrokeError::Agent {
                message: "the probe's process did not answer".to_owned(),
            },
        ))
    }
}
