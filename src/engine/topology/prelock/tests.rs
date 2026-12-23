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
    let Some(name) = std::env::var_os(RELATIVE_NAME) else {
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

/// The refusal of a new run that neither HOME nor USERPROFILE gives a home
/// folder, word for word.
#[cfg(unix)]
const NO_HOME_REFUSAL: &str = "neither HOME nor USERPROFILE is set, so this run has no private \
                               folder for its worktrees and logs. Set HOME and run it again. \
                               Nothing was locked or created.";

/// The variables [`home_folder_child`] is told its scratch tree and its case
/// by. Without both it does nothing.
#[cfg(unix)]
const HOME_FOLDER_TREE: &str = "UPSTROKE_TEST_HOME_FOLDER_TREE";
#[cfg(unix)]
const HOME_FOLDER_CASE: &str = "UPSTROKE_TEST_HOME_FOLDER_CASE";

/// The four cases: no home folder and no fallback folder yet, no home folder
/// and a fallback folder another user could have made first, a private root
/// given, and only USERPROFILE set.
#[cfg(unix)]
const FALLBACK_ABSENT: &str = "fallback-absent";
#[cfg(unix)]
const FALLBACK_PRESENT: &str = "fallback-present";
#[cfg(unix)]
const ROOT_GIVEN: &str = "root-given";
#[cfg(unix)]
const PROFILE_ONLY: &str = "profile-only";

/// What a case's scratch tree holds: a checkout with a one-task plan, the
/// folder for the child's temporary files, the fallback folder
/// `rundir::default_private_root` names in it, the folder given as
/// `private_root` and the folder USERPROFILE names. Each case makes only the
/// folders it needs.
#[cfg(unix)]
struct HomeFolderTree {
    root: PathBuf,
    checkout: PathBuf,
    temporary: PathBuf,
    fallback: PathBuf,
    given: PathBuf,
    profile: PathBuf,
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
            temporary,
            root,
        }
    }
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
struct RecordingAdapters(Mutex<Vec<String>>);

