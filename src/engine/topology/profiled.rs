use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use crate::capacity::Pool;
use crate::runner::{
    CallParts, ExecutionRole, InvocationId, ProbeTarget, RunFuture, Runner, RunnerCall,
    RunnerRequest,
};
use crate::workspace_manager::ComposedCommonDir;

use super::identity::PreflightIdentities;

pub(super) fn profiled(inner: Arc<dyn Runner>, pools: &[Pool]) -> Arc<dyn Runner> {
    let probed = profiles(pools, crate::capacity::pool_for);
    let reviewed = profiles(pools, crate::engine::assembly::pool_for);
    if probed.is_empty() && reviewed.is_empty() {
        return inner;
    }
    Arc::new(Profiled {
        inner,
        probed,
        reviewed,
    })
}

fn profiles<'a>(
    pools: &'a [Pool],
    bound_by: fn(&str, &'a [Pool]) -> Option<&'a Pool>,
) -> BTreeMap<String, PathBuf> {
    pools
        .iter()
        .filter_map(|pool| {
            let bound = bound_by(&pool.agent, pools)?;
            let profile = bound.profile.as_ref()?;
            Some((bound.agent.clone(), PathBuf::from(profile)))
        })
        .collect()
}

struct Profiled {
    inner: Arc<dyn Runner>,
    /// By each agent's first listed pool, as `capacity::pool_for` answers: a probe's.
    probed: BTreeMap<String, PathBuf>,
    /// By each agent's first candidate pool, as `assembly::pool_for` answers: a reviewer's.
    reviewed: BTreeMap<String, PathBuf>,
}

impl Profiled {
    fn stamped(&self, request: &RunnerRequest) -> Option<RunnerRequest> {
        if request.role == ExecutionRole::Implement
            || request.credential_profile.is_some()
            || further_account_probe(&request.invocation)
        {
            return None;
        }
        let agent = request.agent.as_ref()?;
        let profiles = match request.invocation {
            InvocationId::Probe { .. } => &self.probed,
            InvocationId::Attempt { .. } | InvocationId::Sequence { .. } => &self.reviewed,
        };
        let profile = profiles.get(agent.as_str())?;
        Some(request.clone().with_credential_profile(profile.clone()))
    }
}

fn further_account_probe(invocation: &InvocationId) -> bool {
    matches!(
        invocation,
        InvocationId::Probe {
            target: ProbeTarget::Agent(_),
            ordinal,
        } if *ordinal >= PreflightIdentities::FURTHER_POOL_STRIDE
    )
}

