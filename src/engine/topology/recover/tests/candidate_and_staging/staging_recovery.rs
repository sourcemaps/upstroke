#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;
use super::EffectKilledAt;

pub(in super::super) fn run_a_resume_over_a_stale_queued_candidate_with_nothing_staged_takes_the_staging_path_and_publishes_the_proposal()
 {
    let tag = "stale-nothing-staged";
    let fixture = Fixture::build(
        tag,
        Damage {
            two_tasks: true,
            ..Damage::default()
        },
    );
    the_runs_first_resume_by_an_incarnation_that_then_dies(&fixture, tag);
    let (_planted, head) = plant_stale_queued_candidate(&fixture);
    prune_the_planted_candidate_pins(&fixture, &[ALPHA, BETA], tag);
    assert_the_creation_prefix_is_complete(&fixture, tag);
    assert!(
        fixture.manager().intents().expect("intents").is_empty(),
        "{tag}: the durable prefix stages nothing: no staging intent, no staging worktree"
    );
    assert_eq!(
        ref_target(
            &fixture,
            crate::engine::topology::integrate::prepared_pin_ref(
                RUN_ID,
                crate::topology::events::SequenceId(1)
            )
            .as_str()
        ),
        None,
        "{tag}: and no prepared pin for the next sequence"
    );
    assert_eq!(merged_sequences(&fixture), vec![0], "{tag}");

    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed));
    let driven = drive_hooked(&fixture, &DriveSeams::default(), 1, &mut hooks);
    drop(hooks);
    assert_no_repair_of_the_creation_prefix(&observed, tag);
    for (site, phase) in [
        (
            EffectSiteId::Worktree(WorktreeSite::WriteStagingIntent),
            HookPhase::Before,
        ),
        (
            EffectSiteId::Worktree(WorktreeSite::WriteStagingIntent),
            HookPhase::After,
        ),
        (
            EffectSiteId::Worktree(WorktreeSite::AddStaging),
            HookPhase::After,
        ),
        (
            EffectSiteId::Object(ObjectSite::ProposalCherryPick),
            HookPhase::After,
        ),
        (EffectSiteId::Ref(RefSite::PinPrepared), HookPhase::After),
    ] {
        assert!(
            observed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .observed(site, phase),
            "{tag}: the resumed step takes the staging path through `{site}` ({phase})"
        );
    }
    assert_the_candidate_integrates_under_the_next_sequence_on_the_moved_head(
        &fixture, &driven, &head, tag,
    );
}

pub(in super::super) fn run_a_clean_staging_worktree_left_at_the_integration_head_is_reclaimed_and_the_candidate_integrates()
 {
    let tag = "clean-staging-left";
    let fixture = Fixture::build(
        tag,
        Damage {
            two_tasks: true,
            ..Damage::default()
        },
    );
    the_runs_first_resume_by_an_incarnation_that_then_dies(&fixture, tag);
    let (_planted, head) = plant_stale_queued_candidate(&fixture);
    prune_the_planted_candidate_pins(&fixture, &[ALPHA, BETA], tag);
    let staging = plant_staging_worktree(&fixture, 1, head.as_str());
    assert_the_creation_prefix_is_complete(&fixture, tag);
    let site = EffectSiteId::Object(ObjectSite::ProposalCherryPick);
    let target = crate::workspace_manager::ResidueTarget::new(&fixture.repo_root)
        .at(&staging)
        .from_base(head.as_str());
    assert_eq!(
        crate::workspace_manager::classify_object_residue(site, &target).expect("classified"),
        crate::topology::effects::ObjectResidue::None,
        "{tag}: the staging worktree stands at the integration head with nothing cherry-picked \
         into it: `Worktree.AddStaging`'s after phase, `{site}`'s before phase"
    );

    let recovery = harness();
    let (_, handle) = resume_with_real_refs(&fixture, &recovery)
        .expect("the resume reclaims the clean staging worktree rather than refusing");
    assert_no_repair_of_the_creation_prefix(&recovery, tag);
    assert_staging_residue_reclaimed(&fixture, &staging, &handle);
    drop(handle);

    let driven = drive(&fixture, &DriveSeams::default(), 1);
    assert_the_candidate_integrates_under_the_next_sequence_on_the_moved_head(
        &fixture, &driven, &head, tag,
    );
}

