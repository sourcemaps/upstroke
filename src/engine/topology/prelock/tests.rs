use crate::runner::container::runtime::QuestionBound;
use std::collections::BTreeMap;
use std::sync::Mutex;

use super::*;
#[cfg(unix)]
use crate::rundir::remove_public_husk;
use crate::rundir::scratch_tree::{ScratchTree, acquire};
use crate::rundir::{NoHooks, create_private_dir};
use crate::runner::container::runtime::{
    ContainerExecution, CreatedContainer, DiscoveredContainer, ImageInspection, Liveness,
    RuntimeError, RuntimeOp, StopMode,
};
use crate::topology::events::RunnerContract;

const IMAGE_REFERENCE: &str = "ghcr.io/upstroke/sandbox:1";
const IMAGE_ID: &str = "sha256:aaaabbbbccccddddeeeeffff0000111122223333444455556666777788889999";

#[derive(Debug, Default)]
struct Inventory {
    reachable: bool,
    images: BTreeMap<String, (String, Option<String>)>,
    volumes: Vec<String>,
    asked: Mutex<Vec<String>>,
}

impl Inventory {
    fn reachable() -> Self {
        Self {
            reachable: true,
            ..Self::default()
        }
    }

    fn with_image(mut self, reference: &str, id: &str, digest: Option<&str>) -> Self {
        self.images.insert(
            reference.to_owned(),
            (id.to_owned(), digest.map(str::to_owned)),
        );
        self
    }

    fn with_volume(mut self, name: &str) -> Self {
        self.volumes.push(name.to_owned());
        self
    }

    fn asked(&self) -> Vec<String> {
        self.asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn record(&self, what: &str) {
        self.asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(what.to_owned());
    }

    fn unreachable(&self) -> RuntimeError {
        RuntimeError::Unreachable {
            operation: RuntimeOp::Probe,
            detail: "no runtime on this machine".to_owned(),
        }
    }
}

impl ContainerRuntime for Inventory {
    fn probe(&self) -> Result<(), RuntimeError> {
        self.record("probe");
        if self.reachable {
            Ok(())
        } else {
            Err(self.unreachable())
        }
    }

    fn image_by_reference(&self, reference: &str) -> Result<Option<ImageInspection>, RuntimeError> {
        self.record(&format!("image_by_reference {reference}"));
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
        self.record(&format!("image_by_id {id}"));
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
        self.record(&format!("volume_present {name}"));
        Ok(self.volumes.iter().any(|known| known == name))
    }

    fn containers_with_label(
        &self,
        _key: &str,
        _value: &str,
    ) -> Result<Vec<DiscoveredContainer>, RuntimeError> {
        Ok(Vec::new())
    }

    fn observe(&self, _name: &str, _: QuestionBound<'_>) -> Result<Liveness, RuntimeError> {
        Ok(Liveness::Gone)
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
        Ok(CreatedContainer {
            name: spec.name.clone(),
            reported_image_id: spec.image_id.clone(),
        })
    }

    fn start(
        &self,
        _covered: crate::runner::container::CoveredStart<'_>,
    ) -> Result<(), RuntimeError> {
        Ok(())
    }

    fn stop(
        &self,
        _name: &str,
        _mode: StopMode,
    ) -> Result<crate::runner::container::runtime::Settled, RuntimeError> {
        Ok(crate::runner::container::runtime::Settled::ProcessGone)
    }

    fn remove(
        &self,
        _name: &str,
    ) -> Result<crate::runner::container::runtime::Settled, RuntimeError> {
        Ok(crate::runner::container::runtime::Settled::ProcessGone)
    }
}

#[derive(Debug)]
struct Ids;

impl IdSource for Ids {
    fn question_id(&self) -> crate::ir::QuestionId {
        crate::ir::QuestionId("q-fixed".to_owned())
    }

    fn run_id(&self) -> String {
        "01KZTPR7B00000000000000001".to_owned()
    }

    fn incarnation(&self) -> IncarnationId {
        IncarnationId("01KZTINCB0000000000000001".to_owned())
    }

    fn pid(&self) -> u32 {
        4242
    }
}

struct Scratch {
    tree: ScratchTree,
}

impl Scratch {
    fn new(tag: &str) -> Self {
        Self::under(&std::env::temp_dir(), tag)
    }

    fn under(parent: &Path, tag: &str) -> Self {
        match acquire(parent, &format!("prelock-{tag}")) {
            Ok(tree) => Self { tree },
            Err(refusal) => panic!(
                "a scratch tree for `prelock-{tag}` under {}: {refusal:?}",
                parent.display()
            ),
        }
    }

