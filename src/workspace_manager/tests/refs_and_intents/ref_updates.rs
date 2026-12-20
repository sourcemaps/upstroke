#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_a_symbolic_ref_is_refused_without_touching_the_victim() {
    let fixture = Fixture::created("symbolic-ref");
    git(
        &fixture.base,
        &["symbolic-ref", "refs/upstroke/sym", "refs/heads/main"],
    );
    let before = git(&fixture.base, &["rev-parse", "refs/heads/main"]);

    for attempt in [
        fixture.manager.create_ref_zero_old(
            &mut NoHooks,
            RefSite::CreateCandidates,
            "refs/upstroke/sym",
            &fixture.head,
        ),
        fixture.manager.delete_ref_expected_old(
            &mut NoHooks,
            RefSite::DeleteCandidatesRef,
            "refs/upstroke/sym",
            &fixture.head,
        ),
        // The CAS arm, which `ref_rules` names beside the other two and
        // which this loop did not drive. `--no-deref` on all three
        // invocations is unreachable defence in depth *because* this guard
        // runs first, so the guard is the thing that has to be complete —
        // and it was covering two of the three primitives it protects.
        fixture.manager.compare_and_swap_ref(
            &mut NoHooks,
            RefSite::CompareAndSwapIntegration,
            "refs/upstroke/sym",
            &fixture.head,
            &fixture.seed,
        ),
    ] {
        let message = refusal_of(&attempt.expect_err("a symbolic ref refuses"));
        assert!(
            message.contains("symbolic ref") && message.contains("INV-17"),
            "the refusal must name its reason: {message}"
        );
    }
    assert_eq!(
        git(&fixture.base, &["rev-parse", "refs/heads/main"]),
        before,
        "and the victim is untouched"
    );
    assert_eq!(
        git(&fixture.base, &["symbolic-ref", "refs/upstroke/sym"]),
        "refs/heads/main",
        "and the symbolic ref itself is untouched"
    );
}

pub(super) fn run_a_checked_out_ref_is_refused_before_any_publication() {
    let fixture = Fixture::created("checked-out");
    let message = refusal_of(
        &fixture
            .manager
            .assert_publishable("refs/heads/main")
            .expect_err("a checked-out ref refuses"),
    );
    assert!(
        message.contains("checked out in the worktree"),
        "the refusal must name its reason: {message}"
    );
    fixture
        .manager
        .assert_publishable("refs/heads/upstroke/run-1")
        .expect("a ref no worktree has checked out is publishable");
}

pub(super) fn run_a_compare_and_swap_refuses_a_ref_substituted_since_the_caller_recorded_it() {
    let fixture = Fixture::created("cas-substituted");
    let name = "refs/upstroke/runs/run-1/integration";
    fixture
        .manager
        .create_ref_zero_old(
            &mut NoHooks,
            RefSite::CreateIntegration,
            name,
            &fixture.head,
        )
        .expect("create");
    // What the caller recorded, before anyone else touched the ref.
    let recorded = fixture.head.clone();

    // A third value, from a writer this caller never saw.
    git(&fixture.base, &["update-ref", name, &fixture.side]);
    assert_eq!(
        fixture.manager.direct_ref_target(name).expect("read"),
        Some(fixture.side.clone()),
        "the ref really was substituted"
    );
    assert_ne!(recorded, fixture.side);

    let error = fixture
        .manager
        .compare_and_swap_ref(
            &mut NoHooks,
            RefSite::CompareAndSwapIntegration,
            name,
            &recorded,
            &fixture.seed,
        )
        .expect_err("a substituted ref refuses the swap");
    assert_eq!(
        fixture.manager.direct_ref_target(name).expect("read"),
        Some(fixture.side.clone()),
        "and the other writer's value is untouched: {error}"
    );

    // The same swap against the true current value succeeds, so the
    // refusal above is about the substitution and not about the primitive.
    fixture
        .manager
        .compare_and_swap_ref(
            &mut NoHooks,
            RefSite::CompareAndSwapIntegration,
            name,
            &fixture.side,
            &fixture.seed,
        )
        .expect("expected-old matching the current value swaps");
    assert_eq!(
        fixture.manager.direct_ref_target(name).expect("read"),
        Some(fixture.seed.clone())
    );
}

pub(super) fn run_a_symbolic_ref_that_resolves_to_the_expected_object_is_still_refused() {
    let fixture = Fixture::created("symbolic-reader");
    let direct = "refs/upstroke/runs/run-1/candidates/kalpha/1";
    let symbolic = "refs/upstroke/runs/run-1/integration";
    fixture
        .manager
        .create_ref_zero_old(
            &mut NoHooks,
            RefSite::CreateCandidates,
            direct,
            &fixture.head,
        )
        .expect("create the direct ref");
    git(&fixture.base, &["symbolic-ref", symbolic, direct]);
    assert_eq!(
        git(&fixture.base, &["rev-parse", "--verify", symbolic]),
        fixture.head,
        "dereferencing yields exactly the object a caller expects, which is what              makes this the hiding case"
    );

    let error = refusal_of(
        &fixture
            .manager
            .direct_ref_target(symbolic)
            .expect_err("a symbolic ref is not a direct one, whatever it resolves to"),
    );
    assert!(
        error.contains("symbolic"),
        "the refusal must name its reason: {error}"
    );
    // And the direct ref beside it still reads back, so the reader has not
    // simply stopped working.
    assert_eq!(
        fixture.manager.direct_ref_target(direct).expect("read"),
        Some(fixture.head.clone())
    );
}