pub(in super::super) fn run_staging_path_kill_child() {
    let root = PathBuf::from(
        crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_ROOT")
            .expect("the parent names the fixture root"),
    );
    let at = match crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_COORDINATE")
        .expect("the parent names the coordinate")
        .as_str()
    {
        "before-prepared-pin" => (EffectSiteId::Ref(RefSite::PinPrepared), HookPhase::Before),
        "after-staging-intent" => (
            EffectSiteId::Worktree(WorktreeSite::WriteStagingIntent),
            HookPhase::After,
        ),
        "before-staging-add" => (
            EffectSiteId::Worktree(WorktreeSite::AddStaging),
            HookPhase::Before,
        ),
        "after-prepared-pin" => (EffectSiteId::Ref(RefSite::PinPrepared), HookPhase::After),
        other => panic!("`{other}` is not a coordinate of the staging path"),
    };
    let fixture = Fixture::adopted_by_a_kill_child(root, plan_with(true));
    let mut hooks = EffectKilledAt::new(&harness(), at);
    let driven = drive_hooked(&fixture, &DriveSeams::default(), 1, &mut hooks);
    panic!(
        "the kill at `{}` ({}) did not take this process: {:?}",
        at.0,
        at.1,
        driven
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
    );
}

pub(in super::super) fn run_a_kill_before_the_proposals_pin_leaves_a_picked_staging_worktree_the_next_resume_reclaims_and_the_candidate_integrates()
 {
    use crate::engine::topology::scaffold::KILL_CHILD_BOUND;
    use crate::workspace_manager::fixture::{died_by_abort, git, run_kill_child_within};

    let tag = "kill-before-prepared-pin";
    let fixture = Fixture::build(
        tag,
        Damage {
            two_tasks: true,
            ..Damage::default()
        },
    );
    let (_planted, head) = plant_stale_queued_candidate(&fixture);
    let planted = durable_kinds(&fixture).len();
    let Some(status) = run_kill_child_within(
        STAGING_PATH_KILL_CHILD,
        &[
            ("UPSTROKE_TEST_KILL_ROOT", fixture.root.as_os_str()),
            (
                "UPSTROKE_TEST_KILL_COORDINATE",
                std::ffi::OsStr::new("before-prepared-pin"),
            ),
        ],
        KILL_CHILD_BOUND,
    ) else {
        panic!(
            "{tag}: the kill child armed before the proposal's pin did not end within \
             {KILL_CHILD_BOUND:?}, and was killed and reaped"
        );
    };
    assert!(
        died_by_abort(&status),
        "{tag}: the child did not die by the kill before the proposal's pin: {status:?}"
    );
    assert_eq!(
        kinds_after(&fixture, planted),
        vec!["run_resumed"],
        "{tag}: the staging path records nothing before its pin"
    );
    let manager = fixture.manager();
    let slot =
        crate::engine::topology::integrate::staging_slot(crate::topology::events::SequenceId(1));
    let staging = manager.slot_path(&slot);
    assert!(
        staging.is_dir() && manager.intents().expect("intents").contains(&slot),
        "{tag}: R10: the staging worktree and its intent stand"
    );
    let proposal = git(&staging, &["rev-parse", "HEAD"]);
    assert_eq!(
        git(&fixture.repo_root, &["rev-parse", &format!("{proposal}^")]),
        head.0,
        "{tag}: the pick completed: the staging worktree's head is the proposal on the moved head"
    );
    assert_eq!(
        ref_target(
            &fixture,
            crate::engine::topology::integrate::prepared_pin_ref(
                RUN_ID,
                crate::topology::events::SequenceId(1)
            )
            .as_str()
        ),
        None,
        "{tag}: and no prepared pin names it"
    );
    assert!(
        !rundir::is_running(&fixture.public()),
        "{tag}: the run lock went with the dead process"
    );

    let (_, handle) = resume_with_real_refs(&fixture, &harness())
        .expect("the resume reclaims the picked staging worktree rather than refusing");
    assert_staging_residue_reclaimed(&fixture, &staging, &handle);
    drop(handle);
    assert!(
        crate::workspace_manager::unreachable_objects(&fixture.repo_root)
            .expect("fsck")
            .contains(&proposal),
        "{tag}: the unpinned proposal commit is left to Git"
    );

    let driven = drive(&fixture, &DriveSeams::default(), 1);
    assert_the_candidate_integrates_under_the_next_sequence_on_the_moved_head(
        &fixture, &driven, &head, tag,
    );
}

