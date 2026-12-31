#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use super::*;
use crate::rundir::{HuskDisposition, Reclaimable};
use crate::runner::container::runtime::{
    ContainerExecution, CreatedContainer, DiscoveredContainer, ImageInspection, Liveness,
    QuestionBound, RuntimeError, RuntimeOp, StopMode,
};
use crate::topology::effects::{EffectSiteId, HookPhase, Injection};

type ContainerState = BTreeMap<String, (Liveness, BTreeMap<String, String>)>;

#[derive(Debug, Default)]
pub(in super::super) struct Inventory {
    reachable: bool,
    images: BTreeMap<String, (String, Option<String>)>,
    volumes: Vec<String>,
    state: Mutex<ContainerState>,
    ops: Mutex<Vec<String>>,
}

impl Inventory {
    pub(in super::super) fn reachable() -> Self {
        Self {
            reachable: true,
            ..Self::default()
        }
    }

    pub(in super::super) fn with_image(
        mut self,
        reference: &str,
        id: &str,
        digest: Option<&str>,
    ) -> Self {
        self.images.insert(
            reference.to_owned(),
            (id.to_owned(), digest.map(str::to_owned)),
        );
        self
    }

    pub(in super::super) fn with_volume(mut self, name: &str) -> Self {
        self.volumes.push(name.to_owned());
        self
    }

    fn seed_running(&self, name: &str, labels: BTreeMap<String, String>) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(name.to_owned(), (Liveness::Running, labels));
    }

    fn ops(&self) -> Vec<String> {
        self.ops
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn note(&self, what: String) {
        self.ops
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(what);
    }
}

impl crate::runner::container::runtime::ContainerRuntime for Inventory {
    fn probe(&self) -> Result<(), RuntimeError> {
        if self.reachable {
            Ok(())
        } else {
            Err(RuntimeError::Unreachable {
                operation: RuntimeOp::Probe,
                detail: "no runtime on this machine".to_owned(),
            })
        }
    }

    fn image_by_reference(&self, reference: &str) -> Result<Option<ImageInspection>, RuntimeError> {
        Ok(self
            .images
            .get(reference)
            .map(|(id, digest)| ImageInspection {
                id: id.clone(),
                digest: digest.clone(),
                references: vec![reference.to_owned()],
            }))
    }

    fn image_by_id(&self, id: &str) -> Result<Option<ImageInspection>, RuntimeError> {
        Ok(self
            .images
            .values()
            .find(|(known, _)| known == id)
            .map(|(known, digest)| ImageInspection {
                id: known.clone(),
                digest: digest.clone(),
                references: Vec::new(),
            }))
    }

    fn volume_present(&self, name: &str) -> Result<bool, RuntimeError> {
        Ok(self.volumes.iter().any(|known| known == name))
    }

    fn containers_with_label(
        &self,
        key: &str,
        value: &str,
    ) -> Result<Vec<DiscoveredContainer>, RuntimeError> {
        Ok(self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(_, (_, labels))| labels.get(key).map(String::as_str) == Some(value))
            .map(|(name, (_, labels))| DiscoveredContainer {
                name: name.clone(),
                labels: labels.clone(),
            })
            .collect())
    }

    fn observe(&self, name: &str, _: QuestionBound<'_>) -> Result<Liveness, RuntimeError> {
        Ok(self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name)
            .map_or(Liveness::Gone, |(liveness, _)| *liveness))
    }

    fn collect(&self, _name: &str) -> Result<ContainerExecution, RuntimeError> {
        Ok(ContainerExecution {
            exit_code: Some(0),
            stdout: Vec::new(),
            stderr: Vec::new(),
            output_limited: false,
        })
    }

    fn create(
        &self,
        covered: crate::runner::container::CoveredCreate<'_>,
    ) -> Result<CreatedContainer, RuntimeError> {
        let spec = covered.spec();
        self.note(format!("create {}", spec.name));
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(spec.name.clone(), (Liveness::Exited, spec.labels.clone()));
        Ok(CreatedContainer {
            name: spec.name.clone(),
            reported_image_id: spec.image_id.clone(),
        })
    }

    fn start(
        &self,
        covered: crate::runner::container::CoveredStart<'_>,
    ) -> Result<(), RuntimeError> {
        let name = covered.name();
        self.note(format!("start {name}"));
        Ok(())
    }

    fn stop(
        &self,
        name: &str,
        mode: StopMode,
    ) -> Result<crate::runner::container::runtime::Settled, RuntimeError> {
        self.note(format!("stop {name} {}", mode.name()));
        if let Some(entry) = self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(name)
        {
            entry.0 = Liveness::Exited;
        }
        Ok(crate::runner::container::runtime::Settled::ProcessGone)
    }

    fn remove(
        &self,
        name: &str,
    ) -> Result<crate::runner::container::runtime::Settled, RuntimeError> {
        self.note(format!("remove {name}"));
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(name);
        Ok(crate::runner::container::runtime::Settled::ProcessGone)
    }

    fn reaper_program(&self) -> PathBuf {
        PathBuf::from(crate::runner::container::NO_OP_REAPER_PROGRAM)
    }
}

