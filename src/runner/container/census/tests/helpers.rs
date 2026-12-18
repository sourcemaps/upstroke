#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use super::super::{
    Census, CensusComplete, CensusStart, PrefixBytes, PrefixReplay, PrefixReread, PrefixSync,
    StablePrefixBarrier, run_startup_census, view_path,
};
use crate::error::UpstrokeError;
use crate::rundir::scratch_tree::ScratchTree;
use crate::runner::container::intent::{ContainerIntent, ContainerName};
use crate::runner::container::runtime::{
    ContainerRuntime, ContainerTrace, Liveness, OwnerLiveness, QuestionBound,
};
use crate::runner::container::{ContainerHooks, DisposableDirView, FakeRuntime, RecordingHooks};
use crate::runner::{AgentId, InvocationId, ProbeTarget};

/// A scratch tree for one test, guarded by the token that authorises its
/// deletion.
///
/// The helper here built `temp_dir()/upstroke-census-<tag>-<pid>-<thread>` and pre-cleaned it with a
/// discarded `remove_dir_all` before it had any claim on the name, then
/// returned a root nothing reclaimed (`PR64-CLEANUP-003-SCRATCH-PRECLEAN`,
/// `PR7-SCRATCH-FIXTURE-LEAK`). A thread id distinguishes two fixtures inside
/// one process and nothing else: a second process, or a second run of this one
/// under a pid Windows recycled, reaches the same name. `acquire` refuses an
/// occupied root rather than emptying it, keys on a ULID no recycled pid can
/// supply, and reclaims on drop.
///
/// **Bind the guard to a live local**: `let _ = scratch("x")` drops it at the
/// end of that statement and deletes the fixture.
pub(super) fn scratch(tag: &str) -> ScratchTree {
    let parent = std::env::temp_dir();
    match crate::rundir::scratch_tree::acquire(&parent, tag) {
        Ok(tree) => tree,
        Err(refusal) => panic!(
            "a scratch tree for `{tag}` under {}: {refusal:?}",
            parent.display()
        ),
    }
}

pub(super) const REPO_KEY_A: &str = "0123456789abcdef";
pub(super) const REPO_KEY_B: &str = "fedcba9876543210";
pub(super) const RUN_A: &str = "01KZRN48A4ZK3AEDST3RJ8HMA4";
pub(super) const RUN_B: &str = "01KZS7R0V1ZD6MC290MG350QXF";
pub(super) const RUN_C: &str = "01KZSCCCCCCCCCCCCCCCCCCCCC";
pub(super) const INC_1: &str = "01KZTAAAAAAAAAAAAAAAAAAAAA";
pub(super) const INC_2: &str = "01KZTBBBBBBBBBBBBBBBBBBBBB";
pub(super) const INC_3: &str = "01KZTCCCCCCCCCCCCCCCCCCCCC";
pub(super) const POLICY_A: &str =
    "sha256:4444444444444444444444444444444444444444444444444444444444444444";
pub(super) const POLICY_B: &str =
    "sha256:5555555555555555555555555555555555555555555555555555555555555555";
pub(super) const IMAGE_ID: &str =
    "sha256:1111111111111111111111111111111111111111111111111111111111111111";

pub(super) fn shell_probe() -> InvocationId {
    InvocationId::probe(ProbeTarget::Shell, 0).expect("the shell probe identity")
}

pub(super) fn agent_probe() -> InvocationId {
    InvocationId::probe(ProbeTarget::Agent(AgentId::new("claude-code")), 0).expect("an agent probe")
}

#[derive(Debug, Clone)]
pub(super) struct Owner {
    run_id: &'static str,
    incarnation: &'static str,
    pub(super) repo_key: &'static str,
    pub(super) run_dir: PathBuf,
    pub(super) policy: &'static str,
}

impl Owner {
    pub(super) fn new(
        run_id: &'static str,
        incarnation: &'static str,
        repo_key: &'static str,
    ) -> Self {
        Self {
            run_id,
            incarnation,
            repo_key,
            run_dir: PathBuf::from(format!("/repo/.upstroke/runs/{run_id}")),
            policy: POLICY_A,
        }
    }

    pub(super) fn with_policy(mut self, policy: &'static str) -> Self {
        self.policy = policy;
        self
    }

    pub(super) fn name(&self, invocation: &InvocationId) -> ContainerName {
        ContainerName::new(self.repo_key, self.run_id, self.incarnation, invocation)
            .expect("a container name")
    }

    pub(super) fn with_run_dir(mut self, run_dir: PathBuf) -> Self {
        self.run_dir = run_dir;
        self
    }

    pub(super) fn record(&self, invocation: &InvocationId) -> ContainerIntent {
        ContainerIntent::new(
            self.run_id.to_owned(),
            &self.run_dir,
            self.incarnation.to_owned(),
            self.repo_key.to_owned(),
            invocation.render(),
            self.policy.to_owned(),
        )
    }
}

#[derive(Debug, Default)]
pub(super) struct RecordingLiveness {
    live: Mutex<BTreeSet<PathBuf>>,
    asked: Mutex<Vec<PathBuf>>,
}

impl RecordingLiveness {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn set_live(&self, run_dir: &Path) {
        self.live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(run_dir.to_path_buf());
    }

