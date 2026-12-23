#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

/// A manager of the fixture's run under `incarnation`: an earlier or a later
/// coordinator of the same run, over the same repository and private root.
pub(super) fn of_incarnation(fixture: &Fixture, incarnation: &str) -> WorkspaceManager {
    WorkspaceManager::derive(
        &fixture.base,
        &fixture.private,
        super::fixture::RUN_ID,
        incarnation,
    )
    .expect("derive a manager of the fixture's run under another incarnation")
}

/// Whether `path`, a checkout path Git or the filesystem reported, is an
/// instance of `slot` under `manager`'s execution root: its parent is the
/// slot's namespace directory, and its name is the slot's own component, or
/// that component, `_` and twelve characters of the Crockford alphabet.
///
/// Written here against the names, independently of the parser the manager
/// discovers instances with, so that a parser that stopped recognising an
/// instance cannot also blind this oracle to it.
pub(super) fn is_instance_of(manager: &WorkspaceManager, slot: &Slot, path: &Path) -> bool {
    const ALPHABET: &str = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let relative = slot.relative();
    let (Some(namespace), Some(component)) = (
        relative.parent(),
        relative.file_name().and_then(|name| name.to_str()),
    ) else {
        return false;
    };
    let Ok(directory) = canonical_prefix(&manager.execution_root().join(namespace)) else {
        return false;
    };
    let Ok(path) = canonical_prefix(path) else {
        return false;
    };
    if path.parent() != Some(directory.as_path()) {
        return false;
    }
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    name == component
        || name
            .strip_prefix(component)
            .and_then(|rest| rest.strip_prefix('_'))
            .is_some_and(|tag| tag.len() == 12 && tag.chars().all(|c| ALPHABET.contains(c)))
}

/// Every registration Git lists whose checkout is an instance of `slot`.
pub(super) fn registered_instances_of(manager: &WorkspaceManager, slot: &Slot) -> Vec<PathBuf> {
    manager
        .worktree_records()
        .expect("Git enumerates the store")
        .into_iter()
        .map(WorktreeRecord::into_path)
        .filter(|path| is_instance_of(manager, slot, path))
        .collect()
}

/// Every entry under `slot`'s namespace directory that is an instance of it.
pub(super) fn instance_directories_of(manager: &WorkspaceManager, slot: &Slot) -> Vec<PathBuf> {
    let relative = slot.relative();
    let namespace = relative.parent().expect("a slot path has a namespace");
    match fs::read_dir(manager.execution_root().join(namespace)) {
        Ok(entries) => entries
            .map(|entry| entry.expect("a namespace entry").path())
            .filter(|path| is_instance_of(manager, slot, path))
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("list {}: {error}", namespace.display()),
    }
}

/// What a dead incarnation's Git writer that had not yet run does once it
/// runs: `git worktree add --detach` at `path`, which makes the leading
/// directories, the checkout and the registration and writes no intent.
pub(super) fn late_add(fixture: &Fixture, path: &Path) {
    git_os(
        &fixture.base,
        &[
            OsStr::new("worktree"),
            OsStr::new("add"),
            OsStr::new("-q"),
            OsStr::new("--detach"),
            path.as_os_str(),
            OsStr::new(&fixture.head),
        ],
    );
}

/// The removal and intent removal every walk makes of a slot, in the frozen
/// walks' order (`finalize.rs`'s `scrub_slots`, `recover.rs`'s reclaims).
pub(super) fn reclaim_slot(manager: &WorkspaceManager, slot: &Slot) -> Result<(), UpstrokeError> {
    manager.remove_worktree(&mut NoHooks, slot)?;
    manager.remove_intent(&mut NoHooks, slot)
}

/// The follow-up C record's §6.11: a registration of the repository's store
/// whose `gitdir` cannot be read — a directory stands where the file should
/// be — at `<common git dir>/worktrees/<name>`. Git's own list passes over it;
/// the read that discovers earlier incarnations' instances and the removal's
/// scan fail on it, on every attempt, until it is gone.
pub(super) fn plant_an_unreadable_registration(common_git_dir: &Path, name: &str) -> PathBuf {
    let admin = common_git_dir.join("worktrees").join(name);
    create_dir(&admin.join("gitdir"));
    write_file(&admin.join("commondir"), b"../..\n");
    admin
}

