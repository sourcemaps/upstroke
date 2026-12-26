use super::*;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::engine::topology::candidate::run_namespace;
use crate::engine::topology::finalize::CleanupStep;
use crate::events::{BudgetKind, RunOutcome};
use crate::ir::{QuestionId, QuestionKind};
use crate::topology::effects::{
    EffectSiteId, HookPhase, Injection, RefSite, SnapshotSite, WorktreeSite,
};
use crate::topology::events::{
    BudgetExceeded4, FrozenQuestion, IncarnationId, QuestionRaised4, RunResumed4, RunStarted4,
};
use crate::workspace_manager::fixture::{
    Fixture, RUN_ID, create_dir, git, git_os, remove_file, write_file,
};
use crate::workspace_manager::{
    EffectHooks, NoHooks, Slot, SnapshotName, WorkspaceManager, WriterProof,
};

#[cfg(test)]
mod equations;
#[cfg(test)]
mod late_instances;

// A-12 (the PR11 decision appendix's §5.2, O4(a)): a late instance — one an
// earlier incarnation's still-running Git writer creates after terminal
// finalization's final sweep has scanned — is accounted `ResumablyOpen` in its
// slot's row. The end-to-end tests in `late_instances` run at the level of C's own
// final-sweep tests (T-FIN1,
// `src/workspace_manager/tests/incarnations_and_scrub_helpers.rs`): a real
// repository and execution root, instances and registrations made by managers
// of other incarnations, the frozen finalizer's cleanup replayed step by step
// through the manager's public calls, and an observer at the `Before` phase of
// the final sweep's first removal. The rows A-12 changes (R9, R10, R18, R24,
// R27) are measured there; the rows it does not change read a balanced run end
// (`balanced_base`), which the frozen ledger tests measure on real runs.

/// The run's creator, whose `run_started` records it.
const CREATOR: &str = "a12-creator";
/// The coordinator that resumed the run and finalizes it.
const FINALIZER: &str = "a12-finalizer";
/// An incarnation that wrote an intent and started its add, and died before
/// any `run_resumed` recorded it (T-ACC-6's R).
const LOST: &str = "a12-lost";
/// A later resume's incarnation, which finalizes a finished run again
/// (T-ACC-5).
const RESUMER: &str = "a12-resumer";

/// A run's durable log and the fold replayed from it.
struct Run {
    fold: TopologyFold,
    events: Vec<TopologyEvent>,
}

impl Run {
    /// The census's `run_started` under the fixture's run id and `creator`, a
    /// `run_resumed` for each of `resumed`, and, where one more event makes
    /// `outcome` the fold's own derived outcome, that event: an open question
    /// for Parked, a current budget stop for BudgetExceeded. For Complete and
    /// Halted the log is a run with no work in flight, whose logical rows are
    /// those outcomes' zero and void rows.
    fn of(outcome: Outcome, creator: &str, resumed: &[&str]) -> Self {
        let started = started(creator);
        let mut events = vec![event(TopologyEventBody::RunStarted {
            data: Box::new(started.clone()),
        })];
        for incarnation in resumed {
            events.push(event(TopologyEventBody::RunResumed {
                data: Box::new(RunResumed4 {
                    incarnation: IncarnationId((*incarnation).to_owned()),
                    runner: started.runner.clone(),
                    probed_agents: started.probed_agents.clone(),
                    upstroke_version: started.upstroke_version.clone(),
                }),
            }));
        }
        match outcome {
            Outcome::Parked => events.push(event(TopologyEventBody::QuestionRaised {
                data: QuestionRaised4 {
                    question: FrozenQuestion {
                        id: QuestionId::from("a12-parked"),
                        key: TaskKey(0),
                        kind: QuestionKind::Clarify,
                        context: "the late-instance ledger's parked run".to_owned(),
                        options: vec!["continue".to_owned()],
                    },
                },
            })),
            Outcome::BudgetExceeded => {
                let epoch = replay(&events)
                    .epoch()
                    .expect("a started run is in an epoch");
                events.push(event(TopologyEventBody::BudgetExceeded {
                    data: BudgetExceeded4 {
                        epoch,
                        budget: BudgetKind::Run,
                        limit_usd: 1.0,
                        spent_usd: 1.0,
                        key: None,
                    },
                }));
            }
            Outcome::Complete | Outcome::Halted | Outcome::NoRunFinished => {}
        }
        Self {
            fold: replay(&events),
            events,
        }
    }
}