    fn path(&self) -> &Path {
        self.tree.path()
    }
}

fn container_selection(image: &str, volumes: &[(&str, &str)]) -> RunnerSelection {
    RunnerSelection {
        kind: RunnerKind::Container,
        image: Some(image.to_owned()),
        credential_volumes: volumes
            .iter()
            .map(|(agent, volume)| ((*agent).to_owned(), (*volume).to_owned()))
            .collect(),
        mounts: Vec::new(),
        from_config: true,
    }
}

#[test]
fn a_host_selection_resolves_host_v1_and_carries_its_digest() {
    let root = Scratch::new("host");
    let selection = RunnerSelection::host_default();
    let checked = check(&PreLock {
        selection: &selection,
        runtime: None,
        private_root: root.path(),
        ids: &Ids,
        mounts: &crate::runner::container::resolve::MountContext::unbound(),
    })
    .expect("the host runner resolves with nothing to inspect");

    assert_eq!(checked.runner_policy().kind, RunnerKind::Host);
    assert_eq!(checked.runner_policy().policy, RunnerContract::HostV1);
    assert!(checked.runner_policy().image.is_none());
    assert_eq!(
        checked.runner_policy_sha256(),
        runner_policy_sha256(checked.runner_policy()),
        "the carried digest is the digest of the carried policy"
    );
    assert_eq!(checked.run_id(), "01KZTPR7B00000000000000001");
    assert_eq!(checked.incarnation().0, "01KZTINCB0000000000000001");
    assert_eq!(checked.pid(), 4242);
    assert_eq!(
        checked.private_dir(),
        checked.private_root().join("runs").join(checked.run_id()),
        "the locator is <R>/runs/<run_id> and nothing else"
    );
}

#[test]
fn the_pre_lock_checks_leave_no_residue() {
    let root = Scratch::new("residue");
    let before = names_under(root.path());
    let selection = container_selection(IMAGE_REFERENCE, &[("codex", "upstroke-codex")]);
    let runtime = Inventory::reachable()
        .with_image(IMAGE_REFERENCE, IMAGE_ID, Some("sha256:manifest"))
        .with_volume("upstroke-codex");

    let checked = check(&PreLock {
        selection: &selection,
        runtime: Some(&runtime),
        private_root: root.path(),
        ids: &Ids,
        mounts: &crate::runner::container::resolve::MountContext::unbound(),
    })
    .expect("a reachable runtime holding the image and the volume resolves");

    assert_eq!(
        names_under(root.path()),
        before,
        "the pre-lock phase created something under the private root"
    );
    assert!(
        !checked.private_dir().exists(),
        "the private half must not exist before P3a"
    );
    for question in runtime.asked() {
        assert!(
            question.starts_with("probe")
                || question.starts_with("image_by_")
                || question.starts_with("volume_present"),
            "`{question}` is not a read-only inspection"
        );
    }
}

fn names_under(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn the_container_inspections_run_in_order_and_the_first_failure_ends_them() {
    let root = Scratch::new("order");
    let selection = container_selection(IMAGE_REFERENCE, &[("codex", "upstroke-codex")]);
    let runtime = Inventory::reachable()
        .with_image(IMAGE_REFERENCE, IMAGE_ID, None)
        .with_volume("upstroke-codex");
    check(&PreLock {
        selection: &selection,
        runtime: Some(&runtime),
        private_root: root.path(),
        ids: &Ids,
        mounts: &crate::runner::container::resolve::MountContext::unbound(),
    })
    .expect("resolves");
    assert_eq!(
        runtime.asked(),
        vec![
            "probe".to_owned(),
            format!("image_by_reference {IMAGE_REFERENCE}"),
            "volume_present upstroke-codex".to_owned(),
        ],
        "reachability, then the image, then the volumes"
    );

    let unreachable = Inventory::default();
    let refusal = check(&PreLock {
        selection: &selection,
        runtime: Some(&unreachable),
        private_root: root.path(),
        ids: &Ids,
        mounts: &crate::runner::container::resolve::MountContext::unbound(),
    })
    .expect_err("an unreachable runtime refuses");
    assert!(
        refusal.to_string().contains("runtime"),
        "the refusal names the runtime: {refusal}"
    );
    assert_eq!(
        unreachable.asked(),
        vec!["probe".to_owned()],
        "the image and the volumes were not asked about after the runtime refused"
    );
}

#[test]
fn an_absent_credential_volume_refuses() {
    let root = Scratch::new("volume");
    let selection = container_selection(IMAGE_REFERENCE, &[("codex", "upstroke-codex")]);
    let runtime = Inventory::reachable().with_image(IMAGE_REFERENCE, IMAGE_ID, None);
    let refusal = check(&PreLock {
        selection: &selection,
        runtime: Some(&runtime),
        private_root: root.path(),
        ids: &Ids,
        mounts: &crate::runner::container::resolve::MountContext::unbound(),
    })
    .expect_err("an absent volume refuses");
    assert!(
        refusal.to_string().contains("upstroke-codex"),
        "the refusal names the volume: {refusal}"
    );
}

#[test]
fn a_container_selection_without_a_runtime_refuses() {
    let root = Scratch::new("noruntime");
    let selection = container_selection(IMAGE_REFERENCE, &[]);
    let refusal = check(&PreLock {
        selection: &selection,
        runtime: None,
        private_root: root.path(),
        ids: &Ids,
        mounts: &crate::runner::container::resolve::MountContext::unbound(),
    })
    .expect_err("no runtime to inspect");
    assert!(
        refusal.to_string().contains(IMAGE_REFERENCE),
        "the refusal names the image it could not look for: {refusal}"
    );
}

#[test]
fn a_default_root_is_resolved_before_it_exists_and_authorized_only_once_it_does() {
    let scratch = Scratch::new("default-root");
    let root = scratch.path().join("not-yet");
    let selection = container_selection(IMAGE_REFERENCE, &[("codex", "upstroke-codex")]);

    let without_image = Inventory::reachable().with_volume("upstroke-codex");
    let refusal = resolve_runner(&selection, Some(&without_image), &MountContext::unbound())
        .expect_err("an image the runtime does not hold refuses");
    assert!(
        refusal.to_string().contains(IMAGE_REFERENCE),
        "the refusal names the image: {refusal}"
    );
    let unreachable = Inventory::default();
    resolve_runner(&selection, Some(&unreachable), &MountContext::unbound())
        .expect_err("an unreachable runtime refuses");
    assert_eq!(
        unreachable.asked(),
        vec!["probe".to_owned()],
        "nothing past reachability was asked of an unreachable runtime"
    );
    resolve_runner(&selection, None, &MountContext::unbound()).expect_err("no runtime to inspect");
    assert!(
        !root.exists(),
        "a refused resolution created the default root"
    );

    let ready = || {
        Inventory::reachable()
            .with_image(IMAGE_REFERENCE, IMAGE_ID, None)
            .with_volume("upstroke-codex")
    };
    let runtime = ready();
    let resolved = resolve_runner(&selection, Some(&runtime), &MountContext::unbound())
        .expect("a serviceable selection resolves with no root at all");
    assert_eq!(resolved.runner_policy().kind, RunnerKind::Container);
    assert!(!root.exists(), "resolution created the default root");
    resolved
        .authorize(&root, &Ids)
        .expect_err("a root that does not exist is not authorized");
    assert!(!root.exists(), "authorization created the default root");

    create_private_dir(&root, &mut NoHooks)
        .expect("the root, created as production's include does");
    let runtime = ready();
    let checked = resolve_runner(&selection, Some(&runtime), &MountContext::unbound())
        .expect("resolves")
        .authorize(&root, &Ids)
        .expect("an existing root is authorized");
    assert_eq!(
        checked.private_root(),
        std::fs::canonicalize(&root)
            .expect("the root canonicalizes")
            .as_path(),
        "the authorized root is the canonical one"
    );
}

#[test]
fn a_private_root_that_is_not_a_real_directory_refuses_before_any_inspection() {
    let root = Scratch::new("root");
    let absent = root.path().join("absent");
    let selection = container_selection(IMAGE_REFERENCE, &[]);
    let runtime = Inventory::reachable().with_image(IMAGE_REFERENCE, IMAGE_ID, None);
    let refusal = check(&PreLock {
        selection: &selection,
        runtime: Some(&runtime),
        private_root: &absent,
        ids: &Ids,
        mounts: &crate::runner::container::resolve::MountContext::unbound(),
    })
    .expect_err("an absent private root refuses");
    assert!(
        refusal.to_string().contains("absent"),
        "the refusal names the root: {refusal}"
    );
    assert!(
        runtime.asked().is_empty(),
        "the runtime was inspected before the root was even checked"
    );
}

#[test]
fn the_authorized_private_root_is_canonical() {
    let root = Scratch::new("canonical");
    let indirect = root.path().join(".").join("..").join(
        root.path()
            .file_name()
            .expect("the scratch root has a basename")
            .to_string_lossy()
            .as_ref(),
    );
    let selection = RunnerSelection::host_default();
    let checked = check(&PreLock {
        selection: &selection,
        runtime: None,
        private_root: &indirect,
        ids: &Ids,
        mounts: &crate::runner::container::resolve::MountContext::unbound(),
    })
    .expect("a root reachable through `.`/`..` is the same root");
    assert_eq!(
        checked.private_root(),
        std::fs::canonicalize(root.path())
            .expect("the scratch root canonicalizes")
            .as_path(),
        "the witness carries the canonical root, not the spelling it was given"
    );
}

#[test]
fn a_scratch_root_is_reclaimed_on_every_exit_including_an_unwind() {
    let ordinary = {
        let root = Scratch::new("raii-ordinary");
        let path = root.path().to_path_buf();
        create_private_dir(&path.join("nested"), &mut NoHooks).expect("a child of the root");
        assert!(path.join("nested").is_dir(), "the child was not created");
        path
    };
    assert!(
        !ordinary.exists(),
        "the scratch root {} outlived its guard on the ordinary exit",
        ordinary.display()
    );

    let recorded = Mutex::new(None);
    let unwound = std::panic::catch_unwind(|| {
        let root = Scratch::new("raii-unwind");
        let path = root.path().to_path_buf();
        *recorded
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(path.clone());
        assert!(!path.is_dir(), "a deliberate failure, mid-test");
    });
    assert!(
        unwound.is_err(),
        "the closure was supposed to unwind, so nothing about the panic path was measured"
    );
    let path = recorded
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .expect("the closure recorded its root before it panicked");
    assert!(
        !path.exists(),
        "the scratch root {} survived the unwind",
        path.display()
    );
}

#[cfg(unix)]
#[test]
fn a_scratch_root_that_cannot_be_reclaimed_is_reported_rather_than_discarded() {
    let outer = Scratch::new("raii-reported");
    let root = Scratch::under(outer.path(), "replaced");
    let path = root.path().to_path_buf();
    let reported = std::panic::catch_unwind(|| {
        remove_public_husk(&path, &mut NoHooks).expect("the tree reclaims early");
        create_private_dir(&path.join("another-holders-content"), &mut NoHooks)
            .expect("a replacement at the root's name, holding something of its own");
        assert!(
            root.tree.checked_path().is_err(),
            "the guard still sees the directory it acquired at its name, so its reclaim \
             would succeed and nothing about a failed one would be measured"
        );
        drop(root);
    })
    .expect_err("the guard reclaimed a root it had not created, or said nothing");

    let message = reported
        .downcast_ref::<String>()
        .map_or_else(String::new, Clone::clone);
    assert!(
        message.contains("was not reclaimed") && message.contains(&path.display().to_string()),
        "the report must name the root it could not reclaim: {message}"
    );
    assert!(
        path.join("another-holders-content").is_dir(),
        "the guard deleted what stood at its name, which it had not created"
    );
}

#[cfg(unix)]
#[test]
#[ignore = "spawned by a_failed_reclamation_during_an_unwind_does_not_abort_the_process"]
fn scratch_unwind_with_a_failed_reclamation_child() {
    const PRIMARY: &str = "the primary failure this witness keeps observable";

    let outer = Scratch::new("raii-unwind-unreclaimable");
    let caught = std::panic::catch_unwind(|| {
        let root = Scratch::under(outer.path(), "replaced");
        remove_public_husk(root.path(), &mut NoHooks).expect("the tree reclaims early");
        create_private_dir(root.path(), &mut NoHooks)
            .expect("a replacement at the root's name, which the guard did not create");
        assert!(
            root.tree.checked_path().is_err(),
            "the guard's own reclaim has to be the one that fails, and it would succeed \
             against the root it acquired"
        );
        panic!("{PRIMARY}");
    })
    .expect_err("the closure was supposed to unwind");

    let message = caught
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| caught.downcast_ref::<&str>().map(|m| (*m).to_owned()))
        .unwrap_or_default();
    assert_eq!(
        message, PRIMARY,
        "the destructor's own report displaced the primary panic, so the failure a test \
         would be diagnosing is the one that got lost"
    );
}

#[cfg(unix)]
#[test]
fn a_failed_reclamation_during_an_unwind_does_not_abort_the_process() {
    use crate::runner::host::HostRunner;
    use crate::runner::{
        CommandSpec, ExecutionRole, InvocationId, ProbeTarget, Runner, RunnerRequest,
    };

    let workspace = Scratch::new("raii-abort-isolation");
    let exe = std::env::current_exe().expect("the test binary knows where it is");
    let request = RunnerRequest {
        command: CommandSpec {
            program: exe.display().to_string(),
            args: vec![
                "--exact".to_owned(),
                "engine::topology::prelock::tests::scratch_unwind_with_a_failed_reclamation_child"
                    .to_owned(),
                "--ignored".to_owned(),
                "--test-threads".to_owned(),
                "1".to_owned(),
            ],
            env: Vec::new(),
            stdin: Vec::new(),
            settings_file: None,
        },
        workspace: workspace.path().to_path_buf(),
        role: ExecutionRole::Gate,
        timeout: std::time::Duration::from_secs(120),
        agent: None,
        invocation: InvocationId::probe(ProbeTarget::Shell, 11)
            .expect("a probe identity for the spawned child"),
        credential_profile: None,
    };
    let output = HostRunner::new()
        .run_blocking(&request)
        .expect("the child runs");

    assert!(
        !output.timed_out,
        "the child never finished, so nothing about the unwind was observed"
    );
    assert_eq!(
        output.code,
        Some(0),
        "the child did not complete as designed — a destructor that panicked into the live \
         unwind aborts it, and a process killed by that abort reports no exit code at all. \
         Its stderr: {}",
        output.stderr
    );
    assert!(
        output.stdout.contains("test result: ok. 1 passed"),
        "the harness printed no passing result for exactly one selected test, so the child \
         either aborted before printing or selected nothing at all: {}",
        output.stdout
    );
    assert!(
        output.stderr.contains("was not reclaimed while unwinding")
            && output.stderr.contains("upstroke-prelock-replaced-"),
        "the child's stderr carries no report of the root its guard could not reclaim while \
         unwinding, so a tree lost on a failing run would be lost in silence: {}",
        output.stderr
    );
}

#[cfg(unix)]
const RELATIVE_NAME: &str = "UPSTROKE_TEST_R5_PRE_LOCK_NAME";

#[cfg(unix)]
#[test]
fn each_relative_repository_wide_name_refuses_the_pre_lock_checks_before_any_inspection() {
    for name in [
        "GIT_OBJECT_DIRECTORY",
        "GIT_SHALLOW_FILE",
        "GIT_GRAFT_FILE",
        "GIT_CONFIG",
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_SYSTEM",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    ] {
        let ended = crate::agent::proc::test_support::run_test_isolated(
            "engine::topology::prelock::tests::relative_name_pre_lock_child",
            &[
                (name, std::ffi::OsStr::new("../relative")),
                (RELATIVE_NAME, std::ffi::OsStr::new(name)),
            ],
            std::time::Duration::from_secs(180),
        );
        assert!(
            ended.status.is_some_and(|status| status.success())
                && ended.stdout.contains("1 passed"),
            "`{name}`: {ended}"
        );
    }
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn relative_name_pre_lock_child() {
    let Some(name) = crate::util::test_ambient::env_var_os(RELATIVE_NAME) else {
        return;
    };
    let name = name.to_string_lossy().into_owned();
    let root = Scratch::new("relative-name");
    let before = names_under(root.path());
    let selection = container_selection(IMAGE_REFERENCE, &[("codex", "upstroke-codex")]);
    let runtime = Inventory::reachable()
        .with_image(IMAGE_REFERENCE, IMAGE_ID, Some("sha256:manifest"))
        .with_volume("upstroke-codex");
    let refusal = check(&PreLock {
        selection: &selection,
        runtime: Some(&runtime),
        private_root: root.path(),
        ids: &Ids,
        mounts: &crate::runner::container::resolve::MountContext::unbound(),
    })
    .expect_err("a relative repository-wide name refuses the pre-lock checks");
    let message = refusal.to_string();
    assert!(
        message.contains(&format!("the inherited `{name}`"))
            && message.contains(&format!("export `{name}` as an absolute path")),
        "the refusal names the variable and says to export it as an absolute path: {message}"
    );
    assert!(
        runtime.asked().is_empty(),
        "nothing after the refusal ran: the runtime was asked {:?}",
        runtime.asked()
    );
    assert_eq!(
        names_under(root.path()),
        before,
        "the refused pre-lock checks made nothing"
    );
}

#[test]
fn a_runtime_that_reads_no_image_environment_refuses_rather_than_inventing_one() {
    let runtime = Inventory::reachable().with_image(IMAGE_REFERENCE, IMAGE_ID, None);
    let error = runtime
        .image_environment(IMAGE_ID)
        .expect_err("the provided method refuses");
    assert!(
        matches!(
            &error,
            RuntimeError::Failed {
                operation: RuntimeOp::InspectImageById,
                detail,
            } if detail.contains(IMAGE_ID)
        ),
        "{error:?}"
    );
}

/// The refusal of a new run without a home folder, word for word.
#[cfg(unix)]
const NO_HOME_REFUSAL: &str = "HOME (on Windows USERPROFILE) holds no absolute path, so this run \
                               has no private folder for its worktrees and logs. Set it to your \
                               home folder and run the command again. No lock is held, and \
                               nothing was created";

/// The variables [`home_folder_child`] is told its scratch tree and its case
/// by. Without both it does nothing.
#[cfg(unix)]
const HOME_FOLDER_TREE: &str = "UPSTROKE_TEST_HOME_FOLDER_TREE";
#[cfg(unix)]
const HOME_FOLDER_CASE: &str = "UPSTROKE_TEST_HOME_FOLDER_CASE";

/// The thirteen cases. Ten are a new run's: no home folder and no fallback
/// folder yet, no home folder and a fallback folder another user could have made
/// first, a private root given, only USERPROFILE set, only USERPROFILE set and
/// to a relative path, HOME set to the empty text, HOME set to the folder the
/// process runs in, HOME set to the empty text in a checkout with settings of
/// its own ([`leave_settings_in_the_checkout`]), and HOME set to the empty text
/// or to the folder the process runs in, each beside a USERPROFILE that holds
/// an absolute path. Three are commands that only read. Two of them have no
/// home folder and a fallback folder another user made: the planning dry run
/// while it is a link to `/`, and `status` for [`STOPPED_RUN`] while it holds
/// that run's private half. The third is the planning dry run with HOME set to
/// the empty text in a checkout with settings of its own.
#[cfg(unix)]
const FALLBACK_ABSENT: &str = "fallback-absent";
#[cfg(unix)]
const FALLBACK_PRESENT: &str = "fallback-present";
#[cfg(unix)]
const ROOT_GIVEN: &str = "root-given";
#[cfg(unix)]
const PROFILE_ONLY: &str = "profile-only";
#[cfg(unix)]
const PROFILE_RELATIVE: &str = "profile-relative";
#[cfg(unix)]
const HOME_EMPTY: &str = "home-empty";
#[cfg(unix)]
const HOME_RELATIVE: &str = "home-relative";
#[cfg(unix)]
const HOME_EMPTY_IN_CHECKOUT: &str = "home-empty-in-checkout";
#[cfg(unix)]
const HOME_EMPTY_PROFILE_SET: &str = "home-empty-profile-set";
#[cfg(unix)]
const HOME_RELATIVE_PROFILE_SET: &str = "home-relative-profile-set";
#[cfg(unix)]
const PLAN_DRY_RUN: &str = "plan-dry-run";
#[cfg(unix)]
const STATUS_OF_A_HUSK: &str = "status-of-a-husk";
#[cfg(unix)]
const PLAN_DRY_RUN_IN_CHECKOUT: &str = "plan-dry-run-in-checkout";

/// The run [`leave_a_stopped_run`] leaves, stopped before its first event.
#[cfg(unix)]
const STOPPED_RUN: &str = "01KZTPR7B00000000000000004";

/// What HOME is set to in `case`, or `None` where it is not set.
#[cfg(unix)]
fn home_in(case: &str) -> Option<&'static str> {
    match case {
        HOME_EMPTY | HOME_EMPTY_IN_CHECKOUT | HOME_EMPTY_PROFILE_SET | PLAN_DRY_RUN_IN_CHECKOUT => {
            Some("")
        }
        HOME_RELATIVE | HOME_RELATIVE_PROFILE_SET => Some("."),
        _ => None,
    }
}

/// What USERPROFILE is set to in `case`, or `None` where it is not set. Every
/// value names the `profile` folder of `tree`; the relative one names it from
/// the tree's root, in which the child of that case works.
#[cfg(unix)]
fn profile_in(case: &str, tree: &HomeFolderTree) -> Option<PathBuf> {
    match case {
        PROFILE_ONLY | HOME_EMPTY_PROFILE_SET | HOME_RELATIVE_PROFILE_SET => {
            Some(tree.profile.clone())
        }
        PROFILE_RELATIVE => Some(PathBuf::from("profile")),
        _ => None,
    }
}

/// Whether the child of `case` works in the checkout, which then has settings
/// of its own. Every other child works in the scratch tree's root.
#[cfg(unix)]
fn works_in_the_checkout(case: &str) -> bool {
    matches!(case, HOME_EMPTY_IN_CHECKOUT | PLAN_DRY_RUN_IN_CHECKOUT)
}

/// What a case's scratch tree holds: a checkout with a one-task plan, the
/// folder for the child's temporary files, the fallback folder
/// `rundir::default_private_root` names in it, the folder given as
/// `private_root`, the folder USERPROFILE names, and the dry run's own
/// configuration and pools files. Each case makes only what it needs.
#[cfg(unix)]
struct HomeFolderTree {
    root: PathBuf,
    checkout: PathBuf,
    temporary: PathBuf,
    fallback: PathBuf,
    given: PathBuf,
    profile: PathBuf,
    config: PathBuf,
    pools: PathBuf,
}

#[cfg(unix)]
impl HomeFolderTree {
    fn at(root: PathBuf) -> Self {
        let temporary = root.join("tmp");
        Self {
            checkout: root.join("checkout"),
            fallback: temporary.join("upstroke"),
            given: root.join("given"),
            profile: root.join("profile"),
            config: root.join("planner.toml"),
            pools: root.join("pools.toml"),
            temporary,
            root,
        }
    }