    pub(super) fn asked(&self) -> Vec<PathBuf> {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl OwnerLiveness for RecordingLiveness {
    fn is_running(&self, public_run_dir: &Path) -> bool {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(public_run_dir.to_path_buf());
        self.live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(public_run_dir)
    }
}

pub(super) struct WedgedRuntime {
    pub(super) inner: Arc<FakeRuntime>,
}

impl ContainerRuntime for WedgedRuntime {
    fn probe(&self) -> Result<(), crate::runner::container::runtime::RuntimeError> {
        self.inner.probe()
    }
    fn image_by_reference(
        &self,
        reference: &str,
    ) -> Result<
        Option<crate::runner::container::runtime::ImageInspection>,
        crate::runner::container::runtime::RuntimeError,
    > {
        self.inner.image_by_reference(reference)
    }
    fn image_by_id(
        &self,
        id: &str,
    ) -> Result<
        Option<crate::runner::container::runtime::ImageInspection>,
        crate::runner::container::runtime::RuntimeError,
    > {
        self.inner.image_by_id(id)
    }
    fn volume_present(
        &self,
        name: &str,
    ) -> Result<bool, crate::runner::container::runtime::RuntimeError> {
        self.inner.volume_present(name)
    }
    fn containers_with_label(
        &self,
        key: &str,
        value: &str,
    ) -> Result<
        Vec<crate::runner::container::runtime::DiscoveredContainer>,
        crate::runner::container::runtime::RuntimeError,
    > {
        self.inner.containers_with_label(key, value)
    }
    fn observe(
        &self,
        name: &str,
        bound: QuestionBound<'_>,
    ) -> Result<Liveness, crate::runner::container::runtime::RuntimeError> {
        self.inner.observe(name, bound)
    }
    fn collect(
        &self,
        name: &str,
    ) -> Result<
        crate::runner::container::runtime::ContainerExecution,
        crate::runner::container::runtime::RuntimeError,
    > {
        self.inner.collect(name)
    }
    fn create(
        &self,
        _covered: crate::runner::container::CoveredCreate<'_>,
    ) -> Result<
        crate::runner::container::runtime::CreatedContainer,
        crate::runner::container::runtime::RuntimeError,
    > {
        unreachable!("a census creates nothing")
    }
    fn start(
        &self,
        _covered: crate::runner::container::CoveredStart<'_>,
    ) -> Result<(), crate::runner::container::runtime::RuntimeError> {
        unreachable!("a census starts nothing")
    }
    fn stop(
        &self,
        _name: &str,
        _mode: crate::runner::container::runtime::StopMode,
    ) -> Result<
        crate::runner::container::runtime::Settled,
        crate::runner::container::runtime::RuntimeError,
    > {
        Ok(crate::runner::container::runtime::Settled::ProcessGone)
    }
    fn remove(
        &self,
        _name: &str,
    ) -> Result<
        crate::runner::container::runtime::Settled,
        crate::runner::container::runtime::RuntimeError,
    > {
        unreachable!("reclaim refuses before `rm` when termination cannot be observed")
    }
}

fn barrier() -> StablePrefixBarrier {
    let bytes = b"{\"event\":\"run_started\"}\n";
    let measured = PrefixBytes::of(bytes);
    StablePrefixBarrier::establish(
        PrefixSync {
            synced_len: measured.len,
        },
        &PrefixReread {
            first: measured.clone(),
            second: measured.clone(),
        },
        &PrefixReplay { replayed: measured },
    )
    .expect("a barrier over a stable prefix")
}

pub(super) fn fresh(incarnation: &str) -> CensusStart {
    CensusStart::FreshRun {
        incarnation: incarnation.to_owned(),
    }
}

pub(super) fn resume(run_id: &str, incarnation: &str) -> CensusStart {
    CensusStart::Resume {
        run_id: run_id.to_owned(),
        incarnation: incarnation.to_owned(),
        barrier: barrier(),
    }
}

pub(super) struct Harness {
    /// The guard over the root [`Harness::new`] acquired, kept for the
    /// harness's whole life so the tree is reclaimed when it drops -- on a
    /// panicking assertion as much as on a normal return.
    _tree: ScratchTree,
    pub(super) root: PathBuf,
    pub(super) trace: ContainerTrace,
    pub(super) runtime: Arc<FakeRuntime>,
    pub(super) liveness: RecordingLiveness,
    view: DisposableDirView,
}

impl Harness {
    pub(super) fn new(tag: &str) -> Self {
        let tree = scratch(tag);
        let root = tree.path().to_path_buf();
        let trace = ContainerTrace::recording();
        Self {
            _tree: tree,
            root,
            runtime: Arc::new(FakeRuntime::new(trace.clone())),
            liveness: RecordingLiveness::new(),
            view: DisposableDirView::new(trace.clone()),
            trace,
        }
    }

    pub(super) fn census(&self, start: &CensusStart) -> Result<CensusComplete, UpstrokeError> {
        let mut hooks = RecordingHooks::new(self.trace.clone());
        self.run_with(&mut hooks, start)
    }

    pub(super) fn run_with(
        &self,
        hooks: &mut dyn ContainerHooks,
        start: &CensusStart,
    ) -> Result<CensusComplete, UpstrokeError> {
        run_startup_census(
            hooks,
            &Census {
                private_root: &self.root,
                start,
                runtime: self.runtime.as_ref(),
                liveness: &self.liveness,
                view: &self.view,
            },
        )
    }

    pub(super) fn holds(&self, name: &ContainerName) -> bool {
        self.runtime.container(name.as_str()).is_some()
    }

    pub(super) fn intent_exists(&self, name: &ContainerName) -> bool {
        name.intent_path(&self.root).exists()
    }

    pub(super) fn view_exists(&self, name: &ContainerName) -> bool {
        view_path(&self.root, name).exists()
    }
}

pub(super) fn at(trace: &ContainerTrace, needle: &str) -> usize {
    trace.position(needle).unwrap_or_else(|| {
        panic!(
            "`{needle}` is not in the trace, which is {:#?}",
            trace.rendered()
        )
    })
}

pub(super) fn refusal(error: &UpstrokeError) -> String {
    match error {
        UpstrokeError::Refused { message } => message.clone(),
        other => panic!("expected a refusal, got {other:?}"),
    }
}