fn event(body: TopologyEventBody) -> TopologyEvent {
    TopologyEvent {
        ts: "2026-10-12T00:00:00Z".to_owned(),
        body,
    }
}

fn replay(events: &[TopologyEvent]) -> TopologyFold {
    TopologyFold::replay(crate::topology::census::tests::inputs(), events)
        .expect("the run's log replays")
}

/// The census's `run_started`, re-keyed to the fixture's run id and
/// `incarnation`, its registry digest taken again over the record it now is.
fn started(incarnation: &str) -> RunStarted4 {
    let Some(TopologyEventBody::RunStarted { data }) =
        crate::topology::census::tests::deferred_verification_trace()
            .into_iter()
            .next()
            .map(|event| event.body)
    else {
        panic!("the census trace opens with its run_started");
    };
    let mut started = *data;
    started.run_id = RUN_ID.to_owned();
    started.incarnation = IncarnationId(incarnation.to_owned());
    started.registry_digest = TaskRegistry::originals_with_agents(
        &crate::topology::census::tests::inputs().plan,
        &started.registry_record(),
        &started.probed_agents,
    )
    .expect("the census plan derives a registry")
    .digest();
    started
}

/// A manager of the fixture's run under `incarnation`.
fn manager(fixture: &Fixture, incarnation: &str) -> WorkspaceManager {
    WorkspaceManager::derive(&fixture.base, &fixture.private, RUN_ID, incarnation)
        .expect("a manager of the fixture's run under that incarnation")
}

