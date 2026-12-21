#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_the_commit_tree_funnels_refuse_a_base_exchanged_at_the_before_hook() {
    for (site, label) in [
        (ObjectSite::SnapshotCommitTree, "snapshot"),
        (ObjectSite::CandidateCommitTree, "candidate"),
    ] {
        let fixture = Fixture::created(&format!("commit-tree-base-{label}"));
        let victim = victim_clone(&fixture, "victim-repo");
        let objects_before = all_objects(&victim);

        let error = exchange_the_base_at_a_commit_tree_funnel(
            &fixture,
            &fixture.manager,
            &fixture.base,
            site,
            &victim,
        );
        assert_the_refusal_names_the_held_base(label, &fixture.manager, &error);
        assert_eq!(
            all_objects(&victim),
            objects_before,
            "{label}: no object was written into the repository the link named"
        );
    }
}

pub(super) fn run_a_root_inside_a_repository_worktree_refuses() {
    let fixture = Fixture::new("root-inside");
    // The private root *is* the repository checkout: the execution root
    // would then live inside a worktree of the repository it manages.
    let error = WorkspaceManager::derive(
        &fixture.base,
        &fixture.base,
        "01KZSWEEP00000000000000003",
        "inc-1",
    )
    .expect_err("a root inside a repository worktree refuses");
    let message = refusal_of(&error);
    assert!(
        message.contains("inside the repository worktree"),
        "the refusal must name its reason: {message}"
    );
}

pub(super) fn run_a_foreign_repository_worktree_inside_the_root_refuses() {
    let fixture = Fixture::created("worktree-inside");
    let intruder = fixture.manager.execution_root().join("intruder");
    git(
        &fixture.base,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            &intruder.to_string_lossy(),
            &fixture.head,
        ],
    );
    let error = fixture
        .manager
        .revalidate()
        .expect_err("a foreign worktree inside the root refuses");
    let message = refusal_of(&error);
    assert!(
        message.contains("is inside it"),
        "the refusal must name its reason: {message}"
    );

    // And the manager's own slots are not foreign, which is the half a
    // literal reading of the sentence would get wrong.
    git(
        &fixture.base,
        &["worktree", "remove", "--force", &intruder.to_string_lossy()],
    );
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    fixture
        .manager
        .revalidate()
        .expect("the manager's own worktree is not a foreign one");
    fixture
        .manager
        .remove_worktree(&mut NoHooks, &slot)
        .expect("remove");
}

pub(super) fn run_the_slot_primitive_scan_reads_code_and_never_prose() {
    let code = "\n    pub fn newly_added(&self, slot: &Slot) -> Result<(), UpstrokeError> {\n        Ok(())\n    }\n";

    let (found, seen) = slot_taking_fallible_primitives_in(code);
    assert_eq!(seen, 1, "the scan examined the injected signature");
    assert!(
        found.contains("newly_added"),
        "the injected violation must be reported, or this census cannot fail: {found:?}"
    );

    for (what, prose) in [
        ("a block comment", format!("/*{code}*/\n")),
        (
            "a raw string literal",
            format!("const S: &str = r\"{code}\";\n"),
        ),
    ] {
        let (found, seen) = slot_taking_fallible_primitives_in(&prose);
        assert_eq!(
            (found.len(), seen),
            (0, 0),
            "{what} is prose, not a method of this module: {found:?}"
        );
    }
}
