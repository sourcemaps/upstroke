#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

/// `target`, which [`link_store_to`] moved the store to, as a manager derived
/// over the link pins it: canonical, with no verbatim prefix.
pub(super) fn pinned_target(target: &Path) -> PathBuf {
    strip_verbatim(fs::canonicalize(target).expect("the canonical target"))
}

/// The variables a pin child reads, each set by its parent to the `OsStr` it
/// holds: the scratch root of the parent's fixture, its managed base and
/// private root, the case the child runs, and the run's canonical common
/// directory, which the child's `GIT_COMMON_DIR` names.
const PIN_ROOT: &str = "UPSTROKE_TEST_PIN_ROOT";

const PIN_BASE: &str = "UPSTROKE_TEST_PIN_BASE";

const PIN_PRIVATE: &str = "UPSTROKE_TEST_PIN_PRIVATE";

const PIN_CASE: &str = "UPSTROKE_TEST_PIN_CASE";

const PIN_COMMON: &str = "UPSTROKE_TEST_PIN_COMMON";

/// The identity of the snapshot T-PIN-1's parent added, handed to its child:
/// its name, its checkout and the commit its HEAD names, as the handle's own
/// getters return them, and the handle as `Debug` renders it.
const PIN_SNAPSHOT_NAME: &str = "UPSTROKE_TEST_PIN_SNAPSHOT_NAME";

const PIN_SNAPSHOT_PATH: &str = "UPSTROKE_TEST_PIN_SNAPSHOT_PATH";

const PIN_SNAPSHOT_HEAD: &str = "UPSTROKE_TEST_PIN_SNAPSHOT_HEAD";

const PIN_SNAPSHOT_DEBUG: &str = "UPSTROKE_TEST_PIN_SNAPSHOT_DEBUG";

/// Run pin child `test` for `case` over `fixture`, whose store
/// [`link_store_to`] has linked, with `handed` beside the handoff, and say
/// whether it passed: `Ok` only when libtest reports the child's one test
/// passed, within [`super::fixture::LINK_BOUND`], and the child then exits with
/// success, so every assertion it makes held. Otherwise the error says what
/// the child reported, how it ended and what its stderr holds.
///
/// The child is a [`super::fixture::LinkedChild`] of this binary, which runs
/// on every platform. Its environment is this process's, with `GIT_COMMON_DIR`
/// set to the run's canonical common directory, an absolute path, and each
/// handed variable set to the `OsStr` itself. The child adopts no fixture:
/// this process owns `fixture`, and its tree is reclaimed here once the child
/// is gone.
pub(super) fn run_pin_child(
    test: &str,
    fixture: &Fixture,
    case: &str,
    handed: &[(&str, &OsStr)],
) -> Result<(), String> {
    let common = fixture.manager.common_git_dir();
    let mut env = vec![
        (COMMON_DIR, common.as_os_str()),
        (PIN_ROOT, fixture.root.as_os_str()),
        (PIN_BASE, fixture.base.as_os_str()),
        (PIN_PRIVATE, fixture.private.as_os_str()),
        (PIN_CASE, OsStr::new(case)),
        (PIN_COMMON, common.as_os_str()),
    ];
    env.extend_from_slice(handed);
    let test = format!("workspace_manager::tests::{test}");
    let stderr = fixture.root.join("pin-child.stderr");
    let (child, lines) = super::fixture::LinkedChild::spawn(&test, &env, &stderr);
    let deadline = crate::util::test_ambient::instant_now() + super::fixture::LINK_BOUND;
    let mut said = Vec::new();
    let result = loop {
        let left = deadline.saturating_duration_since(crate::util::test_ambient::instant_now());
        match lines.recv_timeout(left) {
            Ok(line) if line.contains("test result:") => break Some(line),
            Ok(line) => said.push(line),
            Err(_) => break None,
        }
    };
    let ended = result
        .as_ref()
        .and_then(|_| child.wait_within(super::fixture::LINK_BOUND));
    match (&result, ended) {
        (Some(line), Some(status))
            if line.contains("test result: ok. 1 passed; 0 failed") && status.success() =>
        {
            Ok(())
        }
        _ => Err(format!(
            "{test} did not pass: its result {result:?}, its exit {ended:?}, its other lines \
             {said:?}; its stderr:\n{}",
            fs::read_to_string(&stderr).unwrap_or_default()
        )),
    }
}

/// What a pin child is handed ([`PIN_ROOT`] and the rest), each value read as
/// the `OsString` its parent set, none converted. Every one is required: a pin
/// child runs only under its parent, and one started without them fails rather
/// than passing with nothing asserted.
pub(super) struct PinChild {
    pub(super) root: PathBuf,
    pub(super) base: PathBuf,
    pub(super) private: PathBuf,
    pub(super) case: OsString,
    pub(super) common: PathBuf,
}