/// The names a directory holds, sorted; none when it does not exist.
fn names(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = match std::fs::read_dir(directory) {
        Ok(entries) => entries
            .map(|entry| {
                entry
                    .expect("a directory entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("list {}: {error}", directory.display()),
    };
    names.sort();
    names
}

/// Every entry under the three slot namespaces, of whatever kind: its row, its
/// path and its name, whoever created it and whether or not anything
/// registers it. Which of them is an instance is the census's to decide, from
/// the entry's kind (`is_directory`) as well as its name.
fn instance_dirs(manager: &WorkspaceManager) -> Vec<(Row, PathBuf, String)> {
    LATE_ROWS
        .iter()
        .flat_map(|&(row, namespace)| {
            let directory = manager.execution_root().join(namespace);
            names(&directory)
                .into_iter()
                .map(move |name| (row, directory.join(&name), name))
        })
        .collect()
}

/// Whether the entry at `path` is a directory, read as the final sweep's
/// discovery reads one (`namespace_instances`): with `symlink_metadata`, so
/// that a link is not followed. A regular file, a link, any other kind, and an
/// entry whose metadata cannot be read are not directories (A12-R3).
fn is_directory(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
}

/// The at-sweep inventory's listing: every entry under the slot namespaces,
/// by row and name.
fn listing(manager: &WorkspaceManager) -> Vec<(Row, String)> {
    instance_dirs(manager)
        .into_iter()
        .map(|(row, _, name)| (row, name))
        .collect()
}

/// The objects the instance at `path` references: every object its `HEAD`
/// reaches, and every blob its index names.
fn references(path: &Path) -> Vec<String> {
    if !path.join(".git").exists() {
        return Vec::new();
    }
    let reached = git(path, &["rev-list", "--objects", "HEAD"]);
    let indexed = git(path, &["ls-files", "--stage"]);
    let mut objects: Vec<String> = reached
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .chain(
            indexed
                .lines()
                .filter_map(|line| line.split_whitespace().nth(1)),
        )
        .map(str::to_owned)
        .collect();
    objects.sort();
    objects.dedup();
    objects
}

/// Every intent file in the execution root's intents directory.
fn intent_names(manager: &WorkspaceManager) -> Vec<String> {
    names(&manager.execution_root().join("intents"))
        .into_iter()
        .filter(|name| name.ends_with(".intent"))
        .collect()
}

/// The records those intent files hold.
fn records(manager: &WorkspaceManager) -> Vec<IntentRecord> {
    let directory = manager.execution_root().join("intents");
    intent_names(manager)
        .into_iter()
        .map(|name| {
            let bytes = std::fs::read(directory.join(name)).expect("read an intent");
            serde_json::from_slice(&bytes).expect("an intent the manager wrote parses")
        })
        .collect()
}

/// A slot namespace's intents and instance directories, each instance once:
/// an intent and the directory of the instance it names are one.
fn slot_count(manager: &WorkspaceManager, namespace: &str) -> u32 {
    let prefix = format!("{namespace}.");
    let mut instances: BTreeSet<String> = intent_names(manager)
        .iter()
        .filter_map(|name| {
            name.strip_prefix(prefix.as_str())?
                .strip_suffix(".intent")
                .map(str::to_owned)
        })
        .collect();
    instances.extend(names(&manager.execution_root().join(namespace)));
    u32::try_from(instances.len()).expect("a small count")
}

fn store(repo: &Path) -> Vec<String> {
    let mut objects: Vec<String> = git(
        repo,
        &[
            "cat-file",
            "--batch-all-objects",
            "--batch-check=%(objectname)",
        ],
    )
    .lines()
    .map(str::to_owned)
    .collect();
    objects.sort();
    objects
}

fn unreachable(repo: &Path) -> Vec<String> {
    let mut objects =
        crate::workspace_manager::unreachable_objects(repo).expect("fsck over the fixture");
    objects.sort();
    objects
}

/// The facts of a balanced run end in the rows A-12 does not change, for
/// which this fixture has no run directory, container or credential volume:
/// the frozen ledger tests measure those rows on real runs.
fn balanced_base() -> PhysicalInventory {
    PhysicalInventory {
        integration_ref_present: true,
        event_log_present: true,
        plan_present: true,
        report_present: true,
        owner_record_present: true,
        commit_record_present: true,
        run_lock_file_present: true,
        cleanup_lock_file_present: true,
        worktree_lock_file_present: true,
        volumes_unchanged: true,
        ..PhysicalInventory::default()
    }
}

fn process() -> ProcessLocal {
    ProcessLocal {
        invocations_balanced: true,
        ..ProcessLocal::default()
    }
}

/// One inventory the ledger takes of the run: the physical facts, measured
/// for the rows A-12 changes, and the late half's.
struct Inventory {
    physical: PhysicalInventory,
    instances: Vec<InstanceSeen>,
    intents: Vec<String>,
    records: Vec<IntentRecord>,
}

impl Inventory {
    fn take(
        fixture: &Fixture,
        manager: &WorkspaceManager,
        released: &[String],
        store_before: &[String],
    ) -> Self {
        let small = |n: usize| u32::try_from(n).expect("a small count");
        let namespace = run_namespace(RUN_ID);
        let refs = |prefix: &str| {
            small(
                manager
                    .refs_under(&format!("{namespace}{prefix}"))
                    .expect("refs")
                    .len(),
            )
        };
        let store_now = store(&fixture.base);
        Self {
            physical: PhysicalInventory {
                task_slots: slot_count(manager, "tasks"),
                staging_slots: slot_count(manager, "merge"),
                snapshot_slots: slot_count(manager, "snapshots"),
                candidates_refs: refs("candidates/"),
                prepared_pins: refs("prepared/"),
                candidate_pins: refs("candidate-prepared/"),
                execution_root_present: manager.execution_root().exists(),
                unreachable_objects: small(unreachable(&fixture.base).len()),
                store_objects: small(store_now.len()),
                store_objects_missing: small(
                    store_before
                        .iter()
                        .filter(|object| store_now.binary_search(object).is_err())
                        .count(),
                ),
                released_objects_checked: small(released.len()),
                released_objects_missing: small(
                    released
                        .iter()
                        .filter(|object| !manager.object_exists(object).unwrap_or(false))
                        .count(),
                ),
                ..balanced_base()
            },
            instances: instance_dirs(manager)
                .into_iter()
                .map(|(row, path, name)| InstanceSeen {
                    row,
                    directory: is_directory(&path),
                    references: references(&path),
                    name,
                })
                .collect(),
            intents: intent_names(manager),
            records: records(manager),
        }
    }
}

/// What the observer took at the final sweep's first removal: the at-sweep
/// inventory's listing and the intent records it read. Neither, when the
/// sweep removed nothing.
#[derive(Default)]
struct Taken {
    listed: Option<Vec<(Row, String)>>,
    records: Vec<IntentRecord>,
}

/// One command's ledgers, and the intent records every inventory it took
/// read, for a later command's attribution.
struct Command {
    before: Ledger,
    after: Ledger,
    records: Vec<IntentRecord>,
}

/// A command's start: its before-inventory, which A-12 takes at the start of
/// every command, with the objects then referenced, the store and the
/// unreachable set its after-inventory is compared against.
struct Start {
    released: Vec<String>,
    store: Vec<String>,
    unreachable: Vec<String>,
    before: Inventory,
}

impl Start {
    fn take(fixture: &Fixture, manager: &WorkspaceManager) -> Self {
        let mut released: Vec<String> = manager
            .refs_under(&run_namespace(RUN_ID))
            .expect("refs")
            .into_iter()
            .map(|(_, oid)| oid)
            .collect();
        released.extend(
            instance_dirs(manager)
                .into_iter()
                .filter(|(_, path, _)| path.join(".git").exists())
                .map(|(_, path, _)| git(&path, &["rev-parse", "HEAD"])),
        );
        released.sort();
        released.dedup();
        let store = store(&fixture.base);
        let unreachable = unreachable(&fixture.base);
        let before = Inventory::take(fixture, manager, &released, &store);
        Self {
            released,
            store,
            unreachable,
            before,
        }
    }

    /// The command's before and after ledgers, its after-inventory taken now.
    /// Attribution reads the intent records of every inventory the ledger took
    /// of the run: `earlier` commands', and this command's before, at-sweep
    /// and after inventories'.
    fn ledgers(
        &self,
        fixture: &Fixture,
        manager: &WorkspaceManager,
        run: &Run,
        earlier: &[IntentRecord],
        taken: Taken,
    ) -> Command {
        let inventory = Inventory::take(fixture, manager, &self.released, &self.store);
        let mut records = earlier.to_vec();
        records.extend(self.before.records.iter().cloned());
        records.extend(taken.records);
        records.extend(inventory.records.iter().cloned());
        let before = observe_late(
            &run.fold,
            &run.events,
            &self.before.physical,
            &LateInventory {
                instances: self.before.instances.clone(),
                intents: self.before.intents.clone(),
                at_sweep: None,
                records: records.clone(),
                unreachable_before: Vec::new(),
            },
            &process(),
        );
        let after = observe_late(
            &run.fold,
            &run.events,
            &inventory.physical,
            &LateInventory {
                instances: inventory.instances,
                intents: inventory.intents,
                at_sweep: taken.listed,
                records: records.clone(),
                unreachable_before: self.unreachable.clone(),
            },
            &process(),
        );
        Command {
            before,
            after,
            records,
        }
    }
}

/// What an earlier incarnation's Git writer that had not yet run does once it
/// runs: `git worktree add --detach` at `path`, which makes the leading
/// directories, the checkout and the registration, and writes no intent.
fn late_add(fixture: &Fixture, path: &Path, commit: &str) {
    git_os(
        &fixture.base,
        &[
            OsStr::new("worktree"),
            OsStr::new("add"),
            OsStr::new("-q"),
            OsStr::new("--detach"),
            path.as_os_str(),
            OsStr::new(commit),
        ],
    );
}

/// An earlier incarnation's instance planted as T-FIN1 plants one: its
/// checkout and registration at `head`, and no intent.
fn plant(fixture: &Fixture, path: &Path) {
    late_add(fixture, path, &fixture.head);
}

/// The test's hook observer at terminal finalization's last step: at the
/// `Before` phase of the final sweep's first removal it takes the at-sweep
/// inventory, through the manager's effect-hook seam, and then makes its late
/// adds, after the sweep's scan and before the root's emptiness check (C
/// §5.4's second row). Every phase proceeds.
struct AtSweep<'a> {
    fixture: &'a Fixture,
    manager: &'a WorkspaceManager,
    adds: Vec<(PathBuf, String)>,
    taken: Option<Taken>,
}

impl<'a> AtSweep<'a> {
    fn new(
        fixture: &'a Fixture,
        manager: &'a WorkspaceManager,
        adds: Vec<(PathBuf, String)>,
    ) -> Self {
        Self {
            fixture,
            manager,
            adds,
            taken: None,
        }
    }

    fn taken(self) -> Taken {
        self.taken.unwrap_or_default()
    }
}

impl EffectHooks for AtSweep<'_> {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        let removal = matches!(
            site,
            EffectSiteId::Worktree(WorktreeSite::Remove | WorktreeSite::RemoveStaging)
                | EffectSiteId::Snapshot(SnapshotSite::Remove)
        );
        if removal && phase == HookPhase::Before && self.taken.is_none() {
            self.taken = Some(Taken {
                listed: Some(listing(self.manager)),
                records: records(self.manager),
            });
            for (path, commit) in &self.adds {
                late_add(self.fixture, path, commit);
            }
        }
        Injection::Proceed
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }
}