impl Runner for Profiled {
    fn run<'a>(&'a self, request: &'a RunnerRequest, call: RunnerCall<'a>) -> RunFuture<'a> {
        match self.stamped(request) {
            None => self.inner.run(request, call),
            Some(stamped) => Box::pin(async move {
                let CallParts {
                    cancellation,
                    leases,
                    spawn,
                    container,
                    input_marker,
                } = call.into_parts();
                let mut relent = RunnerCall::new(cancellation).holding_cleanup_leases(leases);
                if let Some(spawn) = spawn {
                    relent = relent.observed_by(spawn);
                }
                if let Some(container) = container {
                    relent = relent.observed_in_container_by(container);
                }
                if let Some(marker) = input_marker {
                    relent = relent.holding_input_until(marker);
                }
                self.inner.run(&stamped, relent).await
            }),
        }
    }

    fn composed_common_dir(&self, request: &RunnerRequest) -> ComposedCommonDir {
        match self.stamped(request) {
            None => self.inner.composed_common_dir(request),
            Some(stamped) => self.inner.composed_common_dir(&stamped),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::Duration;

    use crate::agent::ProcessOutput;
    use crate::capacity::{Pool, PoolKind};
    use crate::runner::contract::tests::InlineRunner;
    use crate::runner::invocation::AttemptRole;
    use crate::runner::{
        AgentId, CommandSpec, InvocationId, RunFuture, Runner, RunnerCall, RunnerError,
        RunnerRequest, gate_request, review_request, worker_request,
    };
    use crate::topology::events::{AttemptNumber, GenerationId, SequenceId};
    use crate::topology::registry::TaskKey;

    use super::super::identity::SequenceIdentities;
    use super::{PreflightIdentities, profiled};

    #[derive(Debug, Default)]
    struct Recording {
        seen: Mutex<Vec<RunnerRequest>>,
    }

    impl Recording {
        fn seen(&self) -> Vec<RunnerRequest> {
            self.seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        }
    }

    impl InlineRunner for Recording {
        fn run_inline(&self, request: &RunnerRequest) -> Result<ProcessOutput, RunnerError> {
            self.seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request.clone());
            Ok(ProcessOutput {
                code: Some(0),
                stdout: String::new(),
                stderr: String::new(),
                duration: Duration::ZERO,
                timed_out: false,
                output_limited: false,
            })
        }
    }

    fn pool(name: &str, agent: &str, profile: Option<&str>) -> Pool {
        let mut pool = Pool::discovered(name, PoolKind::SubscriptionWindow, agent, Vec::new());
        pool.profile = profile.map(str::to_owned);
        pool
    }

    fn invocation(role: AttemptRole) -> InvocationId {
        InvocationId::attempt(TaskKey(0), GenerationId(0), AttemptNumber(1), role, 0)
    }

    fn worker(agent: &str) -> RunnerRequest {
        worker_request(
            CommandSpec::new(agent).arg("--implement"),
            PathBuf::from("/tmp/ws"),
            AgentId::new(agent),
            Duration::from_secs(30),
            invocation(AttemptRole::Worker),
        )
    }

    fn reviewer(agent: &str) -> RunnerRequest {
        review_request(
            CommandSpec::new(agent).arg("--review"),
            PathBuf::from("/tmp/ws"),
            AgentId::new(agent),
            Duration::from_secs(30),
            invocation(AttemptRole::ReviewPass(0)),
        )
    }

    fn through(pools: &[Pool], request: &RunnerRequest) -> RunnerRequest {
        let recording = Arc::new(Recording::default());
        let runner = profiled(Arc::clone(&recording) as Arc<dyn Runner>, pools);
        runner
            .run_blocking(request)
            .expect("the recording runner answers every request");
        let seen = recording.seen();
        assert_eq!(seen.len(), 1, "one request in, one request through");
        seen.into_iter().next().expect("one request")
    }

    fn same(left: &RunnerRequest, right: &RunnerRequest) -> bool {
        format!("{left:?}") == format!("{right:?}")
    }

    #[test]
    fn a_request_from_an_agent_with_a_profiled_pool_carries_that_profile() {
        let pools = [
            pool("max", "claude-code", Some("/profiles/personal")),
            pool("work", "codex", Some("/profiles/work")),
        ];
        let request = reviewer("claude-code");

        let seen = through(&pools, &request);

        assert_eq!(
            seen.credential_profile.as_deref(),
            Some(Path::new("/profiles/personal")),
            "the reviewer ran without the profile its agent's pool is bound to"
        );
        let unstamped = RunnerRequest {
            credential_profile: None,
            ..seen.clone()
        };
        assert!(
            same(&unstamped, &request),
            "the wrapper changed more than the credential profile: {seen:?}"
        );

        assert_eq!(
            through(&pools, &reviewer("codex"))
                .credential_profile
                .as_deref(),
            Some(Path::new("/profiles/work")),
            "a reviewer takes its own agent's profile, not the first one in the file"
        );
    }

    #[derive(Debug, Default)]
    struct SeesTheCall {
        seen: Mutex<Vec<SeenCall>>,
    }

    type SeenCall = (Option<PathBuf>, Option<Vec<u8>>);

    impl Runner for SeesTheCall {
        fn run<'a>(&'a self, request: &'a RunnerRequest, call: RunnerCall<'a>) -> RunFuture<'a> {
            let marker = call.into_parts().input_marker.map(<[u8]>::to_vec);
            self.seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((request.credential_profile.clone(), marker));
            Box::pin(std::future::ready(Ok(ProcessOutput {
                code: Some(0),
                stdout: String::new(),
                stderr: String::new(),
                duration: Duration::ZERO,
                timed_out: false,
                output_limited: false,
            })))
        }
    }

    #[test]
    fn a_wrapping_runner_carries_the_marker_to_the_runner_it_wraps() {
        let pools = [pool("max", "claude-code", Some("/profiles/personal"))];
        let request = reviewer("claude-code");
        let inner = Arc::new(SeesTheCall::default());
        let runner = profiled(Arc::clone(&inner) as Arc<dyn Runner>, &pools);

        runner
            .run_blocking_with(&request, RunnerCall::default().holding_input_until(b"QX7"))
            .expect("the inner runner answers every request");

        assert_eq!(
            *inner.seen.lock().unwrap_or_else(PoisonError::into_inner),
            vec![(
                Some(PathBuf::from("/profiles/personal")),
                Some(b"QX7".to_vec())
            )],
            "the request was stamped, so the wrapper rebuilt the call on its way through; the \
             rebuilt call must still hold its input until the marker"
        );
    }

    #[test]
    fn a_request_from_an_agent_whose_pool_has_no_profile_goes_through_untouched() {
        let pools = [
            pool("max", "claude-code", None),
            pool("work", "codex", Some("/profiles/work")),
        ];
        let request = reviewer("claude-code");

        let seen = through(&pools, &request);

        assert!(
            same(&seen, &request),
            "an agent with an unprofiled pool had its request changed: {seen:?}"
        );
        assert_eq!(seen.credential_profile, None);
    }

    #[test]
    fn the_first_pool_for_an_agent_decides_its_profile_as_everywhere_else() {
        let pools = [
            pool("max", "claude-code", None),
            pool("spare", "claude-code", Some("/profiles/spare")),
        ];
        let request = reviewer("claude-code");

        let seen = through(&pools, &request);

        assert_eq!(
            seen.credential_profile, None,
            "`assembly::pool_for` binds a reviewer to its agent's first candidate pool; a \
             later pool's profile was applied to it"
        );
    }

    #[test]
    fn a_worker_request_keeps_the_credentials_its_attempt_was_planned_with() {
        let pools = [
            pool("max", "claude-code", Some("/profiles/personal")),
            pool("spare", "claude-code", Some("/profiles/spare")),
        ];
        let unprofiled = worker("claude-code");
        let on_spare =
            worker("claude-code").with_credential_profile(PathBuf::from("/profiles/spare"));

        let seen_unprofiled = through(&pools, &unprofiled);
        let seen_on_spare = through(&pools, &on_spare);

        assert_eq!(
            (
                seen_unprofiled.credential_profile.clone(),
                seen_on_spare.credential_profile.clone(),
            ),
            (None, Some(PathBuf::from("/profiles/spare"))),
            "a worker planned with no profile, then one planned on `spare`: the wrapper \
             put its agent's first pool's profile over what the attempt's plan decided"
        );
        assert!(
            same(&seen_unprofiled, &unprofiled) && same(&seen_on_spare, &on_spare),
            "a worker request was changed on its way through: {seen_unprofiled:?}, \
             {seen_on_spare:?}"
        );
    }

    #[test]
    fn a_probe_that_already_carries_a_profile_keeps_it() {
        let pools = [
            pool("max", "claude-code", Some("/profiles/personal")),
            pool("spare", "claude-code", Some("/profiles/spare")),
        ];
        let unprofiled = crate::agent::probe_request(
            "claude-code",
            CommandSpec::new("claude")
                .arg("auth")
                .arg("status")
                .arg("--json"),
            2,
            Duration::from_secs(30),
        )
        .expect("a probe request");
        let on_spare = unprofiled
            .clone()
            .with_credential_profile(PathBuf::from("/profiles/spare"));

        let seen_unprofiled = through(&pools, &unprofiled);
        let seen_on_spare = through(&pools, &on_spare);

        assert_eq!(
            (
                seen_unprofiled.credential_profile.clone(),
                seen_on_spare.credential_profile.clone(),
            ),
            (
                Some(PathBuf::from("/profiles/personal")),
                Some(PathBuf::from("/profiles/spare")),
            ),
            "a probe with no profile takes its agent's first pool's, and one that already \
             names `spare`'s keeps it, as pre-flight's discovery under a further pool needs"
        );
        assert!(
            same(&seen_on_spare, &on_spare),
            "a probe that carried a profile was changed on its way through: {seen_on_spare:?}"
        );
    }

    #[test]
    fn a_further_accounts_probe_reaches_the_runner_with_exactly_its_own_account() {
        let pools = [
            pool("max", "claude-code", Some("/profiles/personal")),
            pool("default", "claude-code", None),
        ];
        let auth_status = |ordinal: u32| {
            crate::agent::probe_request(
                "claude-code",
                CommandSpec::new("claude")
                    .arg("auth")
                    .arg("status")
                    .arg("--json"),
                ordinal,
                Duration::from_secs(30),
            )
            .expect("a probe request")
        };
        let further = auth_status(PreflightIdentities::FURTHER_POOL_STRIDE + 2);
        let own = auth_status(2);

        let seen_further = through(&pools, &further);
        let seen_own = through(&pools, &own);

        assert_eq!(
            (
                seen_further.credential_profile.clone(),
                seen_own.credential_profile.clone(),
            ),
            (None, Some(PathBuf::from("/profiles/personal"))),
            "a further account's discovery, here the default account's, carries no profile and \
             must reach the CLI with none, while the adapter's own probe takes its agent's first \
             pool's profile"
        );
        assert!(
            same(&seen_further, &further),
            "a further account's probe was changed on its way through: {seen_further:?}"
        );
    }

    #[test]
    fn a_request_with_no_agent_goes_through_untouched() {
        let pools = [pool("max", "claude-code", Some("/profiles/personal"))];
        let gate = gate_request(
            CommandSpec::new("sh").arg("-c").arg("cargo test"),
            PathBuf::from("/tmp/ws"),
            Duration::from_secs(30),
            invocation(AttemptRole::Gate(0)),
        );

        let seen = through(&pools, &gate);

        assert!(
            same(&seen, &gate),
            "a gate was given a credential profile, or otherwise changed: {seen:?}"
        );
        assert_eq!(seen.credential_profile, None);
    }

    #[test]
    fn with_no_profiled_pool_the_runner_is_not_wrapped_at_all() {
        let recording: Arc<dyn Runner> = Arc::new(Recording::default());
        for pools in [
            Vec::new(),
            vec![
                pool("max", "claude-code", None),
                pool("work", "codex", None),
            ],
        ] {
            let runner = profiled(Arc::clone(&recording), &pools);
            assert!(
                Arc::ptr_eq(&runner, &recording),
                "a run with no profiled pool got a wrapper over its runner: {pools:?}"
            );
        }
    }

    #[test]
    fn a_profile_is_the_configured_string_used_as_a_path() {
        let pools = [pool("max", "claude-code", Some("~/profiles/personal"))];

        let seen = through(&pools, &reviewer("claude-code"));

        assert_eq!(
            seen.credential_profile,
            Some(PathBuf::from("~/profiles/personal")),
            "the configuration has no `~/` expansion helper, so the profile is \
             passed as written; pre-flight is where it is checked"
        );
    }

    #[test]
    fn a_reviewer_takes_the_included_pools_profile_and_the_adapters_probe_the_first_listed_pools() {
        const PAID: &str = "/profiles/paid";
        const INCLUDED: &str = "/profiles/included";

        let integration_reviewer = review_request(
            CommandSpec::new("claude-code").arg("--review"),
            PathBuf::from("/tmp/ws"),
            AgentId::new("claude-code"),
            Duration::from_secs(30),
            SequenceIdentities::new(SequenceId(0)).review_pass(0, 0),
        );
        let probe = |ordinal: u32| {
            crate::agent::probe_request(
                "claude-code",
                CommandSpec::new("claude").arg("--version"),
                ordinal,
                Duration::from_secs(30),
            )
            .expect("a probe request")
        };

        for paid_kind in [PoolKind::Credits, PoolKind::ApiKey] {
            for (paid_profile, included_profile) in [
                (Some(PAID), Some(INCLUDED)),
                (Some(PAID), None),
                (None, Some(INCLUDED)),
            ] {
                let mut paid = Pool::discovered("paid", paid_kind, "claude-code", Vec::new());
                paid.profile = paid_profile.map(str::to_owned);
                let pools = [paid, pool("max", "claude-code", included_profile)];
                let case = format!(
                    "a {paid_kind:?} pool with profile {paid_profile:?} listed first, and a \
                     subscription pool with {included_profile:?} second"
                );

                for request in [reviewer("claude-code"), integration_reviewer.clone()] {
                    assert_eq!(
                        through(&pools, &request).credential_profile,
                        included_profile.map(PathBuf::from),
                        "{case}: a reviewer, here {:?}, runs under the profile of the pool it was \
                         planned on, its agent's included one, and never the paid pool's",
                        request.invocation
                    );
                }
                for ordinal in [0, 1, 2] {
                    assert_eq!(
                        through(&pools, &probe(ordinal)).credential_profile,
                        paid_profile.map(PathBuf::from),
                        "{case}: an unprofiled probe, ordinal {ordinal}, is asked about its \
                         agent's first listed pool, as pre-flight's checks are"
                    );
                }
            }
        }
    }
}