impl PinChild {
    /// The handoff, once this process's `GIT_COMMON_DIR` is found to name the
    /// handed common directory exactly, as an absolute path: the configuration
    /// R5's start check admits for a store linked out of it (R-C-REGISTRY part
    /// 2).
    pub(super) fn handed() -> Self {
        let child = Self {
            root: PathBuf::from(pin_variable(PIN_ROOT)),
            base: PathBuf::from(pin_variable(PIN_BASE)),
            private: PathBuf::from(pin_variable(PIN_PRIVATE)),
            case: pin_variable(PIN_CASE),
            common: PathBuf::from(pin_variable(PIN_COMMON)),
        };
        assert!(
            child.common.is_absolute(),
            "the run's common directory is handed as an absolute path: {}",
            child.common.display()
        );
        assert_eq!(
            crate::util::test_ambient::env_var_os(COMMON_DIR).as_deref(),
            Some(child.common.as_os_str()),
            "the child inherits the run's canonical common directory as its `GIT_COMMON_DIR`"
        );
        child
    }

    /// The entry of `cases` whose label is the case the parent named, matched
    /// exactly against the `OsString` it set.
    pub(super) fn case_of<T: Copy, const N: usize>(
        &self,
        cases: [(&'static str, T); N],
    ) -> (&'static str, T) {
        cases
            .into_iter()
            .find(|(label, _)| self.case.as_os_str() == OsStr::new(label))
            .unwrap_or_else(|| panic!("a case its parent runs, not {:?}", self.case))
    }

    /// The manager the parent's fixture holds, run `RUN_ID` and incarnation
    /// `inc-1` over its base and private root, derived here, where the store is
    /// the link the parent planted. `what` is why it must derive, and its common
    /// git dir must be the handed one.
    pub(super) fn derive(&self, what: &str) -> WorkspaceManager {
        let manager =
            WorkspaceManager::derive(&self.base, &self.private, super::fixture::RUN_ID, "inc-1")
                .expect(what);
        assert_eq!(
            manager.common_git_dir(),
            self.common.as_path(),
            "the manager is derived over the run's canonical common directory"
        );
        manager
    }

    /// The snapshot T-PIN-1's parent added, rebuilt here from the identity it
    /// handed over ([`PIN_SNAPSHOT_NAME`] and the rest) through the funnel's own
    /// `Snapshot::new` and `SnapshotHead::Existing`, and checked against that
    /// snapshot: `name` is built by the constructor the parent's add was given,
    /// and the rebuilt handle's getters return the name, checkout and HEAD the
    /// parent's handle returned, its HEAD the existing commit the add was given.
    /// The rebuilt handle is also the parent's field for field, as `Debug`
    /// renders both in this one binary.
    pub(super) fn snapshot(&self, name: SnapshotName, tag: &str) -> Snapshot {
        let path = PathBuf::from(pin_variable(PIN_SNAPSHOT_PATH));
        let head = pin_variable(PIN_SNAPSHOT_HEAD)
            .into_string()
            .unwrap_or_else(|head| panic!("{tag}: an object id is ASCII: {head:?}"));
        let rebuilt = Snapshot::new(name, path.clone(), SnapshotHead::Existing(oid(&head)));
        let Slot::Snapshot { name } = rebuilt.slot() else {
            panic!("{tag}: a snapshot's slot is a snapshot slot: {rebuilt:?}");
        };
        assert!(
            pin_variable(PIN_SNAPSHOT_NAME).as_os_str() == OsStr::new(name.as_str())
                && rebuilt.path() == path
                && rebuilt.head().as_str() == head
                && rebuilt.ephemeral().is_none(),
            "{tag}: the rebuilt handle names the snapshot the parent's add returned, its checkout \
             and its HEAD, the existing commit the add was given: {rebuilt:?}"
        );
        let rendered = pin_variable(PIN_SNAPSHOT_DEBUG)
            .into_string()
            .unwrap_or_else(|rendered| panic!("{tag}: a rendered handle is UTF-8: {rendered:?}"));
        assert_eq!(
            format!("{rebuilt:?}"),
            rendered,
            "{tag}: the rebuilt handle is the parent's, field for field"
        );
        rebuilt
    }
}

/// Pin variable `name`, as its parent set it.
fn pin_variable(name: &str) -> OsString {
    crate::util::test_ambient::env_var_os(name)
        .unwrap_or_else(|| panic!("{name} is set by the pin child's parent"))
}

/// The store is still a link, and still resolves to the pinned `target`.
pub(super) fn assert_pinned_link(store: &Path, target: &Path, tag: &str) {
    let metadata = fs::symlink_metadata(store)
        .unwrap_or_else(|error| panic!("{tag}: the store's link is kept: {error}"));
    assert!(
        is_reparse_point(&metadata),
        "{tag}: the store is still a link"
    );
    assert_eq!(
        strip_verbatim(fs::canonicalize(store).expect("the store resolves")),
        target,
        "{tag}: and it still resolves to the pinned target"
    );
}

/// What a test makes of a pinned store.
#[derive(Debug, Clone, Copy)]
pub(super) enum StoreLoss {
    /// The link removed.
    Removed,
    /// The link replaced by a plain directory holding a copy of the bound
    /// entry.
    PlainDirectory,
    /// The link re-pointed to `substitute`, holding a copy of the bound entry.
    Repointed,
}

/// `loss` made of `store` now. A plain directory, or the substitute a
/// re-pointed link names, holds a copy of `entry`, the bound registration,
/// under its own name.
pub(super) fn lose_store(store: &Path, entry: &Path, loss: StoreLoss, substitute: &Path) {
    let name = entry.file_name().expect("an entry name");
    super::fixture::unlink_directory(store);
    match loss {
        StoreLoss::Removed => {}
        StoreLoss::PlainDirectory => copy_entry(entry, &store.join(name)),
        StoreLoss::Repointed => {
            copy_entry(entry, &substitute.join(name));
            plant_directory_link(substitute, store);
        }
    }
}

/// [`lose_store`] at the removal's `Before` hook: after its scan bound the
/// registration through the pinned link, before anything is removed.
pub(super) struct LoseStoreAtBefore {
    pub(super) site: EffectSiteId,
    pub(super) store: PathBuf,
    pub(super) entry: PathBuf,
    pub(super) loss: StoreLoss,
    pub(super) substitute: PathBuf,
}

impl EffectHooks for LoseStoreAtBefore {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        if site == self.site && phase == HookPhase::Before {
            lose_store(&self.store, &self.entry, self.loss, &self.substitute);
        }
        Injection::Proceed
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }
}

/// T-PIN-1, the pinned store's removals: a store that was a link when the
/// manager was derived has the registrations its removals bound deleted below
/// the pinned target, a snapshot's and a task worktree's, and keeps the link,
/// the target, and every entry no removal bound: another repository's
/// registration beside them, and then the emptied target itself. The target is
/// another repository's store, the adopted layout, and then a directory of no
/// repository, since the pin is unconditional. The registrations are Git's
/// own, made in this process over the ordinary store and moved with it
/// ([`link_store_to`]), and the other repository is made here too, all before
/// anything is inherited.
///
/// **Admission.** With nothing inherited, R5's start check refuses to derive a
/// manager over either layout (R-C-REGISTRY part 1). Each layout's manager is
/// therefore derived, and its removals made, in a [`pinned_store_removals_child`]
/// that inherits the run's canonical common directory as an absolute
/// `GIT_COMMON_DIR`, which the check admits (part 2). That the removals read no
/// `GIT_COMMON_DIR` is a claim of their source, which these runs do not
/// witness. The snapshot this process's `add_snapshot` returned is handed to
/// the child by its identity, and the child removes it through
/// `remove_snapshot`, on the handle it rebuilds from that identity.
#[test]
fn a_store_linked_before_derive_removes_only_its_bound_registrations_and_keeps_link_and_target() {
    let mut cases: Vec<(String, Result<(), String>)> = Vec::new();
    for (tag, repository) in PINNED_REMOVAL_LAYOUTS {
        let fixture = Fixture::created(tag);
        fixture.add_task(&mut NoHooks, "alpha", 1);
        fixture.add_task(&mut NoHooks, "beta", 1);
        let gate = fixture
            .manager
            .add_snapshot(
                &mut NoHooks,
                &SnapshotName::gates(0, 1, 1),
                &SnapshotInput::Commit(oid(&fixture.head)),
            )
            .unwrap_or_else(|error| panic!("{tag}: the snapshot's add: {error}"));
        let Slot::Snapshot { name } = gate.slot() else {
            panic!("{tag}: a snapshot's slot is a snapshot slot: {gate:?}");
        };
        assert!(
            gate.ephemeral().is_none(),
            "{tag}: the snapshot of a commit names that existing commit: {gate:?}"
        );
        if repository {
            let other = fixture.root.join("other");
            create_dir(&other);
            git(&other, &["init", "-q", "-b", "main"]);
        }
        link_store_to(&fixture, &pinned_removal_target(&fixture.root, repository));
        let rendered = format!("{gate:?}");
        let outcome = run_pin_child(
            "pinned_store_removals_child",
            &fixture,
            tag,
            &[
                (PIN_SNAPSHOT_NAME, OsStr::new(name.as_str())),
                (PIN_SNAPSHOT_PATH, gate.path().as_os_str()),
                (PIN_SNAPSHOT_HEAD, OsStr::new(gate.head().as_str())),
                (PIN_SNAPSHOT_DEBUG, OsStr::new(&rendered)),
            ],
        );
        cases.push((tag.to_owned(), outcome));
    }
    report_cases(&cases);
}

/// T-PIN-1's two layouts, each with whether its target is another
/// repository's store.
pub(super) const PINNED_REMOVAL_LAYOUTS: [(&str, bool); 2] =
    [("pinned-repository", true), ("pinned-directory", false)];

/// Where T-PIN-1 moves the store: the store of the repository at
/// `<root>/other`, or `<root>/any-directory`.
pub(super) fn pinned_removal_target(root: &Path, repository: bool) -> PathBuf {
    if repository {
        root.join("other").join(".git").join("worktrees")
    } else {
        root.join("any-directory")
    }
}

/// T-PIN-2's cases: what is made of the pinned store, whether at the removal's
/// `Before` hook rather than before its scan, and what the refusal must say the
/// store is now.
pub(super) const PIN_LOSS_CASES: [(&str, (StoreLoss, bool, &str)); 5] = [
    (
        "re-pointed at the hook",
        (StoreLoss::Repointed, true, "now resolves to"),
    ),
    (
        "a plain directory at the hook",
        (
            StoreLoss::PlainDirectory,
            true,
            "is now a plain directory, not a link",
        ),
    ),
    ("removed at the hook", (StoreLoss::Removed, true, "is gone")),
    (
        "re-pointed before the scan",
        (StoreLoss::Repointed, false, "now resolves to"),
    ),
    (
        "a plain directory before the scan",
        (
            StoreLoss::PlainDirectory,
            false,
            "is now a plain directory, not a link",
        ),
    ),
];

/// T-PIN-3: below the pinned target the walk is the original one. The bound
/// entry, its `gitdir` or its `locked` exchanged at the `Before` hook for a
/// link to a victim refuses the removal, naming that component, before the
/// checkout is touched, with the victim untouched. The two file links need a
/// symlink, which the Windows guest's test user cannot make, so they run on
/// Unix.
///
/// **Admission.** The registration is made in this process, which inherits
/// nothing. Each case's manager is derived, and its removal run, in a
/// [`link_below_pinned_target_child`] that inherits the run's canonical common
/// directory as an absolute `GIT_COMMON_DIR`: with nothing inherited R5's
/// start check refuses the derivation over this store, linked out of the
/// common directory.
#[test]
fn a_link_planted_below_a_pinned_target_at_the_before_hook_refuses_the_removal() {
    let mut cases: Vec<(String, Result<(), String>)> = Vec::new();
    for (index, (case, name)) in LINK_BELOW_TARGET_CASES.into_iter().enumerate() {
        let file_link = !name.is_empty();
        if file_link && cfg!(windows) {
            continue;
        }
        let fixture = Fixture::created(&format!("pin-inside-{index}"));
        fixture.add_task(&mut NoHooks, "alpha", 1);
        link_store_to(&fixture, &fixture.root.join("pinned"));
        let outcome = run_pin_child("link_below_pinned_target_child", &fixture, case, &[]);
        cases.push((case.to_owned(), outcome));
    }
    report_cases(&cases);
}

/// T-PIN-3's cases: what of the bound entry is exchanged for a link, named for
/// the record. The empty name is the entry itself.
pub(super) const LINK_BELOW_TARGET_CASES: [(&str, &str); 3] = [
    ("the entry", ""),
    ("its gitdir", "gitdir"),
    ("its locked", "locked"),
];

pub(super) fn assert_exchanged_target_refused(handed: &PinChild) {
    let manager = handed.derive("derive the manager over the linked store");
    let slot = Slot::Task {
        key: "alpha".to_owned(),
        generation: 1,
    };
    let checkout = manager.slot_path(&slot);
    let target = pinned_target(&handed.root.join("pinned"));
    let name = checkout.file_name().expect("a checkout name").to_owned();
    let victim = handed.root.join("victim");
    copy_entry(&target.join(&name), &victim.join(&name));
    let victim_before = snapshot(&victim.join(&name));
    let original_before = snapshot(&target.join(&name));
    let checkout_before = snapshot(&checkout);
    let moved = target.with_extension("moved-away");
    let mut hooks = SubstituteAtBefore {
        site: slot.remove_site(),
        target,
        moved: moved.clone(),
        victim: victim.clone(),
        file_link: false,
    };
    let error = manager
        .remove_worktree(&mut hooks, &slot)
        .expect_err("an exchanged target refuses");
    let message = refusal_of(&error);
    assert!(
        message.contains("when this run's manager was derived")
            && message.contains("now resolves to"),
        "the refusal names the store's new resolution: {message}"
    );
    assert_eq!(
        snapshot(&victim.join(&name)),
        victim_before,
        "the victim is untouched"
    );
    assert_eq!(
        snapshot(&moved.join(&name)),
        original_before,
        "the original entry, moved aside with its target, is untouched"
    );
    assert_eq!(
        snapshot(&checkout),
        checkout_before,
        "the checkout is untouched"
    );
}

#[cfg(unix)]
pub(super) fn assert_linked_registry_reads(sequence: &OsStr) {
    let sequence = sequence.to_string_lossy().into_owned();
    let root = PathBuf::from(
        crate::util::test_ambient::env_var_os(F_LINKED_ROOT).expect("the scratch root"),
    );
    let below = PathBuf::from(
        crate::util::test_ambient::env_var_os(F_LINKED_BASE).expect("the base below the root"),
    );
    let base = root.join(&below);
    let head = git(&base, &["rev-parse", "HEAD"]);
    let manager = WorkspaceManager::derive(
        &base,
        &root.join("private"),
        super::fixture::RUN_ID,
        "inc-linked",
    )
    .unwrap_or_else(|error| panic!("{sequence}: derive: {error}"));
    if sequence == "C4 with nothing inherited" {
        super::fixture::link_directory(
            &root.join("other").join(".git").join("worktrees"),
            &base.join(".git").join("worktrees"),
        );
    }
    assert_eq!(
        manager.common_git_dir(),
        fs::canonicalize(base.join(".git"))
            .expect("the run's common directory")
            .as_path(),
        "{sequence}: the run's common directory is the base's own"
    );
    manager
        .create_execution_root(&mut NoHooks)
        .expect("the execution root");
    let slot = Slot::Task {
        key: "linked".to_owned(),
        generation: 1,
    };
    manager
        .write_intent(&mut NoHooks, &slot)
        .expect("the slot's intent");
    let path = manager
        .add_worktree(&mut NoHooks, &slot, &head)
        .unwrap_or_else(|error| panic!("{sequence}: the slot add: {error}"));
    let pointer = fs::read_to_string(path.join(".git")).expect("the slot's .git");
    let entry = fs::canonicalize(
        pointer
            .trim()
            .strip_prefix("gitdir:")
            .expect("a gitdir pointer")
            .trim(),
    )
    .expect("the slot's registration entry");
    assert!(
        entry.starts_with(
            fs::canonicalize(root.join("other").join(".git").join("worktrees"))
                .expect("the other repository's store")
        ),
        "{sequence}: the slot's registration is in the linked store: {}",
        entry.display()
    );
    write_file(&path.join("worker.txt"), b"a file the worker made\n");
    let staged = manager.candidate_stage(&mut NoHooks, &slot, &[]);
    if sequence == "C4 with nothing inherited" {
        match staged {
            Err(UpstrokeError::RegistryRefused { message })
                if message.contains("which is not this repository's common git dir") => {}
            other => panic!(
                "{sequence}: with nothing inherited the guarded read refuses by the original \
                 rule: {other:?}"
            ),
        }
        return;
    }
    staged.unwrap_or_else(|error| panic!("{sequence}: the capture stages: {error}"));
    let captured = manager
        .candidate_write_tree(&mut NoHooks, &slot)
        .unwrap_or_else(|error| panic!("{sequence}: the capture writes its tree: {error}"));
    assert_eq!(
        git(&base, &["ls-tree", "--name-only", &captured]),
        "a.txt\nworker.txt",
        "{sequence}: the capture holds the slot's work"
    );
    let kept = manager
        .kept_instances(&mut NoHooks, &slot)
        .unwrap_or_else(|error| panic!("{sequence}: the kept-instance read: {error}"));
    assert!(
        kept.is_empty(),
        "{sequence}: the populated slot's registration reads whole: {kept:?}"
    );
}

/// The variables an isolated work-tree-context child reads: the sequence it
/// runs, the scratch root it runs it in, and the canonical common directory the
/// sequence's `derive` must read.
#[cfg(unix)]
pub(super) const CONTEXT_SEQUENCE: &str = "UPSTROKE_WORK_TREE_CONTEXT_SEQUENCE";

#[cfg(unix)]
pub(super) const CONTEXT_ROOT: &str = "UPSTROKE_WORK_TREE_CONTEXT_ROOT";

#[cfg(unix)]
pub(super) const CONTEXT_COMMON: &str = "UPSTROKE_WORK_TREE_CONTEXT_COMMON";

/// Every path under `at` with its bytes, sorted: two equal results mean
/// nothing under `at` was written between them. An absent `at` is empty.
#[cfg(unix)]
pub(super) fn context_tree_bytes(at: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    fn walk(at: &Path, into: &mut Vec<(PathBuf, Vec<u8>)>) {
        let Ok(metadata) = fs::symlink_metadata(at) else {
            return;
        };
        if metadata.is_dir() {
            into.push((at.to_path_buf(), Vec::new()));
            let mut entries: Vec<PathBuf> = fs::read_dir(at)
                .expect("read a watched directory")
                .map(|entry| entry.expect("a directory entry").path())
                .collect();
            entries.sort();
            for entry in entries {
                walk(&entry, into);
            }
        } else {
            into.push((at.to_path_buf(), fs::read(at).expect("read a watched file")));
        }
    }
    let mut bytes = Vec::new();
    walk(at, &mut bytes);
    bytes
}

/// A topology worker in `slot`: `git <args>` as an `Implement` role through
/// `runner`, which composes the role's environment the way a production
/// runner would.
#[cfg(unix)]
fn context_worker(
    runner: &crate::runner::host::HostRunner,
    slot: &Path,
    args: &[&str],
) -> crate::agent::ProcessOutput {
    use crate::runner::Runner as _;

    let command = args
        .iter()
        .fold(crate::runner::CommandSpec::new("git"), |spec, arg| {
            spec.arg(*arg)
        });
    let request = crate::runner::worker_request(
        command,
        slot.to_path_buf(),
        crate::runner::AgentId::new(crate::agent::claude::ADAPTER_ID),
        std::time::Duration::from_secs(60),
        crate::runner::invocation::InvocationId::attempt(
            crate::topology::registry::TaskKey(0),
            crate::topology::events::GenerationId(0),
            crate::topology::events::AttemptNumber(1),
            crate::runner::invocation::AttemptRole::Worker,
            0,
        ),
    );
    runner
        .run_blocking(&request)
        .unwrap_or_else(|error| panic!("the worker in {}: {args:?}: {error}", slot.display()))
}

#[cfg(unix)]
pub(super) fn run_work_tree_context_sequence(sequence: &OsStr) {
    let sequence = sequence.to_string_lossy().into_owned();
    let root = PathBuf::from(
        crate::util::test_ambient::env_var_os(CONTEXT_ROOT).expect("the scratch root"),
    );
    let private = root.join("private");
    let base = match sequence.as_str() {
        "D1" => root.join("A/work"),
        "newline" => root.join("repo\nname"),
        "C4" => root.join("base"),
        "C5" => root.join("checkouts/user/x/y/z/base"),
        _ => root.join("managed"),
    };
    let head = git(&base, &["rev-parse", "HEAD"]);
    let manager = WorkspaceManager::derive(&base, &private, super::fixture::RUN_ID, "inc-context")
        .unwrap_or_else(|error| panic!("{sequence}: derive: {error}"));
    if matches!(sequence.as_str(), "D1" | "C4" | "C5") {
        assert_eq!(
            manager.common_git_dir(),
            Path::new(
                &crate::util::test_ambient::env_var_os(CONTEXT_COMMON)
                    .expect("the common directory")
            ),
            "{sequence}: derive reads the common directory the inherited names select"
        );
    }
    manager
        .create_execution_root(&mut NoHooks)
        .expect("the execution root");
    let slot = Slot::Task {
        key: "context".to_owned(),
        generation: 1,
    };
    manager
        .write_intent(&mut NoHooks, &slot)
        .expect("the slot's intent");
    let path = manager
        .add_worktree(&mut NoHooks, &slot, &head)
        .unwrap_or_else(|error| panic!("{sequence}: the slot add: {error}"));
    match sequence.as_str() {
        "FUB-D9-ENV" => {
            assert!(
                context_own_index_lists(&path).contains("tracked.txt"),
                "{sequence}: the slot has an index of its own"
            );
        }
        "CR-1" => {
            let earlier =
                WorkspaceManager::derive(&base, &private, super::fixture::RUN_ID, "inc-earlier")
                    .expect("the earlier incarnation");
            let early = Slot::Task {
                key: "earlier".to_owned(),
                generation: 1,
            };
            earlier
                .write_intent(&mut NoHooks, &early)
                .expect("the earlier slot's intent");
            earlier
                .add_worktree(&mut NoHooks, &early, &head)
                .expect("the earlier slot");
            write_file(&path.join("paid.txt"), b"paid output\n");
            manager
                .candidate_stage(&mut NoHooks, &slot, &[])
                .expect("the successor stages its paid output");
            let side = git(&base, &["rev-parse", "side"]);
            earlier
                .repair_materialize(&mut NoHooks, &early, &side)
                .expect("the earlier incarnation's materialization");
            let captured = manager
                .candidate_write_tree(&mut NoHooks, &slot)
                .expect("the successor's capture");
            assert_eq!(
                git(&base, &["ls-tree", "--name-only", &captured]),
                "README.md\npaid.txt\ntracked.txt",
                "{sequence}: the successor's capture holds its paid output"
            );
        }
        "quiescence" => {
            let tree = git(&base, &["rev-parse", "HEAD^{tree}"]);
            write_file(&base.join("tracked.txt"), b"user staged after the add\n");
            git(&base, &["add", "tracked.txt"]);
            let verified = manager
                .quiescence(&path, &Quiescence::HoldsTree(tree))
                .expect("the quiescence read");
            assert!(
                verified.is_ok(),
                "{sequence}: the slot's own index holds the tree it was made at: {verified:?}"
            );
        }
        "newline" => {
            write_file(&path.join("worker-new.txt"), b"a file the worker made\n");
            let added = context_worker(
                &crate::runner::host::HostRunner::new(),
                &path,
                &["add", "worker-new.txt"],
            );
            assert_eq!(added.code, Some(0), "{sequence}: {added:?}");
            assert!(
                context_own_index_lists(&path).contains("worker-new.txt"),
                "{sequence}: the worker's add lands in the slot's own index"
            );
        }
        _ => {
            let include = private.join("git/recorded-objects.gitconfig");
            write_file(&include, crate::runner::host::RECORDED_OBJECTS_INCLUDE);
            let runner = crate::runner::host::HostRunner::new().with_environment(
                crate::runner::host::HostEnvironment::from_process().reading(
                    crate::runner::host::ObjectGraph::RecordedIn(
                        crate::runner::host::ManagedRepository::new(
                            manager.common_git_dir(),
                            &include,
                            crate::runner::host::GitdirRule::native(),
                        )
                        .expect("the run's repository"),
                    ),
                ),
            );
            write_file(&path.join("worker-new.txt"), b"a file the worker made\n");
            let added = context_worker(&runner, &path, &["add", "worker-new.txt"]);
            assert_eq!(added.code, Some(0), "{sequence}: {added:?}");
            manager
                .candidate_stage(&mut NoHooks, &slot, &[])
                .expect("the capture stages");
            let captured = manager
                .candidate_write_tree(&mut NoHooks, &slot)
                .expect("the capture writes its tree");
            let verified = manager
                .quiescence(&path, &Quiescence::HoldsTree(captured.clone()))
                .expect("the verification");
            assert!(
                verified.is_ok(),
                "{sequence}: the slot's verification reads the run's common directory: {verified:?}"
            );
            let commit = manager
                .candidate_commit_tree(&mut NoHooks, &captured, &head, "candidate")
                .unwrap_or_else(|error| panic!("{sequence}: the commit at the base: {error}"));
            assert!(
                manager
                    .object_exists(&commit)
                    .expect("the base reads its objects"),
                "{sequence}: the candidate commit is in the run's repository"
            );
            assert!(
                git(&base, &["ls-tree", "-r", "--name-only", &captured])
                    .lines()
                    .any(|line| line == "worker-new.txt"),
                "{sequence}: the capture holds the worker's file"
            );
        }
    }
}

#[cfg(unix)]
pub(super) fn assert_relative_common_dir_in_slot(root: &Path) {
    let base = root.join("managed");
    let head = git(&base, &["rev-parse", "HEAD"]);
    let manager = WorkspaceManager::derive(
        &base,
        &root.join("private"),
        super::fixture::RUN_ID,
        "inc-relative",
    )
    .expect("derive");
    assert_eq!(
        manager.common_git_dir(),
        Path::new(
            &crate::util::test_ambient::env_var_os(CONTEXT_COMMON).expect("the common directory")
        ),
        "derive reads the common directory the relative value names at the base"
    );
    manager
        .create_execution_root(&mut NoHooks)
        .expect("the execution root");
    let slot = Slot::Task {
        key: "relative".to_owned(),
        generation: 1,
    };
    let beside = manager
        .slot_path(&slot)
        .parent()
        .expect("the slot's namespace")
        .join("common");
    context_copy_tree(&root.join("common"), &beside);
    manager
        .write_intent(&mut NoHooks, &slot)
        .expect("the slot's intent");
    let path = manager
        .add_worktree(&mut NoHooks, &slot, &head)
        .expect("the slot add");
    let before = context_tree_bytes(&beside);
    write_file(&path.join("staged.txt"), b"staged in the slot\n");
    manager
        .candidate_stage(&mut NoHooks, &slot, &[])
        .expect("the capture stages");
    let captured = manager
        .candidate_write_tree(&mut NoHooks, &slot)
        .expect("the capture writes its tree");
    let verified = manager
        .quiescence(&path, &Quiescence::HoldsTree(captured.clone()))
        .expect("the verification");
    assert!(
        verified.is_ok(),
        "the common directory the verification reads in the slot is the base's: {verified:?}"
    );
    let commit = manager
        .candidate_commit_tree(&mut NoHooks, &captured, &head, "candidate")
        .expect("the commit at the base");
    assert_eq!(
        git(&base, &["rev-parse", &format!("{commit}^{{tree}}")]),
        captured,
        "the commit at the base holds the captured tree"
    );
    assert!(
        context_tree_bytes(&beside) == before,
        "the common directory beside the slot was written"
    );
}

/// What [`refuse_relative_repository_wide_values`] is given when the
/// coordinator inherits `name` alone of [`REPOSITORY_WIDE_PATHS`], holding
/// `value`.
pub(super) fn only(name: &str, value: &OsStr) -> [(&'static str, Option<OsString>); 6] {
    REPOSITORY_WIDE_PATHS.map(|each| (each, (each == name).then(|| value.to_os_string())))
}

/// `rest` below a root the platform's rule calls absolute, spelt with no
/// backslash so that C-style quoting carries it unchanged: `/rest` on Unix,
/// `C:/rest` on Windows.
pub(super) fn rooted(rest: &str) -> String {
    if cfg!(windows) {
        format!("C:/{rest}")
    } else {
        format!("/{rest}")
    }
}

/// How a case of [`staging_and_scrub::the_alternates_list_is_split_and_unquoted_exactly_as_git_does`]
/// ends.
#[derive(Debug)]
pub(super) enum Classified {
    /// No entry refuses the list.
    Accepted,
    /// This decoded entry, which is not an absolute path, refuses it.
    Relative(String),
    /// An entry the check cannot classify exactly refuses it.
    Unclassified,
}

/// The names in `dir`, sorted; an absent `dir` has none.
#[cfg(unix)]
pub(super) fn entry_names(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Whether `error` names `entry` and the `target` it resolves to.
pub(super) fn assert_names_entry_and_target(error: &UpstrokeError, entry: &Path, target: &Path) {
    let message = refusal_of(error);
    assert!(
        message.contains(&entry.display().to_string())
            && message.contains(&format!("resolves to {}", target.display())),
        "the refusal names the entry and its target: {message}"
    );
}

/// A slot run under whatever this process inherited, through the manager's own
/// API: the slot add, a file the worker writes, the capture, and the commit at
/// the base. Its errors are returned rather than raised: the witnesses that run
/// it measure what it wrote before it failed closed, which under a relative
/// object directory is at the commit at the base, and under a linked registry
/// at the capture's guarded read.
#[cfg(unix)]
pub(super) fn slot_run_writing_a_file(
    manager: &WorkspaceManager,
    base: &Path,
    key: &str,
) -> Result<(), UpstrokeError> {
    let head = git(base, &["rev-parse", "HEAD"]);
    let slot = Slot::Task {
        key: key.to_owned(),
        generation: 1,
    };
    manager.create_execution_root(&mut NoHooks)?;
    manager.write_intent(&mut NoHooks, &slot)?;
    let path = manager.add_worktree(&mut NoHooks, &slot, &head)?;
    write_file(&path.join("worker-new.txt"), b"a file the worker made\n");
    manager.candidate_stage(&mut NoHooks, &slot, &[])?;
    let captured = manager.candidate_write_tree(&mut NoHooks, &slot)?;
    manager.candidate_commit_tree(&mut NoHooks, &captured, &head, "candidate")?;
    Ok(())
}

/// What a relative-name child prints, before the error, when `derive` returns
/// one.
#[cfg(unix)]
pub(super) const DERIVE_ERROR: &str = "UPSTROKE_R5_DERIVE_ERROR: ";

/// What a relative-name child prints when `derive` returns a manager.
#[cfg(unix)]
pub(super) const DERIVE_DERIVED: &str = "UPSTROKE_R5_DERIVE_DERIVED";

/// The managed checkout, private root and clean execution root of the
/// relative-name `derive` witnesses, made in this process's own environment,
/// which sets none of the names.
#[cfg(unix)]
pub(super) struct RelativeNameLayout {
    /// The scratch tree that holds them, whose path is the children's root.
    pub(super) tree: crate::rundir::scratch_tree::ScratchTree,
    /// The manager derived over them, whose execution root must stay empty.
    pub(super) manager: WorkspaceManager,
    /// The run's object store, canonical: an absolute value that names it.
    pub(super) store: PathBuf,
}

/// One relative-name case: `derive` over the layout's managed checkout in an
/// isolated child whose environment carries `name` holding `value`. The child's
/// report, once it has run and the execution root still holds no intent and no
/// slot.
#[cfg(unix)]
pub(super) fn derive_in_a_child(layout: &RelativeNameLayout, name: &str, value: &OsStr) -> String {
    let label = format!("`{name}={}`", Path::new(value).display());
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "workspace_manager::tests::relative_name_derive_helper",
        &[
            (name, value),
            (CONTEXT_ROOT, layout.tree.path().as_os_str()),
        ],
        std::time::Duration::from_secs(180),
    );
    assert!(
        ended.status.is_some_and(|status| status.success()) && ended.stdout.contains("1 passed"),
        "{label}: {ended}"
    );
    let root = layout.manager.execution_root();
    assert!(
        entry_names(&root.join("intents")).is_empty()
            && entry_names(&root.join("tasks")).is_empty(),
        "{label}: no intent and no slot"
    );
    ended.stdout
}

/// The scope a `core_ignorecase_helper` child measures, and where it records
/// that it ran.
pub(super) const IGNORECASE_SCOPE: &str = "UPSTROKE_D7_IGNORECASE_SCOPE";

pub(super) const IGNORECASE_MARKER: &str = "UPSTROKE_D7_IGNORECASE_MARKER";

pub(super) fn assert_core_ignorecase(scope: &str) {
    let read = |configure: &dyn Fn(&Fixture)| {
        let fixture = Fixture::new("d7-ignorecase");
        // The fixture-local unset baseline (root's
        // PR12-D7-UNSET-FIXTURE-PRECONDITION). `git init` writes
        // `core.ignorecase = true` into a repository it creates on a folding
        // filesystem, and neither the neutral environment nor the pinned
        // global file reaches that. So the key is taken out of this fixture's
        // own file, and its absence there is checked, before the case applies
        // its configuration. Only the new fixture's file is written, and the
        // child's global or environment challenge is left as it was.
        let unset = git_out(
            &fixture.base,
            &["config", "--local", "--unset-all", "core.ignorecase"],
        );
        assert!(
            matches!(unset.status.code(), Some(0 | 5)),
            "clearing the fixture's own core.ignorecase: {unset:?}"
        );
        let left = git_out(
            &fixture.base,
            &["config", "--local", "--get-all", "core.ignorecase"],
        );
        assert_eq!(
            left.status.code(),
            Some(1),
            "the baseline: the fixture's own file sets no core.ignorecase: {left:?}"
        );
        configure(&fixture);
        fixture.manager.core_ignorecase()
    };
    let local = |value: &'static str| {
        move |fixture: &Fixture| {
            git(&fixture.base, &["config", "core.ignorecase", value]);
        }
    };
    let included = |value: Option<&'static str>| {
        move |fixture: &Fixture| {
            let file = fixture.root.join("included.gitconfig");
            let text = value.map_or_else(String::new, |value| {
                format!("[core]\n\tignorecase = {value}\n")
            });
            write_file(&file, text.as_bytes());
            write_include_path(&fixture.base.join(".git").join("config"), &file);
        }
    };
    match scope {
        "neutral" => {
            assert_eq!(read(&|_| {}).expect("an unset key reads"), None);
            assert_eq!(read(&local("true")).expect("reads"), Some(true));
            assert_eq!(read(&local("false")).expect("reads"), Some(false));
            assert_eq!(
                read(&local("yes")).expect("reads"),
                Some(true),
                "Git's own boolean spellings"
            );
            assert_eq!(
                read(&included(Some("true"))).expect("reads"),
                Some(true),
                "a file the repository's config includes"
            );
            assert_eq!(
                read(&included(None)).expect("reads"),
                None,
                "the control: the same include, without the key"
            );
            let malformed = read(&local("sometimes")).expect_err("a value that is not a boolean");
            assert!(
                malformed.to_string().contains("core.ignorecase"),
                "{malformed}"
            );
            let unparseable = read(&|fixture: &Fixture| {
                let config = fixture.base.join(".git").join("config");
                let mut text = fs::read_to_string(&config).expect("the repository's config");
                text.push_str("[core\n");
                write_file(&config, text.as_bytes());
            })
            .expect_err("a configuration file Git cannot parse");
            assert!(
                unparseable.to_string().contains("ended Some("),
                "{unparseable}"
            );
        }
        "global" => {
            assert_eq!(
                read(&|_| {}).expect("reads"),
                Some(true),
                "the fixture's global file sets it, and nothing outranks it"
            );
            assert_eq!(
                read(&local("false")).expect("reads"),
                Some(false),
                "the repository's own file outranks the global one"
            );
        }
        "environment" => {
            assert_eq!(read(&|_| {}).expect("reads"), Some(true));
            assert_eq!(
                read(&local("false")).expect("reads"),
                Some(true),
                "the environment's pair outranks the repository's own file"
            );
        }
        other => panic!("no scope `{other}`"),
    }
}
