use std::sync::Arc;

use crate::agent::AdapterSource;
use crate::error::UpstrokeError;
use crate::runner::{ExecutionRole, RunFuture, Runner, RunnerCall, RunnerError, RunnerRequest};
use crate::workspace_manager::ComposedCommonDir;

type SharedAdapters = Arc<dyn AdapterSource + Send + Sync>;

/// Wraps `inner` so that a worker or reviewer request asks its agent's adapter once more, right
/// before its process starts: the command was built before the invocation waited for its slot, and
/// other work may have changed the checkout meanwhile. Without shareable `adapters` nothing is
/// wrapped: only a run of one invocation at a time accepts such a source, and nothing waits there.
pub(super) fn start_checked(
    inner: Arc<dyn Runner>,
    adapters: Option<SharedAdapters>,
) -> Arc<dyn Runner> {
    match adapters {
        None => inner,
        Some(adapters) => Arc::new(StartChecked { inner, adapters }),
    }
}

struct StartChecked {
    inner: Arc<dyn Runner>,
    adapters: SharedAdapters,
}

impl StartChecked {
    fn check(&self, request: &RunnerRequest) -> Result<(), UpstrokeError> {
        match request.role {
            ExecutionRole::Implement | ExecutionRole::Review => {}
            ExecutionRole::Probe(_) | ExecutionRole::Gate => return Ok(()),
        }
        let adapter = request
            .agent
            .as_ref()
            .and_then(|agent| self.adapters.get(agent.as_str()));
        match adapter {
            None => Ok(()),
            Some(adapter) => adapter.check_before_start(&request.workspace),
        }
    }
}

