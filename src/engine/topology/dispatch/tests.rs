use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::*;
use crate::engine::topology::scaffold::{
    ALPHA, BETA, OUTCOME, Run, kill_child_and_adopt, kill_child_and_adopt_in_a_scratch_tree,
    kill_child_environment, kill_dir,
};
use crate::topology::effects::{
    EffectSiteId, HookPhase, Injection, ObjectResidue, ObjectSite, RefSite, ResidueElement,
    WorktreeSite,
};
use crate::topology::events::{CandidateRef, GitRef};
use crate::topology::fold::{GenerationClass, TaskState};
use crate::workspace_manager::fixture::{fan_out_directory, git, remove_file, write_file};
use crate::workspace_manager::{ComposedCommonDir, WorkspaceManager};

const APPEND: EffectSiteId = EffectSiteId::Event(crate::topology::effects::EventSite::Append);
const INTENT: EffectSiteId = EffectSiteId::Worktree(WorktreeSite::WriteIntent);
const ADD: EffectSiteId = EffectSiteId::Worktree(WorktreeSite::Add);
const VERIFY: EffectSiteId = EffectSiteId::Worktree(WorktreeSite::Verify);
const REMOVE: EffectSiteId = EffectSiteId::Worktree(WorktreeSite::Remove);
const MATERIALIZE: EffectSiteId = EffectSiteId::Object(ObjectSite::RepairMaterialize);

fn git_dir(worktree: &Path) -> PathBuf {
    PathBuf::from(git(worktree, &["rev-parse", "--absolute-git-dir"]))
}

fn plant(worktree: &Path, element: ResidueElement) {
    let dir = git_dir(worktree);
    match element {
        ResidueElement::IndexLock => write_file(&dir.join("index.lock"), b""),
        ResidueElement::CherryPickHead => write_file(&dir.join("CHERRY_PICK_HEAD"), b"abc\n"),
        ResidueElement::MergeHead => write_file(&dir.join("MERGE_HEAD"), b"abc\n"),
        ResidueElement::MergeMsg => write_file(&dir.join("MERGE_MSG"), b"interrupted\n"),
        ResidueElement::SequencerState => write_file(&dir.join("sequencer/todo"), b"pick abc\n"),
        other => panic!("`{other:?}` is not administrative residue of the owning git dir"),
    }
}

const ADMINISTRATIVE: [ResidueElement; 5] = [
    ResidueElement::IndexLock,
    ResidueElement::CherryPickHead,
    ResidueElement::MergeHead,
    ResidueElement::MergeMsg,
    ResidueElement::SequencerState,
];

fn healthy_at(manager: &WorkspaceManager, worktree: &Path, base: &str) -> bool {
    let registered = manager
        .worktree_records()
        .expect("worktree records")
        .into_iter()
        .any(|record| crate::util::same_path(record.path(), worktree));
    registered && git(worktree, &["rev-parse", "HEAD"]) == base
}

#[test]
#[ignore = "spawned as a subprocess by kill_after_dispatch_recreates_worktree_without_spend"]
fn dispatch_kill_child() {
    let (dir, which) = kill_child_environment();
    let mut run = Run::started("killdispatch");
    run.hand_off(&dir);
    match which.as_str() {
        "before_intent" => run.arm(INTENT, HookPhase::Before, Injection::Kill),
        "after_intent" => run.arm(INTENT, HookPhase::After, Injection::Kill),
        "after_add" => run.arm(ADD, HookPhase::After, Injection::Kill),
        other => panic!("unknown site `{other}`"),
    }
    let _ = run.try_dispatch(ALPHA, 0);
    panic!("`{which}`: the dispatch returned past the kill armed at its site");
}