/// One frozen scrub step, `finalize.rs`'s private `scrub_slots`, through the
/// manager's public calls: for every slot the enumeration returns that the
/// step keeps, the forced removal under the finalizer's proof, then the
/// intent.
fn scrub(manager: &WorkspaceManager, keep: fn(&Slot) -> bool) {
    for slot in manager
        .intents_pausing(&mut NoHooks)
        .expect("the scrub's enumeration")
    {
        if !keep(&slot) {
            continue;
        }
        let passed_over = manager
            .remove_worktree_proving(&mut NoHooks, &slot, WriterProof::NoWriterAlive)
            .expect("the scrub's removal");
        assert!(
            passed_over.is_empty(),
            "no registration here names nothing: {passed_over:?}"
        );
        manager
            .remove_intent(&mut NoHooks, &slot)
            .expect("the scrub's intent removal");
    }
}

/// `finalize.rs`'s private `delete_refs_under`, through the manager's public
/// call.
fn delete_refs(manager: &WorkspaceManager, prefix: &str, site: RefSite) {
    for (refname, oid) in manager.refs_under(prefix).expect("refs") {
        manager
            .delete_ref_expected_old(&mut NoHooks, site, &refname, &oid)
            .expect("the ref's deletion");
    }
}

/// Terminal finalization's cleanup for `outcome`, in the frozen finalizer's
/// order (`CleanupStep::ORDER`, `CleanupStep::applies_to`) and through the
/// calls its private steps make. `plant` runs after the last scrub, before
/// the step that holds the final sweep, so that only the sweep can discover
/// what it plants; `hooks` is that step's. Returns what the finalizer reports
/// as `execution_root_removed`.
fn finalize_as(
    manager: &WorkspaceManager,
    outcome: &RunOutcome,
    plant: impl FnOnce(),
    hooks: &mut dyn EffectHooks,
) -> bool {
    let namespace = run_namespace(RUN_ID);
    let mut plant = Some(plant);
    let mut execution_root_removed = false;
    for step in CleanupStep::ORDER {
        if !step.applies_to(outcome) {
            continue;
        }
        match step {
            CleanupStep::TaskWorktrees => scrub(manager, |slot| matches!(slot, Slot::Task { .. })),
            CleanupStep::Snapshots => scrub(manager, |slot| matches!(slot, Slot::Snapshot { .. })),
            CleanupStep::Staging => scrub(manager, |slot| matches!(slot, Slot::Staging { .. })),
            CleanupStep::Pins => {
                delete_refs(
                    manager,
                    &format!("{namespace}prepared/"),
                    RefSite::DeletePreparedPin,
                );
                delete_refs(
                    manager,
                    &format!("{namespace}candidate-prepared/"),
                    RefSite::DeleteCandidatePin,
                );
            }
            CleanupStep::CandidatesRefs => delete_refs(
                manager,
                &format!("{namespace}candidates/"),
                RefSite::DeleteCandidatesRef,
            ),
            CleanupStep::ExecutionRoot => {
                if let Some(plant) = plant.take() {
                    plant();
                }
                manager
                    .remove_staging_leftovers(&mut NoHooks)
                    .expect("the staging leftovers");
                execution_root_removed = manager
                    .remove_execution_root(
                        hooks,
                        crate::workspace_manager::RootRemoval::AtFinalization,
                    )
                    .expect("finalization's last step");
            }
        }
    }
    execution_root_removed
}