    /// The working folder of the child of `case`.
    fn working_folder(&self, case: &str) -> &Path {
        if works_in_the_checkout(case) {
            &self.checkout
        } else {
            &self.root
        }
    }
}

/// Leave in `tree` a checkout whose own `.upstroke` holds a machine settings
/// file that is not valid TOML, so that a command which takes that folder for
/// the operator's fails on the file.
#[cfg(unix)]
fn leave_settings_in_the_checkout(tree: &HomeFolderTree) {
    crate::workspace_manager::fixture::write_file(
        &tree
            .checkout
            .join(".upstroke")
            .join(crate::config::MACHINE_SETTINGS),
        b"this is not TOML\n",
    );
}

/// Leave in `tree` what [`STOPPED_RUN`] leaves when it is stopped before its
/// first event: its folder in the checkout with the marker run creation writes,
/// and the private half that marker records, in the fallback folder. The owner
/// record there is a pipe nobody writes to, so a command that opens it waits
/// until the harness stops it.
#[cfg(unix)]
fn leave_a_stopped_run(tree: &HomeFolderTree) {
    use crate::workspace_manager::fixture;

    fixture::git(&tree.checkout, &["init", "-q", "-b", "main"]);
    let public = rundir::public_dir(&tree.checkout, STOPPED_RUN);
    let private = tree.fallback.join("runs").join(STOPPED_RUN);
    let marker = rundir::CreatingMarker {
        run_id: STOPPED_RUN.to_owned(),
        repo_key: rundir::RepoKey::for_repo(&tree.checkout)
            .expect("the checkout is a repository")
            .to_string(),
        private_dir: private
            .to_str()
            .expect("the scratch path is UTF-8")
            .to_owned(),
        incarnation: Ids.incarnation().0,
        pid: Ids.pid(),
        runner_policy_sha256: runner_policy_sha256(
            &resolve_host().expect("the host runner resolves"),
        ),
    };
    fixture::create_dir(&public);
    rundir::stage_marker(&public, &marker, &mut NoHooks).expect("the marker is staged");
    rundir::publish_marker(&public, &mut NoHooks).expect("the marker is published");
    fixture::create_dir(&private);
    fixture::make_fifo(&private.join(rundir::OWNER_RECORD));
}

/// The line [`home_folder_child`] prints last, so that a child which did
/// nothing cannot pass for one that held its case.
#[cfg(unix)]
fn home_folder_line(case: &str) -> String {
    format!("home_folder_child held the case `{case}`")
}

/// An adapter source that records each id it is asked for and answers `None`.
#[cfg(unix)]
#[derive(Default)]
struct RecordingAdapters(std::cell::RefCell<Vec<String>>);

#[cfg(unix)]
impl crate::agent::AdapterSource for RecordingAdapters {
    fn get(&self, id: &str) -> Option<&dyn crate::agent::AgentAdapter> {
        self.0.borrow_mut().push(id.to_owned());
        None
    }
}

/// Every path under `root`, sorted, found without following a link.
fn every_path_under(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let entries = dir
            .read_dir()
            .unwrap_or_else(|error| panic!("listing {}: {error}", dir.display()));
        for entry in entries {
            let entry =
                entry.unwrap_or_else(|error| panic!("an entry of {}: {error}", dir.display()));
            let path = entry.path();
            let kind = entry
                .file_type()
                .unwrap_or_else(|error| panic!("the type of {}: {error}", path.display()));
            if kind.is_dir() {
                pending.push(path.clone());
            }
            found.push(path);
        }
    }
    found.sort();
    found
}