#[test]
fn kill_after_dispatch_recreates_worktree_without_spend() {
    for site in ["before_intent", "after_intent", "after_add"] {
        let (_handoff, mut run) = kill_child_and_adopt_in_a_scratch_tree(
            "engine::topology::dispatch::tests::dispatch_kill_child",
            site,
        );

        assert_eq!(
            run.emitter.durable_kinds(),
            vec!["run_started", "task_dispatched"],
            "`{site}`: the dispatch is durable and nothing was spent"
        );
        assert_eq!(
            run.emitter
                .generation_class(ALPHA, crate::topology::events::GenerationId(0)),
            GenerationClass::OpenNoAttempt,
            "`{site}`"
        );
        assert_eq!(run.task_state(ALPHA), TaskState::Pending, "`{site}`");

        let dispatched = Dispatched {
            key: ALPHA,
            generation: crate::topology::events::GenerationId(0),
            base: run.base(),
            slot: task_slot(ALPHA, crate::topology::events::GenerationId(0)),
            worktree: run
                .fixture
                .manager
                .slot_path(&task_slot(ALPHA, crate::topology::events::GenerationId(0))),
            kind: DispatchKind::Ordinary {
                paths: run.predicted(ALPHA),
            },
            materialized: None,
        };

        let existed = dispatched.worktree.is_dir();
        assert_eq!(
            existed,
            site == "after_add",
            "`{site}`: the child left the wrong prefix on disk"
        );
        assert_eq!(
            run.fixture
                .manager
                .intents()
                .expect("the intents list")
                .contains(&dispatched.slot),
            site != "before_intent",
            "`{site}`: the durable intent is there exactly when the child died after writing it"
        );

        let reuse = resume_open_no_attempt(
            &run.fixture.manager,
            &mut run.hooks,
            &dispatched.open_generation(),
        )
        .expect("recover")
        .reuse;
        assert_eq!(
            reuse.reused(),
            site == "after_add",
            "`{site}`: an existing quiescent worktree is reused and an absent one is rebuilt \
             ({reuse:?})"
        );
        assert!(
            healthy_at(
                &run.fixture.manager,
                &dispatched.worktree,
                &dispatched.base.0
            ),
            "`{site}`: the worktree is at the recorded base after recovery"
        );
        assert_eq!(
            run.emitter.durable_kinds(),
            vec!["run_started", "task_dispatched"],
            "`{site}`: recovery of an OpenNoAttempt generation appends nothing and spends nothing"
        );
        run.replay_twice_equal();
    }
}

fn protected_candidate(run: &mut Run) -> CandidateRef {
    let refname = "refs/upstroke/runs/run-1/candidates/k0/0".to_owned();
    let commit = run.fixture.side.clone();
    run.fixture
        .manager
        .create_ref_zero_old(
            run.hooks.effects(),
            RefSite::CreateCandidates,
            &refname,
            &commit,
        )
        .expect("the authoritative candidates ref");
    CandidateRef {
        key: ALPHA,
        generation: crate::topology::events::GenerationId(0),
        commit_sha: crate::topology::events::CommitSha(commit),
        candidate_ref: GitRef(refname),
    }
}

#[test]
#[ignore = "spawned as a subprocess by repair_materialization_reproduced_after_kill"]
fn repair_kill_child() {
    let (dir, which) = kill_child_environment();
    let mut run = Run::started("killrepair");
    run.hand_off(&dir);
    let source = protected_candidate(&mut run);
    let repair = run.spawn_repair(ALPHA);
    let phase = match which.as_str() {
        "before_materialize" => HookPhase::Before,
        "after_materialize" => HookPhase::After,
        other => panic!("unknown site `{other}`"),
    };
    run.arm(MATERIALIZE, phase, Injection::Kill);
    let request = DispatchRequest {
        key: repair,
        generation: crate::topology::events::GenerationId(0),
        base: run.base(),
        kind: DispatchKind::Repair {
            root: ALPHA,
            source,
        },
    };
    let _ = dispatch(
        &run.fixture.manager,
        &mut run.hooks,
        &mut run.emitter,
        &request,
    );
    unreachable!("the kill must have taken this process");
}

fn dispatch_repair(
    run: &mut Run,
    key: TaskKey,
    generation: u32,
    base: &str,
    source: &CandidateRef,
) -> Dispatched {
    let root = run
        .emitter
        .fold()
        .registry()
        .and_then(|registry| registry.get(key))
        .and_then(|entry| entry.lineage)
        .map_or(ALPHA, |lineage| lineage.root);
    let request = DispatchRequest {
        key,
        generation: crate::topology::events::GenerationId(generation),
        base: crate::topology::events::CommitSha(base.to_owned()),
        kind: DispatchKind::Repair {
            root,
            source: source.clone(),
        },
    };
    dispatch(
        &run.fixture.manager,
        &mut run.hooks,
        &mut run.emitter,
        &request,
    )
    .expect("the repair dispatches")
}

