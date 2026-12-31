#![cfg_attr(not(test), forbid(clippy::disallowed_methods))]
#![forbid(clippy::disallowed_types, clippy::disallowed_macros)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::agent::ProcessOutput;
use crate::error::ProcessFate;
use crate::error::UpstrokeError;
use crate::rundir::RunPaths;
use crate::runner::policy::runner_policy_sha256;
use crate::runner::{
    AgentId, Cancellation, CommandSpec, ExecutionRole, InvocationId, RunFuture, Runner, RunnerCall,
    RunnerError, RunnerRequest,
};
use crate::topology::events::{RecordedMount, RunnerContract, RunnerKind, RunnerPolicy};

use super::census::ReaperContainerScope;
use super::env::{BoundaryLayout, ContainerEnvironment, RoleScope, supplies_credential_location};
use super::intent::{ContainerIntent, ContainerName, LABEL_INCARNATION, LABEL_PRIVATE_ROOT};
use super::resolve::{
    MountContext, MountExclusion, RepositoryGit, canonical_spelling, mount_label, nested_targets,
    overlap, recheck_recorded_source, refuse_excluded, refuse_recorded_targets,
};
use super::runtime::{
    ContainerRuntime, ContainerTrace, ContainerUser, CreateSpec, Mount, QuestionBound, RuntimeError,
};
use super::view::{self, RoleGitView};
use super::{
    CancelResidue, CauseFate, ContainerHooks, ContainerToRelease, GitView, GitViewRequest,
    LaunchPlan, Launched, NoHooks, create_container, mount_git_view, start_container, write_intent,
};
use crate::topology::effects::ContainerSite;
pub(in crate::runner::container) use cover::{CoveredCreate, CoveredStart};

pub const OUTPUT_LIMIT_BYTES: usize = 16 * 1024 * 1024;

pub const SUPERVISION_POLL: Duration = Duration::from_millis(25);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunIdentity {
    pub private_root: PathBuf,
    pub run_id: String,
    pub run_dir: PathBuf,
    pub incarnation: String,
    pub repo_key: String,
}

#[must_use]
pub const fn receives_a_worktree(role: &ExecutionRole) -> bool {
    match role {
        ExecutionRole::Implement | ExecutionRole::Gate | ExecutionRole::Review => true,
        ExecutionRole::Probe(_) => false,
    }
}