pub(in super::super) const IMAGE_REFERENCE: &str = "ghcr.io/upstroke/sandbox:1";
pub(in super::super) const IMAGE_ID: &str =
    "sha256:cccc111122223333444455556666777788889999aaaabbbbccccddddeeeeffff";
pub(in super::super) const CREDENTIAL_VOLUME: &str = "upstroke-creds-codex";

pub(in super::super) fn container_selection() -> crate::config::RunnerSelection {
    crate::config::RunnerSelection {
        kind: crate::topology::events::RunnerKind::Container,
        image: Some(IMAGE_REFERENCE.to_owned()),
        credential_volumes: [(AGENT.to_owned(), CREDENTIAL_VOLUME.to_owned())]
            .into_iter()
            .collect(),
        mounts: Vec::new(),
        from_config: true,
    }
}

pub(in super::super) fn container_runtime() -> Inventory {
    Inventory::reachable()
        .with_image(IMAGE_REFERENCE, IMAGE_ID, Some("sha256:manifest"))
        .with_volume(CREDENTIAL_VOLUME)
}

fn container_execution(
    fixture: &Fixture,
    checked: &PreLockChecked,
    hooks: ArmedContainer,
) -> crate::runner::container::exec::ContainerRunner {
    let identity = crate::runner::container::exec::RunIdentity {
        private_root: checked.private_root().to_path_buf(),
        run_id: checked.run_id().to_owned(),
        run_dir: fixture.public(),
        incarnation: checked.incarnation().0.clone(),
        repo_key: fixture.repo_key.as_str().to_owned(),
    };
    crate::runner::container::exec::ContainerRunner::new(
        checked.runner_policy().clone(),
        identity,
        &fixture.repo,
        crate::runner::container::resolve::fixtures::plain_checkout(&fixture.repo.join(".git")),
        crate::runner::container::env::ContainerEnvironment::from_image(vec![(
            "PATH".to_owned(),
            "/usr/bin:/bin".to_owned(),
        )]),
        Box::new(container_runtime()),
    )
    .expect("a container runner over the resolved policy")
    .with_hooks(Box::new(hooks))
}

struct ContainerProbes {
    policy_digest: String,
    workspace: PathBuf,
}

impl ContainerProbes {
    fn over(runner: &crate::runner::container::exec::ContainerRunner, fixture: &Fixture) -> Self {
        Self {
            policy_digest: runner.policy_digest().to_owned(),
            workspace: fixture.repo.clone(),
        }
    }
}

impl crate::engine::topology::create::sealed::Sealed for ContainerProbes {}

impl Probes for ContainerProbes {
    fn policy_digest(&self) -> &str {
        &self.policy_digest
    }

    fn shell(
        &self,
        invocation: InvocationId,
        through: &ShellProbe<'_>,
    ) -> Result<(), UpstrokeError> {
        crate::runner::host::run_shell_probe(
            through,
            crate::gates::ShellKind::Sh,
            self.workspace.clone(),
            invocation,
        )
    }