fn unmerged_entries(worktree: &Path) -> usize {
    git(worktree, &["ls-files", "--unmerged"]).lines().count()
}

fn index_is_clean(worktree: &Path) -> bool {
    crate::workspace_manager::fixture::git_out(worktree, &["diff", "--cached", "--quiet"])
        .status
        .success()
}

/// The checkout the worker is handed, read from disk: every path the index
/// names, with the bytes its file holds. Never `write-tree`, which reads the
/// index and not the files — PR #249's refusals review kept the index right
/// and overwrote the files (mutation M6), and every SHA oracle in this module
/// passed.
fn checkout_bytes(worktree: &Path) -> BTreeMap<String, Vec<u8>> {
    git(worktree, &["ls-files"])
        .lines()
        .map(|name| {
            let bytes = std::fs::read(worktree.join(name))
                .unwrap_or_else(|error| panic!("{name} is in the index and not on disk: {error}"));
            (name.to_owned(), bytes)
        })
        .collect()
}

/// What one pick of `source` onto `base` must leave on disk, derived from
/// the two commits and nothing the materialization wrote: `base`'s files,
/// with the paths `source` adds or changes read from `source`.
fn expected_checkout(
    run: &Run,
    base: &str,
    source: &str,
    changed_by_source: &[&str],
) -> BTreeMap<String, Vec<u8>> {
    let repo = &run.fixture.base;
    let show = |commit: &str, name: &str| {
        crate::workspace_manager::fixture::git_out(repo, &["show", &format!("{commit}:{name}")])
            .stdout
    };
    let mut expected: BTreeMap<String, Vec<u8>> =
        git(repo, &["ls-tree", "-r", "--name-only", base])
            .lines()
            .map(|name| (name.to_owned(), show(base, name)))
            .collect();
    for name in changed_by_source {
        expected.insert((*name).to_owned(), show(source, name));
    }
    expected
}

/// The worktree's files are exactly `expected`, and the index agrees with
/// them: the two reads that together pin what the worker sees.
fn assert_checkout_is(worktree: &Path, expected: &BTreeMap<String, Vec<u8>>, label: &str) {
    assert!(
        crate::workspace_manager::fixture::git_out(worktree, &["diff-files", "--quiet"])
            .status
            .success(),
        "{label}: the working tree differs from the index"
    );
    assert_eq!(
        &checkout_bytes(worktree),
        expected,
        "{label}: the bytes on disk are not what one pick of the source onto the base leaves"
    );
}