/// An earlier incarnation's ephemeral snapshot commit that nothing references:
/// a new blob, a tree holding it and a commit of that tree on `head`, written
/// through the base checkout's index, which then lets go of them. Returns the
/// commit and its three objects, sorted.
fn ephemeral_commit(fixture: &Fixture) -> (String, Vec<String>) {
    let file = fixture.base.join("a12-ephemeral.txt");
    write_file(&file, b"an earlier incarnation's ephemeral snapshot\n");
    git(&fixture.base, &["add", "a12-ephemeral.txt"]);
    let blob = git(&fixture.base, &["rev-parse", ":a12-ephemeral.txt"]);
    let tree = git(&fixture.base, &["write-tree"]);
    let commit = git(
        &fixture.base,
        &[
            "commit-tree",
            tree.as_str(),
            "-p",
            fixture.head.as_str(),
            "-m",
            "an ephemeral snapshot commit",
        ],
    );
    git(
        &fixture.base,
        &["rm", "-q", "--cached", "a12-ephemeral.txt"],
    );
    remove_file(&file);
    let mut objects = vec![blob, tree, commit.clone()];
    objects.sort();
    let unreachable = unreachable(&fixture.base);
    assert!(
        objects
            .iter()
            .all(|object| unreachable.binary_search(object).is_ok()),
        "nothing references the commit, its tree or its blob: {objects:?} against {unreachable:?}"
    );
    (commit, objects)
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .expect("a slot instance's name is UTF-8")
        .to_owned()
}

#[track_caller]
fn part_of(ledger: &Ledger, row: Row, name: &str) -> Fact {
    ledger
        .observation(row)
        .and_then(|observation| observation.part(name))
        .unwrap_or_else(|| panic!("{row} carries its `{name}` part"))
}

fn disagreeing(disagreements: &[Disagreement]) -> Vec<(Row, Option<&'static str>)> {
    disagreements
        .iter()
        .map(|disagreement| (disagreement.row, disagreement.part))
        .collect()
}

#[track_caller]
fn assert_agrees(command: &Command, outcome: Outcome, what: &str) {
    let disagreements = check(&command.before, &command.after, outcome);
    assert!(
        disagreements.is_empty(),
        "{what}: the {outcome:?} equation disagrees:\n{disagreements:#?}\n\n{}",
        record(&command.before, &command.after, outcome).render()
    );
}

/// The row `record` exports for `row` from a before and an after ledger.
#[track_caller]
fn exported(before: &Ledger, after: &Ledger, outcome: Outcome, row: Row) -> LedgerRecordRow {
    record(before, after, outcome)
        .rows
        .into_iter()
        .find(|exported| exported.row == row)
        .unwrap_or_else(|| panic!("{row} is exported"))
}