/// Run [`home_folder_child`] for `case` over a scratch tree of its own, with
/// this process's variables less HOME, USERPROFILE and every `GIT_` one, plus
/// those the case sets, and answer every path under the tree before the child
/// and after it. The child's working folder is
/// [`HomeFolderTree::working_folder`].
#[cfg(unix)]
fn home_folder_case(case: &str) -> (Vec<PathBuf>, Vec<PathBuf>) {
    use std::ffi::{OsStr, OsString};

    use crate::runner::host::{HostEnvironment, HostRunner, KeyCase};
    use crate::runner::{
        CommandSpec, ExecutionRole, InvocationId, ProbeTarget, Runner, RunnerRequest,
    };
    use crate::workspace_manager::fixture;

    let scratch = Scratch::new(&format!("home-folder-{case}"));
    let tree = HomeFolderTree::at(fixture::canonical(scratch.path()));
    fixture::create_dir(&tree.checkout);
    fixture::write_file(
        &tree.checkout.join("plan.md"),
        b"## One\n<!-- upstroke: id=t1 depends= -->\n",
    );
    fixture::create_dir(&tree.temporary);
    match case {
        FALLBACK_PRESENT => fixture::create_dir(&tree.fallback),
        ROOT_GIVEN => fixture::create_dir(&tree.given),
        PROFILE_ONLY | PROFILE_RELATIVE | HOME_EMPTY_PROFILE_SET | HOME_RELATIVE_PROFILE_SET => {
            fixture::create_dir(&tree.profile);
        }
        HOME_EMPTY_IN_CHECKOUT => leave_settings_in_the_checkout(&tree),
        PLAN_DRY_RUN_IN_CHECKOUT => {
            leave_settings_in_the_checkout(&tree);
            fixture::write_file(&tree.config, b"");
        }
        PLAN_DRY_RUN => {
            fixture::link_directory(Path::new("/"), &tree.fallback);
            fixture::write_file(&tree.config, b"");
            fixture::write_file(&tree.pools, b"");
        }
        STATUS_OF_A_HUSK => leave_a_stopped_run(&tree),
        _ => {}
    }

    let set_here = [
        "HOME",
        "USERPROFILE",
        "TMPDIR",
        HOME_FOLDER_TREE,
        HOME_FOLDER_CASE,
    ];
    let mut base: Vec<(OsString, OsString)> = crate::util::test_ambient::env_vars_os()
        .into_iter()
        .filter(|(name, _)| {
            !name.as_encoded_bytes().starts_with(b"GIT_")
                && !set_here
                    .iter()
                    .any(|own| name.as_os_str() == OsStr::new(own))
        })
        .collect();
    base.push(("TMPDIR".into(), tree.temporary.clone().into_os_string()));
    base.push((HOME_FOLDER_TREE.into(), tree.root.clone().into_os_string()));
    base.push((HOME_FOLDER_CASE.into(), case.into()));
    if let Some(profile) = profile_in(case, &tree) {
        base.push(("USERPROFILE".into(), profile.into_os_string()));
    }
    if let Some(home) = home_in(case) {
        base.push(("HOME".into(), home.into()));
    }

    let exe = std::env::current_exe().expect("the test binary knows where it is");
    let request = RunnerRequest {
        command: CommandSpec {
            program: exe.display().to_string(),
            args: vec![
                "--exact".to_owned(),
                "engine::topology::prelock::tests::home_folder_child".to_owned(),
                "--ignored".to_owned(),
                "--nocapture".to_owned(),
                "--test-threads".to_owned(),
                "1".to_owned(),
            ],
            env: Vec::new(),
            stdin: Vec::new(),
            settings_file: None,
        },
        workspace: tree.working_folder(case).to_path_buf(),
        role: ExecutionRole::Gate,
        timeout: std::time::Duration::from_secs(120),
        agent: None,
        invocation: InvocationId::probe(ProbeTarget::Shell, 12)
            .expect("a probe identity for the spawned child"),
        credential_profile: None,
    };
    let before = every_path_under(&tree.root);
    let output = HostRunner::new()
        .with_environment(HostEnvironment::with_base(base, KeyCase::current()))
        .run_blocking(&request)
        .expect("the child runs");
    let after = every_path_under(&tree.root);

    assert!(
        !output.timed_out,
        "`{case}`: the child never finished. Its stderr: {}",
        output.stderr
    );
    assert_eq!(
        output.code,
        Some(0),
        "`{case}`: the child did not hold its case. Its stdout: {}\nIts stderr: {}",
        output.stdout,
        output.stderr
    );
    assert!(
        output.stdout.contains("test result: ok. 1 passed"),
        "`{case}`: the child ran no single passing test: {}",
        output.stdout
    );
    assert!(
        output.stderr.contains(&home_folder_line(case)),
        "`{case}`: the child never printed that it held its case, so it did nothing: {}",
        output.stderr
    );
    (before, after)
}

