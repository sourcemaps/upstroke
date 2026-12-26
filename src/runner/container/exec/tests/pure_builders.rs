#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]
use super::super::*;
use super::Fixture;
use super::helpers::{GATED_RUNS, VOLUMES, gate_id};
use crate::gates::ShellKind;
#[cfg(unix)]
use crate::runner::container::intent::LABEL_PRIVATE_ROOT;
use crate::runner::container::resolve::fixtures;
use crate::runner::container::runtime::ContainerTrace;
use crate::runner::container::{GitView, RecordingHooks, list_intents};
use crate::runner::host::{self, HostEnvironment};
use crate::runner::invocation::AttemptRole;
use crate::runner::{
    AgentId, InvocationId, ProbeTarget, RunnerRequest, gate_request, review_request, worker_request,
};
use crate::topology::events::{AttemptNumber, GenerationId, ImageIdentity};
use crate::topology::registry::TaskKey;
use std::collections::BTreeSet;

pub(super) const INCARNATION_2: &str = "01KZTBBBBBBBBBBBBBBBBBBBBB";

pub(super) const IMAGE_ID: &str =
    "sha256:1111111111111111111111111111111111111111111111111111111111111111";

pub(super) const OTHER_IMAGE_ID: &str =
    "sha256:2222222222222222222222222222222222222222222222222222222222222222";

pub(super) const IMAGE_REFERENCE: &str = "ghcr.io/example/upstroke-runner:v1";

pub(super) const MANIFEST_DIGEST: &str =
    "sha256:3333333333333333333333333333333333333333333333333333333333333333";

pub(super) const EVENT_LOG_MARKER: &str = "COORDINATOR-EVENT-LOG-a5f2";

pub(super) fn removal_in_progress_diagnostic(name: &str) -> String {
    format!("Error response from daemon: removal of container {name} is already in progress")
}

pub(super) const IMAGE_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

pub(super) const CWD_RELATIVE_PATH: &str = "/usr/local/bin:.:/usr/bin";