/// T-FIN1 (§5.4): an earlier incarnation's writer adds its instance after
/// finalization's task scrub. The final sweep at the root's removal finds it
/// — directory and registration — removes it through its kind's removal, and
/// the root is removed.
#[test]
fn the_final_sweep_removes_an_instance_an_earlier_incarnation_added_after_the_scrub() {
    let fixture = Fixture::created("final-sweep");
    let earlier = of_incarnation(&fixture, "inc-0");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    for slot in fixture.manager.intents().expect("intents") {
        fixture
            .manager
            .remove_worktree_proving(&mut NoHooks, &slot, WriterProof::NoWriterAlive)
            .expect("the task scrub");
        fixture
            .manager
            .remove_intent(&mut NoHooks, &slot)
            .expect("the task scrub's intent removal");
    }
    let late = earlier.slot_path(&slot);
    late_add(&fixture, &late);
    let late_admin = super::fixture::registration_of(&fixture.manager, &late);

    let (mut hooks, shared) = harness();
    let removed = fixture
        .manager
        .remove_execution_root(&mut hooks, RootRemoval::AtFinalization)
        .expect("finalization's last step");
    assert!(removed, "the sweep left the root empty, and it was removed");
    assert!(!late.exists() && !late_admin.exists());
    assert!(registered_instances_of(&fixture.manager, &slot).is_empty());
    let harness = shared.lock().expect("the harness");
    assert_eq!(
        harness.count(
            EffectSiteId::Worktree(WorktreeSite::Remove),
            HookPhase::After
        ),
        1,
        "the instance went through its kind's removal site, once"
    );
    assert_eq!(
        harness.count(
            EffectSiteId::Worktree(WorktreeSite::RemoveExecutionRoot),
            HookPhase::After
        ),
        1
    );
}

/// Finalization's last step, by the two calls `finalize.rs` makes for it: the
/// staging leftovers, and then the root, which waits for the registration
/// store's barriers.
pub(super) fn remove_root_as_finalization_does(
    manager: &WorkspaceManager,
    hooks: &mut dyn EffectHooks,
) -> Result<bool, UpstrokeError> {
    manager.remove_staging_leftovers(hooks)?;
    manager.remove_execution_root(hooks, RootRemoval::AtFinalization)
}

/// The execution root and the directories it was created with all stand.
pub(super) fn assert_root_stands(manager: &WorkspaceManager, place: &str) {
    for directory in ["", "intents", "tasks", "merge", "snapshots"] {
        let path = manager.execution_root().join(directory);
        assert!(path.is_dir(), "{place}: {} stays", path.display());
    }
}

/// An instance an earlier incarnation's writer added has no intent, so once the
/// final sweep has deleted its checkout and its registration no walk finds it
/// again. A barrier the sweep was refused is then taken by finalization's next
/// attempt, which keeps the root until the store's barrier and that of the
/// directory above it both hold.
#[test]
fn a_store_barrier_the_final_sweep_was_refused_is_retaken_before_the_root_goes() {
    let fixture = Fixture::created("final-sweep-barrier");
    let manager = &fixture.manager;
    let slot = Slot::Task {
        key: "alpha".to_owned(),
        generation: 1,
    };
    let late = of_incarnation(&fixture, "inc-0").slot_path(&slot);
    late_add(&fixture, &late);
    let late_admin = super::fixture::registration_of(manager, &late);
    let common = manager.common_git_dir();
    let store = common.join("worktrees");

    for (refused, attempt) in [
        (store.as_path(), "the sweep that deletes the instance"),
        (store.as_path(), "a retry that finds nothing to delete"),
        (common, "a retry refused at the directory above the store"),
    ] {
        let _fault = crate::util::fail_barriers_at(refused);
        let error = remove_root_as_finalization_does(manager, &mut NoHooks).expect_err(attempt);
        assert!(
            error.to_string().contains("injected barrier fault"),
            "{attempt}: it ends at the barrier's own error: {error}"
        );
        assert!(
            !late.exists() && !late_admin.exists(),
            "{attempt}: the instance is gone"
        );
        assert!(
            manager.intents().expect("the three sources").is_empty(),
            "{attempt}: nothing names the instance any more"
        );
        assert_root_stands(manager, attempt);
    }

    let mut hooks = harness().0.recording_durability();
    assert!(
        remove_root_as_finalization_does(manager, &mut hooks).expect("both barriers hold"),
        "the root is removed"
    );
    assert_eq!(
        synced_directories(&hooks.ledger()),
        [store.as_path(), common],
        "the store, and then the directory above it"
    );
}

/// A run whose removals left no registration store has nothing to sync there.
/// The store's own removal is held by the common git directory, which is
/// synced before the root goes. Once the root is gone, nothing is synced.
#[test]
fn a_finalization_with_no_registration_store_syncs_the_common_git_directory() {
    let fixture = Fixture::created("final-sweep-no-store");
    let manager = &fixture.manager;
    let common = manager.common_git_dir();
    assert!(!common.join("worktrees").exists(), "no store");

    let mut hooks = harness().0.recording_durability();
    assert!(
        remove_root_as_finalization_does(manager, &mut hooks).expect("nothing refuses"),
        "the root is removed"
    );
    assert_eq!(synced_directories(&hooks.ledger()), [common]);

    let _fault = crate::util::fail_barriers_at(common);
    assert!(
        !remove_root_as_finalization_does(manager, &mut NoHooks)
            .expect("an attempt after the root went takes no barrier"),
        "no root is there to remove"
    );
}

