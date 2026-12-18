#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;
use std::env;

use crate::workspace_manager::fixture as wm_fixture;

/// A scratch tree for one test, guarded by the token that authorises its
/// deletion.
///
/// The helper here built `temp_dir()/upstroke-ws-<tag>-<pid>` and
/// pre-cleaned it with a discarded `remove_dir_all` before it had any
/// claim on the name, then returned a root nothing reclaimed
/// (`PR64-CLEANUP-003-SCRATCH-PRECLEAN`, `PR7-SCRATCH-FIXTURE-LEAK`).
/// `acquire` refuses an occupied root rather than emptying it, keys on a
/// ULID no recycled pid can supply, and reclaims on drop.
///
/// **Bind the guard to a live local**: `let _ = scratch("x")` drops it at
/// the end of that statement and deletes the fixture.
fn scratch(tag: &str) -> crate::rundir::scratch_tree::ScratchTree {
    let parent = env::temp_dir();
    match crate::rundir::scratch_tree::acquire(&parent, tag) {
        Ok(tree) => tree,
        Err(refusal) => panic!(
            "a scratch tree for `{tag}` under {}: {refusal:?}",
            parent.display()
        ),
    }
}

/// A git repository in a scratch tree this test owns. The guard comes back
/// with the path because it owns the root the path is under: dropping it
/// here would reclaim the repository before the caller's first assertion.
fn temp_repo(tag: &str) -> (crate::rundir::scratch_tree::ScratchTree, PathBuf) {
    let tree = scratch(tag);
    // A CHILD of the tree, not the tree itself: a linked worktree is a
    // sibling of its repository (`commits_and_durability::exclusions_work_in_a_linked_worktree`),
    // and a repository that was the root would put that sibling outside
    // every guard.
    let dir = tree.path().join("repo");
    test_fixture::create_dir(&dir).expect("the repository, a child of the guarded tree");
    let run = |args: &[&str]| {
        let out = wm_fixture::git_out(&dir, args);
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run(&["init", "-q", "-b", "main"]);
    run(&["config", "user.email", "test@upstroke.local"]);
    run(&["config", "user.name", "upstroke tests"]);
    test_fixture::write_file(dir.join("README.md"), "seed\n").expect("seed file");
    run(&["add", "-A"]);
    run(&["commit", "-q", "-m", "seed"]);
    (tree, dir)
}

fn run_git(repo: &Path, args: &[&str]) -> Vec<u8> {
    let output = wm_fixture::git_out(repo, args);
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

#[cfg(test)]
mod commits_and_durability;
#[cfg(test)]
mod filters_and_snapshots;
#[cfg(test)]
mod registry_tears;
#[cfg(test)]
mod replacements_and_census;
#[cfg(test)]
mod selection_scope;