pub(super) fn image_environment() -> ContainerEnvironment {
    ContainerEnvironment::from_image(
        [
            ("PATH", IMAGE_PATH),
            ("HOME", "/root"),
            ("UPSTROKE_IMAGE_MARKER", IMAGE_MARKER_VALUE),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect(),
    )
}

pub(super) fn container_policy() -> RunnerPolicy {
    RunnerPolicy {
        kind: RunnerKind::Container,
        policy: RunnerContract::ContainerV1,
        image: Some(ImageIdentity {
            reference: IMAGE_REFERENCE.to_owned(),
            id: IMAGE_ID.to_owned(),
            digest: Some(MANIFEST_DIGEST.to_owned()),
        }),
        credential_volumes: Some(
            VOLUMES
                .iter()
                .map(|(agent, volume)| ((*agent).to_owned(), (*volume).to_owned()))
                .collect(),
        ),
        mounts: Vec::new(),
    }
}

pub(super) fn worker_id(ordinal: u32) -> InvocationId {
    InvocationId::attempt(
        TaskKey(0),
        GenerationId(0),
        AttemptNumber(1),
        AttemptRole::Worker,
        ordinal,
    )
}

pub(super) fn shell_probe_id() -> InvocationId {
    InvocationId::probe(ProbeTarget::Shell, 0).expect("the shell probe identity")
}

pub(super) fn agent_probe_id(agent: &str) -> InvocationId {
    InvocationId::probe(ProbeTarget::Agent(AgentId::new(agent)), 0)
        .expect("an agent probe identity")
}

pub(super) fn requests(workspace: &Path) -> Vec<RunnerRequest> {
    let claude = AgentId::new("claude-code");
    let spec = ShellKind::Sh.spec("exit 0");
    vec![
        crate::agent::probe_request("claude-code", spec.clone(), 0, Duration::from_secs(10))
            .expect("an agent probe request"),
        host::shell_probe_request(ShellKind::Sh, workspace.to_path_buf(), shell_probe_id()),
        worker_request(
            spec.clone(),
            workspace.to_path_buf(),
            claude.clone(),
            Duration::from_secs(10),
            worker_id(0),
        ),
        gate_request(
            spec.clone(),
            workspace.to_path_buf(),
            Duration::from_secs(10),
            gate_id(0),
        ),
        review_request(
            spec,
            workspace.to_path_buf(),
            claude,
            Duration::from_secs(10),
            InvocationId::attempt(
                TaskKey(0),
                GenerationId(0),
                AttemptNumber(1),
                AttemptRole::ReviewPass(0),
                0,
            ),
        ),
    ]
}

pub(super) fn hostile_bindings(workspace: &Path) -> Vec<RunnerRequest> {
    let claude = AgentId::new("claude-code");
    vec![
        RunnerRequest {
            command: ShellKind::Sh.spec("cargo test"),
            workspace: workspace.to_path_buf(),
            role: ExecutionRole::Gate,
            timeout: Duration::from_secs(10),
            agent: Some(claude.clone()),
            invocation: gate_id(7),
            credential_profile: None,
        },
        RunnerRequest {
            command: ShellKind::Sh.spec("exit 0"),
            workspace: workspace.to_path_buf(),
            role: ExecutionRole::Probe(ProbeTarget::Shell),
            timeout: Duration::from_secs(10),
            agent: Some(claude),
            invocation: shell_probe_id(),
            credential_profile: None,
        },
    ]
}

pub(super) fn sources(mounts: &[Mount]) -> Vec<PathBuf> {
    mounts
        .iter()
        .filter_map(|mount| match mount {
            Mount::Path { source, .. } => Some(source.clone()),
            Mount::Volume { .. } | Mount::Tmpfs { .. } => None,
        })
        .collect()
}

pub(super) fn target_of<'a>(mounts: &'a [Mount], target: &str) -> Option<&'a Mount> {
    mounts.iter().find(|mount| mount.target() == target)
}

pub(super) fn review_pass_id() -> InvocationId {
    InvocationId::attempt(
        TaskKey(0),
        GenerationId(0),
        AttemptNumber(1),
        AttemptRole::ReviewPass(0),
        0,
    )
}

pub(super) fn naming_its_settings(own: &Path) -> crate::runner::CommandSpec {
    crate::runner::CommandSpec::new("claude")
        .arg("-p")
        .arg("--settings")
        .arg(own.to_string_lossy().into_owned())
        .settings_file(Some(own.to_path_buf()))
}

pub(super) fn settings_mounts(mounts: &[Mount]) -> Vec<&Mount> {
    mounts
        .iter()
        .filter(|mount| mount.target().starts_with(BoundaryLayout::DEFAULT_SETTINGS))
        .collect()
}