/// A run whose creation is aborted never made a registration, so its root's
/// removal takes no barrier of the store: a common git directory that refuses
/// to be synced does not keep such a root.
#[test]
fn the_root_of_an_aborted_creation_goes_without_the_common_git_directory() {
    let fixture = Fixture::created("aborted-root");
    let _fault = crate::util::fail_barriers_at(fixture.manager.common_git_dir());
    assert!(
        fixture
            .manager
            .remove_execution_root(&mut NoHooks, RootRemoval::OfAbortedCreation)
            .expect("no barrier of the store is taken"),
        "the root is removed"
    );
}

/// A barrier taken through a link would answer for the directory it names, so
/// a link at the repository's own store refuses finalization and the root
/// stays. A link that leads nowhere holds no registration: the store counts as
/// gone, the directory above the place it names is synced in its stead, and the
/// link is left as it is.
#[test]
fn a_link_at_the_repositorys_own_store_refuses_finalization_unless_it_leads_nowhere() {
    let fixture = Fixture::created("final-sweep-store-linked");
    let manager = &fixture.manager;
    let common = manager.common_git_dir();
    let store = common.join("worktrees");
    let elsewhere = fixture.root.join("elsewhere");
    create_dir(&elsewhere);
    let above = pinned_target(&fixture.root);
    plant_directory_link(&elsewhere, &store);

    let error = remove_root_as_finalization_does(manager, &mut NoHooks)
        .expect_err("a link at the store refuses the root's removal");
    let message = refusal_of(&error);
    assert!(
        message.contains("symlink or reparse point")
            && message.contains(&store.display().to_string()),
        "the refusal names the link: {message}"
    );
    assert_root_stands(manager, "a link at the store");

    super::fixture::remove_dir(&elsewhere);
    let mut hooks = harness().0.recording_durability();
    assert!(
        remove_root_as_finalization_does(manager, &mut hooks)
            .expect("nothing is behind the link any more"),
        "the root is removed"
    );
    assert_eq!(
        synced_directories(&hooks.ledger()),
        [above.as_path(), common],
        "the directory above the place the link names, and the one that holds the link"
    );
    assert!(
        fs::symlink_metadata(&store).is_ok(),
        "the operator's link is left alone"
    );
}

/// The directories whose barrier held, in the order `ledger` has them.
pub(super) fn synced_directories(ledger: &DurabilityLedger) -> Vec<PathBuf> {
    ledger
        .records()
        .into_iter()
        .filter(|record| record.step == DurableStep::SyncedDirectory)
        .map(|record| record.path)
        .collect()
}

/// One frozen scrub step, `finalize.rs`'s private `scrub_slots`, through the
/// manager's public calls: for every slot `intents()` returns that the step
/// keeps, the forced removal under the finalizer's proof, then the intent.
/// `scrub_slots` is frozen, so this sequence cannot drift from it; what it
/// returns is the count the frozen step returns.
pub(super) fn scrub_kind(
    manager: &WorkspaceManager,
    hooks: &mut dyn EffectHooks,
    keep: fn(&Slot) -> bool,
) -> Result<usize, UpstrokeError> {
    let mut count = 0;
    for slot in manager.intents()? {
        if !keep(&slot) {
            continue;
        }
        let passed_over =
            manager.remove_worktree_proving(hooks, &slot, WriterProof::NoWriterAlive)?;
        assert!(
            passed_over.is_empty(),
            "no registration here names nothing: {passed_over:?}"
        );
        manager.remove_intent(hooks, &slot)?;
        count += 1;
    }
    Ok(count)
}

pub(super) fn tasks_only(slot: &Slot) -> bool {
    matches!(slot, Slot::Task { .. })
}

pub(super) fn snapshots_only(slot: &Slot) -> bool {
    matches!(slot, Slot::Snapshot { .. })
}

/// One instance an oracle tracks: its checkout, its registration's
/// administrative directory, captured by `gitdir` before anything ran, and
/// its intent.
pub(super) struct Tracked {
    pub(super) checkout: PathBuf,
    pub(super) admin: PathBuf,
    pub(super) intent: PathBuf,
}

/// The instance `manager` adds of `slot`, intent first, tracked.
pub(super) fn add_tracked(fixture: &Fixture, manager: &WorkspaceManager, slot: &Slot) -> Tracked {
    manager
        .write_intent(&mut NoHooks, slot)
        .expect("write the intent");
    let checkout = manager
        .add_worktree(&mut NoHooks, slot, &fixture.head)
        .expect("add the worktree");
    Tracked {
        admin: super::fixture::registration_of(&fixture.manager, &checkout),
        intent: manager.intent_path(slot),
        checkout,
    }
}

/// The frozen `CrossKind` fixture (`finalize.rs:370-400`) and, with
/// `earlier`, the replacement's second fixture: alpha's task `g1`, the
/// integration snapshot of sequence 1 torn as a killed add leaves it, and an
/// earlier incarnation's instance of alpha beside the fixture's own.
pub(super) struct CrossKindInstances {
    pub(super) alpha: Slot,
    pub(super) snapshot: Slot,
    pub(super) tracked: Vec<Tracked>,
}