fn remove_packed_refs_lock_residue(git_dir: &Path) -> Option<PathBuf> {
    let packed = git_dir.join("packed-refs.lock");
    packed.exists().then(|| {
        crate::workspace_manager::fixture::remove_file(&packed);
        packed
    })
}

fn child_outran_the_kill(status: &std::process::ExitStatus) -> bool {
    status.success()
}

pub(in super::super) fn run_sampled_cherry_pick_child_kills_every_residue_classified_and_recovered()
{
    use crate::workspace_manager::fixture::{KillBudget, KillableGitChild, died_by_kill, time_git};

    const SAMPLING_N: u32 = 8;
    /// One bounded retry: when the first `SAMPLING_N` all completed before
    /// their kill, `SAMPLING_N` more are sampled before the refusal below
    /// fires, and their kills are not aimed by the ladder that has just
    /// missed `SAMPLING_N` times: while none has landed while the pick was
    /// writing, each waits for the pick's index lock, which git takes at the
    /// start of the pick, before it changes anything
    /// (`KillableGitChild::run_until_exists`).
    const MAX_SPAWNS: u32 = 2 * SAMPLING_N;
    /// A warm-up the budget discards, then the three it takes the median of.
    const PROBE_PICKS: usize = 4;
    let site = EffectSiteId::Object(ObjectSite::ProposalCherryPick);

    let two_tasks = || Damage {
        two_tasks: true,
        ..Damage::default()
    };
    let mut budget = {
        let probe = Fixture::build("sample-probe", two_tasks());
        let (planted, head) = plant_stale_queued_candidate(&probe);
        let staging = plant_staging_worktree(&probe, 1, head.as_str());
        let argv = vec!["cherry-pick".to_owned(), planted.commit.0.clone()];
        let mut picks = Vec::with_capacity(PROBE_PICKS);
        for _ in 0..PROBE_PICKS {
            picks.push(time_git(&staging, &argv));
            crate::workspace_manager::fixture::git(
                &staging,
                &["reset", "-q", "--hard", head.as_str()],
            );
        }
        KillBudget::probed(&picks)
    };

    let mut observed = Vec::new();
    let mut refusals = Vec::new();
    let mut timeline = Vec::new();
    let mut killed_while_running = 0_u32;
    // Kills that found the pick's own state — its index lock, its sequencer
    // state, an object written and not yet published (`Internal`): a kill
    // after the pick's first write and before its publish, inside a pick
    // under way, which is what a sample is advertised as evidence of. A
    // kill that found nothing written (`None`) interrupted a child that had
    // not begun, and one that found the commit published (`After`) a pick
    // that had finished; both are kills, and the ultra reviews of
    // `2d3fa9d1` and `8441c5fe` each passed this test on seven of the
    // first kind alone.
    let mut killed_while_writing = 0_u32;
    let mut spawns = 0_u32;
    let mut planned = SAMPLING_N;
    while spawns < planned {
        let run = spawns;
        spawns += 1;
        let fixture = Fixture::build(&format!("sample-{run}"), two_tasks());
        let (planted, head) = plant_stale_queued_candidate(&fixture);
        let staging = plant_staging_worktree(&fixture, 1, head.as_str());

        let aim = budget.aim(run % SAMPLING_N, SAMPLING_N);
        let index_lock = (run >= SAMPLING_N && killed_while_writing == 0).then(|| {
            let git_file = std::fs::read_to_string(staging.join(".git"))
                .expect("the staging worktree's .git file");
            let git_dir = git_file
                .trim()
                .strip_prefix("gitdir: ")
                .expect("the .git file names the worktree's git dir");
            staging.join(git_dir).join("index.lock")
        });
        let mut child = KillableGitChild::spawn(
            &staging,
            &["cherry-pick".to_owned(), planted.commit.0.clone()],
        );
        let ran = match &index_lock {
            Some(lock) => child.run_until_exists(lock),
            None => child.run_until(aim),
        };
        let running_at_kill = ran.is_none();
        let status = child.wait();
        let died_by_kill = died_by_kill(&status);
        assert!(
            died_by_kill || status.success(),
            "run {run}: the child ended {status:?}, which is neither the kill's signature nor \
             a completed pick; the sample says nothing about a kill"
        );
        if died_by_kill {
            killed_while_running += 1;
        } else {
            assert!(
                !running_at_kill || child_outran_the_kill(&status),
                "run {run}: the child was running when the kill fired and yet exited \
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
        timeline.push(format!(
            "run {run}: {}, {}",
            match index_lock {
                Some(_) => "aimed at its index lock".to_owned(),
                None => format!("aimed at {aim:?}"),
            },
            match (ran, child.kill_error()) {
                (Some(ran), _) => format!("completed in {ran:?}"),
                (None, _) if died_by_kill => format!("killed, the kill returned at {fired}"),
                (None, None) => {
                    format!("outran the kill, which returned at {fired}; exited by {reaped}")
                }
                (None, Some(error)) => format!(
                    "outlived the kill, which failed at {fired} ({error}); exited by {reaped}"
                ),
            }
        ));
        let _ = remove_packed_refs_lock_residue(&fixture.git_dir);

        let target = crate::workspace_manager::ResidueTarget::new(&fixture.repo_root)
            .at(&staging)
            .from_base(head.as_str());
        match crate::workspace_manager::classify_object_residue(site, &target) {
            Ok(class) => {
                if died_by_kill && class == crate::topology::effects::ObjectResidue::Internal {
                    killed_while_writing += 1;
                }
                observed.push((class, status));
            }
            Err(error) => refusals.push(format!("run {run}: {error}")),
        }

        let (_, handle) = resume_with_real_refs(&fixture, &harness())
            .unwrap_or_else(|error| panic!("run {run}: the resume did not converge: {error}"));
        assert_staging_residue_reclaimed(&fixture, &staging, &handle);
        drop(handle);
        let driven = drive(&fixture, &DriveSeams::default(), 1);
        assert!(
            matches!(
                driven.progress.first(),
                Some(Ok(Progress::Integrated {
                    key: ALPHA,
                    sequence: crate::topology::events::SequenceId(1),
                    ..
                }))
            ),
            "run {run}: the candidate integrates after the reclaim under sequence 1: {:?}",
            driven.progress
        );

        // The first batch is in. When no kill in it landed inside a writing
        // pick — every child completed before its kill, or every kill found
        // a child that had not begun or one that had finished — a whole
        // second batch is sampled, as the T-ATTEMPT sibling's is, not a
        // second batch cut short at its first kill, which made one
        // earliest-rung kill the evidence of eight. Its kills wait for the
        // pick's index lock, not a rung of the ladder that has just missed
        // eight times, until one of them lands while the pick is writing.
        if spawns == SAMPLING_N && killed_while_writing == 0 {
            planned = MAX_SPAWNS;
        }
    }

    assert!(
        refusals.is_empty(),
        "the classifier refused {} of {spawns} samples: {refusals:?}",
        refusals.len()
    );
    assert_eq!(
        observed.len(),
        spawns as usize,
        "every sample was classified into one of the site's classes and recovered"
    );
    assert!(
        killed_while_running >= 1,
        "no sample died by the kill: the ladder is aimed at fractions of the probe's median pick \
         and re-aimed inside every pick that completed before its kill, and when the first \
         {SAMPLING_N} samples all completed, {SAMPLING_N} more were sampled whose kills waited \
         for the pick's index lock, so a kill that reaches a running child cannot leave it exit 0, and a run in \
         which every child exited cleanly is a run in which nothing was killed — the evidence of \
         {spawns} samples was of completed picks, not of kills: {observed:?}; the probe measured \
         {:?}, and the ladder followed {} completion(s): {timeline:?}",
        budget.probe(),
        budget.completions()
    );
    assert!(
        killed_while_writing >= 1,
        "none of the {killed_while_running} kills in {spawns} spawns landed while the pick was \
         writing — each found a child that had not begun (`None`, nothing written) or one \
         that had published its commit (`After`) — so the sample interrupted no pick under \
         way: {observed:?}; the probe measured {:?}, and the ladder followed {} \
         completion(s): {timeline:?}",
        budget.probe(),
        budget.completions()
    );
}