#[cfg(target_os = "linux")]
pub(super) fn effective_ids() -> ContainerUser {
    let status = std::fs::read_to_string("/proc/self/status").expect("this process's status");
    let effective = |key: &str| -> u32 {
        status
            .lines()
            .find_map(|line| line.strip_prefix(key))
            .and_then(|ids| ids.split_whitespace().nth(1))
            .and_then(|id| id.parse().ok())
            .unwrap_or_else(|| panic!("no effective id after `{key}` in {status}"))
    };
    ContainerUser {
        uid: effective("Uid:"),
        gid: effective("Gid:"),
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
pub(super) fn effective_ids() -> ContainerUser {
    // SAFETY: `geteuid` and `getegid` take no arguments, read no memory of
    // this process's, and always succeed (POSIX.1-2008).
    let (uid, gid) = unsafe { (libc::geteuid(), libc::getegid()) };
    ContainerUser { uid, gid }
}

pub(super) const PROMPT_MARKER: &str = "PROMPT-MARKER-91f3";

pub(super) fn prompt(tag: &str, bytes: usize) -> Vec<u8> {
    let mut payload = format!("{PROMPT_MARKER} {tag}\n").into_bytes();
    let mut state: u32 = 0x9e37_79b9;
    while payload.len() < bytes {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        payload.push(state.to_le_bytes()[0]);
    }
    payload
}

/// A directory as selection records a mount source (`resolve_source`): its
/// canonical spelling, and the identity of the object that spelling names.
#[cfg(unix)]
pub(super) fn recorded_directory(
    path: &Path,
) -> (String, crate::topology::events::MountSourceIdentity) {
    use std::os::unix::fs::MetadataExt as _;
    let canonical = std::fs::canonicalize(path).expect("the directory resolves");
    let metadata = std::fs::metadata(&canonical).expect("the directory");
    (
        canonical.to_str().expect("utf-8").to_owned(),
        crate::topology::events::MountSourceIdentity::Unix {
            kind: crate::topology::events::MountSourceKind::Directory,
            device: metadata.dev(),
            inode: metadata.ino(),
        },
    )
}

#[derive(Debug, Default)]
pub(super) struct FailingView;

impl GitView for FailingView {
    fn materialize(&self, request: &GitViewRequest) -> Result<PathBuf, UpstrokeError> {
        Err(UpstrokeError::Refused {
            message: format!("VIEW-REFUSED for {}", request.path.display()),
        })
    }

    fn discard(&self, _path: &Path) -> Result<(), UpstrokeError> {
        Ok(())
    }
}

pub(super) const PREFERRED_IMAGES: &[&str] = &[
    "upstroke-test/git:v1",
    "alpine:3.20",
    "busybox:latest",
    "debian:stable-slim",
];

pub(super) const GIT_IMAGES: &[&str] = &["upstroke-test/git:v1"];

pub(super) const MARKER_IMAGE: &str = "upstroke-test/git:v1";

pub(super) const IMAGE_MARKER_VALUE: &str = "image-environment-v1";

pub(super) const CREDENTIAL_ENV_IMAGE: &str = "upstroke-test/credenv:v1";

pub(super) const CREDENTIAL_ENV_CONTROL: (&str, &str) = ("GH_CONFIG_DIR", "/image/gh");

pub(super) const ROOM_FOR_A_SLOW_CONTAINER_START: Duration = Duration::from_secs(30);

pub(super) fn skipped(reason: &str) {
    use crate::runner::container::fake::{absent_reason, processes_out_of_sight_reason};
    assert!(
        [absent_reason(), processes_out_of_sight_reason()].contains(&reason.to_owned()),
        "a Docker-gated test skipped for a reason the gate does not know about: {reason}"
    );
}

pub(super) fn no_image(reason: &str) {
    assert!(reason.contains("never pull"), "{reason}");
    assert!(
        crate::util::test_ambient::env_var_os(crate::runner::container::fake::REQUIRE_DOCKER)
            .is_none(),
        "{} is set and a gated test found no usable image: {reason}",
        crate::runner::container::fake::REQUIRE_DOCKER
    );
}

pub(super) fn discover(
    docker: &dyn ContainerRuntime,
    preferred: &[&str],
) -> Result<(String, String), String> {
    for reference in preferred {
        if let Ok(Some(found)) = docker.image_by_reference(reference) {
            return Ok(((*reference).to_owned(), found.id));
        }
    }
    Err(format!(
        "the container runtime holds none of {preferred:?} and these tests never pull \
         (non_goals[1])"
    ))
}

pub(super) fn real_policy(image_id: &str) -> RunnerPolicy {
    RunnerPolicy {
        kind: RunnerKind::Container,
        policy: RunnerContract::ContainerV1,
        image: Some(ImageIdentity {
            reference: "discovered-locally".to_owned(),
            id: image_id.to_owned(),
            digest: None,
        }),
        credential_volumes: None,
        mounts: Vec::new(),
    }
}

pub(super) fn gated_run(tag: &str) -> &'static str {
    GATED_RUNS
        .iter()
        .find(|(name, _)| *name == tag)
        .map(|(_, run)| *run)
        .unwrap_or_else(|| panic!("`{tag}` has no gated run id"))
}

#[cfg(unix)]
pub(super) fn mount(source: &Path, target: &str, read_only: bool) -> crate::config::RunnerMount {
    crate::config::RunnerMount {
        source: source.to_path_buf(),
        target: target.to_owned(),
        read_only,
    }
}

#[cfg(unix)]
pub(super) fn stdout_value(output: &ProcessOutput, key: &str) -> String {
    output
        .stdout
        .lines()
        .find_map(|line| line.strip_prefix(key))
        .unwrap_or_else(|| {
            panic!(
                "`{key}` is not in stdout {:?} / stderr {:?}",
                output.stdout, output.stderr
            )
        })
        .trim()
        .to_owned()
}

pub(super) struct CancelAfter {
    pub(super) inner: RecordingHooks,
    pub(super) cancellation: crate::runner::Cancellation,
    pub(super) at: crate::topology::effects::EffectSiteId,
}

impl ContainerHooks for CancelAfter {
    fn phase(
        &mut self,
        site: crate::topology::effects::EffectSiteId,
        phase: crate::topology::effects::HookPhase,
    ) -> crate::topology::effects::Injection {
        if site == self.at && phase == crate::topology::effects::HookPhase::After {
            self.cancellation.cancel();
        }
        self.inner.phase(site, phase)
    }

    fn trace(&self) -> ContainerTrace {
        self.inner.trace()
    }
}

#[cfg(unix)]
pub(super) fn reaper_spec(private_root: &Path, incarnation: &str) -> CreateSpec {
    CreateSpec {
        name: format!("upstroke-reaper-scope-{incarnation}"),
        image_id: IMAGE_ID.to_owned(),
        labels: [
            (
                LABEL_PRIVATE_ROOT.to_owned(),
                crate::runner::container::intent::private_root_label(private_root),
            ),
            (LABEL_INCARNATION.to_owned(), incarnation.to_owned()),
        ]
        .into_iter()
        .collect(),
        mounts: Vec::new(),
        env: Vec::new(),
        command: Vec::new(),
        workdir: None,
        read_only_root: true,
        user: None,
        open_stdin: false,
    }
}

#[cfg(unix)]
pub(super) fn armed_for(private_root: &Path, incarnation: &str) -> bool {
    crate::agent::proc::armed_container_reaper_selects(
        &crate::runner::container::intent::private_root_label(private_root),
        incarnation,
    )
}

pub(super) struct ProbeEnd {
    pub(super) fate: crate::error::ProcessFate,
    pub(super) cancelled: bool,
    pub(super) message: String,
    pub(super) view_retained: bool,
    pub(super) intent_retained: bool,
    pub(super) registration_kept: bool,
    pub(super) slot_held: bool,
    pub(super) spawn_outage: bool,
}

pub(super) fn assert_settled_and_released(case: &str, end: &ProbeEnd) {
    use crate::error::ProcessFate;

    assert_eq!(
        end.fate,
        ProcessFate::NeverStarted,
        "{case}: {}",
        end.message
    );
    assert!(
        !end.view_retained && !end.intent_retained,
        "{case}: the cancel released the R19 view and the R26 intent: {}",
        end.message
    );
    assert!(
        !end.registration_kept && !end.slot_held,
        "{case}: the ledger released the registration and its slot"
    );
    assert!(
        end.spawn_outage,
        "{case}: a settled pre-start failure is the outage verification settles"
    );
}

pub(super) fn assert_unresolved_and_held(case: &str, end: &ProbeEnd) {
    use crate::error::ProcessFate;

    assert_eq!(end.fate, ProcessFate::Unresolved, "{case}: {}", end.message);
    assert!(
        !end.cancelled,
        "{case}: not a plain cancellation: {}",
        end.message
    );
    assert!(
        end.view_retained && end.intent_retained,
        "{case}: the R19 view and the R26 intent are kept for the census: {}",
        end.message
    );
    assert!(
        end.registration_kept && end.slot_held,
        "{case}: the ledger keeps the registration and its slot"
    );
    assert!(
        !end.spawn_outage,
        "{case}: no RunnerSpawnFailure outage is settled over an unresolved process"
    );
    assert!(
        end.message.contains(ProcessFate::Unresolved.describe())
            && end.message.contains("deliberately retained"),
        "{case}: the error names the unresolved fate and the residue it keeps: {}",
        end.message
    );
}

#[cfg(unix)]
pub(super) fn every_container_is_created_as_the_coordinators_user() {
    let expected = effective_ids();
    let fixture = Fixture::new("container-user", true);
    let runner = fixture.runner();
    let mut roles = BTreeSet::new();
    for request in requests(&fixture.task_a) {
        let plan = runner.plan(&request).expect("plans");
        assert_eq!(
            plan.launch.spec.user,
            Some(expected),
            "{:?} is not created as the coordinator's effective uid and gid",
            request.role
        );
        let args = crate::runner::container::docker_create_arguments(&plan.launch.spec)
            .expect("the planned mounts are carried exactly");
        let at = args
            .iter()
            .position(|arg| arg == "--user")
            .unwrap_or_else(|| panic!("{:?}: no --user in {args:?}", request.role));
        assert_eq!(
            args.get(at + 1),
            Some(&format!("{}:{}", expected.uid, expected.gid)),
            "{:?}: {args:?}",
            request.role
        );
        assert!(
            at < args
                .iter()
                .position(|arg| *arg == plan.launch.spec.image_id)
                .expect("the image id"),
            "{:?}: --user is an option of `docker create`, before the image: {args:?}",
            request.role
        );
        roles.insert(request.role.label());
    }
    assert_eq!(
        roles.len(),
        5,
        "both probes, the worker, the gate and the reviewer: {roles:?}"
    );
}

#[cfg(not(unix))]
pub(super) fn every_container_keeps_the_images_user_off_unix() {
    let fixture = Fixture::new("container-user", true);
    let runner = fixture.runner();
    for request in requests(&fixture.task_a) {
        let plan = runner.plan(&request).expect("plans");
        assert_eq!(plan.launch.spec.user, None, "{:?}", request.role);
        assert!(
            !crate::runner::container::docker_create_arguments(&plan.launch.spec)
                .expect("the planned mounts are carried exactly")
                .contains(&"--user".to_owned()),
            "{:?}",
            request.role
        );
    }
}

pub(super) fn the_credential_volume_is_mounted_exactly_when_its_location_is_supplied() {
    let fixture = Fixture::new("creds", true);
    let with_volumes = fixture.runner();
    let without_volumes = ContainerRunner::new(
        RunnerPolicy {
            credential_volumes: None,
            ..container_policy()
        },
        fixture.identity.clone(),
        &fixture.repo,
        fixtures::plain_checkout(&fixture.repo.join(".git")),
        image_environment(),
        Box::new(fixture.runtime.clone()),
    )
    .expect("a container policy with no volumes")
    .with_poll(Duration::ZERO);

    let mut mounted = 0_usize;
    let mut cells = 0_usize;
    let mut volume_names: BTreeSet<String> = BTreeSet::new();
    for (recorded, runner) in [(true, &with_volumes), (false, &without_volumes)] {
        for request in requests(&fixture.task_a) {
            let plan = runner.plan(&request).expect("plans");
            let volume = plan.mounts().iter().find_map(|mount| match mount {
                Mount::Volume { name, target, .. } => Some((name.clone(), target.clone())),
                Mount::Path { .. } | Mount::Tmpfs { .. } => None,
            });
            let key = request.agent.as_ref().and_then(host::credential_location);
            let in_env = key.and_then(|key| {
                plan.env()
                    .iter()
                    .find(|(name, _)| name == key)
                    .map(|(_, value)| value.clone())
                    .filter(|value| !value.is_empty())
            });
            let expected =
                recorded && supplies_credential_location(&request.role) && request.agent.is_some();
            if let Some(key) = key {
                assert!(
                    plan.env().iter().any(|(name, _)| name == key),
                    "{} (recorded: {recorded}): `{key}` is not named at all, so the recorded \
                     image's own value reaches the container",
                    request.role
                );
            }
            assert_eq!(
                volume.is_some(),
                expected,
                "{} (recorded: {recorded}) mounted {volume:?}",
                request.role
            );
            assert_eq!(
                in_env.is_some(),
                volume.is_some(),
                "{}: the mount and the location disagree — {volume:?} vs {in_env:?}",
                request.role
            );
            if let (Some((name, target)), Some(value)) = (volume, in_env) {
                assert_eq!(
                    target, value,
                    "{}: the variable points elsewhere",
                    request.role
                );
                volume_names.insert(name);
                mounted += 1;
            }
            assert_eq!(
                runner
                    .credential_volume_for(&request.role, request.agent.as_ref())
                    .is_some(),
                expected,
                "{}",
                request.role
            );
            cells += 1;
        }
    }
    assert_eq!(cells, 10, "five roles crossed with recorded/absent");
    assert_eq!(mounted, 3, "implement, review and the agent probe, once");

    let mut hostile_cells = 0_usize;
    for request in hostile_bindings(&fixture.task_a) {
        assert!(request.agent.is_some(), "the fixture bound no agent");
        assert!(
            !supplies_credential_location(&request.role),
            "{}: this role does take credentials, so the cell is not hostile",
            request.role
        );
        assert!(
            fixture
                .runtime
                .volume_present("upstroke-creds-claude")
                .expect("reachable"),
            "the volume this role must not receive does not exist"
        );
        let plan = with_volumes.plan(&request).expect("plans");
        assert!(
            !plan
                .mounts()
                .iter()
                .any(|mount| matches!(mount, Mount::Volume { .. })),
            "{}: a role that takes no credentials was handed a credential volume — \
             `host-v1` refuses this shape whatever agent the request names",
            request.role
        );
        assert_eq!(
            plan.env()
                .iter()
                .find(|(key, _)| key == "CLAUDE_CONFIG_DIR")
                .map(|(_, value)| value.as_str()),
            Some(""),
            "{}: and it was told where they live",
            request.role
        );
        assert_eq!(
            with_volumes.credential_volume_for(&request.role, request.agent.as_ref()),
            None,
            "{}",
            request.role
        );
        hostile_cells += 1;
    }
    assert_eq!(
        hostile_cells, 2,
        "a gate and a shell probe, each bound anyway"
    );
    assert_eq!(
        volume_names,
        BTreeSet::from(["upstroke-creds-claude".to_owned()]),
        "the volume is the one the record names for that agent"
    );
}

pub(super) fn host_and_container_compose_the_same_environment_for_every_role() {
    let base: Vec<(String, String)> = [
        ("PATH", "/usr/local/bin:/usr/bin:/bin"),
        ("HOME", "/root"),
        ("LANG", "C.UTF-8"),
        ("CLAUDE_CONFIG_DIR", "/host/claude"),
        ("UPSTROKE_SHARED", "shared"),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value.to_owned()))
    .collect();
    let host_base: Vec<(std::ffi::OsString, std::ffi::OsString)> = base
        .iter()
        .map(|(key, value)| (key.into(), value.into()))
        .collect();
    let host_env =
        HostEnvironment::with_base(host_base, super::super::super::env::CONTAINER_KEY_CASE);
    let container_env =
        ContainerEnvironment::with_base(base.clone(), super::super::super::env::CONTAINER_KEY_CASE);
    let volumes: BTreeMap<String, String> = VOLUMES
        .iter()
        .map(|(agent, volume)| ((*agent).to_owned(), (*volume).to_owned()))
        .collect();
    let layout = BoundaryLayout::new();
    let overlay = vec![
        ("UPSTROKE_OVERLAY".to_owned(), "1".to_owned()),
        ("LANG".to_owned(), "en_GB.UTF-8".to_owned()),
    ];

    let mut supplied_locations = 0_usize;
    let mut rows = 0_usize;
    for role in ExecutionRole::all() {
        let agent = match &role {
            ExecutionRole::Probe(ProbeTarget::Agent(agent)) => Some(agent.clone()),
            ExecutionRole::Implement | ExecutionRole::Review => Some(AgentId::new("claude-code")),
            ExecutionRole::Gate | ExecutionRole::Probe(ProbeTarget::Shell) => None,
        };
        let scope = RoleScope {
            role: &role,
            agent: agent.as_ref(),
            volumes: &volumes,
            layout: &layout,
        };
        let mut host_composed: BTreeMap<String, String> = host_env
            .compose(&role, agent.as_ref(), None, &overlay)
            .expect("the host composes")
            .into_iter()
            .map(|(key, value)| {
                (
                    key.to_string_lossy().into_owned(),
                    value.to_string_lossy().into_owned(),
                )
            })
            .collect();
        // The one key the two boundaries compose by different mechanisms since PR12's Q2:
        // this host environment's default object graph (`Recorded`) disables replacements
        // with the process-wide variable, and the container states the same policy in the
        // role's projected view config instead, so that other repositories keep theirs.
        // Named and checked here rather than compared.
        assert_eq!(
            host_composed
                .remove(crate::workspace_manager::NO_REPLACEMENT_OBJECTS.0)
                .as_deref(),
            Some(crate::workspace_manager::NO_REPLACEMENT_OBJECTS.1),
            "{role}: the host's default object graph composes the process-wide variable"
        );
        let container_composed: BTreeMap<String, String> = container_env
            .compose(&scope, &overlay)
            .expect("the container composes")
            .into_iter()
            .collect();
        assert!(
            !container_composed.contains_key(crate::workspace_manager::NO_REPLACEMENT_OBJECTS.0),
            "{role}: the container composed a process-wide replacement setting"
        );

        let withheld: BTreeMap<String, String> = container_env
            .withheld_credential_locations(&scope)
            .into_iter()
            .collect();
        for (key, value) in &withheld {
            assert_eq!(value, "", "{role}: `{key}` is withheld with a value");
            assert!(
                !host_composed.contains_key(key),
                "{role}: the host supplies `{key}`, so the container must not withhold it"
            );
            assert_eq!(
                container_composed.get(key).map(String::as_str),
                Some(""),
                "{role}: `{key}` is withheld and is not in the composed vector, so the \
                 image's own value reaches the container"
            );
        }
        let container_supplied: Vec<&String> = container_composed
            .keys()
            .filter(|key| !withheld.contains_key(*key))
            .collect();
        assert_eq!(
            host_composed.keys().collect::<Vec<_>>(),
            container_supplied,
            "{role}: the two runners composed different key sets"
        );
        let location = agent.as_ref().and_then(host::credential_location);
        for (key, host_value) in &host_composed {
            let container_value = &container_composed[key];
            if Some(key.as_str()) == location {
                assert_eq!(host_value, "/host/claude");
                assert_eq!(
                    container_value,
                    &layout.credentials(agent.as_ref().expect("an agent")),
                    "{role}: the container named a location that is not its own"
                );
                supplied_locations += 1;
            } else {
                assert_eq!(
                    host_value, container_value,
                    "{role}: `{key}` composed differently"
                );
            }
        }
        for reserved in host::reserved_keys() {
            let bad = vec![(reserved.to_owned(), "x".to_owned())];
            host_env
                .compose(&role, agent.as_ref(), None, &bad)
                .expect_err("the host refuses");
            container_env
                .compose(&scope, &bad)
                .expect_err("and so does the container");
        }
        rows += 1;
    }
    assert_eq!(rows, 5, "all five roles, both probe targets");
    assert_eq!(
        supplied_locations, 3,
        "implement, review and the agent probe get a location at both boundaries"
    );
    assert!(base.iter().any(|(key, _)| key == "CLAUDE_CONFIG_DIR"));
}