/// N real `cherry-pick --no-commit` children killed at spread points, every
/// residue classified and every worktree recovered to what one pick leaves.
///
/// **A completed pick is a control, not a sample.** A child the kill missed
/// — it had already exited — proves that recovery from the after phase
/// converges, and is verified as such, but it is evidence of no interruption.
/// PR #249's refusals review killed one child at spawn and let seven picks
/// finish (mutation M3): the floor of "eight classified samples and at least
/// one kill" accepted `killed=1/8, observed=[None, After ×7]` as the
/// advertised sampled-interruption evidence. So the populations are kept
/// apart: `SAMPLING_N` is the number of children that actually died by the
/// kill, collected over as many spawns as that takes (bounded), and at
/// least one of them must have died before the pick published its index —
/// a kill that landed after the publish is an interruption of nothing the
/// site registers. And at least one kill must have landed **while the pick
/// was writing** ([`KilledSample::while_writing`]): PR #249's adequacy
/// review killed every child at spawn and the floor above accepted eight
/// `None`s. The loop keeps sampling, within `MAX_SPAWNS`, until it has seen
/// one. That needs a kill that reaches git: on Windows `git` on the `PATH`
/// is Git for Windows' `cmd\git.exe`, a launcher that starts the real git as
/// its own child and waits, and the winguest lane at `56ea88c9` recorded 30
/// kills of it in 32 spawns — ten `None`, twenty `After` with `MERGE_MSG` in
/// place, none between — so `KillableGitChild::spawn` runs the real binary
/// (`fixture::sampled_git`; `PR249-KILL-SAMPLER-WINDOWS-WRAPPER`).
///
/// The budget is `fixture::KillBudget`: the median of three probe picks
/// after a discarded warm-up, re-aimed inside every pick that completed
/// before its kill (sized against macOS slow-child observations).
///
/// From the ninth spawn on, while no kill so far has landed while the pick
/// was writing, the kill is not timed: it waits for the worktree's
/// `index.lock`, which git takes at the start of the pick, before it changes
/// anything (`KillableGitChild::run_until_exists`). The ladder alone cannot
/// promise such a kill on hosted macOS, where the pick writes for less time
/// than two picks differ by, so every fraction can miss the write. Nor on
/// Windows, where only a pick that finishes before its kill lengthens the
/// ladder, so once the ladder is short every kill lands before the first
/// write and nothing lengthens it again. The floor therefore shows that a
/// pick killed under way, with its own state left behind, was recovered. It
/// does not show that the ladder reached one, nor how far that pick had got.
#[test]
fn sampled_repair_materialization_child_kills_every_residue_classified_and_recovered() {
    use crate::workspace_manager::fixture::{KillBudget, KillableGitChild, died_by_kill, time_git};
    use crate::workspace_manager::{ResidueTarget, classify_object_residue};

    /// Children that must die by the kill.
    const SAMPLING_N: u32 = 8;
    /// Spawns allowed to collect them: a pick faster than every kill point
    /// fails here, loudly, rather than counting its completions.
    const MAX_SPAWNS: u32 = 8 * SAMPLING_N;
    /// A warm-up the budget discards, then the three it takes the median of.
    const PROBE_PICKS: usize = 4;

    let mut run = Run::started("sampled-materialization");
    let source = protected_candidate(&mut run);
    let head = run.fixture.head.clone();
    let argv = vec![
        "cherry-pick".to_owned(),
        "--no-commit".to_owned(),
        source.commit_sha.0.clone(),
    ];

    let probe_slot = task_slot(TaskKey(80), crate::topology::events::GenerationId(0));
    run.fixture
        .manager
        .write_intent(run.hooks.effects(), &probe_slot)
        .expect("probe intent");
    let probe = run
        .fixture
        .manager
        .add_worktree(run.hooks.effects(), &probe_slot, &head)
        .expect("probe worktree");
    let mut picks = Vec::with_capacity(PROBE_PICKS);
    for pick in 0..PROBE_PICKS {
        if pick > 0 {
            git(&probe, &["read-tree", "--reset", "-u", "HEAD"]);
        }
        picks.push(time_git(&probe, &argv));
    }
    let mut budget = KillBudget::probed(&picks);
    let expected_tree = git(&probe, &["write-tree"]);
    let expected_files = expected_checkout(&run, &head, &source.commit_sha.0, &["c.txt"]);
    assert_checkout_is(&probe, &expected_files, "probe");

    let mut kills = Vec::new();
    let mut completed_classes = Vec::new();
    let mut refusals = Vec::new();
    let mut timeline = Vec::new();
    let mut spawns = 0_u32;
    while (kills.len() < SAMPLING_N as usize || !kills.iter().any(KilledSample::while_writing))
        && spawns < MAX_SPAWNS
    {
        let sample = spawns;
        spawns += 1;
        let key = TaskKey(90 + sample);
        let slot = task_slot(key, crate::topology::events::GenerationId(0));
        run.fixture
            .manager
            .write_intent(run.hooks.effects(), &slot)
            .expect("sample intent");
        let worktree = run
            .fixture
            .manager
            .add_worktree(run.hooks.effects(), &slot, &head)
            .expect("sample worktree");

        let aim = budget.aim(sample % SAMPLING_N, SAMPLING_N);
        let index_lock = (sample >= SAMPLING_N && !kills.iter().any(KilledSample::while_writing))
            .then(|| {
                crate::workspace_manager::fixture::registration_of(&run.fixture.manager, &worktree)
                    .join("index.lock")
            });
        let mut child = KillableGitChild::spawn(&worktree, &argv);
        let ran = match &index_lock {
            Some(lock) => child.run_until_exists(lock),
            None => child.run_until(aim),
        };
        let running_at_kill = ran.is_none();
        let status = child.wait();
        let killed = died_by_kill(&status);
        assert!(
            killed || status.success(),
            "sample {sample}: the child ended {status:?}, which is neither the kill's signature \
             nor a completed pick"
        );
        if !killed {
            assert!(
                !running_at_kill || status.success(),
                "sample {sample}: the child was running when the kill fired and yet exited \
                 {status:?}"
            );
            // A completed pick measured the pick, and what is fed back is the
            // clock at which the parent established its exit: `ran`, the poll
            // that found it gone, or, when the kill attempt did not stop it —
            // it exited between the poll that found it running and the system
            // call, or the attempt failed and sent nothing — the clock once
            // `wait` had returned its status. The kill's own clock is neither
            // (the ultra reviews of `2d3fa9d1` and `8441c5fe`, finding 1 of
            // each).
            if let Some(clock) = ran.or(child.reaped()) {
                budget.completed(clock);
            }
        }
        let fired = child
            .fired()
            .map_or_else(|| "never".to_owned(), |fired| format!("{fired:?}"));
        let reaped = child
            .reaped()
            .map_or_else(|| "never".to_owned(), |reaped| format!("{reaped:?}"));

        let target = ResidueTarget::new(&run.fixture.base).at(&worktree);
        let class = match classify_object_residue(MATERIALIZE, &target) {
            Ok(class) => Some(class),
            Err(error) => {
                refusals.push(format!("sample {sample}: {error}"));
                None
            }
        };
        // Read before recovery clears it: a completed `--no-commit` pick
        // always leaves `MERGE_MSG` (R5), so its absence beside a published
        // index is a kill between the publish and the pick's last write.
        let merge_msg_written = git_dir(&worktree).join("MERGE_MSG").is_file();

        let open = OpenGeneration {
            key,
            generation: crate::topology::events::GenerationId(0),
            base: crate::topology::events::CommitSha(head.clone()),
            slot: slot.clone(),
            source: Some(source.clone()),
        };
        let resumed = resume_open_no_attempt(&run.fixture.manager, &mut run.hooks, &open)
            .unwrap_or_else(|error| {
                panic!("sample {sample}: the recovery did not converge: {error}")
            });
        assert_eq!(
            resumed.materialized,
            Some(crate::topology::events::Materialization::Clean),
            "sample {sample}: the materialization is reproduced after whatever the kill left"
        );
        assert_eq!(
            git(&worktree, &["write-tree"]),
            expected_tree,
            "sample {sample}: deterministically"
        );
        assert_checkout_is(&worktree, &expected_files, &format!("sample {sample}"));
        assert_eq!(
            classify_object_residue(MATERIALIZE, &target).expect("classified after recovery"),
            ObjectResidue::After,
            "sample {sample}: the recovered worktree's index references the merge objects"
        );
        run.fixture
            .manager
            .remove_worktree(run.hooks.effects(), &slot)
            .expect("scrub the sample");
        run.fixture
            .manager
            .remove_intent(run.hooks.effects(), &slot)
            .expect("scrub the sample intent");

        timeline.push(format!(
            "sample {sample}: {}, {}{}",
            match index_lock {
                Some(_) => "aimed at its index lock".to_owned(),
                None => format!("aimed at {aim:?}"),
            },
            match (ran, child.kill_error()) {
                (Some(ran), _) => format!("completed in {ran:?}"),
                (None, _) if killed => format!("killed, the kill returned at {fired}"),
                (None, None) => {
                    format!("outran the kill, which returned at {fired}; exited by {reaped}")
                }
                (None, Some(error)) => format!(
                    "outlived the kill, which failed at {fired} ({error}); exited by {reaped}"
                ),
            },
            class.map_or_else(|| ", refused".to_owned(), |class| format!(", {class:?}"))
        ));
        if let Some(class) = class {
            if killed {
                kills.push(KilledSample {
                    class,
                    merge_msg_written,
                });
            } else {
                completed_classes.push(class);
            }
        }
    }
    let schedule = format!(
        "the probe measured {:?} and the ladder followed {} completion(s): {timeline:?}",
        budget.probe(),
        budget.completions()
    );

    assert!(
        refusals.is_empty(),
        "the classifier refused {} of {spawns} samples: {refusals:?}",
        refusals.len()
    );
    let killed_classes: Vec<ObjectResidue> = kills.iter().map(|sample| sample.class).collect();
    assert!(
        kills.len() >= SAMPLING_N as usize,
        "{} children died by the kill in {spawns} spawns; {} picks completed before their kill \
         and are controls, not samples of an interruption: killed={kills:?}, \
         completed={completed_classes:?}; {schedule}",
        kills.len(),
        completed_classes.len()
    );
    assert!(
        completed_classes
            .iter()
            .all(|class| *class == ObjectResidue::After),
        "a pick that completed left its after phase and nothing else: {completed_classes:?}"
    );
    assert!(
        killed_classes
            .iter()
            .any(|class| *class != ObjectResidue::After),
        "every one of the {} kills landed after the index was published, so the sample \
         interrupted no materialization the site registers: {killed_classes:?}; {schedule}",
        kills.len()
    );
    assert!(
        kills.iter().any(KilledSample::while_writing),
        "none of the {} kills in {spawns} spawns landed while the pick was writing — each \
         found a child that had not begun (`None`, nothing written) or one that had finished \
         (`After` with `MERGE_MSG` in place) — so the sample interrupted no materialization \
         under way: {kills:?}; {schedule}",
        kills.len()
    );
}