#[cfg(unix)]
impl RecordingAdapters {
    fn asked(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

#[cfg(unix)]
impl crate::agent::AdapterSource for RecordingAdapters {
    fn get(&self, id: &str) -> Option<&dyn crate::agent::AgentAdapter> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(id.to_owned());
        None
    }
}

/// Every path under `root`, sorted, found without following a link.
#[cfg(unix)]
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
/// this process's variables less HOME, USERPROFILE and every `GIT_` one, and
/// answer every path under the tree before the child and after it.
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
        PROFILE_ONLY => fixture::create_dir(&tree.profile),
        _ => {}
    }

    let set_here = [
        "HOME",
        "USERPROFILE",
        "TMPDIR",
        HOME_FOLDER_TREE,
        HOME_FOLDER_CASE,
    ];
    let mut base: Vec<(OsString, OsString)> = std::env::vars_os()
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
    if case == PROFILE_ONLY {
        base.push(("USERPROFILE".into(), tree.profile.clone().into_os_string()));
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
        workspace: tree.root.clone(),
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

/// The child of the two tests below: with no HOME, a new run's preparation
/// under the case its parent names.
#[cfg(unix)]
#[test]
#[ignore = "spawned by a_new_run_without_a_home_folder_is_refused_and_creates_nothing and \
            a_run_starts_under_a_private_root_it_is_given_or_under_either_home_variable"]
fn home_folder_child() {
    use crate::engine::topology::entry::prepare_fresh;
    use crate::engine::{Harness, RunOptions};

    let (Some(root), Some(case)) = (
        std::env::var_os(HOME_FOLDER_TREE),
        std::env::var_os(HOME_FOLDER_CASE),
    ) else {
        return;
    };
    let case = case.to_string_lossy().into_owned();
    let tree = HomeFolderTree::at(PathBuf::from(root));

    assert_eq!(
        std::env::var_os("HOME"),
        None,
        "`{case}`: the premise is a process without HOME"
    );
    let profile = std::env::var_os("USERPROFILE").map(PathBuf::from);
    assert_eq!(
        profile,
        (case == PROFILE_ONLY).then(|| tree.profile.clone()),
        "`{case}`: USERPROFILE is set in its own case alone"
    );
    if profile.is_none() {
        assert_eq!(
            crate::rundir::default_private_root(),
            tree.fallback,
            "`{case}`: with neither variable set the fallback is `upstroke` in the folder for \
             temporary files, which is the folder this case is about"
        );
    }

    let mut opts = RunOptions::new(tree.checkout.join("plan.md"), tree.checkout.clone());
    if case == ROOT_GIVEN {
        opts.private_root = Some(tree.given.clone());
    }
    let adapters = RecordingAdapters::default();
    let prepared = prepare_fresh(&opts, &Harness::new(&adapters));
    match case.as_str() {
        FALLBACK_ABSENT | FALLBACK_PRESENT => {
            match prepared {
                Err(UpstrokeError::Refused { message }) => assert_eq!(
                    message, NO_HOME_REFUSAL,
                    "`{case}`: the refusal says why and what to do"
                ),
                Err(other) => panic!("`{case}`: refused for another reason: {other}"),
                Ok(prepared) => panic!(
                    "`{case}`: a new run without a home folder was prepared under {}, a \
                     folder other local users can make first",
                    prepared.private_root().display()
                ),
            }
            assert_eq!(
                adapters.asked(),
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
fn a_run_starts_under_a_private_root_it_is_given_or_under_either_home_variable() {
    for case in [ROOT_GIVEN, PROFILE_ONLY] {
        home_folder_case(case);
    }
}

/// The run whose recorded folder the tests below judge.
const RECORDED_RUN: &str = "01KZTPR7B00000000000000002";

/// What each of the three refusals says and the other two do not.
const SAYS_SHARED: &str = "It is the folder that upstroke used when neither HOME nor USERPROFILE \
                           was set, and other local users can make that folder first.";
const SAYS_GONE: &str = "That folder does not exist, and it is not made again, because it is not \
                         the one today's home gives.";
#[cfg(unix)]
const SAYS_FOREIGN: &str = "belongs to another user";

/// Judge a run whose log records its private half under `root`, with
/// `home_root` as the private root today's home gives and `temporary` as the
/// system's temporary folder, for the user this process runs as.
fn resume_recorded_in(
    root: &Path,
    home_root: Option<&Path>,
    temporary: &Path,
) -> Result<(), UpstrokeError> {
    refuse_recorded_root(
        RECORDED_RUN,
        &root.join("runs").join(RECORDED_RUN),
        &Today {
            home_root: home_root.map(Path::to_path_buf),
            temporary: temporary.to_path_buf(),
            #[cfg(unix)]
            user: process_user(),
        },
    )
}

/// Assert that `judged` refuses the run in `root` for the reason `says`, and
/// that the refusal names both, says that nothing was written and what to do.
#[track_caller]
fn assert_refused_in(judged: Result<(), UpstrokeError>, root: &Path, says: &str) {
    let message = match judged {
        Err(UpstrokeError::Refused { message }) => message,
        Err(other) => panic!("{}: failed for another reason: {other}", root.display()),
        Ok(()) => panic!("{}: the run would go on there", root.display()),
    };
    let records = format!(
        "the log of run `{RECORDED_RUN}` records {} ",
        root.display()
    );
    for said in [
        records.as_str(),
        says,
        "The run is not continued there and nothing was written there.",
        "Start a new run with HOME set, or, if this run was started with another HOME set, set \
         that HOME and resume it again.",
    ] {
        assert!(
            message.contains(said),
            "the refusal does not say `{said}`: {message}"
        );
    }
}

#[test]
fn a_recorded_root_with_the_fallbacks_name_is_refused_whether_it_exists_or_not() {
    use crate::workspace_manager::fixture;

    let scratch = Scratch::new("recorded-name");
    let tree = fixture::canonical(scratch.path());
    let temporary = tree.join("tmp");
    let capitals = FALLBACK_ROOT_NAME.to_ascii_uppercase();
    // A parent of its own for each spelling, because some file systems hold both as one folder.
    for (parent, name) in [("first", FALLBACK_ROOT_NAME), ("second", capitals.as_str())] {
        let root = tree.join(parent).join(name);
        assert_refused_in(
            resume_recorded_in(&root, None, &temporary),
            &root,
            SAYS_SHARED,
        );
        assert!(
            !tree.join(parent).exists(),
            "`{name}`: the refusal made the folder it refused"
        );
        fixture::create_dir(&root);
        assert_refused_in(
            resume_recorded_in(&root, None, &temporary),
            &root,
            SAYS_SHARED,
        );
        assert_eq!(
            names_under(&root),
            Vec::<String>::new(),
            "`{name}`: the refusal wrote in the folder it refused"
        );
    }

    let root = tree.join("first").join(FALLBACK_ROOT_NAME);
    let today = Today {
        home_root: None,
        temporary: temporary.clone(),
        #[cfg(unix)]
        user: process_user(),
    };
    assert_refused_in(
        refuse_recorded_root(RECORDED_RUN, &root, &today),
        &root,
        SAYS_SHARED,
    );

    for name in ["other", ".upstroke"] {
        let root = tree.join(name);
        fixture::create_dir(&root);
        resume_recorded_in(&root, None, &temporary)
            .unwrap_or_else(|error| panic!("`{name}` is the user's own folder: {error}"));
    }
}

#[test]
fn a_recorded_root_that_is_gone_is_refused_unless_it_is_todays_home() {
    use crate::workspace_manager::fixture;

    let scratch = Scratch::new("recorded-gone");
    let tree = fixture::canonical(scratch.path());
    let temporary = tree.join("tmp");
    let gone = tree.join("gone");
    let home_root = tree.join("home").join(".upstroke");
    for today in [None, Some(home_root.as_path())] {
        assert_refused_in(
            resume_recorded_in(&gone, today, &temporary),
            &gone,
            SAYS_GONE,
        );
    }
    resume_recorded_in(&gone, Some(&gone), &temporary)
        .expect("the folder today's home gives is the caller's own choice");
    assert_eq!(
        names_under(&tree),
        Vec::<String>::new(),
        "judging a folder that is gone made something"
    );
}

#[cfg(unix)]
#[test]
fn a_recorded_root_is_compared_with_its_links_resolved() {
    use crate::workspace_manager::fixture;

    let scratch = Scratch::new("recorded-links");
    let tree = fixture::canonical(scratch.path());
    let temporary = tree.join("tmp");
    let fallback = temporary.join(FALLBACK_ROOT_NAME);
    fixture::create_dir(&temporary);

    // Today's private folder is a link to a folder that has the fallback's name.
    let kept = tree.join("kept").join(FALLBACK_ROOT_NAME);
    let linked_home = tree.join("home").join(".upstroke");
    fixture::create_dir(&kept);
    fixture::create_dir(&tree.join("home"));
    fixture::link_directory(&kept, &linked_home);
    for recorded in [&kept, &linked_home] {
        resume_recorded_in(recorded, Some(&linked_home), &temporary)
            .unwrap_or_else(|error| panic!("{} is today's home: {error}", recorded.display()));
    }
    assert_refused_in(
        resume_recorded_in(&kept, None, &temporary),
        &kept,
        SAYS_SHARED,
    );

    // The fallback is a link to a folder of any other name, which the log then records.
    let planted = tree.join("planted");
    fixture::create_dir(&planted);
    resume_recorded_in(&planted, None, &temporary)
        .expect("without the link the folder is the user's own");
    fixture::link_directory(&planted, &fallback);
    assert_refused_in(
        resume_recorded_in(&planted, None, &temporary),
        &planted,
        SAYS_SHARED,
    );

    // A fallback that cannot be resolved, here a link to itself, is no folder a run was in.
    fixture::unlink_directory(&fallback);
    fixture::link_directory(&fallback, &fallback);
    resume_recorded_in(&planted, None, &temporary)
        .expect("a fallback that leads nowhere stopped the resume of another folder");

    // A recorded link that leads to today's own home now can be turned elsewhere later.
    let own_home = tree.join("own").join(".upstroke");
    let lure = tree.join("lure").join(FALLBACK_ROOT_NAME);
    fixture::create_dir(&own_home);
    fixture::create_dir(&tree.join("lure"));
    fixture::link_directory(&own_home, &lure);
    assert_refused_in(
        resume_recorded_in(&lure, Some(&own_home), &temporary),
        &lure,
        SAYS_SHARED,
    );

    let nowhere = tree.join("nowhere");
    let dangling = tree.join("dangling");
    fixture::link_directory(&nowhere, &dangling);
    assert_refused_in(
        resume_recorded_in(&dangling, None, &temporary),
        &dangling,
        SAYS_GONE,
    );
    assert!(
        !nowhere.exists(),
        "judging a link that leads nowhere made its target"
    );
}

#[cfg(unix)]
#[test]
fn a_recorded_root_must_belong_to_the_user_who_resumes() {
    use crate::workspace_manager::fixture;

    const USER: u32 = 1000;
    const THIRD: u32 = 1001;

    for (owner, user, of_the_root, of_the_way) in [
        (USER, USER, true, true),
        (SUPERUSER, USER, false, true),
        (THIRD, USER, false, false),
        (SUPERUSER, SUPERUSER, true, true),
        (THIRD, SUPERUSER, false, false),
    ] {
        assert_eq!(
            (may_own_the_root(owner, user), may_own_the_way(owner, user)),
            (of_the_root, of_the_way),
            "owner {owner} and user {user}, for the root and for an entry on the way"
        );
    }

    let scratch = Scratch::new("recorded-owners");
    let tree = fixture::canonical(scratch.path());
    let resolved = tree.join("target").join("held");
    let recorded = tree.join("spelled").join("link");
    fixture::create_dir(&resolved);
    fixture::create_dir(&tree.join("spelled"));
    fixture::link_directory(&resolved, &recorded);
    assert_eq!(
        std::fs::canonicalize(&recorded).expect("the recorded link resolves"),
        resolved,
        "the premise: the recorded root is a link to the resolved one"
    );

    // The user owns what is in the tree and the superuser what is above it, but for one entry.
    let walk = |changed: Option<(&Path, u32)>| {
        foreign_entry(&recorded, &resolved, USER, |entry| {
            Ok(match changed {
                Some((changed, owner)) if entry == changed => owner,
                _ if entry.starts_with(&tree) => USER,
                _ => SUPERUSER,
            })
        })
        .expect("every owner is read")
    };
    assert_eq!(walk(None), None, "no entry belongs to another user");
    for on_the_way in [recorded.as_path(), &tree.join("spelled")] {
        assert_eq!(
            walk(Some((on_the_way, SUPERUSER))),
            None,
            "the superuser may own {}",
            on_the_way.display()
        );
    }
    for (what, entry, owner) in [
        ("the resolved root", resolved.clone(), THIRD),
        (
            "the resolved root, the superuser's",
            resolved.clone(),
            SUPERUSER,
        ),
        ("the recorded link itself", recorded.clone(), THIRD),
        (
            "a folder above the recorded path",
            tree.join("spelled"),
            THIRD,
        ),
        (
            "a folder above the resolved root",
            tree.join("target"),
            THIRD,
        ),
        ("the folder above both", tree.clone(), THIRD),
    ] {
        let found = walk(Some((&entry, owner)));
        assert_eq!(
            found,
            Some(UnsafeRoot::Foreign {
                entry: entry.clone(),
                owner,
                user: USER,
            }),
            "{what} belongs to {owner}"
        );
        let refusal = found.map_or(Ok(()), |found| Err(found.refusal(RECORDED_RUN, &recorded)));
        assert_refused_in(
            refusal,
            &recorded,
            &format!(
                "{} {SAYS_FOREIGN}: its owner is user number {owner}, and this process runs as \
                 user number {USER}.",
                entry.display()
            ),
        );
    }

    let failing = |kind: std::io::ErrorKind| {
        foreign_entry(&recorded, &resolved, USER, |entry| {
            if entry == recorded {
                Err(kind.into())
            } else {
                Ok(USER)
            }
        })
    };
    assert_eq!(
        failing(std::io::ErrorKind::NotFound).expect("a missing file is an answer"),
        Some(UnsafeRoot::Gone),
        "an entry that went missing leaves no folder to go on in"
    );
    match failing(std::io::ErrorKind::PermissionDenied) {
        Err(UpstrokeError::Io { path, source }) => assert_eq!(
            (path.as_path(), source.kind()),
            (recorded.as_path(), std::io::ErrorKind::PermissionDenied),
            "the failed read is named"
        ),
        other => panic!("an owner that could not be read was judged: {other:?}"),
    }
}

#[cfg(unix)]
#[test]
fn the_superusers_folder_is_refused_as_a_recorded_root() {
    let scratch = Scratch::new("recorded-superuser");
    let user = owner_of(scratch.path()).expect("the owner of the scratch folder");
    let private_dir = Path::new("/").join("runs").join(RECORDED_RUN);
    let judged = refuse_unsafe_recorded_root(RECORDED_RUN, &private_dir);
    if user == SUPERUSER {
        judged.expect("the superuser's own folder");
    } else {
        assert_refused_in(
            judged,
            Path::new("/"),
            &format!(
                "/ {SAYS_FOREIGN}: its owner is user number {SUPERUSER}, and this process runs as \
                 user number {user}."
            ),
        );
    }
}