impl Runner for StartChecked {
    fn run<'a>(&'a self, request: &'a RunnerRequest, call: RunnerCall<'a>) -> RunFuture<'a> {
        match self.check(request) {
            Ok(()) => self.inner.run(request, call),
            Err(refusal) => Box::pin(std::future::ready(Err(RunnerError::never_started(
                &request.invocation,
                refusal,
            )))),
        }
    }

    fn composed_common_dir(&self, request: &RunnerRequest) -> ComposedCommonDir {
        self.inner.composed_common_dir(request)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::Duration;

    use crate::agent::{AdapterSource, BuiltinAdapters, ProcessOutput, probe_request};
    use crate::error::ProcessFate;
    use crate::runner::invocation::AttemptRole;
    use crate::runner::{
        AgentId, CommandSpec, InvocationId, RunFuture, Runner, RunnerCall, RunnerRequest,
        gate_request, review_request, worker_request,
    };
    use crate::topology::events::{AttemptNumber, GenerationId};
    use crate::topology::registry::TaskKey;
    use crate::workspace_manager::ComposedCommonDir;
    use crate::workspace_manager::fixture::{create_dir, remove_file, scratch, write_file};

    use super::start_checked;

    /// What reached the wrapped runner: each request, with the marker its call held.
    #[derive(Debug, Default)]
    struct Reached {
        seen: Mutex<Vec<(String, Option<Vec<u8>>)>>,
    }

    impl Reached {
        fn take(&self) -> Vec<(String, Option<Vec<u8>>)> {
            std::mem::take(&mut *self.seen.lock().unwrap_or_else(PoisonError::into_inner))
        }
    }

    impl Runner for Reached {
        fn run<'a>(&'a self, request: &'a RunnerRequest, call: RunnerCall<'a>) -> RunFuture<'a> {
            let marker = call.into_parts().input_marker.map(<[u8]>::to_vec);
            self.seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((format!("{request:?}"), marker));
            Box::pin(std::future::ready(Ok(ProcessOutput {
                code: Some(0),
                stdout: String::new(),
                stderr: String::new(),
                duration: Duration::ZERO,
                timed_out: false,
                output_limited: false,
            })))
        }

        fn composed_common_dir(&self, request: &RunnerRequest) -> ComposedCommonDir {
            ComposedCommonDir::Present(request.workspace.clone().into_os_string())
        }
    }

    fn invocation(role: AttemptRole) -> InvocationId {
        InvocationId::attempt(TaskKey(0), GenerationId(0), AttemptNumber(1), role, 0)
    }

    fn worker(agent: &str, checkout: &Path) -> RunnerRequest {
        worker_request(
            CommandSpec::new(agent),
            checkout.to_path_buf(),
            AgentId::new(agent),
            Duration::from_secs(30),
            invocation(AttemptRole::Worker),
        )
    }

    fn reviewer(agent: &str, checkout: &Path) -> RunnerRequest {
        review_request(
            CommandSpec::new(agent),
            checkout.to_path_buf(),
            AgentId::new(agent),
            Duration::from_secs(30),
            invocation(AttemptRole::ReviewPass(0)),
        )
    }

    fn checked(inner: &Arc<Reached>) -> Arc<dyn Runner> {
        start_checked(
            Arc::clone(inner) as Arc<dyn Runner>,
            BuiltinAdapters.shared(),
        )
    }

    #[test]
    fn a_worker_or_reviewer_whose_agent_refuses_its_checkout_never_starts() {
        let tree = scratch("start-check-refused");
        let entry = tree.path().join(".agents").join("hooks.json");
        let inner = Arc::new(Reached::default());
        let runner = checked(&inner);

        for (role, request) in [
            ("worker", worker("antigravity", tree.path())),
            ("reviewer", reviewer("antigravity", tree.path())),
        ] {
            write_file(&entry, b"{}");
            let error = runner
                .run_blocking(&request)
                .expect_err("the checkout names programs");
            assert_eq!(error.fate, ProcessFate::NeverStarted, "{role}: {error}");
            assert_eq!(error.invocation, request.invocation, "{role}");
            assert!(
                error.source.to_string().contains("hooks.json"),
                "{role}: {error}"
            );
            assert_eq!(inner.take(), [], "{role}: the wrapped runner was asked");

            remove_file(&entry);
            runner
                .run_blocking(&request)
                .unwrap_or_else(|error| panic!("{role}: the entry is gone: {error}"));
            assert_eq!(inner.take(), [(format!("{request:?}"), None)], "{role}");
        }
    }

    #[test]
    fn a_request_no_adapter_refuses_reaches_the_runner_as_it_was() {
        let tree = scratch("start-check-passed");
        write_file(&tree.path().join(".agents").join("hooks.json"), b"{}");
        let clean = tree.path().join("clean");
        create_dir(&clean);
        let mut probe = probe_request(
            "antigravity",
            CommandSpec::new("agy").arg("--version"),
            0,
            Duration::from_secs(30),
        )
        .expect("a probe request");
        probe.workspace = tree.path().to_path_buf();
        let gate = gate_request(
            CommandSpec::new("sh").arg("-c").arg("cargo test"),
            tree.path().to_path_buf(),
            Duration::from_secs(30),
            invocation(AttemptRole::Gate(0)),
        );
        let inner = Arc::new(Reached::default());
        let runner = checked(&inner);

        for (case, request) in [
            ("a clean checkout", worker("antigravity", &clean)),
            ("another agent's worker", worker("claude-code", tree.path())),
            ("another agent's reviewer", reviewer("codex", tree.path())),
            ("an unknown agent", worker("no-such-agent", tree.path())),
            ("a gate", gate),
            ("a probe", probe),
        ] {
            runner
                .run_blocking_with(&request, RunnerCall::default().holding_input_until(b"QX7"))
                .unwrap_or_else(|error| panic!("{case}: {error}"));
            assert_eq!(
                inner.take(),
                [(format!("{request:?}"), Some(b"QX7".to_vec()))],
                "{case}"
            );
            assert_eq!(
                runner.composed_common_dir(&request),
                inner.composed_common_dir(&request),
                "{case}"
            );
        }
    }

    #[test]
    fn adapters_that_cannot_be_shared_leave_the_runner_unwrapped() {
        let inner: Arc<dyn Runner> = Arc::new(Reached::default());

        assert!(Arc::ptr_eq(
            &start_checked(Arc::clone(&inner), None),
            &inner
        ));
    }
}