/// One child the sampler killed: what it left, and whether it had finished.
#[derive(Debug, Clone, Copy)]
struct KilledSample {
    class: ObjectResidue,
    /// Whether `MERGE_MSG` was in place when the kill was observed — the last
    /// thing a completed `--no-commit` pick writes.
    merge_msg_written: bool,
}

impl KilledSample {
    /// Whether the kill landed while the pick was writing: after its first
    /// write (`index.lock`, so `Internal`) and before its last (`MERGE_MSG`).
    ///
    /// PR #249's adequacy review removed the sampler's delay so that every
    /// child was killed the instant it was spawned, and the floor "at least
    /// one kill before the index was published" accepted eight `None`s — kills
    /// that interrupted processes which had not started. A kill before the
    /// first write interrupted nothing; a kill after `MERGE_MSG` interrupted a
    /// pick that had finished; only one between them is the interruption of a
    /// materialization already under way that the sample is advertised as
    /// evidence of, and the loop keeps sampling, within `MAX_SPAWNS`, until it
    /// has seen one.
    fn while_writing(&self) -> bool {
        match self.class {
            ObjectResidue::Internal => true,
            ObjectResidue::After => !self.merge_msg_written,
            ObjectResidue::None => false,
        }
    }
}

/// The two kill points of `cherry-pick --no-commit` that lie *after* its index
/// write, pinned deterministically (the sampler above reaches them only when
/// its timing does). Measured on git 2.43: the index lock is released by
/// `write_locked_index` before `write_message` creates `MERGE_MSG.lock` and
/// renames it to `MERGE_MSG`, so a kill in between leaves a merged index with
/// no state file at all (K2), and a kill inside `write_message` leaves the
/// merged index plus the held `MERGE_MSG.lock` (K3). K3 is what the sampler
/// first found: `Worktree.Verify` read only the committed `MERGE_MSG`, passed
/// the worktree, and the re-run pick died on `could not lock 'MERGE_MSG'`.
#[test]
fn a_materialization_killed_after_its_index_write_converges_from_both_of_its_states() {
    use crate::topology::effects::ResidueElement;
    use crate::topology::events::Materialization;

    let mut run = Run::started("materialization-late-kills");
    let source = protected_candidate(&mut run);
    let repair = run.spawn_repair(ALPHA);
    let head = run.fixture.head.clone();
    let dispatched = dispatch_repair(&mut run, repair, 0, &head, &source);
    assert_eq!(dispatched.materialized, Some(Materialization::Clean));
    let open = dispatched.open_generation();
    let worktree = dispatched.worktree.clone();
    let dir = git_dir(&worktree);
    let expected_tree = git(&worktree, &["write-tree"]);
    let expected_files = expected_checkout(&run, &head, &source.commit_sha.0, &["c.txt"]);
    assert_checkout_is(&worktree, &expected_files, "the first pick");
    assert!(
        !dir.join("MERGE_MSG").exists() && !dir.join("AUTO_MERGE").exists(),
        "the funnel cleared the pick's state files once the pick had ended"
    );

    // K3: the message's lock held, the message itself not yet in place.
    write_file(&dir.join("MERGE_MSG.lock"), b"side\n");
    let resumed = resume_open_no_attempt(&run.fixture.manager, &mut run.hooks, &open)
        .expect("a held MERGE_MSG.lock is recovered from");
    assert_eq!(
        resumed.reuse,
        Reuse::Recreated {
            failure: crate::workspace_manager::VerifyFailure::Residue(ResidueElement::MergeMsg)
        },
        "the held lock is read as the message's residue and the worktree is recreated"
    );
    assert_eq!(resumed.materialized, Some(Materialization::Clean));
    assert_eq!(git(&worktree, &["write-tree"]), expected_tree);
    assert_checkout_is(&worktree, &expected_files, "K3");
    assert!(
        !git_dir(&worktree).join("MERGE_MSG.lock").exists(),
        "a recreated worktree has a fresh git dir"
    );

    // K2: the index written and released, no state file — which, since the
    // funnel clears the state files itself, is also the completed after phase.
    // The packet's quiescence rule (HEAD at base, index unlocked, no
    // cherry-pick state) is satisfied, so the worktree is reused as it stands;
    // the funnel restores the base's tree before it picks again, so the
    // re-run is one pick onto the base, reporting the same observation and
    // producing the same tree (a pick onto the merged index is not a no-op:
    // `a_continuation_after_a_completed_pick_hands_the_worker_the_tree_one_pick_produces`).
    let dir = git_dir(&worktree);
    remove_file(&dir.join("MERGE_MSG"));
    remove_file(&dir.join("AUTO_MERGE"));
    assert!(
        !index_is_clean(&worktree),
        "the merged index is the state under test"
    );
    let resumed = resume_open_no_attempt(&run.fixture.manager, &mut run.hooks, &open)
        .expect("a merged index with no state file is recovered from");
    assert_eq!(resumed.reuse, Reuse::Verified);
    assert_eq!(resumed.materialized, Some(Materialization::Clean));
    assert_eq!(git(&worktree, &["write-tree"]), expected_tree);
    assert_checkout_is(&worktree, &expected_files, "K2");

    // K2 for a conflicting source: the unmerged entries are the state.
    let conflicting = run.commit_with(&head, "c.txt", "not the side's content\n", "c-other");
    // Rooted at BETA: the scaffold's repair display ids are per root.
    let conflict_key = run.spawn_repair(BETA);
    let conflicted = dispatch_repair(&mut run, conflict_key, 0, &conflicting, &source);
    assert_eq!(conflicted.materialized, Some(Materialization::Conflict));
    let conflicted_open = conflicted.open_generation();
    let dir = git_dir(&conflicted.worktree);
    let unmerged_before = unmerged_entries(&conflicted.worktree);
    assert!(unmerged_before > 0, "the conflict left unmerged entries");
    assert!(
        !dir.join("MERGE_MSG").exists(),
        "a conflicting pick's state files are cleared too"
    );
    let resumed = resume_open_no_attempt(&run.fixture.manager, &mut run.hooks, &conflicted_open)
        .expect("an unmerged index with no state file is recovered from");
    assert_eq!(resumed.reuse, Reuse::Verified);
    assert_eq!(
        resumed.materialized,
        Some(Materialization::Conflict),
        "the restore clears the unmerged index and the re-run pick conflicts again"
    );
    assert_eq!(
        unmerged_entries(&conflicted.worktree),
        unmerged_before,
        "and the unmerged entries the worker is to resolve are exactly the ones it left"
    );
    run.replay_twice_equal();
}

#[cfg(test)]
mod open_generations;
#[cfg(test)]
mod repair_materialization;
#[cfg(test)]
mod worktree_and_closure;