pub(super) fn run_refs_are_created_zero_old_and_moved_or_deleted_only_expected_old() {
    let fixture = Fixture::created("ref-rules");
    let name = "refs/upstroke/runs/run-1/candidates/kalpha/1";
    fixture
        .manager
        .create_ref_zero_old(&mut NoHooks, RefSite::CreateCandidates, name, &fixture.head)
        .expect("zero-old creation");
    assert_eq!(
        fixture
            .manager
            .direct_ref_target(name)
            .expect("read the ref"),
        Some(fixture.head.clone())
    );

    fixture
        .manager
        .create_ref_zero_old(&mut NoHooks, RefSite::CreateCandidates, name, &fixture.seed)
        .expect_err("zero-old refuses a ref that already exists");
    assert_eq!(
        fixture.manager.direct_ref_target(name).expect("read"),
        Some(fixture.head.clone()),
        "and leaves it where it was"
    );

    fixture
        .manager
        .delete_ref_expected_old(
            &mut NoHooks,
            RefSite::DeleteCandidatesRef,
            name,
            &fixture.seed,
        )
        .expect_err("a wrong expected-old refuses");
    assert_eq!(
        fixture.manager.direct_ref_target(name).expect("read"),
        Some(fixture.head.clone()),
        "and leaves it where it was"
    );

    fixture
        .manager
        .delete_ref_expected_old(
            &mut NoHooks,
            RefSite::DeleteCandidatesRef,
            name,
            &fixture.head,
        )
        .expect("the right expected-old deletes");
    assert_eq!(fixture.manager.direct_ref_target(name).expect("read"), None);
}

pub(super) fn run_the_null_object_id_is_never_an_expected_old_value() {
    let fixture = Fixture::created("null-old");
    let name = "refs/upstroke/runs/run-1/candidate-prepared/kalpha/1";
    fixture
        .manager
        .create_ref_zero_old(
            &mut NoHooks,
            RefSite::PinCandidatePrepared,
            name,
            &fixture.head,
        )
        .expect("pin");

    for null in ["0".repeat(40), "0".repeat(64)] {
        let message = refusal_of(
            &fixture
                .manager
                .delete_ref_expected_old(&mut NoHooks, RefSite::DeleteCandidatePin, name, &null)
                .expect_err("the null expected-old refuses"),
        );
        assert!(
            message.contains("null object id") && message.contains("INV-17"),
            "the refusal must name its reason: {message}"
        );
    }
    assert_eq!(
        fixture.manager.direct_ref_target(name).expect("read"),
        Some(fixture.head.clone()),
        "and the pin is still there"
    );

    // The measurement this refusal is derived from: raw Git really does
    // delete on the null id, so the refusal is guarding a live hazard and
    // not a hypothetical one.
    let raw = git_out(
        &fixture.base,
        &["update-ref", "--no-deref", "-d", name, &"0".repeat(40)],
    );
    assert!(
        raw.status.success()
            && fixture
                .manager
                .direct_ref_target(name)
                .expect("read")
                .is_none(),
        "raw `git update-ref -d <ref> 0{{40}}` deletes unconditionally; that is why the \
             primitive refuses it"
    );
}

pub(super) fn run_the_null_object_id_is_never_a_new_value_through_create_or_compare_and_swap() {
    for fixture in [
        Fixture::created("null-new-sha1"),
        Fixture::created_sha256("null-new-sha256"),
    ] {
        null_new_value_refuses_and_raw_git_would_not(&fixture);
    }
}

pub(super) fn run_a_malformed_object_id_never_reaches_the_ref_command() {
    let fixture = Fixture::created("malformed-oid");
    for hostile in ["--delete", "", "refs/heads/main", "zzzz", &"a".repeat(39)] {
        let message = refusal_of(
            &fixture
                .manager
                .create_ref_zero_old(
                    &mut NoHooks,
                    RefSite::CreateIntegration,
                    "refs/heads/upstroke/run-1",
                    hostile,
                )
                .expect_err("a malformed object id refuses"),
        );
        assert!(
            message.contains("full hexadecimal object id"),
            "the refusal must name its reason for `{hostile}`: {message}"
        );
    }
    assert_eq!(
        fixture
            .manager
            .direct_ref_target("refs/heads/upstroke/run-1")
            .expect("read"),
        None
    );
}

pub(super) fn run_an_integration_ref_checked_out_in_a_second_worktree_is_refused() {
    let fixture = Fixture::created("checked-out-elsewhere");
    let refname = "refs/heads/upstroke/run-1";
    git(&fixture.base, &["branch", "upstroke/run-1", &fixture.head]);
    fixture
        .manager
        .assert_publishable(refname)
        .expect("checked out nowhere yet");

    let elsewhere = fixture.root.join("elsewhere");
    git(
        &fixture.base,
        &[
            "worktree",
            "add",
            "-q",
            &elsewhere.to_string_lossy(),
            "upstroke/run-1",
        ],
    );
    assert_eq!(
        git(&elsewhere, &["symbolic-ref", "-q", "--", "HEAD"]),
        refname,
        "the second worktree really has the integration ref checked out"
    );
    assert!(
        fixture.manager.worktree_records().expect("records").len() >= 2,
        "and it is not the first record, which a truncated scan would still see"
    );

    let message = refusal_of(
        &fixture
            .manager
            .assert_publishable(refname)
            .expect_err("a ref checked out in a linked worktree refuses"),
    );
    assert!(
        message.contains("checked out in the worktree"),
        "the refusal must name its reason: {message}"
    );
}