    fn agent(&self, agent: &str, through: &AgentProbe<'_>) -> Result<(), UpstrokeError> {
        through
            .run_blocking(&probe_request_for(
                PreflightIdentities::agent(agent, 0)?,
                Some(agent),
            ))
            .map(|_output| ())
            .map_err(UpstrokeError::from)
    }

    fn reported_caps(&self) -> Vec<(String, crate::agent::Caps)> {
        bound_caps()
    }
}

#[test]
#[ignore = "spawned as a subprocess by the containerized-probe tests"]
fn container_probe_kill_child() {
    let root =
        PathBuf::from(crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_DIR").expect("dir"));
    let fixture = Fixture::at(&root);
    let selection = container_selection();
    let runtime = container_runtime();
    let checked =
        crate::engine::topology::prelock::check(&crate::engine::topology::prelock::PreLock {
            selection: &selection,
            runtime: Some(&runtime),
            private_root: &fixture.private_root,
            ids: &Fixed::default(),
            mounts: &crate::runner::container::resolve::MountContext::unbound(),
        })
        .expect("the container policy resolves by inspection");
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    let execution = container_execution(&fixture, &checked, hooks.container_double());
    let probes = ContainerProbes::over(&execution, &fixture);
    hooks.faults().arm_phase(
        EffectSiteId::Container(crate::topology::effects::ContainerSite::Start),
        HookPhase::Before,
        Injection::Kill,
    );
    let plan_bytes = normalized_plan();
    let clock = Fixed::default();
    let agents = agents();
    let ledger = std::sync::Mutex::new(InvocationLedger::new());
    let no_root = fixture.no_root();
    let request = Request {
        repo_root: &fixture.repo,
        repo_key: fixture.repo_key.clone(),
        normalized_plan: &plan_bytes,
        inputs: inputs(),
        record: record(&agents, checked.runner_policy().clone()),
        root: &no_root,
        agents: &agents,
        probes: &probes,
        refs: &refs,
        clock: &clock,
        runner: &execution,
        pair: ProbePair::grant(&ledger),
    };
    let mut warnings = Vec::new();
    let _ = create_run(checked, request, &mut hooks, &mut warnings);
    unreachable!("the kill must have taken this process");
}

fn intents(
    private_root: &Path,
) -> Vec<(String, crate::runner::container::intent::ContainerIntent)> {
    let dir = crate::runner::container::intent::containers_dir(private_root);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".intent") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(entry.path()) else {
            continue;
        };
        if let Ok(record) = serde_json::from_str(&text) {
            found.push((name, record));
        }
    }
    found.sort_by(|left, right| left.0.cmp(&right.0));
    found
}

#[test]
fn probe_intent_carries_runner_policy_digest_matching_owner_record() {
    let fixture = Fixture::new("intent-digest");
    let code = spawn_and_wait(
        "engine::topology::create::tests::containers::container_probe_kill_child",
        &fixture.root,
        "container",
        70,
    );
    assert_ne!(code, Some(0), "the child must have died");

    let owner = owner_of(&fixture.private());
    let expected = crate::runner::policy::runner_policy_sha256(&owner.runner);
    let found = intents(&fixture.private_root);
    assert!(
        !found.is_empty(),
        "a containerized probe left no intent under {}",
        crate::runner::container::intent::containers_dir(&fixture.private_root).display()
    );
    for (name, intent) in &found {
        assert_eq!(
            intent.runner_policy_sha256, expected,
            "`{name}`'s intent names a boundary the owner record does not describe"
        );
        assert_eq!(intent.run_id, RUN_ID, "`{name}`");
        assert_eq!(intent.incarnation, INCARNATION, "`{name}`");
        assert_eq!(intent.repo_key, fixture.repo_key.as_str(), "`{name}`");
    }
    assert_ne!(
        expected,
        host_digest(),
        "the fixture ran under the host boundary, so the assertion above is trivially true"
    );

    let fixture = Fixture::new("intent-digest-refusal");
    let probes = RecordingProbes::new("sha256:not-this-run");
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    let mut driver = Driver::new(&fixture, &probes, &refs);
    let refused = driver
        .run(&mut hooks)
        .expect_err("a foreign boundary refuses");
    assert!(
        probes.calls().is_empty(),
        "a probe ran under a boundary the owner record does not describe"
    );
    assert!(
        matches!(*refused.disposition, Disposition::BothHalvesRemoved { .. }),
        "a P4 refusal is a creator error before P5b: {:?}",
        refused.disposition
    );
}

