#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]
use super::super::*;
use super::helpers::{GATED_RUNS, VOLUMES, gate_id};
use crate::gates::ShellKind;
#[cfg(unix)]
use crate::runner::container::intent::LABEL_PRIVATE_ROOT;
use crate::runner::container::runtime::ContainerTrace;
use crate::runner::container::{GitView, RecordingHooks};
use crate::runner::host;
use crate::runner::invocation::AttemptRole;
use crate::runner::{
    AgentId, InvocationId, ProbeTarget, RunnerRequest, gate_request, review_request, worker_request,
};
use crate::topology::events::{AttemptNumber, GenerationId, ImageIdentity};
use crate::topology::registry::TaskKey;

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
        std::env::var_os(crate::runner::container::fake::REQUIRE_DOCKER).is_none(),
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