impl CrossKindInstances {
    pub(super) fn build(fixture: &Fixture, earlier: bool) -> Self {
        let alpha = fixture.task("alpha", 1);
        let mut tracked = vec![add_tracked(fixture, &fixture.manager, &alpha)];
        if earlier {
            let earlier = of_incarnation(fixture, "inc-0");
            tracked.push(add_tracked(fixture, &earlier, &alpha));
        }
        let snapshot = Slot::Snapshot {
            name: SnapshotName::integration(1),
        };
        let mut torn = add_tracked(fixture, &fixture.manager, &snapshot);
        torn.admin = tear_registration(&fixture.manager, &torn.checkout);
        assert_enumeration_dies_on(fixture, &torn.admin);
        tracked.push(torn);
        assert_eq!(
            fixture.manager.intents().expect("intents"),
            vec![alpha.clone(), snapshot.clone()],
            "one task slot and one snapshot slot, whatever instances each has"
        );
        Self {
            alpha,
            snapshot,
            tracked,
        }
    }

    /// R-O1's assertion, which asks Git and not a suffix: no registration
    /// names any instance of either slot, every captured administrative path
    /// is absent, and every checkout and intent is gone.
    pub(super) fn assert_converged(&self, fixture: &Fixture) {
        assert!(
            fixture.manager.intents().expect("intents").is_empty(),
            "both slots are reclaimed"
        );
        for tracked in &self.tracked {
            assert!(
                !tracked.checkout.exists() && !tracked.admin.exists() && !tracked.intent.exists(),
                "{} is reclaimed, its registration and intent with it",
                tracked.checkout.display()
            );
        }
        for slot in [&self.alpha, &self.snapshot] {
            assert!(
                registered_instances_of(&fixture.manager, slot).is_empty(),
                "Git lists no instance of {slot:?}"
            );
        }
    }
}

/// Answers `Error` at the `stop`-th phase it sees, and records every phase.
struct StopAt {
    stop: usize,
    seen: Vec<(EffectSiteId, HookPhase)>,
}

impl EffectHooks for StopAt {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.seen.push((site, phase));
        if self.seen.len() == self.stop {
            Injection::Error
        } else {
            Injection::Proceed
        }
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }
}

/// R-O2, the replacement for `finalize.rs:421-422` at every injected phase
/// (`a_cross_kind_scrub_stopped_at_any_phase_converges_on_the_next`): both
/// scrubs stopped at the stop-th phase, then both again without injection,
/// R-O1's assertion after every retry, and a completed run's phases exactly
/// the frozen test's ten — on the frozen fixture or, with `earlier`, on its
/// second-incarnation twin. The two `r_o2_*` tests in `staging_and_scrub` run one fixture each and
/// hold both to the same ten, so an earlier incarnation's instance costs no
/// phase of its own.
pub(super) fn stop_a_cross_kind_scrub_at_every_phase(earlier: bool) {
    let mut stop = 0;
    let completed = loop {
        stop += 1;
        assert!(
            stop <= 32,
            "two scrubs of one slot each consult a bounded number of phases"
        );
        let fixture = Fixture::created(&format!("r-o2-{earlier}-{stop}"));
        let instances = CrossKindInstances::build(&fixture, earlier);
        let mut hooks = StopAt {
            stop,
            seen: Vec::new(),
        };
        let stopped = scrub_kind(&fixture.manager, &mut hooks, tasks_only)
            .and_then(|_| scrub_kind(&fixture.manager, &mut hooks, snapshots_only));
        for tracked in &instances.tracked {
            if tracked.checkout.exists() || tracked.admin.exists() {
                assert!(
                    tracked.intent.exists(),
                    "stopped at phase {stop}: {} outlives its intent",
                    tracked.checkout.display()
                );
            }
        }
        scrub_kind(&fixture.manager, &mut NoHooks, tasks_only)
            .and_then(|_| scrub_kind(&fixture.manager, &mut NoHooks, snapshots_only))
            .unwrap_or_else(|error| {
                panic!("stopped at phase {stop}, the next scrubs converge: {error}")
            });
        instances.assert_converged(&fixture);
        if stopped.is_ok() {
            break hooks.seen;
        }
    };
    let remove = EffectSiteId::Worktree(WorktreeSite::Remove);
    let remove_intent = EffectSiteId::Worktree(WorktreeSite::RemoveIntent);
    let snapshot_remove = EffectSiteId::Snapshot(SnapshotSite::Remove);
    let snapshot_remove_intent = EffectSiteId::Snapshot(SnapshotSite::RemoveIntent);
    assert_eq!(
        completed,
        vec![
            (remove, HookPhase::Before),
            (remove, HookPhase::After),
            (snapshot_remove, HookPhase::Before),
            (snapshot_remove, HookPhase::After),
            (remove_intent, HookPhase::Before),
            (remove_intent, HookPhase::After),
            (snapshot_remove, HookPhase::Before),
            (snapshot_remove, HookPhase::After),
            (snapshot_remove_intent, HookPhase::Before),
            (snapshot_remove_intent, HookPhase::After),
        ],
        "the frozen test's ten phases, with {} instance(s) of alpha",
        if earlier { 2 } else { 1 }
    );
}