#[test]
fn kill_during_containerized_probe_before_run_started_reclaims_container_and_husk_and_reports_boundary()
 {
    let fixture = Fixture::new("container-kill");
    let code = spawn_and_wait(
        "engine::topology::create::tests::containers::container_probe_kill_child",
        &fixture.root,
        "container",
        71,
    );
    assert_ne!(code, Some(0), "the child must have died");

    assert_eq!(
        crate::rundir::classify_run_dir(&fixture.public()),
        crate::rundir::RunDirClass::Husk
    );
    let found = intents(&fixture.private_root);
    assert_eq!(found.len(), 1, "{found:?}");
    let (file_name, intent) = &found[0];
    let name = crate::runner::container::intent::ContainerName::from_intent_file_name(file_name)
        .expect("the intent file name parses")
        .expect("it is an intent file");

    let runtime = container_runtime();
    runtime.seed_running(
        name.as_str(),
        intent.labels(&fixture.private_root_canonical()),
    );
    let start = crate::runner::container::census::CensusStart::FreshRun {
        incarnation: "01KZTOTHERINCARNATION00001".to_owned(),
    };
    let view = DiscardOnly;
    let liveness = crate::runner::container::runtime::LockProbe;
    let mut hooks = TestHooks::new();
    let complete = crate::runner::container::census::run_startup_census(
        hooks.container(),
        &crate::runner::container::census::Census {
            private_root: &fixture.private_root_canonical(),
            start: &start,
            runtime: &runtime,
            liveness: &liveness,
            view: &view,
        },
    )
    .expect("the census runs");

    let report = complete.report();
    assert_eq!(report.reclaimed.len(), 1, "{report:?}");
    let reclaimed = &report.reclaimed[0];
    assert_eq!(reclaimed.run_id, RUN_ID);
    assert_eq!(reclaimed.incarnation, INCARNATION);
    assert_eq!(
        reclaimed.boundary.digest(),
        Some(intent.runner_policy_sha256.as_str()),
        "the census does not report the reclaimed container's boundary from its intent"
    );
    assert!(
        runtime.ops().iter().any(|op| op.starts_with("stop ")),
        "the container was not killed: {:?}",
        runtime.ops()
    );
    assert!(
        runtime.ops().iter().any(|op| op.starts_with("remove ")),
        "the container was not removed: {:?}",
        runtime.ops()
    );
    assert!(
        intents(&fixture.private_root).is_empty(),
        "the intent survived its container's reclaim"
    );

    let husk = fixture.husk();
    assert!(
        matches!(
            husk.disposition,
            HuskDisposition::Unstarted(Reclaimable::BothHalves)
        ),
        "{:?}",
        husk.disposition
    );
    let crate::rundir::PrivateHalfOwnership::Proven(token) =
        prove_private_half_ownership(&fixture.public(), &fixture.repo_key, &fixture.private_root)
    else {
        panic!("the bound husk must prove");
    };
    remove_private_husk(token, hooks.rundir()).expect("the token authorises this deletion");
    remove_public_husk(&fixture.public(), hooks.rundir()).expect("then the public half");
    assert!(!fixture.private().exists());
    assert!(!fixture.public().exists());
}

#[derive(Debug)]
struct DiscardOnly;

impl crate::runner::container::GitView for DiscardOnly {
    fn materialize(
        &self,
        request: &crate::runner::container::GitViewRequest,
    ) -> Result<PathBuf, UpstrokeError> {
        Ok(request.path.clone())
    }

    fn discard(&self, _path: &Path) -> Result<(), UpstrokeError> {
        Ok(())
    }
}