/// The planning dry run in [`PLAN_DRY_RUN`]: an absent output in the checkout is
/// accepted, although the checkout lies under what the fallback folder links to.
#[cfg(unix)]
fn the_dry_run_accepts_an_output_in_the_checkout(tree: &HomeFolderTree) {
    use crate::planner::prepare::{Brief, Options, prepare};

    assert_eq!(
        std::fs::canonicalize(&tree.fallback).expect("the fallback folder's link resolves"),
        Path::new("/"),
        "the premise is a fallback folder under whose target every folder lies"
    );
    let output = tree.checkout.join("draft.md");
    let prepared = prepare(&Options {
        output: output.clone(),
        brief: Brief::Text("Plan the work.".to_owned()),
        config: Some(tree.config.clone()),
        pools: Some(tree.pools.clone()),
    })
    .unwrap_or_else(|refusal| panic!("the dry run refused a good output path: {refusal}"));
    assert_eq!(prepared.output(), output, "the output that was asked for");
    assert_eq!(prepared.parent(), tree.checkout, "and its own folder");
}

/// The planning dry run in [`PLAN_DRY_RUN_IN_CHECKOUT`]: with an explicit
/// configuration file and no pools path it succeeds, so it did not read the
/// settings in the checkout's own `.upstroke`.
#[cfg(unix)]
fn the_dry_run_leaves_the_checkouts_own_settings_alone(tree: &HomeFolderTree) {
    use crate::planner::prepare::{Brief, Options, prepare};

    let output = tree.checkout.join("draft.md");
    let prepared = prepare(&Options {
        output: output.clone(),
        brief: Brief::Text("Plan the work.".to_owned()),
        config: Some(tree.config.clone()),
        pools: None,
    })
    .unwrap_or_else(|refusal| panic!("the dry run with an empty HOME was refused: {refusal}"));
    assert_eq!(prepared.output(), output, "the output that was asked for");
}

/// `status` in [`STATUS_OF_A_HUSK`]: it says that no home folder is set, and
/// does not open the pipe in the private half [`STOPPED_RUN`] records.
#[cfg(unix)]
fn status_says_that_no_home_folder_is_set(tree: &HomeFolderTree) {
    assert_eq!(
        rundir::list_husks(&tree.checkout),
        [STOPPED_RUN],
        "the premise is a run folder without a first event"
    );
    match crate::status::load(&tree.checkout, Some(STOPPED_RUN)) {
        Err(UpstrokeError::Refused { message }) => assert_eq!(
            message,
            format!(
                "run `{STOPPED_RUN}` never recorded a committed run_started. No home folder is \
                 set as an absolute path, so upstroke has no private folder to compare it with. \
                 Set HOME (on Windows USERPROFILE) and ask again."
            ),
            "the answer says why there is no more to say and what to do"
        ),
        Err(other) => panic!("status failed for another reason: {other}"),
        Ok(_) => panic!("status reported a run that never started"),
    }
}

/// The child of the seven tests below: a new run's preparation, or a command
/// that only reads, under the case its parent names.
#[cfg(unix)]
#[test]
#[ignore = "spawned by a_new_run_without_a_home_folder_is_refused_and_creates_nothing, \
            a_new_run_under_a_home_that_is_not_an_absolute_path_is_refused_and_creates_nothing, \
            a_new_run_with_an_empty_home_does_not_read_the_checkouts_own_settings, \
            a_run_starts_under_a_private_root_it_is_given_or_under_either_home_variable, \
            a_new_run_does_not_start_under_the_other_variable_when_the_first_is_no_absolute_path, \
            without_a_home_folder_the_dry_run_and_status_leave_the_shared_folder_alone \
            and the_dry_run_with_an_empty_home_does_not_read_the_checkouts_own_settings"]
fn home_folder_child() {
    use crate::engine::topology::entry::prepare_fresh;
    use crate::engine::{Harness, RunOptions};

    let (Some(root), Some(case)) = (
        crate::util::test_ambient::env_var_os(HOME_FOLDER_TREE),
        crate::util::test_ambient::env_var_os(HOME_FOLDER_CASE),
    ) else {
        return;
    };
    let case = case.to_string_lossy().into_owned();
    let tree = HomeFolderTree::at(PathBuf::from(root));

    let home = home_in(&case);
    assert_eq!(
        crate::util::test_ambient::env_var_os("HOME"),
        home.map(std::ffi::OsString::from),
        "`{case}`: the premise is a process with HOME as the case sets it, or without HOME"
    );
    assert_eq!(
        crate::util::test_ambient::env_var_os("USERPROFILE").map(PathBuf::from),
        profile_in(&case, &tree),
        "`{case}`: the premise is a process with USERPROFILE as the case sets it, or without \
         USERPROFILE"
    );
    if home.is_some() || case == PROFILE_RELATIVE {
        assert_eq!(
            std::env::current_dir().expect("the child has a working folder"),
            tree.working_folder(&case),
            "`{case}`: the premise is a working folder in which a folder made shows, and which is \
             the checkout in the two cases about its own settings"
        );
    }
    if works_in_the_checkout(&case) {
        // The private root is not asked for here, so that where an empty HOME counts these two
        // cases fail on what the command itself then reads.
        assert!(
            Path::new(".upstroke")
                .join(crate::config::MACHINE_SETTINGS)
                .is_file(),
            "`{case}`: the premise is a settings file where an empty HOME would lead"
        );
        assert_eq!(
            std::env::temp_dir(),
            tree.temporary,
            "`{case}`: the premise is a folder for temporary files in this case's scratch tree"
        );
    } else if case != PROFILE_ONLY {
        assert_eq!(
            crate::rundir::default_private_root(),
            tree.fallback,
            "`{case}`: without a home folder the fallback is `upstroke` in the folder for \
             temporary files, which is in this case's scratch tree"
        );
    }

    let only_reads = match case.as_str() {
        PLAN_DRY_RUN => {
            the_dry_run_accepts_an_output_in_the_checkout(&tree);
            true
        }
        PLAN_DRY_RUN_IN_CHECKOUT => {
            the_dry_run_leaves_the_checkouts_own_settings_alone(&tree);
            true
        }
        STATUS_OF_A_HUSK => {
            status_says_that_no_home_folder_is_set(&tree);
            true
        }
        _ => false,
    };
    if only_reads {
        crate::workspace_manager::fixture::say(&home_folder_line(&case));
        return;
    }

    let mut opts = RunOptions::new(tree.checkout.join("plan.md"), tree.checkout.clone());
    if case == ROOT_GIVEN {
        opts.private_root = Some(tree.given.clone());
    }
    let adapters = RecordingAdapters::default();
    let prepared = prepare_fresh(&opts, &Harness::new(&adapters));
    match case.as_str() {
        FALLBACK_ABSENT
        | FALLBACK_PRESENT
        | PROFILE_RELATIVE
        | HOME_EMPTY
        | HOME_RELATIVE
        | HOME_EMPTY_IN_CHECKOUT
        | HOME_EMPTY_PROFILE_SET
        | HOME_RELATIVE_PROFILE_SET => {
            match prepared {
                Err(UpstrokeError::Refused { message }) => assert_eq!(
                    message, NO_HOME_REFUSAL,
                    "`{case}`: the refusal says why and what to do"
                ),
                Err(other) => panic!("`{case}`: refused for another reason: {other}"),
                Ok(prepared) => panic!(
                    "`{case}`: a new run without a home folder was prepared under {}, a \
                     folder the user did not choose",
                    prepared.private_root().display()
                ),
            }
            assert_eq!(
                *adapters.0.borrow(),
                Vec::<String>::new(),
                "`{case}`: an adapter was asked for before the refusal"
            );
        }
        ROOT_GIVEN | PROFILE_ONLY => {
            let prepared = prepared
                .unwrap_or_else(|error| panic!("`{case}`: the run was not prepared: {error}"));
            let expected = if case == ROOT_GIVEN {
                crate::workspace_manager::fixture::canonical(&tree.given)
            } else {
                tree.profile.join(".upstroke")
            };
            assert_eq!(
                prepared.private_root(),
                expected.as_path(),
                "`{case}`: the run is prepared under the root it was given or under the home \
                 folder USERPROFILE names"
            );
        }
        other => panic!("no such case: `{other}`"),
    }
    crate::workspace_manager::fixture::say(&home_folder_line(&case));
}