#[must_use]
pub const fn forces_configured_mounts_read_only(role: &ExecutionRole) -> bool {
    match role {
        ExecutionRole::Review | ExecutionRole::Probe(_) => true,
        ExecutionRole::Implement | ExecutionRole::Gate => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Withheld {
    PublicLog,
    SiblingWorktree,
    PrivateArtifacts,
    AuthoritativeGit,
}

impl Withheld {
    pub const ALL: &'static [Self] = &[
        Self::PublicLog,
        Self::SiblingWorktree,
        Self::PrivateArtifacts,
        Self::AuthoritativeGit,
    ];

    #[must_use]
    pub const fn passage(self) -> &'static str {
        match self {
            Self::PublicLog => "DESIGN.md:400 — it never receives the public log",
            Self::SiblingWorktree => "DESIGN.md:400 — it never receives sibling worktrees",
            Self::PrivateArtifacts => "DESIGN.md:400 — it never receives private artifacts",
            Self::AuthoritativeGit => {
                "DESIGN.md:612 — authoritative Git and the event log never cross the boundary"
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confinement {
    entries: Vec<(Withheld, PathBuf)>,
}

impl Confinement {
    #[must_use]
    pub fn of_run(identity: &RunIdentity, repo_root: &Path, git: RepositoryGit<'_>) -> Self {
        let paths =
            RunPaths::with_private_root(repo_root, &identity.run_id, &identity.private_root);
        let execution_root = crate::workspace_manager::execution_root_of(
            &identity.private_root,
            &identity.repo_key,
            &identity.run_id,
        );
        let namespaces = worktree_namespaces(&execution_root);
        let mut entries = vec![
            (Withheld::PublicLog, paths.public),
            (Withheld::PrivateArtifacts, paths.private),
            (
                Withheld::PrivateArtifacts,
                super::intent::containers_dir(&identity.private_root),
            ),
            (Withheld::AuthoritativeGit, repo_root.join(".git")),
        ];
        for directory in [git.git_dir, git.common_dir] {
            if !entries.iter().any(|(_, withheld)| withheld == directory) {
                entries.push((Withheld::AuthoritativeGit, directory.to_path_buf()));
            }
        }
        entries.push((Withheld::SiblingWorktree, execution_root));
        for namespace in namespaces {
            entries.push((Withheld::SiblingWorktree, namespace));
        }
        Self { entries }
    }

    #[must_use]
    pub fn withholding(mut self, category: Withheld, path: impl Into<PathBuf>) -> Self {
        self.entries.push((category, path.into()));
        self
    }

    #[must_use]
    pub fn entries(&self) -> &[(Withheld, PathBuf)] {
        &self.entries
    }

    #[must_use]
    pub fn violations(&self, mounts: &[Mount]) -> Vec<String> {
        let mut found = Vec::new();
        for mount in mounts {
            let Mount::Path { source, target, .. } = mount else {
                continue;
            };
            for (category, withheld) in &self.entries {
                if withheld.starts_with(source) {
                    found.push(format!(
                        "the mount `{}` -> `{target}` would hand the container `{}` ({})",
                        source.display(),
                        withheld.display(),
                        category.passage()
                    ));
                }
            }
        }
        found
    }

    #[must_use]
    pub fn configured_violations(&self, configured: &[Mount]) -> Vec<String> {
        let mut found = Vec::new();
        for mount in configured {
            let Mount::Path { source, target, .. } = mount else {
                continue;
            };
            for (category, withheld) in &self.entries {
                let relation = overlap(source, withheld)
                    .or_else(|| overlap(source, &canonical_spelling(withheld)));
                if let Some(relation) = relation {
                    found.push(format!(
                        "the configured mount `{}` -> `{target}` {relation} `{}` ({})",
                        source.display(),
                        withheld.display(),
                        category.passage()
                    ));
                }
            }
        }
        found
    }
}

#[cfg(unix)]
fn coordinator_user() -> Option<ContainerUser> {
    // SAFETY: `geteuid` and `getegid` take no arguments, read no memory of
    // this process's, and always succeed (POSIX.1-2008); they only report the
    // calling process's effective credentials.
    let (uid, gid) = unsafe { (libc::geteuid(), libc::getegid()) };
    Some(ContainerUser { uid, gid })
}

#[cfg(not(unix))]
const fn coordinator_user() -> Option<ContainerUser> {
    None
}

fn worktree_namespaces(execution_root: &Path) -> Vec<PathBuf> {
    use crate::workspace_manager::{Slot, SnapshotName};
    let representatives = [
        Slot::Task {
            key: "0".to_owned(),
            generation: 0,
        },
        Slot::Staging { sequence: 0 },
        Slot::Snapshot {
            name: SnapshotName::gates(0, 0, 0),
        },
    ];
    let mut namespaces: Vec<PathBuf> = representatives
        .iter()
        .filter_map(|slot| {
            slot.relative()
                .components()
                .next()
                .map(|first| execution_root.join(first))
        })
        .collect();
    namespaces.sort();
    namespaces.dedup();
    namespaces
}

pub fn recorded_image_id(policy: &RunnerPolicy) -> Result<&str, UpstrokeError> {
    if policy.kind != RunnerKind::Container || policy.policy != RunnerContract::ContainerV1 {
        return Err(UpstrokeError::Refused {
            message: format!(
                "the container runner was given a `{:?}`/`{:?}` RunnerPolicy; \
                 `container-v1` is the mount, environment, Git-view and supervision \
                 contract this runner implements (INV-23)",
                policy.kind, policy.policy
            ),
        });
    }
    let Some(image) = &policy.image else {
        return Err(UpstrokeError::Refused {
            message: "the recorded RunnerPolicy is a container policy with no image; INV-23 \
                      records `image: {reference, id, digest}` and every container is created \
                      from the recorded id"
                .to_owned(),
        });
    };
    if image.id.trim().is_empty() {
        return Err(UpstrokeError::Refused {
            message: "the recorded RunnerPolicy carries an empty image id".to_owned(),
        });
    }
    Ok(&image.id)
}

#[must_use]
pub fn recorded_volumes(policy: &RunnerPolicy) -> BTreeMap<String, String> {
    policy.credential_volumes.clone().unwrap_or_default()
}

#[derive(Debug, Clone)]
pub struct InvocationPlan {
    pub launch: LaunchPlan,
    pub git: Option<view::GitLayout>,
}

impl InvocationPlan {
    #[must_use]
    pub fn mounts(&self) -> &[Mount] {
        &self.launch.spec.mounts
    }

    #[must_use]
    pub fn env(&self) -> &[(String, String)] {
        &self.launch.spec.env
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ContainerReached {
    NotCreated,
    Created,
    Started,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Reached {
    view: Option<PathBuf>,
    container: ContainerReached,
}

impl Reached {
    const INTENT_ONLY: Self = Self {
        view: None,
        container: ContainerReached::NotCreated,
    };
}

/// Makes the list a configured mount is checked against, as the host is at that moment.
pub(crate) type MountCheck = Box<dyn Fn() -> Result<MountContext, UpstrokeError> + Send + Sync>;

// `hooks` is the one lock this runner owns, and it exists only when a
// runner-level observer was installed: a caller then holds it for the whole
// invocation (launch, supervision, release), so callers on one runner wait their
// turn. A call that carries its own observer, or a runner with none installed,
// takes no guard, and its invocations run at once. The guard releases on return
// or unwind; a poisoned lock retains its observer.
pub struct ContainerRunner {
    policy: RunnerPolicy,
    image_id: String,
    digest: String,
    volumes: BTreeMap<String, String>,
    identity: RunIdentity,
    environment: ContainerEnvironment,
    layout: BoundaryLayout,
    confinement: Confinement,
    mount_exclusions: Vec<(MountExclusion, PathBuf)>,
    mount_check: Option<MountCheck>,
    settings_directory: PathBuf,
    user: Option<ContainerUser>,
    runtime: Box<dyn ContainerRuntime>,
    view: Box<dyn GitView>,
    view_is_explicit: bool,
    hooks: Option<Mutex<Box<dyn ContainerHooks + Send>>>,
    poll: Duration,
    output_limit: usize,
    reaping: Reaping,
    worktree_lock: PathBuf,
}

/// Concurrency protocol for container reaper arming: one mutex over the reaper
/// state. `cover` holds `state` across the fork on the first cover so a
/// concurrent first launch waits for the reaper to be armed rather than racing
/// past it without a backstop; it is never held while a container runs, and
/// `Covered`'s drop takes it only to decrement `in_flight` / mark `unsettled`.
#[derive(Default)]
struct Reaping {
    state: Mutex<ReapingState>,
}

/// State protected by [`Reaping::state`]: `armed` holds the reaper backstop(s)
/// and their label scope once armed; `in_flight` counts active covers;
/// `unsettled` is sticky once any cover ends with a fate other than `Gone` or
/// `NeverStarted` (or unwinds).
#[derive(Default)]
struct ReapingState {
    armed: Option<Armed>,
    in_flight: usize,
    unsettled: bool,
}

struct Armed {
    #[cfg(unix)]
    dormant: Vec<DormantBackstop>,
    scope: ReaperContainerScope,
}

#[cfg(unix)]
struct DormantBackstop {
    leases: Vec<PathBuf>,
    _reaper: crate::agent::proc::ContainerReaper,
}

#[cfg(unix)]
impl DormantBackstop {
    fn arm(
        scope: &ReaperContainerScope,
        leases: &[PathBuf],
        run_lock: &Path,
        worktree_lock: &Path,
    ) -> Result<Self, UpstrokeError> {
        Ok(Self {
            leases: leases.to_vec(),
            _reaper: crate::agent::proc::arm_container_reaper(
                crate::topology::effects::ProcessSite::Terminate,
                scope,
                crate::agent::proc::BackstopHold::BeforeActing {
                    leases,
                    run_lock,
                    worktree_lock,
                },
            )?,
        })
    }

    fn covers(&self, leases: &[PathBuf]) -> bool {
        leases.iter().all(|path| self.leases.contains(path))
    }
}

fn refuse_unless_selected(
    scope: &ReaperContainerScope,
    labels: &BTreeMap<String, String>,
) -> Result<(), UpstrokeError> {
    if scope.selects(labels) {
        return Ok(());
    }
    let label = |key: &str| labels.get(key).map_or("<absent>", String::as_str);
    Err(UpstrokeError::Refused {
        message: format!(
            "the container is labeled `{LABEL_PRIVATE_ROOT}={}` and `{LABEL_INCARNATION}={}`, and \
             this runner's container reaper lists `{}`, which would not find it; the launch is \
             refused before any reaper is armed and before its intent is written",
            label(LABEL_PRIVATE_ROOT),
            label(LABEL_INCARNATION),
            scope.list_argv().join(" ")
        ),
    })
}

impl Armed {
    const fn new(scope: ReaperContainerScope) -> Self {
        Self {
            #[cfg(unix)]
            dormant: Vec::new(),
            scope,
        }
    }

    #[cfg(unix)]
    fn cover_dormant(
        &mut self,
        leases: &[PathBuf],
        run_lock: &Path,
        worktree_lock: &Path,
    ) -> Result<(), UpstrokeError> {
        if self.dormant.iter().any(|backstop| backstop.covers(leases)) {
            return Ok(());
        }
        self.dormant.push(DormantBackstop::arm(
            &self.scope,
            leases,
            run_lock,
            worktree_lock,
        )?);
        Ok(())
    }

    fn kept_until_the_process_exits(self) {
        #[cfg(unix)]
        std::mem::forget(self.dormant);
    }
}

impl Drop for Reaping {
    fn drop(&mut self) {
        let state = self.state.get_mut().unwrap_or_else(PoisonError::into_inner);
        let Some(armed) = state.armed.take() else {
            return;
        };
        if state.in_flight == 0 && !state.unsettled {
            drop(armed);
        } else {
            armed.kept_until_the_process_exits();
        }
    }
}

impl std::fmt::Debug for ContainerRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContainerRunner")
            .field("policy", &self.policy)
            .field("digest", &self.digest)
            .field("identity", &self.identity)
            .field("layout", &self.layout)
            .finish_non_exhaustive()
    }
}

impl ContainerRunner {
    pub fn new(
        policy: RunnerPolicy,
        identity: RunIdentity,
        repo_root: &Path,
        git: RepositoryGit<'_>,
        environment: ContainerEnvironment,
        runtime: Box<dyn ContainerRuntime>,
    ) -> Result<Self, UpstrokeError> {
        let image_id = recorded_image_id(&policy)?.to_owned();
        let digest = runner_policy_sha256(&policy);
        let volumes = recorded_volumes(&policy);
        let layout = BoundaryLayout::new();
        let view = RoleGitView::new(ContainerTrace::off())
            .for_reader(layout.git_view(), layout.git_objects());
        let confinement = Confinement::of_run(&identity, repo_root, git);
        let mount_exclusions = if policy.mounts.is_empty() {
            Vec::new()
        } else {
            MountContext::bind(repo_root, git, &identity.private_root)?.into_excluded()
        };
        let settings_directory =
            RunPaths::with_private_root(repo_root, &identity.run_id, &identity.private_root)
                .settings();
        let user = coordinator_user();
        let worktree_lock = crate::rundir::worktree_lock_file(git.git_dir);
        Ok(Self {
            policy,
            image_id,
            digest,
            volumes,
            identity,
            environment,
            layout,
            confinement,
            mount_exclusions,
            mount_check: None,
            settings_directory,
            user,
            runtime,
            view: Box::new(view),
            view_is_explicit: false,
            hooks: None,
            poll: SUPERVISION_POLL,
            output_limit: OUTPUT_LIMIT_BYTES,
            reaping: Reaping::default(),
            worktree_lock,
        })
    }

    #[must_use]
    pub fn with_layout(mut self, layout: BoundaryLayout) -> Self {
        self.layout = layout;
        self.rebuild_view();
        self
    }

    #[must_use]
    pub fn also_withholding(mut self, category: Withheld, path: impl Into<PathBuf>) -> Self {
        self.confinement = self.confinement.withholding(category, path);
        self
    }

    /// Has each container's configured mounts checked against what `check` finds just before that
    /// container is planned. A runner without it accepts no configured mount.
    #[must_use]
    pub(crate) fn with_mount_check(mut self, check: MountCheck) -> Self {
        self.mount_check = Some(check);
        self
    }

    #[must_use]
    pub fn with_hooks(mut self, hooks: Box<dyn ContainerHooks + Send>) -> Self {
        self.hooks = Some(Mutex::new(hooks));
        self.rebuild_view();
        self
    }

    #[must_use]
    pub fn with_view(mut self, view: Box<dyn GitView>) -> Self {
        self.view = view;
        self.view_is_explicit = true;
        self
    }

    fn rebuild_view(&mut self) {
        if self.view_is_explicit {
            return;
        }
        self.view = Box::new(
            RoleGitView::new(self.trace())
                .for_reader(self.layout.git_view(), self.layout.git_objects()),
        );
    }

    #[must_use]
    pub const fn with_poll(mut self, poll: Duration) -> Self {
        self.poll = poll;
        self
    }

    #[must_use]
    pub const fn with_output_limit(mut self, bytes: usize) -> Self {
        self.output_limit = bytes;
        self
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
    pub const fn layout(&self) -> &BoundaryLayout {
        &self.layout
    }

    #[must_use]
    pub const fn environment(&self) -> &ContainerEnvironment {
        &self.environment
    }

    #[must_use]
    pub const fn confinement(&self) -> &Confinement {
        &self.confinement
    }

    fn trace(&self) -> ContainerTrace {
        match &self.hooks {
            Some(hooks) => hooks.lock().unwrap_or_else(PoisonError::into_inner).trace(),
            None => ContainerTrace::off(),
        }
    }

    pub fn plan(&self, request: &RunnerRequest) -> Result<InvocationPlan, UpstrokeError> {
        if let Some(profile) = &request.credential_profile {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "the container runner cannot run `{}` with the credential profile {}: a \
                     pool's profile is supported on the host runner only",
                    request.invocation.render(),
                    profile.display()
                ),
            });
        }
        let name = ContainerName::new(
            &self.identity.repo_key,
            &self.identity.run_id,
            &self.identity.incarnation,
            &request.invocation,
        )?;
        let intent = ContainerIntent::new(
            self.identity.run_id.clone(),
            &self.identity.run_dir,
            self.identity.incarnation.clone(),
            self.identity.repo_key.clone(),
            request.invocation.render(),
            self.digest.clone(),
        );

        let git = if receives_a_worktree(&request.role) {
            view::resolve(&request.workspace)?
        } else {
            None
        };
        let (args, settings) = self.settings_for(&request.role, &request.command)?;
        let mut mounts = self.mounts(request, git.as_ref(), &name);
        mounts.extend(settings);
        let configured = self.configured_mounts(&request.role, &mounts)?;
        for mount in mounts.iter().chain(&configured) {
            super::mount_argument(mount).map_err(|reason| UpstrokeError::Refused {
                message: format!(
                    "the container for `{}` cannot be given its mount at `{}`: {reason}",
                    request.invocation.render(),
                    mount.target()
                ),
            })?;
        }
        let mut confinement = self.confinement.clone();
        if let Some(layout) = &git {
            confinement =
                confinement.withholding(Withheld::AuthoritativeGit, layout.common_dir.as_path());
        }
        let mut violations = confinement.violations(&mounts);
        violations.extend(confinement.configured_violations(&configured));
        mounts.extend(configured);
        if !violations.is_empty() {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "the container for `{}` would receive a path this run withholds: {}",
                    request.invocation.render(),
                    violations.join("; ")
                ),
            });
        }

        let scope = RoleScope {
            role: &request.role,
            agent: request.agent.as_ref(),
            volumes: &self.volumes,
            layout: &self.layout,
        };
        let env = self.environment.compose(&scope, &request.command.env)?;

        let mut command = vec![request.command.program.clone()];
        command.extend(args);
        let view_path = view_dir(&self.identity.private_root, &name);

        Ok(InvocationPlan {
            launch: LaunchPlan {
                private_root: self.identity.private_root.clone(),
                invocation: request.invocation.clone(),
                spec: CreateSpec {
                    name: name.as_str().to_owned(),
                    image_id: self.image_id.clone(),
                    labels: intent.labels(&self.identity.private_root),
                    mounts,
                    env,
                    command,
                    workdir: Some(if receives_a_worktree(&request.role) {
                        self.layout.workspace().to_owned()
                    } else {
                        self.layout.scratch().to_owned()
                    }),
                    read_only_root: true,
                    user: self.user,
                    open_stdin: !request.command.stdin.is_empty(),
                },
                view: GitViewRequest {
                    path: view_path.clone(),
                    workspace: if receives_a_worktree(&request.role) {
                        request.workspace.clone()
                    } else {
                        view_path
                    },
                    head: None,
                },
                name,
                intent,
            },
            git,
        })
    }

    fn configured_mounts(
        &self,
        role: &ExecutionRole,
        own: &[Mount],
    ) -> Result<Vec<Mount>, UpstrokeError> {
        let refused = |mount: &RecordedMount, reason: String| UpstrokeError::Refused {
            message: format!(
                "the recorded mount {} is refused for this container: {reason}",
                mount_label(&mount.source, &mount.target)
            ),
        };
        refuse_recorded_targets(&self.policy.mounts)
            .map_err(|(mount, reason)| refused(mount, reason))?;
        // Made anew for each container, because the host may have changed since the last one.
        let fresh = match &self.mount_check {
            Some(check) if !self.policy.mounts.is_empty() => Some(check()?),
            _ => None,
        };
        let forced = forces_configured_mounts_read_only(role);
        let mut configured = Vec::with_capacity(self.policy.mounts.len());
        for mount in &self.policy.mounts {
            recheck_recorded_source(mount).map_err(|reason| refused(mount, reason))?;
            refuse_excluded(Path::new(&mount.source), &self.mount_exclusions)
                .map_err(|reason| refused(mount, reason))?;
            let Some(context) = fresh.as_ref().filter(|context| context.is_bound()) else {
                return Err(refused(
                    mount,
                    "no check of the checkout was given to this runner, so no configured mount is \
                     accepted"
                        .to_owned(),
                ));
            };
            refuse_excluded(Path::new(&mount.source), context.excluded())
                .map_err(|reason| refused(mount, reason))?;
            if let Some(clash) = own
                .iter()
                .find(|given| nested_targets(given.target(), &mount.target))
            {
                return Err(refused(
                    mount,
                    format!(
                        "its target and `{}`, which this role is given, are the same path or one \
                         holds the other",
                        clash.target()
                    ),
                ));
            }
            configured.push(Mount::Path {
                source: PathBuf::from(&mount.source),
                target: mount.target.clone(),
                read_only: mount.read_only || forced,
            });
        }
        Ok(configured)
    }

    fn settings_for(
        &self,
        role: &ExecutionRole,
        command: &CommandSpec,
    ) -> Result<(Vec<String>, Vec<Mount>), UpstrokeError> {
        let unchanged = || Ok((command.args.clone(), Vec::new()));
        if !matches!(role, ExecutionRole::Implement | ExecutionRole::Review) {
            return unchanged();
        }
        let Some(own) = command.settings_file.as_deref() else {
            return unchanged();
        };
        let Some(host) = own
            .to_str()
            .filter(|host| command.args.iter().any(|arg| arg == host))
        else {
            return unchanged();
        };
        let file_name = own
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| *own == self.settings_directory.join(name));
        let Some(file_name) = file_name else {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "the settings file `{}` this invocation names is not a file of the run's \
                     settings directory `{}`, so no container receives it",
                    own.display(),
                    self.settings_directory.display()
                ),
            });
        };
        let metadata = std::fs::symlink_metadata(own).map_err(|source| UpstrokeError::Io {
            path: own.to_path_buf(),
            source,
        })?;
        if !metadata.file_type().is_file() {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "the settings file `{}` this invocation names is not a regular file; a \
                     directory or a link is never bound into a container",
                    own.display()
                ),
            });
        }
        let target = self.layout.settings(file_name);
        let args = command
            .args
            .iter()
            .map(|arg| {
                if arg == host {
                    target.clone()
                } else {
                    arg.clone()
                }
            })
            .collect();
        Ok((
            args,
            vec![Mount::Path {
                source: own.to_path_buf(),
                target,
                read_only: true,
            }],
        ))
    }

    fn mounts(
        &self,
        request: &RunnerRequest,
        git: Option<&view::GitLayout>,
        name: &ContainerName,
    ) -> Vec<Mount> {
        let mut mounts = Vec::new();
        if receives_a_worktree(&request.role) {
            mounts.push(Mount::Path {
                source: request.workspace.clone(),
                target: self.layout.workspace().to_owned(),
                read_only: request.role == ExecutionRole::Review,
            });
        }
        if let Some(layout) = git {
            let view = view_dir(&self.identity.private_root, name);
            mounts.push(Mount::Path {
                source: view.clone(),
                target: self.layout.git_view().to_owned(),
                read_only: false,
            });
            mounts.push(Mount::Path {
                source: layout.objects.clone(),
                target: self.layout.git_objects().to_owned(),
                read_only: true,
            });
            let source = if layout.dot_git_is_file {
                view.join(view::WORKTREE_GITFILE)
            } else {
                view
            };
            mounts.push(Mount::Path {
                source,
                target: self.layout.git_pointer(),
                read_only: false,
            });
        }
        if supplies_credential_location(&request.role) {
            if let Some(agent) = request.agent.as_ref() {
                if let Some(volume) = self.volumes.get(agent.as_str()) {
                    mounts.push(Mount::Volume {
                        name: volume.clone(),
                        target: self.layout.credentials(agent),
                        read_only: false,
                    });
                }
            }
        }
        mounts.push(Mount::Tmpfs {
            target: self.layout.scratch().to_owned(),
        });
        mounts
    }

    #[must_use]
    pub fn credential_volume_for(
        &self,
        role: &ExecutionRole,
        agent: Option<&AgentId>,
    ) -> Option<&str> {
        if !supplies_credential_location(role) {
            return None;
        }
        agent
            .and_then(|agent| self.volumes.get(agent.as_str()))
            .map(String::as_str)
    }

    fn launch(
        &self,
        hooks: &mut dyn ContainerHooks,
        plan: &LaunchPlan,
        to_create: CoveredCreate<'_>,
        to_start: CoveredStart<'_>,
    ) -> Result<Launched, RunnerError> {
        let written = match write_intent(
            hooks,
            ContainerSite::WriteIntent,
            &plan.private_root,
            &plan.name,
            &plan.intent,
        ) {
            Ok(written) => written,
            Err(error) => {
                return Err(self.cancelled(hooks, plan, error, Reached::INTENT_ONLY));
            }
        };
        let intent_path = written.path().to_path_buf();
        let view_path = match mount_git_view(
            hooks,
            ContainerSite::MountGitView,
            self.view.as_ref(),
            &plan.view,
        ) {
            Ok(path) => path,
            Err(error) => {
                return Err(self.cancelled(
                    hooks,
                    plan,
                    error,
                    Reached {
                        view: Some(plan.view.path.clone()),
                        container: ContainerReached::NotCreated,
                    },
                ));
            }
        };
        let created = match create_container(
            hooks,
            ContainerSite::Create,
            self.runtime.as_ref(),
            &written,
            to_create,
        ) {
            Ok(created) => created,
            Err(error) => {
                return Err(self.cancelled(
                    hooks,
                    plan,
                    error,
                    Reached {
                        view: Some(view_path),
                        container: ContainerReached::Created,
                    },
                ));
            }
        };
        if created.reported_image_id != plan.spec.image_id {
            let refusal = ImageIdMismatch::of(&plan.invocation).error(
                &plan.name,
                &created.reported_image_id,
                &plan.spec.image_id,
            );
            return Err(self.cancelled(
                hooks,
                plan,
                refusal,
                Reached {
                    view: Some(view_path),
                    container: ContainerReached::Created,
                },
            ));
        }
        if let Err(failure) = start_container(
            hooks,
            ContainerSite::Start,
            self.runtime.as_ref(),
            &written,
            to_start,
        ) {
            return Err(self.cancelled(
                hooks,
                plan,
                failure.error,
                Reached {
                    view: Some(view_path),
                    container: if failure.attempted {
                        ContainerReached::Started
                    } else {
                        ContainerReached::Created
                    },
                },
            ));
        }

        Ok(Launched {
            name: plan.name.clone(),
            intent_path,
            view_path,
            reported_image_id: created.reported_image_id,
        })
    }

    fn cancelled(
        &self,
        hooks: &mut dyn ContainerHooks,
        plan: &LaunchPlan,
        cause: UpstrokeError,
        reached: Reached,
    ) -> RunnerError {
        // A cause that left a process unresolved stays unresolved: the container's cleanup, or a
        // settled attached client, does not establish a different process gone.
        let unresolved = matches!(
            cause,
            UpstrokeError::Runner {
                fate: ProcessFate::Unresolved,
                ..
            }
        );
        let residue = self.cancel(
            hooks,
            &plan.private_root,
            &plan.name,
            &reached,
            if unresolved {
                CauseFate::Unresolved
            } else {
                CauseFate::Settled
            },
        );
        let fate = match reached.container {
            _ if unresolved || residue.process_unresolved => ProcessFate::Unresolved,
            ContainerReached::NotCreated | ContainerReached::Created => ProcessFate::NeverStarted,
            ContainerReached::Started if residue.container_gone => ProcessFate::Gone,
            ContainerReached::Started => ProcessFate::Unresolved,
        };
        if residue.is_empty() {
            return RunnerError::new(&plan.invocation, fate, cause);
        }
        RunnerError::new(
            &plan.invocation,
            fate,
            UpstrokeError::Refused {
                message: format!(
                    "{cause}. The cancel could not release everything the failed launch \
                     created, so this run's R19/R26 ledgers do not balance and a census will \
                     find the residue: {}",
                    residue.messages.join("; ")
                ),
            },
        )
    }

    fn cancel(
        &self,
        hooks: &mut dyn ContainerHooks,
        private_root: &Path,
        name: &ContainerName,
        reached: &Reached,
        cause: CauseFate,
    ) -> CancelResidue {
        super::cancel_reached(
            hooks,
            self.runtime.as_ref(),
            self.view.as_ref(),
            private_root,
            name,
            match reached.container {
                ContainerReached::NotCreated => ContainerToRelease::Absent,
                ContainerReached::Created | ContainerReached::Started => {
                    ContainerToRelease::MayBeRunning
                }
            },
            reached.view.as_deref(),
            cause,
        )
    }

    fn release(
        &self,
        hooks: &mut dyn ContainerHooks,
        private_root: &Path,
        launched: &Launched,
        container: ContainerToRelease,
    ) -> Result<(), super::ReleaseFailure> {
        super::release_classified(
            hooks,
            self.runtime.as_ref(),
            self.view.as_ref(),
            private_root,
            launched,
            container,
        )
    }

    fn supervise(
        &self,
        name: &ContainerName,
        deadline: Instant,
        cancellation: &Cancellation,
    ) -> Result<Watched, UpstrokeError> {
        loop {
            let observed = self.runtime.observe(
                name.as_str(),
                QuestionBound::Invocation {
                    deadline,
                    cancellation,
                },
            );
            let state = match observed {
                Ok(state) => state,
                Err(error @ RuntimeError::Unresolved { .. }) => return Err(super::refused(error)),
                Err(_) if Instant::now() >= deadline => return Ok(Watched::TimedOut),
                Err(_) if cancellation.is_cancelled() => return Ok(Watched::Cancelled),
                Err(error) => return Err(super::refused(error)),
            };
            if state.is_terminated() {
                return Ok(Watched::Exited);
            }
            if Instant::now() >= deadline {
                return Ok(Watched::TimedOut);
            }
            if cancellation.is_cancelled() {
                return Ok(Watched::Cancelled);
            }
            let rest = self
                .poll
                .min(deadline.saturating_duration_since(Instant::now()));
            if !rest.is_zero() {
                std::thread::sleep(rest);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ImageIdMismatch {
    RefusedBeforeStart,
    SpawnFailureOutage,
}

impl ImageIdMismatch {
    pub const ALL: &'static [Self] = &[Self::RefusedBeforeStart, Self::SpawnFailureOutage];

    #[must_use]
    pub const fn of(invocation: &InvocationId) -> Self {
        match invocation {
            InvocationId::Probe { .. } => Self::RefusedBeforeStart,
            InvocationId::Attempt { .. } | InvocationId::Sequence { .. } => {
                Self::SpawnFailureOutage
            }
        }
    }

    #[must_use]
    pub fn error(self, name: &ContainerName, reported: &str, recorded: &str) -> UpstrokeError {
        let message = format!(
            "the container runtime created `{name}` and reports image id `{reported}`, and the \
             run's recorded image id is `{recorded}`; a created container whose reported image \
             id differs from the record is refused before start (INV-23){}",
            match self {
                Self::RefusedBeforeStart => String::new(),
                Self::SpawnFailureOutage => format!(
                    ". This invocation is mid-run, so the boundary the run recorded could not be \
                     entered for `{name}` and the attempt settles as a RunnerSpawnFailure outage \
                     rather than failing on its own"
                ),
            }
        );
        match self {
            Self::RefusedBeforeStart => UpstrokeError::Refused { message },
            Self::SpawnFailureOutage => UpstrokeError::Agent { message },
        }
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::RefusedBeforeStart => "refused-before-start",
            Self::SpawnFailureOutage => "runner-spawn-failure-outage",
        }
    }
}

#[must_use]
pub fn view_dir(private_root: &Path, name: &ContainerName) -> PathBuf {
    super::census::view_path(private_root, name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Watched {
    Exited,
    TimedOut,
    Cancelled,
}

impl Runner for ContainerRunner {
    fn run<'a>(&'a self, request: &'a RunnerRequest, call: RunnerCall<'a>) -> RunFuture<'a> {
        Box::pin(async move { self.invoke(request, call) })
    }
}

impl ContainerRunner {
    fn invoke(
        &self,
        request: &RunnerRequest,
        call: RunnerCall<'_>,
    ) -> Result<ProcessOutput, RunnerError> {
        let parts = call.into_parts();
        if parts.input_marker.is_some() {
            return Err(RunnerError::never_started(
                &request.invocation,
                UpstrokeError::Agent {
                    message: "the container runner cannot hold a command's input open until its output carries a line".to_owned(),
                },
            ));
        }
        let carried: &[PathBuf] = parts.leases;
        #[cfg(unix)]
        let _carried_scope = crate::rundir::enter_carried_cleanup_scope(carried);
        let leases = invocation_cleanup_leases(carried);
        match (parts.container, &self.hooks) {
            (Some(observer), _) => self.contain(request, &parts.cancellation, observer, &leases),
            (None, Some(hooks)) => {
                let mut hooks = hooks.lock().unwrap_or_else(PoisonError::into_inner);
                self.contain(request, &parts.cancellation, &mut **hooks, &leases)
            }
            (None, None) => self.contain(request, &parts.cancellation, &mut NoHooks, &leases),
        }
    }

    fn contain(
        &self,
        request: &RunnerRequest,
        cancellation: &Cancellation,
        hooks: &mut dyn ContainerHooks,
        leases: &[PathBuf],
    ) -> Result<ProcessOutput, RunnerError> {
        if cancellation.is_cancelled() {
            return Err(RunnerError::cancelled(
                &request.invocation,
                ProcessFate::NeverStarted,
            ));
        }
        let never_started = |error| RunnerError::never_started(&request.invocation, error);
        let plan = self.plan(request).map_err(never_started)?;
        let started = Instant::now();
        let deadline = started
            .checked_add(request.timeout)
            .ok_or_else(|| never_started(unrepresentable_deadline(request)))?;
        let (covered, to_create, to_start) = self
            .reaping
            .cover(
                self.runtime.as_ref(),
                &self.identity,
                &plan.launch.spec,
                &request.command.stdin,
                deadline,
                cancellation,
                leases,
                &self.worktree_lock,
            )
            .map_err(never_started)?;

        let launched: Launched = match self.launch(hooks, &plan.launch, to_create, to_start) {
            Ok(launched) => launched,
            Err(error) => {
                covered.settle(error.fate);
                if cancellation.is_cancelled() {
                    return Err(RunnerError::cancelled(&request.invocation, error.fate));
                }
                return Err(error);
            }
        };

        let supervised = self.supervise(&launched.name, deadline, cancellation);
        let exit_observed = matches!(supervised, Ok(Watched::Exited));
        let outcome = match supervised {
            Ok(Watched::Cancelled) => Ok(None),
            Ok(watched) => self
                .collect(&launched, started, watched == Watched::TimedOut)
                .map(Some),
            Err(error) => Err(error),
        };
        let released = self.release(
            hooks,
            &self.identity.private_root,
            &launched,
            if exit_observed {
                ContainerToRelease::ObservedExited
            } else {
                ContainerToRelease::MayBeRunning
            },
        );
        let fate = match (&outcome, &released) {
            (
                Err(UpstrokeError::Runner {
                    fate: ProcessFate::Unresolved,
                    ..
                }),
                _,
            ) => ProcessFate::Unresolved,
            (_, Ok(())) => ProcessFate::Gone,
            (_, Err(failure)) if failure.container_gone => ProcessFate::Gone,
            (_, Err(_)) => ProcessFate::Unresolved,
        };
        covered.settle(fate);
        match (outcome, released) {
            (Ok(None), Ok(())) => Err(RunnerError::cancelled(&request.invocation, fate)),
            (Ok(Some(output)), Ok(())) => Ok(output),
            (Ok(_), Err(failure)) => {
                Err(RunnerError::new(&request.invocation, fate, failure.error))
            }
            (Err(error), Ok(())) => Err(RunnerError::new(&request.invocation, fate, error)),
            (Err(error), Err(failure)) => Err(RunnerError::new(
                &request.invocation,
                fate,
                error.with_cleanup(Err(failure.error)),
            )),
        }
    }
}

impl ContainerRunner {
    fn collect(
        &self,
        launched: &Launched,
        started: Instant,
        timed_out: bool,
    ) -> Result<ProcessOutput, UpstrokeError> {
        let execution = self
            .runtime
            .collect(launched.name.as_str())
            .map_err(super::refused)?;
        let (stdout, stdout_limited) = bounded(&execution.stdout, self.output_limit);
        let (stderr, stderr_limited) = bounded(&execution.stderr, self.output_limit);
        Ok(ProcessOutput {
            code: if timed_out { None } else { execution.exit_code },
            stdout,
            stderr,
            duration: started.elapsed(),
            timed_out,
            output_limited: execution.output_limited || stdout_limited || stderr_limited,
        })
    }
}

fn unrepresentable_deadline(request: &RunnerRequest) -> UpstrokeError {
    UpstrokeError::Refused {
        message: format!(
            "`{}` was given a timeout of {} s, which puts its deadline past any instant this \
             platform's clock can hold, so it is refused before anything of it is written or \
             launched; a timeout configured that long can never be enforced",
            request.invocation.render(),
            request.timeout.as_secs()
        ),
    }
}

fn invocation_cleanup_leases(carried: &[PathBuf]) -> Vec<PathBuf> {
    #[cfg(unix)]
    let mut leases = crate::rundir::active_cleanup_lease_paths();
    #[cfg(not(unix))]
    let mut leases: Vec<PathBuf> = Vec::new();
    for path in carried {
        if !leases.contains(path) {
            leases.push(path.clone());
        }
    }
    leases
}

fn bounded(bytes: &[u8], limit: usize) -> (String, bool) {
    if bytes.len() <= limit {
        return (String::from_utf8_lossy(bytes).into_owned(), false);
    }
    let mut end = limit;
    while end > 0 && (bytes[end] & 0b1100_0000) == 0b1000_0000 {
        end -= 1;
    }
    (String::from_utf8_lossy(&bytes[..end]).into_owned(), true)
}

pub(super) mod cover {
    use std::path::{Path, PathBuf};
    use std::sync::PoisonError;
    use std::time::Instant;

    use crate::error::{ProcessFate, UpstrokeError};
    use crate::runner::Cancellation;
    use crate::runner::container::census::ReaperContainerScope;
    use crate::runner::container::runtime::{ContainerRuntime, CreateSpec};

    use super::{Armed, Reaping, RunIdentity, refuse_unless_selected};

    pub(in crate::runner::container::exec) struct Covered<'a> {
        reaping: &'a Reaping,
        fate: Option<ProcessFate>,
    }

    pub struct CoveredCreate<'a> {
        spec: &'a CreateSpec,
    }

    pub struct CoveredStart<'a> {
        name: &'a str,
        stdin: &'a [u8],
        deadline: Instant,
        cancellation: Cancellation,
        leases: &'a [PathBuf],
    }

    impl Reaping {
        #[expect(
            clippy::too_many_arguments,
            reason = "the cover's inputs are each the invocation's own: the runtime and identity its backstop lists with, the spec and stdin it launches, the deadline and cancellation it is bounded by, the cleanup leases its helpers hold, and the worktree lock its backstop asks before it may act"
        )]
        pub(in crate::runner::container::exec) fn cover<'a>(
            &'a self,
            runtime: &dyn ContainerRuntime,
            identity: &RunIdentity,
            spec: &'a CreateSpec,
            stdin: &'a [u8],
            deadline: Instant,
            cancellation: &Cancellation,
            leases: &'a [PathBuf],
            worktree_lock: &Path,
        ) -> Result<(Covered<'a>, CoveredCreate<'a>, CoveredStart<'a>), UpstrokeError> {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let armed = match &mut state.armed {
                Some(armed) => {
                    refuse_unless_selected(&armed.scope, &spec.labels)?;
                    armed
                }
                unarmed @ None => {
                    let scope = ReaperContainerScope::new(
                        runtime.reaper_program(),
                        &identity.private_root,
                        &identity.incarnation,
                    )?;
                    refuse_unless_selected(&scope, &spec.labels)?;
                    unarmed.insert(Armed::new(scope))
                }
            };
            #[cfg(unix)]
            armed.cover_dormant(
                leases,
                &crate::rundir::lock_file(&identity.run_dir),
                worktree_lock,
            )?;
            #[cfg(not(unix))]
            let _ = (armed, worktree_lock);
            state.in_flight = state.in_flight.saturating_add(1);
            Ok((
                Covered {
                    reaping: self,
                    fate: None,
                },
                CoveredCreate { spec },
                CoveredStart {
                    name: &spec.name,
                    stdin,
                    deadline,
                    cancellation: cancellation.clone(),
                    leases,
                },
            ))
        }
    }

    impl Covered<'_> {
        pub(in crate::runner::container::exec) fn settle(mut self, fate: ProcessFate) {
            self.fate = Some(fate);
        }
    }

    impl Drop for Covered<'_> {
        fn drop(&mut self) {
            let mut state = self
                .reaping
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            state.in_flight = state.in_flight.saturating_sub(1);
            if !matches!(
                self.fate,
                Some(ProcessFate::Gone | ProcessFate::NeverStarted)
            ) {
                state.unsettled = true;
            }
        }
    }

    impl<'a> CoveredCreate<'a> {
        #[must_use]
        pub fn spec(&self) -> &'a CreateSpec {
            self.spec
        }
    }

    impl<'a> CoveredStart<'a> {
        #[must_use]
        pub fn name(&self) -> &'a str {
            self.name
        }

        #[must_use]
        pub fn stdin(&self) -> &'a [u8] {
            self.stdin
        }

        #[must_use]
        pub const fn deadline(&self) -> Instant {
            self.deadline
        }

        #[must_use]
        pub const fn cancellation(&self) -> &Cancellation {
            &self.cancellation
        }

        #[must_use]
        pub const fn leases(&self) -> &'a [PathBuf] {
            self.leases
        }
    }

    #[cfg(test)]
    mod without_a_reaper {
        use std::time::{Duration, Instant};

        use super::{Cancellation, CoveredCreate, CoveredStart, CreateSpec};

        impl<'a> CoveredCreate<'a> {
            pub(crate) fn without_a_reaper(spec: &'a CreateSpec) -> Self {
                Self { spec }
            }
        }

        impl<'a> CoveredStart<'a> {
            pub(crate) fn without_a_reaper(name: &'a str) -> Self {
                Self::without_a_reaper_until(
                    name,
                    Instant::now() + Duration::from_secs(24 * 60 * 60),
                )
            }

            pub(crate) fn without_a_reaper_until(name: &'a str, deadline: Instant) -> Self {
                Self {
                    name,
                    stdin: &[],
                    deadline,
                    cancellation: Cancellation::new(),
                    leases: &[],
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