/// What a census of the execution root finds: every entry under the three
/// slot namespaces, and every checkout under the root Git lists, each as
/// `<namespace>/<name>`, and every file in its intents directory, by name.
///
/// The intents are a census half of their own because an intent is an
/// instance's durable record too: a resume that removed every earlier
/// instance's checkout and registration and kept their intents left the
/// first two halves clean (the follow-up C record, §6.10).
pub(super) fn instance_census(
    manager: &WorkspaceManager,
) -> (Vec<String>, Vec<String>, Vec<String>) {
    let root = canonical_prefix(manager.execution_root()).expect("the root's canonical prefix");
    let mut entries = Vec::new();
    for namespace in ["tasks", "merge", "snapshots"] {
        if let Ok(listing) = fs::read_dir(root.join(namespace)) {
            for entry in listing {
                let entry = entry.expect("a namespace entry");
                entries.push(format!(
                    "{namespace}/{}",
                    entry.file_name().to_string_lossy()
                ));
            }
        }
    }
    let mut registered = Vec::new();
    for record in manager
        .worktree_records()
        .expect("Git enumerates the store")
    {
        let path = canonical_prefix(record.path()).expect("a registered path's prefix");
        if let Ok(relative) = path.strip_prefix(&root) {
            registered.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
    let intents = intent_names(manager);
    entries.sort();
    registered.sort();
    (entries, registered, intents)
}

/// Every file name in `manager`'s intents directory, sorted; none when the
/// directory does not exist.
pub(super) fn intent_names(manager: &WorkspaceManager) -> Vec<String> {
    let directory = manager.execution_root().join("intents");
    let mut names = match fs::read_dir(&directory) {
        Ok(listing) => listing
            .map(|entry| {
                entry
                    .expect("an intents entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect::<Vec<_>>(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("list {}: {error}", directory.display()),
    };
    names.sort();
    names
}

/// The three halves of [`instance_census`] hold only `manager`'s own
/// instances: each entry and registration ends in `_<tag>`, and each intent
/// in `_<tag>.intent`.
pub(super) fn assert_only_own_instances(manager: &WorkspaceManager, when: &str) {
    let suffix = format!("_{}", manager.instance_tag().as_str());
    let intent_suffix = format!("{suffix}.intent");
    let (entries, registered, intents) = instance_census(manager);
    for (name, own) in entries
        .iter()
        .chain(&registered)
        .map(|name| (name, &suffix))
        .chain(intents.iter().map(|name| (name, &intent_suffix)))
    {
        assert!(
            name.ends_with(own.as_str()),
            "{when}: `{name}` is not this incarnation's instance; census {entries:?} / \
             {registered:?} / {intents:?}"
        );
    }
}

/// Whether `manager`'s own instance of `slot` is registered with Git and
/// checked out at `base`.
pub(super) fn healthy_instance(manager: &WorkspaceManager, slot: &Slot, base: &str) -> bool {
    let checkout = manager.slot_path(slot);
    manager
        .worktree_records()
        .expect("Git enumerates the store")
        .into_iter()
        .any(|record| crate::util::same_path(record.path(), &checkout))
        && git(&checkout, &["rev-parse", "HEAD"]) == base
}

/// A rerere resolution the user recorded the ordinary way (§5.2's witness,
/// as a fixture): `r.txt` of ten lines whose fifth is `main` on `main` and
/// `side` on a side commit; the user's own pick of the side commit
/// conflicted, they wrote the fifth line as `resolved`, ran `git rerere` and
/// aborted. The repository then enables rerere and its auto-update, so a
/// pick that reached rerere would replay the resolution and stage it.
pub(super) struct RecordedResolution {
    pub(super) main: String,
    pub(super) side: String,
    pub(super) rr_cache: PathBuf,
}

pub(super) fn record_a_resolution(fixture: &Fixture) -> RecordedResolution {
    let base = &fixture.base;
    let lines = |fifth: &str| -> String {
        (1..=10)
            .map(|line| format!("line {line} {}\n", if line == 5 { fifth } else { "base" }))
            .collect()
    };
    write_file(&base.join("r.txt"), lines("base").as_bytes());
    git(base, &["add", "r.txt"]);
    git(base, &["commit", "-q", "-m", "rerere base"]);
    git(base, &["checkout", "-q", "-b", "rerere-side"]);
    write_file(&base.join("r.txt"), lines("side").as_bytes());
    git(base, &["commit", "-q", "-am", "rerere side"]);
    let side = git(base, &["rev-parse", "HEAD"]);
    git(base, &["checkout", "-q", "main"]);
    write_file(&base.join("r.txt"), lines("main").as_bytes());
    git(base, &["commit", "-q", "-am", "rerere main"]);
    let main = git(base, &["rev-parse", "HEAD"]);
    let pick = git_out(base, &["-c", "rerere.enabled=true", "cherry-pick", &side]);
    assert!(!pick.status.success(), "the user's own pick conflicts");
    write_file(&base.join("r.txt"), lines("resolved").as_bytes());
    git(base, &["-c", "rerere.enabled=true", "rerere"]);
    git(base, &["cherry-pick", "--abort"]);
    git(base, &["config", "rerere.enabled", "true"]);
    git(base, &["config", "rerere.autoUpdate", "true"]);
    let rr_cache = fixture.manager.common_git_dir().join("rr-cache");
    assert!(
        !tree_bytes(&rr_cache).is_empty(),
        "the premise: the user's resolution is recorded in the shared rr-cache"
    );
    RecordedResolution {
        main,
        side,
        rr_cache,
    }
}

/// The slot's own git dir (its registration), for its `MERGE_RR`.
pub(super) fn slot_git_dir(fixture: &Fixture, slot: &Slot) -> PathBuf {
    super::fixture::registration_of(&fixture.manager, &fixture.manager.slot_path(slot))
}

/// The running Git's version as `(major, minor)`.
pub(super) fn git_version() -> (u32, u32) {
    let text = git(Path::new("."), &["version"]);
    let numbers = text
        .trim_start_matches("git version ")
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|part| part.parse::<u32>().ok())
        .collect::<Vec<_>>();
    match numbers.as_slice() {
        [major, minor, ..] => (*major, *minor),
        _ => panic!("an unreadable `git version`: {text}"),
    }
}

/// How long a witness waits for anything it handshakes on, and how long a
/// held filter or helper waits for its release before it gives up: so a
/// mutation that breaks a handshake fails its test rather than wedging it.
#[cfg(unix)]
pub(super) const WITNESS_BOUND: std::time::Duration = std::time::Duration::from_secs(60);

/// Wait, within [`WITNESS_BOUND`], for `marker` to exist.
#[cfg(unix)]
pub(super) fn await_marker(marker: &Path, what: &str) {
    let deadline = std::time::Instant::now() + WITNESS_BOUND;
    while !marker.exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "{what} did not happen within {WITNESS_BOUND:?}"
        );
        super::fixture::rest(std::time::Duration::from_millis(10));
    }
}

/// `path` as one POSIX shell word: single-quoted, with each `'` in it
/// closed, escaped and reopened (`'\''`). Git hands a filter's command to the
/// shell, and the witnesses' scripts assign their directory in shell, so a
/// temporary directory whose name holds a space or an apostrophe reaches both
/// whole (the follow-up C record, §6.10).
#[cfg(unix)]
fn sh_quoted(path: &Path) -> String {
    let text = path.to_str().expect("a fixture path is UTF-8");
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// The DESC witness's repository (the record, §3.3.3): `.gitattributes`
/// sends `*.dat` through the `hold` filter, whose smudge runs `script`; C1
/// adds `b.dat`, and C2, on top of it, rewrites `a.txt` as `C2 base`. Returns
/// `(c1, c2)`.
#[cfg(unix)]
fn filtered_commits(fixture: &Fixture, script: &Path) -> (String, String) {
    let base = &fixture.base;
    git(
        base,
        &[
            "config",
            "filter.hold.smudge",
            &format!("sh {}", sh_quoted(script)),
        ],
    );
    git(base, &["config", "filter.hold.clean", "cat"]);
    write_file(&base.join(".gitattributes"), b"*.dat filter=hold\n");
    write_file(&base.join("b.dat"), b"held data\n");
    git(base, &["add", ".gitattributes", "b.dat"]);
    git(base, &["commit", "-q", "-m", "C1"]);
    let c1 = git(base, &["rev-parse", "HEAD"]);
    write_file(&base.join("a.txt"), b"C2 base\n");
    git(base, &["commit", "-q", "-am", "C2"]);
    let c2 = git(base, &["rev-parse", "HEAD"]);
    (c1, c2)
}

/// The successor's half of every route: its walk reclaims the slot — every
/// instance and intent the dead incarnation left — it adds its own instance
/// at C2, and the worker writes its paid edits there. Returns the successor's
/// checkout.
#[cfg(unix)]
pub(super) fn successor_takes_the_slot(
    successor: &WorkspaceManager,
    slot: &Slot,
    c2: &str,
) -> PathBuf {
    for found in successor.intents().expect("intents") {
        reclaim_slot(successor, &found).expect("the successor's walk");
    }
    successor
        .write_intent(&mut NoHooks, slot)
        .expect("the successor's intent");
    let checkout = successor
        .add_worktree(&mut NoHooks, slot, c2)
        .expect("the successor's instance");
    write_file(&checkout.join("a.txt"), b"paid worker edits\n");
    checkout
}

/// What every route asserts at the end: the successor's checkout holds the
/// paid edits, its registration is there and names it, and its HEAD is C2.
#[cfg(unix)]
pub(super) fn assert_successor_intact(successor: &WorkspaceManager, checkout: &Path, c2: &str) {
    assert_eq!(
        fs::read_to_string(checkout.join("a.txt")).ok().as_deref(),
        Some("paid worker edits\n"),
        "PAID EDITS LOST: the dead incarnation's writer reached the successor's checkout"
    );
    let admin = successor
        .revalidate_removal_proving(checkout, WriterProof::Unknown)
        .expect("the store binds")
        .admin;
    assert!(
        admin.is_some_and(|admin| admin.is_dir()),
        "REGISTRATION LOST: the successor's checkout is no longer registered"
    );
    assert_eq!(git(checkout, &["rev-parse", "HEAD"]), c2, "HEAD REWRITTEN");
}

/// The DESC witness's **filter** route through the production funnels
/// (the record, §3.3.3; at base, #329's `witness-locks-filter-base.log`): a
/// dead incarnation's add is held in its checkout's smudge filter; the
/// successor reclaims the slot, adds its own and writes the paid edits; the
/// filter is released, the dead add's checkout fails, and its junk removal
/// deletes its own paths by name. Under one name per slot that is the
/// successor's registration and checkout; under per-incarnation instances it
/// is the dead incarnation's own, already gone.
#[cfg(unix)]
#[test]
fn desc_filter_route_a_dead_adds_junk_removal_cannot_reach_the_successors_slot() {
    let fixture = Fixture::created("desc-filter-route");
    let hold = fixture.root.join("hold");
    create_dir(&hold);
    let script = hold.join("filter.sh");
    write_file(
        &script,
        format!(
            "dir={dir}\n\
             if mkdir \"$dir/claimed\" 2>/dev/null; then\n\
             : > \"$dir/held\"\n\
             n=0\n\
             while [ ! -e \"$dir/release\" ] && [ \"$n\" -lt 6000 ]; do sleep 0.01; n=$((n+1)); done\n\
             fi\n\
             exec cat\n",
            dir = sh_quoted(&hold)
        )
        .as_bytes(),
    );
    let (c1, c2) = filtered_commits(&fixture, &script);
    let slot = fixture.task("alpha", 1);
    let dead = of_incarnation(&fixture, "inc-0");
    dead.write_intent(&mut NoHooks, &slot)
        .expect("the dead incarnation's intent");
    let dead_add = {
        let (dead, slot) = (dead.clone(), slot.clone());
        std::thread::spawn(move || dead.add_worktree(&mut NoHooks, &slot, &c1))
    };
    await_marker(
        &hold.join("held"),
        "the dead add's checkout reaching its filter",
    );

    let checkout = successor_takes_the_slot(&fixture.manager, &slot, &c2);
    write_file(&hold.join("release"), b"");
    let dead_outcome = dead_add.join().expect("the dead add's thread");
    assert!(
        dead_outcome.is_err(),
        "the dead add's checkout lost its directory and failed: {dead_outcome:?}"
    );
    assert_successor_intact(&fixture.manager, &checkout, &c2);
}

/// The DESC witness's **helper** route (the record, §3.3.3; #329's
/// `pr329-d3-reg-recreated` result): the dead add completes, but its filter
/// started a helper that keeps the checkout's path and, once released, runs
/// `git -C <that path> reset --hard HEAD` after the successor has re-taken
/// the slot. Under one name per slot it resets the successor's checkout and
/// the paid edits are lost; under per-incarnation instances the path it kept
/// is the dead incarnation's own, which the successor's walk removed.
#[cfg(unix)]
#[test]
fn desc_helper_route_a_dead_filters_late_helper_cannot_reach_the_successors_slot() {
    let fixture = Fixture::created("desc-helper-route");
    let hold = fixture.root.join("hold");
    create_dir(&hold);
    let script = hold.join("filter.sh");
    write_file(
        &script,
        format!(
            "dir={dir}\n\
             if mkdir \"$dir/claimed\" 2>/dev/null; then\n\
             top=\"$(pwd)\"\n\
             ( unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR\n\
               n=0\n\
               while [ ! -e \"$dir/release\" ] && [ \"$n\" -lt 6000 ]; do sleep 0.01; n=$((n+1)); done\n\
               git -C \"$top\" reset -q --hard HEAD > \"$dir/helper.log\" 2>&1\n\
               : > \"$dir/helper-done\" ) < /dev/null > /dev/null 2>&1 &\n\
             fi\n\
             exec cat\n",
            dir = sh_quoted(&hold)
        )
        .as_bytes(),
    );
    let (c1, c2) = filtered_commits(&fixture, &script);
    let slot = fixture.task("alpha", 1);
    let dead = of_incarnation(&fixture, "inc-0");
    dead.write_intent(&mut NoHooks, &slot)
        .expect("the dead incarnation's intent");
    dead.add_worktree(&mut NoHooks, &slot, &c1)
        .expect("the dead add completes; its filter's helper lives on");
    assert!(
        hold.join("claimed").is_dir(),
        "the filter started its helper"
    );

    let checkout = successor_takes_the_slot(&fixture.manager, &slot, &c2);
    write_file(&hold.join("release"), b"");
    await_marker(&hold.join("helper-done"), "the helper's late reset");
    assert_successor_intact(&fixture.manager, &checkout, &c2);
}

pub(super) const INSTANCE_KILL_ROOT: &str = "UPSTROKE_PR330_INSTANCE_KILL_ROOT";

pub(super) const INSTANCE_KILL_INCARNATION: &str = "UPSTROKE_PR330_INSTANCE_KILL_INCARNATION";

pub(super) const INSTANCE_KILL_PHASE: &str = "UPSTROKE_PR330_INSTANCE_KILL_PHASE";

pub(super) const INSTANCE_KILL_SLOT: &str = "UPSTROKE_PR330_INSTANCE_KILL_SLOT";

/// The real `git` on this process's `PATH`, which P-3's stub hands on to.
#[cfg(unix)]
pub(super) fn real_git() -> PathBuf {
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .map(|directory| directory.join("git"))
        .find(|candidate| candidate.is_file())
        .expect("a git on PATH")
}

#[cfg(unix)]
pub(super) const LATE_ADD_ROOT: &str = "UPSTROKE_PR330_LATE_ADD_ROOT";

#[cfg(unix)]
pub(super) const LATE_ADD_HOLD: &str = "UPSTROKE_PR330_LATE_ADD_HOLD";

#[cfg(unix)]
pub(super) const LATE_ADD_REAL_GIT: &str = "UPSTROKE_PR330_LATE_ADD_REAL_GIT";

/// Acts once at `phase` of `site`, then proceeds.
pub(super) struct AtPhase<F: FnMut()> {
    pub(super) site: EffectSiteId,
    pub(super) phase: HookPhase,
    pub(super) act: Option<F>,
}

impl<F: FnMut()> AtPhase<F> {
    pub(super) fn new(site: EffectSiteId, phase: HookPhase, act: F) -> Self {
        Self {
            site,
            phase,
            act: Some(act),
        }
    }
}

impl<F: FnMut()> EffectHooks for AtPhase<F> {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        if site == self.site && phase == self.phase {
            if let Some(mut act) = self.act.take() {
                act();
            }
        }
        Injection::Proceed
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }
}

/// Collect each case's outcome before asserting, so that a red run reports
/// every case's answer and not only the first.
pub(super) fn report_cases(cases: &[(String, Result<(), String>)]) {
    let failed: Vec<String> = cases
        .iter()
        .filter_map(|(label, outcome)| outcome.as_ref().err().map(|why| format!("{label}: {why}")))
        .collect();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The registry refusal a case expects, naming `words`, or why not.
pub(super) fn refused_naming<T: std::fmt::Debug>(
    result: Result<T, UpstrokeError>,
    words: &[&str],
) -> Result<(), String> {
    match result {
        Err(UpstrokeError::RegistryRefused { message }) => {
            match words.iter().find(|word| !message.contains(**word)) {
                None => Ok(()),
                Some(word) => Err(format!("a registry refusal not naming `{word}`: {message}")),
            }
        }
        other => Err(format!("expected a registry refusal, got {other:?}")),
    }
}

/// A task slot added at `at`, with its checkout and registration entry.
pub(super) fn task_slot_at(fixture: &Fixture, key: &str, at: &str) -> (Slot, PathBuf, PathBuf) {
    let slot = fixture.task(key, 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("the intent");
    let checkout = fixture
        .manager
        .add_worktree(&mut NoHooks, &slot, at)
        .expect("the worktree");
    let entry = super::fixture::registration_of(&fixture.manager, &checkout);
    (slot, checkout, entry)
}

/// A repair slot left conflicted on `a.txt` by its materialization, with its
/// checkout and registration entry.
pub(super) fn a_conflicted_repair_slot(fixture: &Fixture) -> (Slot, PathBuf, PathBuf) {
    let ours = commit_changing_a(fixture, &fixture.seed, "ours\n", "ours");
    let theirs = commit_changing_a(fixture, &fixture.seed, "theirs\n", "theirs");
    let (slot, checkout, entry) = task_slot_at(fixture, "alpha", &ours);
    assert_eq!(
        fixture
            .manager
            .repair_materialize(&mut NoHooks, &slot, &theirs)
            .expect("the conflict a repair materializes through"),
        Materialized::Conflict
    );
    (slot, checkout, entry)
}

/// The scratch root of a [`linked_registry_guarded_reads_child`], given to it
/// alone.
#[cfg(unix)]
pub(super) const F_LINKED_ROOT: &str = "UPSTROKE_TEST_F_LINKED_ROOT";

/// Where the managed base sits below that root.
#[cfg(unix)]
pub(super) const F_LINKED_BASE: &str = "UPSTROKE_TEST_F_LINKED_BASE";

/// Which sequence the child runs: `C4`, `C5`, or `C4 with nothing inherited`.
#[cfg(unix)]
pub(super) const F_LINKED_SEQUENCE: &str = "UPSTROKE_TEST_F_LINKED_SEQUENCE";