pub(super) fn the_working_directory_is_the_runners_own_for_every_role() {
    let fixture = Fixture::new("workdir", true);
    let runner = fixture.runner();
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    for request in requests(&fixture.task_a) {
        let plan = runner.plan(&request).expect("plans");
        let workdir =
            plan.launch.spec.workdir.clone().unwrap_or_else(|| {
                panic!("{}: the image chose the working directory", request.role)
            });
        seen.insert(request.role.label(), workdir);
    }
    assert_eq!(
        seen,
        BTreeMap::from([
            ("implement".to_owned(), "/upstroke/workspace".to_owned()),
            ("gate".to_owned(), "/upstroke/workspace".to_owned()),
            ("review".to_owned(), "/upstroke/workspace".to_owned()),
            ("probe(shell)".to_owned(), "/tmp".to_owned()),
            ("probe(claude-code)".to_owned(), "/tmp".to_owned()),
        ]),
        "the working directory rule moved"
    );
    for request in requests(&fixture.task_a) {
        let plan = runner.plan(&request).expect("plans");
        let workdir = plan.launch.spec.workdir.clone().expect("pinned");
        assert!(
            plan.mounts().iter().any(|mount| mount.target() == workdir),
            "{}: the working directory `{workdir}` is not a declared mount",
            request.role
        );
    }
}