#[cfg(unix)]
#[test]
fn a_new_run_without_a_home_folder_is_refused_and_creates_nothing() {
    for case in [FALLBACK_ABSENT, FALLBACK_PRESENT] {
        let (before, after) = home_folder_case(case);
        assert_eq!(
            after, before,
            "`{case}`: the refused run changed what is under its scratch tree"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_new_run_under_a_home_that_is_not_an_absolute_path_is_refused_and_creates_nothing() {
    for case in [HOME_EMPTY, HOME_RELATIVE, PROFILE_RELATIVE] {
        let (before, after) = home_folder_case(case);
        assert_eq!(
            after, before,
            "`{case}`: the refused run changed what is under its scratch tree"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_run_starts_under_a_private_root_it_is_given_or_under_either_home_variable() {
    for case in [ROOT_GIVEN, PROFILE_ONLY] {
        home_folder_case(case);
    }
}

#[cfg(unix)]
#[test]
fn without_a_home_folder_the_dry_run_and_status_leave_the_shared_folder_alone() {
    for case in [PLAN_DRY_RUN, STATUS_OF_A_HUSK] {
        let (before, after) = home_folder_case(case);
        assert_eq!(
            after, before,
            "`{case}`: a command that only reads changed what is under its scratch tree"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_new_run_with_an_empty_home_does_not_read_the_checkouts_own_settings() {
    let (before, after) = home_folder_case(HOME_EMPTY_IN_CHECKOUT);
    assert_eq!(
        after, before,
        "`{HOME_EMPTY_IN_CHECKOUT}`: the refused run changed what is under its scratch tree"
    );
}

#[cfg(unix)]
#[test]
fn the_dry_run_with_an_empty_home_does_not_read_the_checkouts_own_settings() {
    let (before, after) = home_folder_case(PLAN_DRY_RUN_IN_CHECKOUT);
    assert_eq!(
        after, before,
        "`{PLAN_DRY_RUN_IN_CHECKOUT}`: a command that only reads changed what is under its \
         scratch tree"
    );
}

#[cfg(unix)]
#[test]
fn a_new_run_does_not_start_under_the_other_variable_when_the_first_is_no_absolute_path() {
    for case in [HOME_EMPTY_PROFILE_SET, HOME_RELATIVE_PROFILE_SET] {
        let (before, after) = home_folder_case(case);
        assert_eq!(
            after, before,
            "`{case}`: the refused run changed what is under its scratch tree"
        );
    }
}

/// The run whose recorded folder the tests below compare.
const RECORDED_RUN: &str = "01KZTPR7B00000000000000002";

/// The whole refusal of [`RECORDED_RUN`], for the recorded folder and the
/// private root today's home gives.
fn other_folder_refusal(recorded: &Path, home_root: &Path) -> String {
    format!(
        "run `{RECORDED_RUN}` recorded `{}` as the folder for its worktrees and logs, and \
         today's home folder gives `{}`. A resume goes on only in the folder today's home folder \
         gives. No lock is held, and nothing was created or changed. If this run has event schema \
         4 and you started it under another home folder, set HOME (on Windows USERPROFILE) to that \
         one and resume it again. Otherwise start a new run",
        recorded.display(),
        home_root.display()
    )
}

#[test]
fn a_resume_goes_on_only_in_the_root_todays_home_gives() {
    use crate::workspace_manager::fixture;

    let scratch = Scratch::new("recorded-root");
    let tree = fixture::canonical(scratch.path());
    let home = tree.join("home");
    let home_root = home.join(".upstroke");
    let absent = tree.join("absent").join(".upstroke");
    let target = tree.join("elsewhere").join("upstroke");
    let linked = tree.join("linked").join(".upstroke");
    let lure = tree.join("lure").join(".upstroke");
    let sibling = home.join(".upstroke-other");
    for folder in [
        &home_root,
        &target,
        &tree.join("linked"),
        &tree.join("lure"),
        &sibling,
    ] {
        fixture::create_dir(folder);
    }
    fixture::link_directory(&target, &linked);
    fixture::link_directory(&home_root, &lure);
    let resolved = std::fs::canonicalize(&linked).expect("today's linked root resolves");
    assert_ne!(
        resolved, linked,
        "the premise: today's linked root is a link"
    );
    assert_eq!(
        std::fs::canonicalize(&lure).expect("the recorded link resolves"),
        std::fs::canonicalize(&home_root).expect("today's root resolves"),
        "the premise: the recorded link leads to today's root"
    );
    let half = |root: &Path| root.join("runs").join(RECORDED_RUN);
    let before = every_path_under(&tree);

    for (what, recorded, private_dir, today) in [
        ("today's root", &home_root, half(&home_root), &home_root),
        (
            "today's root, the recorded path ending in a separator",
            &home_root,
            half(&home_root).join(""),
            &home_root,
        ),
        (
            "today's root, which does not exist",
            &absent,
            half(&absent),
            &absent,
        ),
        (
            "today's root, a link, as it is spelled",
            &linked,
            half(&linked),
            &linked,
        ),
        (
            "the folder today's root links to",
            &resolved,
            half(&resolved),
            &linked,
        ),
        (
            "the folder today's root links to, as an older run on Windows recorded it",
            &target,
            half(&target),
            &linked,
        ),
    ] {
        let accepted = recorded_root_in_home(RECORDED_RUN, &private_dir, today)
            .unwrap_or_else(|error| panic!("{what}: refused: {error}"));
        assert_eq!(&accepted, recorded, "{what}: another root was answered");
    }

    // A relative path that would be today's root if it were made absolute.
    let relative = PathBuf::from("upstroke-test-relative-home").join(".upstroke");
    let from_here = std::env::current_dir()
        .expect("the test has a working folder")
        .join(&relative);
    let runs = home_root.join("runs");
    let bare = Path::new("runs").join(RECORDED_RUN);
    let without_runs = home_root.join(RECORDED_RUN);
    let below_the_run = half(&home_root).join("transcripts");
    let of_another_run = runs.join("01KZTPR7B00000000000000003");
    for (what, shown, private_dir, today) in [
        (
            "a recorded link that leads to today's root",
            &lure,
            half(&lure),
            &home_root,
        ),
        ("a relative path", &relative, half(&relative), &from_here),
        ("nothing before `runs`", &bare, bare.clone(), &home_root),
        ("the parent of today's root", &home, half(&home), &home_root),
        (
            "a sibling of today's root",
            &sibling,
            half(&sibling),
            &home_root,
        ),
        (
            "an existing folder, while today's root does not exist",
            &sibling,
            half(&sibling),
            &absent,
        ),
        (
            "today's root itself",
            &home_root,
            home_root.clone(),
            &home_root,
        ),
        ("no run id", &runs, runs.clone(), &home_root),
        (
            "no `runs` before the run id",
            &without_runs,
            without_runs.clone(),
            &home_root,
        ),
        (
            "a folder below the run's",
            &below_the_run,
            below_the_run.clone(),
            &home_root,
        ),
        (
            "another run's id",
            &of_another_run,
            of_another_run.clone(),
            &home_root,
        ),
    ] {
        match recorded_root_in_home(RECORDED_RUN, &private_dir, today) {
            Err(UpstrokeError::Refused { message }) => assert_eq!(
                message,
                other_folder_refusal(shown, today),
                "{what}: the refusal names both folders and says what to do"
            ),
            Err(other) => panic!("{what}: failed for another reason: {other}"),
            Ok(root) => panic!("{what}: the run would go on in {}", root.display()),
        }
    }
    assert_eq!(
        every_path_under(&tree),
        before,
        "comparing a recorded folder made or removed something"
    );
}

/// Today's root is here a link to itself, which no system call can resolve.
#[cfg(unix)]
#[test]
fn a_home_that_cannot_be_resolved_is_an_io_error_and_not_a_refusal() {
    use crate::workspace_manager::fixture;

    let scratch = Scratch::new("recorded-loop");
    let tree = fixture::canonical(scratch.path());
    let looped = tree.join(".upstroke");
    fixture::link_directory(&looped, &looped);
    let private_dir = tree.join("other").join("runs").join(RECORDED_RUN);
    match recorded_root_in_home(RECORDED_RUN, &private_dir, &looped) {
        Err(UpstrokeError::Io { path, .. }) => {
            assert_eq!(path, looped, "the error names today's root");
        }
        other => panic!("a home that cannot be resolved was compared: {other:?}"),
    }
}

/// The log of [`RECORDED_RUN`] as the older engine starts one, with `private_dir`
/// as the private half it records.
fn older_run_log(private_dir: &Path) -> String {
    let started = serde_json::json!({
        "ts": "2026-08-20T00:00:00Z",
        "event": "run_started",
        "data": {
            "schema": 1,
            "upstroke_version": "0.1.0",
            "run_id": RECORDED_RUN,
            "branch": format!("upstroke/run-{RECORDED_RUN}"),
            "base_sha": "0000000000000000000000000000000000000000",
            "plan_path": "plan.md",
            "config_path": null,
            "plan_hash": "sha256:0",
            "private_dir": private_dir.to_str().expect("the scratch path is UTF-8"),
            "gates": [],
            "gates_from_config": false,
            "interaction_mode": "never",
            "chains": [],
        },
    });
    format!("{started}\n")
}

/// The opening record that `log` holds now.
fn opening_record_of(log: &Path) -> RunStarted {
    let recorded = events::read_all(log, &mut Vec::new()).expect("the log is readable");
    events::started_of(&recorded, log)
        .expect("the log has an opening record")
        .clone()
}

#[test]
fn the_options_of_an_older_run_come_back_with_the_recorded_root_as_the_given_one() {
    use crate::workspace_manager::fixture;

    let scratch = Scratch::new("recorded-options");
    let tree = fixture::canonical(scratch.path());
    let checkout = tree.join("checkout");
    let home_root = tree.join("home").join(".upstroke");
    let private_dir = home_root.join("runs").join(RECORDED_RUN);
    let log = rundir::public_dir(&checkout, RECORDED_RUN).join(rundir::EVENT_LOG);
    fixture::write_file(&log, older_run_log(&private_dir).as_bytes());

    let mut opts = ResumeOptions::new(RECORDED_RUN.to_owned(), checkout);
    opts.config_path = Some(tree.join("other.toml"));
    opts.pools_path = Some(tree.join("pools.toml"));
    opts.max_defers = 7;
    opts.wait_on_block = Some(std::time::Duration::from_secs(11));
    opts.budget_usd = Some(2.5);
    let before = every_path_under(&tree);

    let (accepted, routed) = under_home_root(&opts, || Ok(home_root.clone()))
        .expect("the run recorded the root today's home gives");
    assert!(
        routed.is_none(),
        "a run of the sequential engine has no topology root: {routed:?}"
    );
    let mut expected = opts.clone();
    expected.private_root = Some(home_root.clone());
    expected.accepted_opening = Some(opening_record_of(&log));
    assert_eq!(
        format!("{accepted:?}"),
        format!("{expected:?}"),
        "the recorded root is the given one, the opening record is the one in the log, and \
         every other option is as it was"
    );

    let other_home = tree.join("other").join(".upstroke");
    match under_home_root(&opts, || Ok(other_home.clone())) {
        Err(UpstrokeError::Refused { message }) => assert_eq!(
            message,
            other_folder_refusal(&home_root, &other_home),
            "under another home the same options are refused"
        ),
        other => panic!("under another home the run was not refused: {other:?}"),
    }
    assert_eq!(
        every_path_under(&tree),
        before,
        "reading what the run recorded made or removed something"
    );
}

/// The log lies in the checkout, so it can change between the reading that is
/// compared and the resume. Here it changes while today's home is asked, which
/// is after that reading.
#[test]
fn a_log_changed_after_its_first_reading_does_not_change_the_folder_a_resume_goes_on_in() {
    use crate::workspace_manager::fixture;

    let scratch = Scratch::new("recorded-changed");
    let tree = fixture::canonical(scratch.path());
    let checkout = tree.join("checkout");
    let log = rundir::public_dir(&checkout, RECORDED_RUN).join(rundir::EVENT_LOG);
    let home_root = tree.join("home").join(".upstroke");
    let other_half = tree
        .join("other")
        .join(".upstroke")
        .join("runs")
        .join(RECORDED_RUN);
    let first_log = older_run_log(&home_root.join("runs").join(RECORDED_RUN));
    let other_log = older_run_log(&other_half);
    fixture::write_file(&log, first_log.as_bytes());
    let first_opening = opening_record_of(&log);

    let opts = ResumeOptions::new(RECORDED_RUN.to_owned(), checkout);
    let (accepted, routed) = under_home_root(&opts, || {
        fixture::write_file(&log, other_log.as_bytes());
        Ok(home_root.clone())
    })
    .expect("the first reading recorded the root today's home gives");

    let on_disk = std::fs::read_to_string(&log).expect("the log is readable");
    let started: serde_json::Value =
        serde_json::from_str(on_disk.trim_end()).expect("the log is one JSON line");
    assert_eq!(
        started
            .pointer("/data/private_dir")
            .and_then(serde_json::Value::as_str),
        other_half.to_str(),
        "the premise: the log on disk names the other folder now"
    );
    assert_eq!(
        accepted.private_root.as_deref(),
        Some(home_root.as_path()),
        "the resume goes on in the folder that was compared"
    );
    assert_eq!(
        accepted.accepted_opening.as_ref(),
        Some(&first_opening),
        "the resume compares the opening record of the first reading"
    );
    assert_eq!(
        accepted.run_id, RECORDED_RUN,
        "the options name the run that was read"
    );
    assert!(
        routed.is_none(),
        "a run of the sequential engine has no topology root: {routed:?}"
    );
}

/// A link whose target is away answers "not found", like a root that is not there. The root is that
/// link here, or lies below it.
#[cfg(unix)]
#[test]
fn a_private_root_behind_a_link_that_leads_nowhere_is_an_io_error_and_not_another_folder() {
    use crate::workspace_manager::fixture;

    let scratch = Scratch::new("recorded-away");
    let tree = fixture::canonical(scratch.path());
    let checkout = tree.join("checkout");
    let private_dir = tree.join("other").join("runs").join(RECORDED_RUN);
    let log = rundir::public_dir(&checkout, RECORDED_RUN).join(rundir::EVENT_LOG);
    fixture::write_file(&log, older_run_log(&private_dir).as_bytes());
    let away = tree.join("away");
    let link = tree.join("link");
    fixture::link_directory(&away, &link);

    let roots = [
        ("the root is the link", link.clone()),
        (
            "the root is the link, with `/` after it",
            PathBuf::from(format!("{}/", link.display())),
        ),
        (
            "the root is the link, with `/.` after it",
            PathBuf::from(format!("{}/.", link.display())),
        ),
        ("the root lies below the link", link.join(".upstroke")),
    ];
    let compare = |root: &Path| {
        let opts = ResumeOptions::new(RECORDED_RUN.to_owned(), checkout.clone());
        [
            recorded_root_in_home(RECORDED_RUN, &private_dir, root).map(|_| ()),
            older_run_under_given_root(&opts, root).map(|_| ()),
        ]
    };
    for (what, root) in &roots {
        for answer in compare(root) {
            match answer {
                Err(UpstrokeError::Io { path, .. }) => {
                    assert_eq!(path, link, "{what}: the error names the link");
                }
                other => panic!("{what}: it was taken for another folder: {other:?}"),
            }
        }
    }

    fixture::create_dir(&away);
    for (what, root) in &roots {
        for answer in compare(root) {
            assert!(
                matches!(answer, Err(UpstrokeError::Refused { .. })),
                "{what}, and its target is back: this is another folder: {answer:?}"
            );
        }
    }
}

/// A drive that is away may be back soon, like the target of a link that leads nowhere.
#[cfg(windows)]
#[test]
fn a_private_root_on_a_drive_that_is_away_is_an_io_error_and_not_another_folder() {
    let missing = |place: &Path| {
        std::fs::symlink_metadata(place)
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    };
    let drive = ('A'..='Z')
        .rev()
        .map(|letter| format!("{letter}:\\"))
        .find(|drive| missing(Path::new(drive)))
        .expect("the premise: nothing stands behind some drive letter");
    let given = PathBuf::from(format!("{drive}home\\.upstroke"));
    let recorded = PathBuf::from(format!("\\\\?\\{drive}home\\.upstroke"));
    assert!(
        given.ancestors().all(missing) && given != recorded,
        "the premise: nothing stands on the way up, and only the prefix differs"
    );
    let private_dir = recorded.join("runs").join(RECORDED_RUN);
    match recorded_root_in_home(RECORDED_RUN, &private_dir, &given) {
        Err(UpstrokeError::Io { path, .. }) => assert_eq!(path, Path::new(&drive)),
        other => panic!("it was taken for another folder: {other:?}"),
    }
    assert!(
        matches!(
            nothing_stands_at(&private_dir),
            Err(UpstrokeError::Io { .. })
        ),
        "the later looks name the drive too"
    );
}

/// No folder can ever stand below a file, so the error names the file.
fn is_not_a_directory<T: std::fmt::Debug>(answer: Result<T, UpstrokeError>, file: &Path) {
    let Err(UpstrokeError::Io { path, source }) = answer else {
        panic!("the file was taken for a folder: {answer:?}");
    };
    assert_eq!(path, file);
    assert_eq!(source.kind(), std::io::ErrorKind::NotADirectory);
}

#[cfg(windows)]
#[test]
fn a_file_ancestor_of_a_private_root_is_an_io_error() {
    let scratch = Scratch::new("file-ancestor");
    let file = scratch.path().join("home");
    crate::workspace_manager::fixture::write_file(&file, b"a file");
    let recorded = Path::new("C:\\recorded\\runs").join(RECORDED_RUN);
    let answer = recorded_root_in_home(RECORDED_RUN, &recorded, &file.join(".upstroke"));
    is_not_a_directory(answer, &std::fs::canonicalize(&file).expect("it resolves"));
}

#[test]
fn only_a_directory_carries_the_missing_part_of_a_path() {
    let scratch = Scratch::new("missing-part");
    let file = scratch.path().join("file");
    crate::workspace_manager::fixture::write_file(&file, b"a file");
    must_carry(scratch.path(), Path::new("missing")).expect("a folder can hold more");
    must_carry(&file, Path::new("")).expect("nothing is missing");
    is_not_a_directory(must_carry(&file, Path::new("missing")), &file);
}

/// A root that does not exist cannot be resolved, but the links above it can, and a run of schema 4
/// recorded its root with those resolved. On Windows that spelling carries the verbatim prefix too.
#[test]
fn a_root_that_is_missing_today_is_compared_with_the_links_above_it_resolved() {
    use crate::workspace_manager::fixture;

    let scratch = Scratch::new("recorded-missing");
    let tree = fixture::canonical(scratch.path());
    let home = tree.join("home");
    let link = tree.join("link");
    fixture::create_dir(&home);
    fixture::link_directory(&home, &link);
    let resolved = std::fs::canonicalize(&home).expect("the home folder resolves");
    let compare = |recorded: &Path, today: &Path| {
        recorded_root_in_home(
            RECORDED_RUN,
            &recorded.join(".upstroke").join("runs").join(RECORDED_RUN),
            &today.join(".upstroke"),
        )
    };

    for (what, recorded, today) in [
        ("today's home is a link to the recorded one", &home, &link),
        ("the same, recorded as it resolves", &resolved, &link),
        ("the same folder, recorded as it resolves", &resolved, &home),
    ] {
        match compare(recorded, today) {
            Ok(root) => assert_eq!(
                root,
                recorded.join(".upstroke"),
                "{what}: the run goes on under the root it recorded"
            ),
            Err(error) => panic!("{what}: it was taken for another root: {error}"),
        }
    }
    let another = compare(&tree.join("another"), &link);
    assert!(
        matches!(another, Err(UpstrokeError::Refused { .. })),
        "another root that is missing too is still another one: {another:?}"
    );
    // A root given as a bare name starts at the current folder. An empty one doesn't.
    let here = std::fs::canonicalize(".").expect("the current folder resolves");
    let gone = here.join("never-made-by-any-test");
    for (recorded, given, accepted) in [
        (&gone, "never-made-by-any-test", true),
        (&gone, "./never-made-by-any-test", true),
        (&gone, "never-made-by-any-test/.", true),
        (&gone, "another-never-made-one", false),
        (&here, "", false),
    ] {
        let same = is_resolved_form_of(recorded, Path::new(given)).expect("nothing stands there");
        assert_eq!(same, accepted, "the given root {given:?}");
    }
}

/// The typed id is looked up once, before any of these three is called. They get the full id. Here
/// the folder of that run is gone, and its id is the beginning of another run's.
#[test]
fn a_full_run_id_is_not_looked_up_again_and_never_leads_to_another_run() {
    use crate::workspace_manager::fixture;

    let scratch = Scratch::new("full-id");
    let tree = fixture::canonical(scratch.path());
    let checkout = tree.join("checkout");
    let root = tree.join("home").join(".upstroke");
    let log_of = |run_id: &str| rundir::public_dir(&checkout, run_id).join(rundir::EVENT_LOG);
    let other_log = older_run_log(&root.join("runs").join(RECORDED_RUN));
    fixture::write_file(&log_of(RECORDED_RUN), other_log.as_bytes());
    let gone = RECORDED_RUN
        .get(..RECORDED_RUN.len() - 1)
        .expect("a run id is ASCII");
    let opts = ResumeOptions::new(gone.to_owned(), checkout.clone());

    let answers = [
        (
            "derive",
            RootDerived::derive(&checkout, gone, None).map(|_| ()),
        ),
        ("route_resume", route_resume(&opts).map(|_| ())),
        (
            "older_run_under_given_root",
            older_run_under_given_root(&opts, &root).map(|_| ()),
        ),
    ];
    let elsewhere: Vec<_> = answers
        .iter()
        .filter(|(_, answer)| {
            !matches!(
                answer,
                Err(UpstrokeError::Io { path, .. } | UpstrokeError::EventLog { path, .. })
                    if *path == log_of(gone)
            )
        })
        .collect();
    assert!(
        elsewhere.is_empty(),
        "these don't name the missing log of `{gone}`: {elsewhere:?}"
    );
}

// Delete this test when no log of schema 1 to 3 can be resumed any more.
#[test]
fn an_older_run_given_a_private_root_goes_on_only_in_the_one_it_recorded() {
    use crate::workspace_manager::fixture;

    let scratch = Scratch::new("given-root");
    let tree = fixture::canonical(scratch.path());
    let checkout = tree.join("checkout");
    let log = rundir::public_dir(&checkout, RECORDED_RUN).join(rundir::EVENT_LOG);
    let parent = tree.join("home");
    let own = parent.join(".upstroke");
    let sibling = parent.join(".upstroke-other");
    let link = tree.join("link");
    let absent = tree.join("absent").join(".upstroke");
    fixture::create_dir(&own);
    fixture::create_dir(&sibling);
    fixture::link_directory(&own, &link);
    assert_eq!(
        fixture::canonical(&link),
        own,
        "the premise: the link leads to the folder, whose own path has no link on it"
    );
    let half = |root: &Path| root.join("runs").join(RECORDED_RUN);
    let options_given = |given: &Path| {
        let mut opts = ResumeOptions::new(RECORDED_RUN.to_owned(), checkout.clone());
        opts.max_defers = 7;
        opts.budget_usd = Some(2.5);
        opts.private_root = Some(given.to_path_buf());
        opts
    };
    // Calls the function over a log that records `private_dir`, and holds that it only reads.
    let compare = |what: &str, private_dir: &Path, opts: &ResumeOptions, given: &Path| {
        fixture::write_file(&log, older_run_log(private_dir).as_bytes());
        let before = every_path_under(&tree);
        let answer = older_run_under_given_root(opts, given);
        assert_eq!(
            every_path_under(&tree),
            before,
            "{what}: comparing the given root made or removed something"
        );
        answer
    };

    for (what, recorded, given) in [
        ("the recorded folder as it is spelled", &own, &own),
        ("a link to the recorded folder", &own, &link),
        (
            "a recorded path that is a link, in the same spelling",
            &link,
            &link,
        ),
        (
            "a recorded folder that does not exist, in the same spelling",
            &absent,
            &absent,
        ),
    ] {
        let opts = options_given(given);
        let accepted = compare(what, &half(recorded), &opts, given)
            .unwrap_or_else(|error| panic!("{what}: refused: {error}"));
        let mut expected = opts.clone();
        expected.private_root = Some(recorded.clone());
        expected.accepted_opening = Some(opening_record_of(&log));
        assert_eq!(
            format!("{accepted:?}"),
            format!("{expected:?}"),
            "{what}: the recorded root and the opening record are in place, and every other \
             option is as it was"
        );
    }

    let without_runs = own.join(RECORDED_RUN);
    for (what, shown, private_dir, given) in [
        (
            "a recorded link that leads to the given folder",
            &link,
            half(&link),
            &own,
        ),
        (
            "the parent of the given folder",
            &parent,
            half(&parent),
            &own,
        ),
        (
            "a sibling of the given folder",
            &sibling,
            half(&sibling),
            &own,
        ),
        (
            "an existing folder, while the given one does not exist",
            &own,
            half(&own),
            &absent,
        ),
        (
            "no `runs` before the run id",
            &without_runs,
            without_runs.clone(),
            &own,
        ),
    ] {
        match compare(what, &private_dir, &options_given(given), given) {
            Err(UpstrokeError::Refused { message }) => assert_eq!(
                message,
                format!(
                    "run `{RECORDED_RUN}` records its private folder under `{}`, and the private \
                     root given is `{}`. A run goes on only in the folder it recorded. That path \
                     is compared as it is written, and no link on it is followed. No lock \
                     is held, and nothing was created or changed.",
                    shown.display(),
                    given.display()
                ),
                "{what}: the refusal names both folders"
            ),
            Err(other) => panic!("{what}: failed for another reason: {other}"),
            Ok(accepted) => panic!("{what}: the run would go on: {accepted:?}"),
        }
    }
}
