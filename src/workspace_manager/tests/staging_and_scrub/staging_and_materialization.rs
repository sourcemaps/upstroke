#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_t_rr1_the_repair_pick_neither_replays_nor_records_a_rerere_resolution() {
    let fixture = Fixture::created("rerere-repair");
    let recorded = record_a_resolution(&fixture);
    let slot = fixture.task("alpha", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("intent");
    let path = fixture
        .manager
        .add_worktree(&mut NoHooks, &slot, &recorded.main)
        .expect("the repair slot at main");
    let before = tree_bytes(&recorded.rr_cache);
    let materialized = fixture
        .manager
        .repair_materialize(&mut NoHooks, &slot, &recorded.side)
        .expect("the pick runs");
    assert_eq!(
        materialized,
        Materialized::Conflict,
        "Git's own conflict, unresolved"
    );
    let content = fs::read_to_string(path.join("r.txt")).expect("the conflicted file");
    assert!(
        content.contains("<<<<<<<") && !content.contains("line 5 resolved"),
        "Git's markers, not the user's recorded resolution: {content}"
    );
    assert_eq!(
        tree_bytes(&recorded.rr_cache),
        before,
        "rr-cache is untouched"
    );
    assert!(
        !slot_git_dir(&fixture, &slot).join("MERGE_RR").exists(),
        "and the slot's git dir has no MERGE_RR"
    );
}

pub(super) fn run_t_rr2_the_proposal_pick_neither_replays_nor_records_a_rerere_resolution() {
    let fixture = Fixture::created("rerere-proposal");
    let recorded = record_a_resolution(&fixture);
    let slot = Slot::Staging { sequence: 1 };
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("intent");
    let path = fixture
        .manager
        .add_worktree(&mut NoHooks, &slot, &recorded.main)
        .expect("the staging slot at main");
    let before = tree_bytes(&recorded.rr_cache);
    fixture
        .manager
        .proposal_cherry_pick(&mut NoHooks, &slot, &recorded.side)
        .expect_err("the pick conflicts");
    assert!(
        matches!(
            fixture
                .manager
                .proposal_state(&slot, &recorded.main, &recorded.side)
                .expect("the state the pick left"),
            ProposalState::Conflict { .. }
        ),
        "the proposal reads Git's conflict, not a resolution staged behind it"
    );
    let content = fs::read_to_string(path.join("r.txt")).expect("the conflicted file");
    assert!(
        content.contains("<<<<<<<") && !content.contains("line 5 resolved"),
        "{content}"
    );
    assert_eq!(
        tree_bytes(&recorded.rr_cache),
        before,
        "rr-cache is untouched"
    );
    assert!(!slot_git_dir(&fixture, &slot).join("MERGE_RR").exists());
}

pub(super) fn run_a_staging_conflict_in_a_whole_registration_is_classified_as_the_conflict() {
    let fixture = Fixture::created("f-cls-whole");
    let (staging, _, _, head, picked) = a_conflicted_staging_pick_on_an_empty_head(&fixture);
    match fixture.manager.proposal_state(&staging, &head, &picked) {
        Ok(ProposalState::Conflict { paths }) => {
            assert!(format!("{paths:?}").contains("a.txt"), "{paths:?}");
        }
        other => panic!("the genuine conflict: {other:?}"),
    }
}

pub(super) fn run_a_candidate_diff_failing_in_a_whole_registration_stays_a_git_error() {
    let fixture = Fixture::created("f-diff-whole");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let absent = "0123456789abcdef0123456789abcdef01234567";
    match fixture.manager.candidate_diff(&slot, &fixture.seed, absent) {
        Err(UpstrokeError::Git { .. }) => {}
        other => panic!("the Git error, unrefused: {other:?}"),
    }
}

pub(super) fn run_a_materializations_own_git_error_in_a_whole_registration_stays_a_git_error() {
    let fixture = Fixture::created("f-ownerr-whole");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    match fixture.manager.repair_materialize(
        &mut NoHooks,
        &slot,
        "0123456789abcdef0123456789abcdef01234567",
    ) {
        Err(UpstrokeError::Git { message }) => {
            assert!(message.contains("left no unmerged entry"), "{message}");
        }
        other => panic!("the function's own Git error: {other:?}"),
    }
}

pub(super) fn run_a_materialization_in_a_whole_registration_observes_conflict_empty_and_clean() {
    let fixture = Fixture::created("f-materialize-whole");
    let ours = commit_changing_a(&fixture, &fixture.seed, "ours\n", "ours");
    let theirs = commit_changing_a(&fixture, &fixture.seed, "theirs\n", "theirs");
    let (conflict, _, _) = task_slot_at(&fixture, "conflict", &ours);
    assert_eq!(
        fixture
            .manager
            .repair_materialize(&mut NoHooks, &conflict, &theirs)
            .expect("the conflict is a result"),
        Materialized::Conflict
    );
    let (present, _, _) = task_slot_at(&fixture, "present", &fixture.side.clone());
    assert_eq!(
        fixture
            .manager
            .repair_materialize(&mut NoHooks, &present, &fixture.side)
            .expect("an already-present change"),
        Materialized::Empty
    );
    let empty = git(
        &fixture.base,
        &["hash-object", "-t", "tree", "-w", "/dev/null"],
    );
    let head = git(
        &fixture.base,
        &[
            "commit-tree",
            &empty,
            "-p",
            &fixture.seed,
            "-m",
            "an empty head",
        ],
    );
    let (applies, _, _) = task_slot_at(&fixture, "applies", &head);
    assert_eq!(
        fixture
            .manager
            .repair_materialize(&mut NoHooks, &applies, &fixture.side)
            .expect("a change that applies"),
        Materialized::Clean
    );
}