pub(super) fn a_cwd_relative_or_absent_path_refuses_every_role_before_any_effect() {
    let fixture = Fixture::new("hostile-path", true);
    let cases: Vec<(&str, ContainerEnvironment, &str)> = vec![
        (
            "a relative component",
            ContainerEnvironment::from_image(vec![(
                "PATH".to_owned(),
                CWD_RELATIVE_PATH.to_owned(),
            )]),
            "DESIGN.md:612",
        ),
        (
            "no PATH at all — the production default",
            ContainerEnvironment::inherited(),
            "names no `PATH`",
        ),
    ];
    let mut refused = 0_usize;
    for (tag, environment, expected) in cases {
        let runner = ContainerRunner::new(
            container_policy(),
            fixture.identity.clone(),
            &fixture.repo,
            fixtures::plain_checkout(&fixture.repo.join(".git")),
            environment,
            Box::new(fixture.runtime.clone()),
        )
        .expect("a container policy");
        for request in requests(&fixture.task_a) {
            let refusal = runner
                .plan(&request)
                .expect_err("an environment that cannot certify resolution is refused");
            assert!(
                refusal.to_string().contains(expected),
                "{tag} / {}: {refusal}",
                request.role
            );
            refused += 1;
        }
    }
    assert_eq!(refused, 2 * 5, "two hostile bases crossed with five roles");

    assert!(
        list_intents(&fixture.private_root)
            .expect("scan")
            .is_empty()
    );
    assert!(fixture.runtime.fake().container_names().is_empty());

    let runner = fixture.runner();
    let mut supplied: BTreeSet<String> = BTreeSet::new();
    for request in requests(&fixture.task_a) {
        let plan = runner.plan(&request).expect("plans");
        supplied.insert(
            plan.env()
                .iter()
                .find(|(key, _)| key == "PATH")
                .map(|(_, value)| value.clone())
                .expect("the runner supplies PATH"),
        );
    }
    assert_eq!(
        supplied,
        BTreeSet::from([IMAGE_PATH.to_owned()]),
        "the five roles do not execute under one PATH"
    );
}
