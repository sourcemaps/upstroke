#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;
use std::ffi::OsStr;

#[test]
fn open_requires_a_git_worktree() {
    let (_tree, repo) = temp_repo("open");
    assert!(Workspace::open(&repo).is_ok());

    let plain_tree = scratch("ws-plain");
    assert!(Workspace::open(plain_tree.path()).is_err());
}

#[test]
fn sparse_checkout_is_refused_before_worker_spend() {
    let (_tree, repo) = temp_repo("sparse-preflight");
    run_git(&repo, &["update-index", "--skip-worktree", "README.md"]);
    run_git(&repo, &["update-index", "--assume-unchanged", "README.md"]);
    let workspace = Workspace::open(&repo).expect("open");

    let error = workspace
        .ensure_execution_prerequisites()
        .expect_err("an incomplete index must fail closed")
        .to_string();
    assert!(error.contains("sparse checkout is active"), "{error}");
    run_git(&repo, &["update-index", "--no-skip-worktree", "README.md"]);
    run_git(
        &repo,
        &["update-index", "--no-assume-unchanged", "README.md"],
    );
    workspace
        .ensure_execution_prerequisites()
        .expect("a complete checkout is accepted");
}

#[test]
fn git_without_check_attr_source_is_refused_before_worker_spend() {
    let error = require_check_attr_source(Err(UpstrokeError::Git {
        message: "error: unknown option `source=HEAD`".to_owned(),
    }))
    .expect_err("missing exact-tree attribute support must fail closed")
    .to_string();
    assert!(error.contains("Git 2.41 or newer"), "{error}");
    assert!(error.contains("check-attr --source"), "{error}");
}

#[test]
fn a_git_older_than_the_floor_is_refused_by_name() {
    for (reported, accepted) in [
        ("git version 2.40.0", false),
        ("git version 2.40.4\n", false),
        ("git version 2.39.5 (Apple Git-154)", false),
        ("git version 1.99.9", false),
        ("git version 2.41.0", true),
        ("git version 2.41.0.windows.1\r\n", true),
        ("git version 2.43.0", true),
        ("git version 2.45.GIT", true),
        ("git version 3.0.0", true),
        ("git version 2", false),
        ("git version two", false),
        ("", false),
    ] {
        let verdict = require_git_floor(reported);
        assert_eq!(verdict.is_ok(), accepted, "{reported:?}: {verdict:?}");
        if let Err(refused) = verdict {
            let refused = refused.to_string();
            assert!(
                refused.contains("Git 2.41 or newer is required")
                    && refused.contains(reported.trim()),
                "{refused}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn execution_prerequisites_ask_git_its_version_and_refuse_2_40() {
    let status = wm_fixture::run_kill_child(
        "workspace::tests::commits_and_durability::git_2_40_prerequisites_helper",
        &[("UPSTROKE_GIT_FLOOR_WITNESS", OsStr::new("1"))],
    );
    assert!(
        status.success(),
        "the helper runs the execution prerequisites with a `git` on PATH that reports \
         2.40.0, and ended {status:?}"
    );
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn git_2_40_prerequisites_helper() {
    use std::os::unix::fs::PermissionsExt;

    if crate::util::test_ambient::env_var_os("UPSTROKE_GIT_FLOOR_WITNESS").is_none() {
        return;
    }
    let (_tree, repo) = temp_repo("git-floor");
    let path_env = crate::util::test_ambient::env_var_os("PATH").expect("a PATH");
    let real = env::split_paths(&path_env)
        .map(|dir| dir.join("git"))
        .find(|candidate| {
            fs::metadata(candidate)
                .is_ok_and(|meta| meta.is_file() && (meta.permissions().mode() & 0o111) != 0)
        })
        .expect("find git")
        .into_os_string()
        .into_string()
        .expect("a UTF-8 path");
    let bin = repo.with_file_name("bin");
    test_fixture::create_dir(&bin).expect("the stub's directory");
    let asked = repo.with_file_name("asked");
    let stub = bin.join("git");
    test_fixture::write_file(
        &stub,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\n\
             case \" $* \" in *' version '*) echo 'git version 2.40.0'; exit 0;; esac\n\
             exec '{real}' \"$@\"\n",
            asked.display()
        ),
    )
    .expect("the stub");
    test_fixture::set_mode(&stub, 0o755).expect("an executable stub");
    let path = format!(
        "{}:{}",
        bin.display(),
        crate::util::test_ambient::env_var("PATH").expect("a PATH")
    );
    let status = wm_fixture::run_kill_child(
        "workspace::tests::commits_and_durability::git_2_40_prerequisites_child",
        &[
            ("PATH", OsStr::new(&path)),
            ("UPSTROKE_GIT_FLOOR_REPO", repo.as_os_str()),
        ],
    );
    assert!(
        status.success(),
        "git_2_40_prerequisites_child failed with {status:?}"
    );
    let asked = fs::read_to_string(&asked).expect("what the stub was asked");
    assert!(
        asked.lines().any(|line| line.ends_with(" version")),
        "the prerequisites asked the `git` on PATH for its version: {asked}"
    );
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn git_2_40_prerequisites_child() {
    let Some(repo) = crate::util::test_ambient::env_var_os("UPSTROKE_GIT_FLOOR_REPO") else {
        return;
    };
    let refused = Workspace::open(Path::new(&repo))
        .expect("open")
        .ensure_execution_prerequisites()
        .expect_err("Git 2.40 is below the floor")
        .to_string();
    assert!(
        refused.contains("Git 2.41 or newer is required")
            && refused.contains("git version 2.40.0")
            && refused.contains("merge-tree"),
        "{refused}"
    );
}

#[test]
fn the_recorded_objects_scope_names_the_repositorys_own_common_directory() {
    let (tree, repo) = temp_repo("recorded-scope");
    let private = tree.path().join("home");
    let ws = Workspace::open(&repo).expect("open");
    let scope = test_fixture::recorded_objects_scope(&ws, Some(&private))
        .expect("the scope the v0.1 runner reads");
    assert_eq!(
        scope.common_dir(),
        strip_verbatim(
            fs::canonicalize(repo.join(".git")).expect("the canonical common directory"),
        ),
    );
    let include = private.join("git").join("recorded-objects.gitconfig");
    assert_eq!(scope.include(), include);
    assert_eq!(
        fs::read(&include).expect("the include"),
        RECORDED_OBJECTS_INCLUDE
    );
    scope.verify_include().expect("the include verifies");

    test_fixture::write_file(&include, "[core]\n\tuseReplaceRefs = true\n")
        .expect("an altered include");
    test_fixture::recorded_objects_scope(&ws, Some(&private)).expect("a second scope");
    assert_eq!(
        fs::read(&include).expect("the include, written again"),
        RECORDED_OBJECTS_INCLUDE,
        "an altered include is replaced, never adopted"
    );
    let linked = tree.path().join("linked");
    run_git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            &linked.to_string_lossy(),
        ],
    );
    assert_eq!(
        test_fixture::recorded_objects_scope(
            &Workspace::open(&linked).expect("open the linked worktree"),
            Some(&private),
        )
        .expect("its scope")
        .parameters(),
        scope.parameters(),
        "a linked worktree names the same repository"
    );
    let staged: Vec<_> = fs::read_dir(private.join("git"))
        .expect("the include's directory")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name())
        .collect();
    assert_eq!(staged.len(), 1, "no staged copy is left behind: {staged:?}");
}

/// Root's D2 (b) from the include's side, over a real repository: the scope
/// spells the common directory exactly as `WorkspaceManager::common_git_dir`
/// does, which `engine::topology::entry::one_spelling` requires of every
/// schema-4 run and resume before any role. On Windows the scope kept the
/// verbatim prefix the manager strips, and that check refused them all (CI
/// run 41520547341). Only a Windows host produces the prefix, so elsewhere
/// this holds without discriminating.
#[test]
fn the_recorded_objects_scope_spells_the_common_directory_as_the_workspace_manager_does() {
    let fixture = crate::workspace_manager::fixture::Fixture::new("scope-spelling");
    let scope = test_fixture::recorded_objects_scope(
        &Workspace::open(&fixture.base).expect("open the managed base"),
        Some(&fixture.private),
    )
    .expect("the include's repository");
    assert_eq!(
        scope.common_dir(),
        fixture.manager.common_git_dir(),
        "the include and the workspace manager spell one common directory two ways"
    );
}

#[test]
fn clean_detection_and_rollback() {
    let (_tree, repo) = temp_repo("clean");
    let ws = Workspace::open(&repo).expect("open");
    assert!(ws.is_clean().expect("clean check"));

    test_fixture::write_file(repo.join("README.md"), "changed\n").expect("edit");
    test_fixture::write_file(repo.join("stray.txt"), "untracked\n").expect("stray");
    assert!(!ws.is_clean().expect("dirty check"));

    ws.discard_uncommitted().expect("discard");
    assert!(ws.is_clean().expect("clean again"));
    assert!(!repo.join("stray.txt").exists(), "untracked cleaned");
    let readme = fs::read_to_string(repo.join("README.md")).expect("read");
    assert_eq!(readme.replace("\r\n", "\n"), "seed\n");
}

#[test]
fn branch_diff_commit_cycle() {
    let (_tree, repo) = temp_repo("cycle");
    let ws = Workspace::open(&repo).expect("open");
    ws.create_branch("upstroke/run-TEST").expect("branch");
    assert_eq!(
        ws.current_branch().expect("branch name"),
        "upstroke/run-TEST"
    );

    test_fixture::write_file(repo.join("new.rs"), "fn main() {}\n").expect("new file");
    let diff = ws.capture_diff().expect("diff");
    assert!(diff.contains("new.rs"), "diff sees new files: {diff}");
    assert!(diff.contains("fn main"), "diff carries content");

    let sha = ws.commit("[upstroke] t1: demo").expect("commit");
    assert!(!sha.is_empty());
    assert!(ws.is_clean().expect("clean after commit"));
    assert!(ws.capture_diff().expect("empty diff").trim().is_empty());

    let full = ws.head_sha_full().expect("full sha");
    assert_eq!(
        ws.commit_subject(&full).expect("subject"),
        "[upstroke] t1: demo"
    );
    let parent = test_fixture::parent_sha(&ws, &full)
        .expect("parent")
        .expect("has a parent");
    assert_ne!(parent, full);
    assert_eq!(
        test_fixture::parent_sha(&ws, &parent).expect("root lookup"),
        None,
        "the seed commit is the root, and that is an answer rather than an error"
    );
}

#[test]
fn captured_candidate_keeps_one_parent_tree_and_diff() {
    let (_tree, repo) = temp_repo("captured-candidate");
    let ws = Workspace::open(&repo).expect("open");
    let original_parent = ws.head_sha_full().expect("parent before capture");
    test_fixture::write_file(repo.join("README.md"), "first candidate\n").expect("first edit");

    let candidate = ws.capture_candidate().expect("capture candidate");
    assert_eq!(candidate.branch_ref, "refs/heads/main");
    assert_eq!(candidate.parent_oid, original_parent);
    assert!(
        candidate.diff.contains("first candidate"),
        "{}",
        candidate.diff
    );
    assert_eq!(
        ws.git(&["cat-file", "-t", &candidate.tree_oid])
            .expect("tree type")
            .trim(),
        "tree"
    );

    test_fixture::write_file(repo.join("README.md"), "second candidate\n").expect("second edit");
    ws.capture_diff().expect("stage second candidate");
    let snapshot = ws
        .gate_snapshot_for_candidate(&candidate.parent_oid, &candidate.tree_oid)
        .expect("materialize frozen tree");
    assert_eq!(
        fs::read_to_string(snapshot.workspace().root().join("README.md"))
            .expect("frozen README")
            .replace("\r\n", "\n"),
        "first candidate\n"
    );
    let snapshot_commit = snapshot
        .workspace()
        .head_sha_full()
        .expect("snapshot commit");
    assert_eq!(
        test_fixture::parent_sha(snapshot.workspace(), &snapshot_commit).expect("snapshot parent"),
        Some(candidate.parent_oid.clone()),
        "the ephemeral commit must retain the captured parent, not mutable HEAD"
    );

    let error = match ws.gate_snapshot_for_tree(&candidate.parent_oid) {
        Ok(_) => panic!("a commit object is not a supplied tree OID"),
        Err(error) => error.to_string(),
    };
    assert!(error.contains("not a tree"), "{error}");
}

#[test]
fn prepared_commit_uses_frozen_objects_identity_and_hook_free_ref_transactions() {
    let (_tree, repo) = temp_repo("prepared");
    let ws = Workspace::open(&repo).expect("open");
    let hook_marker = repo.join("hook-ran");
    ws.git(&["config", "core.hooksPath", ".githooks"])
        .expect("candidate-controlled hooks path");
    test_fixture::create_dir_all(repo.join(".githooks")).expect("hooks directory");
    let hook = repo.join(".githooks").join("reference-transaction");
    test_fixture::write_file(
        &hook,
        format!(
            "#!/bin/sh\nprintf ran > '{}'\nexit 1\n",
            hook_marker.display()
        ),
    )
    .expect("hook");
    #[cfg(unix)]
    {
        test_fixture::set_mode(&hook, 0o755).expect("executable hook");
    }

    test_fixture::write_file(repo.join("README.md"), "reviewed candidate\n").expect("candidate");
    let candidate = ws.capture_candidate().expect("freeze candidate");
    test_fixture::write_file(repo.join("README.md"), "later unreviewed index\n")
        .expect("later edit");
    ws.capture_diff().expect("move index past candidate");

    let pin_ref = "refs/upstroke/prepared/01RUN/0-1";
    let prepared = ws
        .prepare_commit_from_candidate(
            &candidate.branch_ref,
            &candidate.parent_oid,
            &candidate.tree_oid,
            "[upstroke] t1: task",
            pin_ref,
        )
        .expect("commit-tree and pin creation ignore candidate hooks");
    assert_eq!(ws.head_sha_full().expect("head"), candidate.parent_oid);
    assert_eq!(
        test_fixture::prepared_pin_target(&ws, pin_ref)
            .expect("pin")
            .as_deref(),
        Some(prepared.commit_sha.as_str()),
        "the object is reachable before settlement"
    );
    let object = ws
        .git(&["cat-file", "commit", &prepared.commit_sha])
        .expect("prepared object");
    assert!(
        object.contains("author upstroke <upstroke@upstroke.local> "),
        "{object}"
    );
    assert!(
        object.contains("committer upstroke <upstroke@upstroke.local> "),
        "{object}"
    );
    assert_eq!(
        ws.git(&["show", &format!("{}:README.md", prepared.commit_sha)])
            .expect("frozen blob"),
        "reviewed candidate\n",
        "preparation never rereads the later index"
    );
    assert!(!hook_marker.exists(), "pin creation never ran the ref hook");

    ws.advance_prepared_commit(&candidate.branch_ref, &prepared)
        .expect("branch CAS");
    assert_eq!(
        ws.head_sha_full().expect("advanced head"),
        prepared.commit_sha
    );
    assert_eq!(
        test_fixture::prepared_pin_target(&ws, pin_ref).expect("deleted pin"),
        None
    );
    assert!(
        !hook_marker.exists(),
        "neither HEAD publication nor pin deletion ran the ref hook"
    );
}

#[test]
fn prepared_pins_reject_symbolic_refs_without_touching_the_victim() {
    let (_tree, repo) = temp_repo("prepared-symbolic-pin");
    let ws = Workspace::open(&repo).expect("open");
    let victim_before = ws.head_sha_full().expect("victim target");
    run_git(&repo, &["branch", "victim", &victim_before]);

    test_fixture::write_file(repo.join("README.md"), "reviewed candidate\n").expect("candidate");
    let candidate = ws.capture_candidate().expect("capture");
    let pin_ref = "refs/upstroke/prepared/01RUN/0-1";
    run_git(&repo, &["symbolic-ref", pin_ref, "refs/heads/victim"]);

    let prepare_error = ws
        .prepare_commit_from_candidate(
            &candidate.branch_ref,
            &candidate.parent_oid,
            &candidate.tree_oid,
            "[upstroke] t1: task",
            pin_ref,
        )
        .expect_err("a private prepared pin must be direct");
    assert!(
        prepare_error.to_string().contains("is symbolic"),
        "{prepare_error}"
    );

    let cleanup_error = ws
        .remove_orphan_prepared_pin(pin_ref)
        .expect_err("cleanup must not dereference the private symref");
    assert!(
        cleanup_error.to_string().contains("is symbolic"),
        "{cleanup_error}"
    );
    assert_eq!(
        String::from_utf8(run_git(&repo, &["rev-parse", "refs/heads/victim"]))
            .expect("utf8")
            .trim(),
        victim_before,
        "the victim branch survives both create and cleanup paths"
    );
    assert_eq!(
        ws.symbolic_ref_target(pin_ref)
            .expect("inspect symref")
            .as_deref(),
        Some("refs/heads/victim"),
        "refusal preserves the hostile pin for explicit operator repair"
    );
}

#[test]
fn prepared_publication_refuses_same_oid_symbolic_head_change_after_capture() {
    let (_tree, repo) = temp_repo("prepared-branch-binding");
    let ws = Workspace::open(&repo).expect("open");
    test_fixture::write_file(repo.join("README.md"), "reviewed candidate\n").expect("candidate");
    let candidate = ws.capture_candidate().expect("capture on main");
    assert_eq!(candidate.branch_ref, "refs/heads/main");

    ws.create_branch("other").expect("same-OID branch switch");
    assert_eq!(
        ws.head_sha_full().expect("same parent"),
        candidate.parent_oid
    );
    let before_prepare = ws
        .prepare_commit_from_candidate(
            &candidate.branch_ref,
            &candidate.parent_oid,
            &candidate.tree_oid,
            "[upstroke] t1: task",
            "refs/upstroke/prepared/01RUN/0-1",
        )
        .expect_err("same object on another branch is still the wrong owner");
    assert!(
        before_prepare.to_string().contains("HEAD moved"),
        "{before_prepare}"
    );

    ws.switch_branch("main").expect("return to captured branch");
    let prepared = ws
        .prepare_commit_from_candidate(
            &candidate.branch_ref,
            &candidate.parent_oid,
            &candidate.tree_oid,
            "[upstroke] t1: task",
            "refs/upstroke/prepared/01RUN/0-1",
        )
        .expect("prepare on captured branch");
    ws.switch_branch("other").expect("switch after preparation");
    let publish_error = ws
        .advance_prepared_commit(&candidate.branch_ref, &prepared)
        .expect_err("publication must not follow mutable HEAD");
    assert!(
        publish_error
            .to_string()
            .contains("not recorded run branch"),
        "{publish_error}"
    );
    assert_eq!(
        String::from_utf8(run_git(&repo, &["rev-parse", "refs/heads/main"]))
            .expect("utf8")
            .trim(),
        candidate.parent_oid,
        "the recorded branch is unchanged"
    );
    assert_eq!(
        String::from_utf8(run_git(&repo, &["rev-parse", "refs/heads/other"]))
            .expect("utf8")
            .trim(),
        candidate.parent_oid,
        "the current unrelated branch is unchanged"
    );
    assert_eq!(
        test_fixture::prepared_pin_target(&ws, &prepared.pin_ref)
            .expect("pin retained")
            .as_deref(),
        Some(prepared.commit_sha.as_str()),
        "resume still has the exact prepared object"
    );
}

#[test]
fn run_exclusions_hide_upstroke_dir() {
    let (_tree, repo) = temp_repo("exclude");
    let ws = Workspace::open(&repo).expect("open");
    test_fixture::ensure_run_exclusions(&ws).expect("exclude");
    test_fixture::ensure_run_exclusions(&ws).expect("idempotent");
    test_fixture::create_dir_all(repo.join(".upstroke").join("runs")).expect("run dir");
    test_fixture::write_file(repo.join(".upstroke").join("runs").join("x.json"), "{}")
        .expect("artifact");
    assert!(ws.is_clean().expect("upstroke dir invisible"));
    assert!(
        ws.capture_diff().expect("diff").trim().is_empty(),
        "run artifacts never enter a commit"
    );
}

#[test]
fn exclusions_work_in_a_linked_worktree() {
    let (_tree, repo) = temp_repo("worktree-main");
    // A SIBLING of the repository and therefore inside the guarded tree,
    // which reclaims it: `temp_dir()/upstroke-ws-worktree-linked-<pid>`
    // was outside every guard and was pre-cleaned on the way in
    // (`PR64-CLEANUP-003-SCRATCH-PRECLEAN`, `PR7-SCRATCH-FIXTURE-LEAK`).
    let linked = repo.with_file_name("worktree-linked");
    wm_fixture::git_os(
        &repo,
        &[
            OsStr::new("worktree"),
            OsStr::new("add"),
            OsStr::new("-q"),
            OsStr::new("-b"),
            OsStr::new("wt"),
            linked.as_os_str(),
        ],
    );

    let ws = Workspace::open(&linked).expect("open linked worktree");
    let main_ws = Workspace::open(&repo).expect("open main worktree");
    assert_ne!(
        fs::canonicalize(ws.worktree_git_dir().expect("linked private git dir"))
            .expect("canonical linked git dir"),
        fs::canonicalize(main_ws.worktree_git_dir().expect("main private git dir"))
            .expect("canonical main git dir"),
        "each physical worktree needs an independent lease directory"
    );
    test_fixture::ensure_run_exclusions(&ws).expect("exclude");
    test_fixture::create_dir_all(linked.join(".upstroke").join("runs")).expect("run dir");
    test_fixture::write_file(linked.join(".upstroke").join("runs").join("t.json"), "{}")
        .expect("artifact");
    assert!(
        ws.is_clean().expect("status"),
        "linked worktrees read excludes from the common dir, so info/exclude would not work"
    );
}

#[test]
fn open_normalizes_to_the_worktree_toplevel() {
    let (_tree, repo) = temp_repo("toplevel");
    let nested = repo.join("crates").join("inner");
    test_fixture::create_dir_all(&nested).expect("nested dirs");
    let ws = Workspace::open(&nested).expect("open from a subdirectory");
    let expected = fs::canonicalize(&repo).expect("canonical repo");
    let actual = fs::canonicalize(ws.root()).expect("canonical root");
    assert_eq!(
        actual, expected,
        "root normalized to the worktree top level"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn worktree_git_dir_preserves_non_utf8_repo_path() {
    use std::os::unix::ffi::OsStringExt;

    // The non-UTF-8 name is what this test is about, so it is built
    // INSIDE an acquired tree rather than beside one: `acquire` names its
    // own root and that name is UTF-8. The guard reclaims the tree, and
    // the repository under it, however this test ends.
    let tree = scratch("ws-non-utf8-git-dir");
    let mut name = b"repo-".to_vec();
    name.push(0xff);
    let repo = tree.path().join(OsString::from_vec(name));
    test_fixture::create_dir(&repo).expect("create non-UTF-8 repo");
    run_git(&repo, &["init", "-q", "-b", "main"]);
    run_git(&repo, &["config", "user.email", "test@upstroke.local"]);
    run_git(&repo, &["config", "user.name", "upstroke tests"]);
    test_fixture::write_file(repo.join("README.md"), "seed\n").expect("seed file");
    run_git(&repo, &["add", "-A"]);
    run_git(&repo, &["commit", "-q", "-m", "seed"]);

    let workspace = Workspace::open(&repo).expect("open non-UTF-8 worktree");
    assert_eq!(
        fs::canonicalize(workspace.root()).expect("canonical workspace root"),
        fs::canonicalize(&repo).expect("canonical expected root")
    );
    assert_eq!(
        fs::canonicalize(
            workspace
                .worktree_git_dir()
                .expect("resolve non-UTF-8 git dir")
        )
        .expect("canonical resolved git dir"),
        fs::canonicalize(repo.join(".git")).expect("canonical expected git dir")
    );
}

#[test]
fn capture_diff_is_immune_to_user_diff_config() {
    let (_tree, repo) = temp_repo("extdiff");
    let set = |k: &str, v: &str| {
        let out = wm_fixture::git_out(&repo, &["config", "--local", k, v]);
        assert!(out.status.success());
    };
    set("diff.external", "definitely-not-a-real-differ");
    set("color.ui", "always");
    set("color.diff", "always");

    let ws = Workspace::open(&repo).expect("open");
    test_fixture::write_file(repo.join("new.rs"), "#[test]\nfn works() {}\n").expect("file");
    let diff = ws.capture_diff().expect("diff");
    assert!(diff.contains("+++ "), "plain unified diff: {diff}");
    assert!(!diff.contains('\u{1b}'), "no ANSI escapes: {diff}");
}

#[test]
fn opaque_git_diffs_are_rejected_before_review() {
    let (_tree, repo) = temp_repo("opaque-diff");
    let ws = Workspace::open(&repo).expect("open");

    test_fixture::write_file(repo.join(".gitattributes"), "hidden.rs -diff\n").expect("attributes");
    test_fixture::write_file(repo.join("hidden.rs"), "fn hidden_change() {}\n")
        .expect("hidden source");
    test_fixture::write_file(repo.join("asset.bin"), b"\0opaque bytes\xff").expect("binary asset");

    let diff = ws.capture_diff().expect("binary-complete diff");
    assert!(
        diff.lines().any(|line| line == "GIT binary patch"),
        "opaque paths must be represented explicitly: {diff}"
    );
    let refusal = crate::review::complete_diff_error(&diff)
        .expect("an opaque patch cannot receive a semantic review");
    assert!(refusal.to_string().contains("opaque binary"), "{refusal}");
}

#[test]
fn non_utf8_text_diff_is_refused_before_review() {
    let (_tree, repo) = temp_repo("non-utf8-diff");
    let ws = Workspace::open(&repo).expect("open");
    test_fixture::write_file(repo.join("invalid.rs"), b"fn changed() { // \xff\n}\n")
        .expect("invalid text");

    let error = ws
        .capture_diff()
        .expect_err("lossy conversion would change the evidence the reviewer sees");
    assert!(error.to_string().contains("not valid UTF-8"), "{error}");
}

#[test]
fn a_kept_pin_is_written_whatever_head_is_and_a_publication_pin_is_not() {
    for shape in [
        "moved",
        "detached",
        "other-branch",
        "branch-deleted",
        "branch-symbolic",
    ] {
        let (_tree, repo) = temp_repo(&format!("k1-{shape}"));
        run_git(&repo, &["switch", "-q", "-c", "upstroke/run-k1"]);
        test_fixture::write_file(repo.join("agent-output.txt"), "paid output\n")
            .expect("an output");
        let workspace = Workspace::open(&repo).expect("the workspace");
        let candidate = workspace.capture_candidate().expect("a capture");
        let parent = candidate.parent_oid.clone();
        let branch_ref = candidate.branch_ref.clone();
        match shape {
            "moved" => {
                let moved = String::from_utf8(run_git(
                    &repo,
                    &["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "moved"],
                ))
                .expect("an object id");
                run_git(&repo, &["update-ref", &branch_ref, moved.trim()]);
            }
            "detached" => {
                run_git(&repo, &["checkout", "-q", "--detach"]);
            }
            "other-branch" => {
                run_git(&repo, &["switch", "-q", "-c", "other"]);
            }
            "branch-deleted" => {
                run_git(&repo, &["update-ref", "-d", &branch_ref]);
            }
            _ => {
                run_git(&repo, &["branch", "-q", "victim", &parent]);
                run_git(&repo, &["symbolic-ref", &branch_ref, "refs/heads/victim"]);
            }
        }
        let kept = workspace
            .prepare_commit_from_candidate(
                &branch_ref,
                &parent,
                &candidate.tree_oid,
                "[upstroke] kept: t1 attempt 1",
                "refs/upstroke/prepared/k1/0-1-kept",
            )
            .unwrap_or_else(|error| panic!("{shape}: the kept pin is written: {error:?}"));
        assert_eq!(kept.parent_sha, parent, "{shape}: on the captured parent");
        assert_eq!(
            kept.tree_sha, candidate.tree_oid,
            "{shape}: with the captured tree"
        );
        let published = workspace.prepare_commit_from_candidate(
            &branch_ref,
            &parent,
            &candidate.tree_oid,
            "[upstroke] t1: Implement the widget",
            "refs/upstroke/prepared/k1/0-1",
        );
        assert!(published.is_err(), "{shape}: a publication pin is refused");
    }
}

fn kept_copy_files(dir: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut bundles = Vec::new();
    let mut partials = Vec::new();
    for entry in fs::read_dir(dir).expect("read kept copies dir") {
        let path = entry.expect("dir entry").path();
        match path.extension().and_then(|ext| ext.to_str()) {
            Some("bundle") => bundles.push(path),
            Some("partial") => partials.push(path),
            _ => {}
        }
    }
    bundles.sort();
    partials.sort();
    (bundles, partials)
}

#[test]
fn write_copy_refuses_file_barrier_failure_before_rename_and_keeps_checkout() {
    let (_tree, repo) = temp_repo("copy-barrier-file-half");
    run_git(&repo, &["switch", "-q", "-c", "upstroke/run-cb1"]);
    let workspace = Workspace::open(&repo).expect("the workspace");
    test_fixture::ensure_run_exclusions(&workspace).expect("exclusions");
    let copies_dir = repo.join(".upstroke").join("runs").join("cb1");
    test_fixture::create_dir_all(&copies_dir).expect("copies dir");
    let output = repo.join("agent-output.txt");
    test_fixture::write_file(&output, "paid output\n").expect("uncommitted output");

    let head = workspace.head_sha_full().expect("head");
    let pin = KeptPin {
        branch_ref: "refs/heads/upstroke/run-cb1",
        message: "[upstroke] kept: t1 attempt 1",
        pin_ref: "refs/upstroke/prepared/cb1/0-1-kept",
    };
    let copies = KeptCopies {
        directory: &copies_dir,
        stem: "kept-0-1",
    };

    let fault = crate::util::fail_file_barriers_within(&copies_dir);
    let error = test_fixture::discard_into_kept_pin(&workspace, &pin, &head, &copies)
        .err()
        .expect("file barrier failure must refuse the kept copy and discard");
    drop(fault);

    match error {
        UpstrokeError::Io { path, source } => {
            assert_eq!(path.parent(), Some(copies_dir.as_path()));
            assert_eq!(
                path.extension().and_then(|ext| ext.to_str()),
                Some("partial"),
                "the file barrier must run on the .partial path before rename: {}",
                path.display()
            );
            assert!(
                source.to_string().contains("injected barrier fault"),
                "unexpected io error: {source}"
            );
        }
        other => panic!("expected UpstrokeError::Io on .partial barrier, got {other:?}"),
    }

    let (bundles, partials) = kept_copy_files(&copies_dir);
    assert!(
        bundles.is_empty(),
        "rename must not publish a .bundle when the file barrier fails: {bundles:?}"
    );
    assert!(
        partials.is_empty(),
        "copy_pin must clean up .partial after a file barrier failure: {partials:?}"
    );
    assert_eq!(
        fs::read_to_string(&output).expect("uncommitted output kept"),
        "paid output\n",
        "checkout must stay untouched when the file barrier fails"
    );
    assert!(
        test_fixture::prepared_pin_target(&workspace, pin.pin_ref)
            .expect("read pin")
            .is_some(),
        "the kept pin ref must exist before copy_pin runs"
    );

    let discard = test_fixture::discard_into_kept_pin(&workspace, &pin, &head, &copies)
        .expect("retry without barrier fault succeeds");
    let copy = discard.copy.expect("published copy path");
    assert!(copy.is_file(), "published bundle must exist on disk");
    let (bundles, partials) = kept_copy_files(&copies_dir);
    assert_eq!(bundles, vec![copy]);
    assert!(partials.is_empty());
    assert!(
        !output.exists(),
        "checkout must be discarded once both barrier halves succeed"
    );
}

#[test]
fn write_copy_refuses_exact_partial_file_barrier_failure_before_rename() {
    let (_tree, repo) = temp_repo("copy-barrier-exact-partial");
    run_git(&repo, &["switch", "-q", "-c", "upstroke/run-cb0"]);
    let workspace = Workspace::open(&repo).expect("the workspace");
    test_fixture::ensure_run_exclusions(&workspace).expect("exclusions");
    let copies_dir = repo.join(".upstroke").join("runs").join("cb0");
    test_fixture::create_dir_all(&copies_dir).expect("copies dir");
    test_fixture::write_file(repo.join("agent-output.txt"), "paid output\n")
        .expect("uncommitted output");
    let candidate = workspace.capture_candidate().expect("capture");
    let pin_ref = "refs/upstroke/prepared/cb0/0-1-kept";
    let kept = workspace
        .prepare_commit_from_candidate(
            &candidate.branch_ref,
            &candidate.parent_oid,
            &candidate.tree_oid,
            "[upstroke] kept: t1 attempt 1",
            pin_ref,
        )
        .expect("kept pin");

    let partial = copies_dir.join("kept-0-1-exact.partial");
    let copy = copies_dir.join("kept-0-1-exact.bundle");
    let fault = crate::util::fail_barriers_at(&partial);
    let error = workspace
        .write_copy(
            &partial,
            &copy,
            pin_ref,
            &candidate.parent_oid,
            &kept.commit_sha,
        )
        .expect_err("exact partial barrier fault must refuse write_copy");
    drop(fault);

    match error {
        UpstrokeError::Io { path, source } => {
            assert_eq!(
                path, partial,
                "file barrier must target the exact partial path"
            );
            assert!(
                source.to_string().contains("injected barrier fault"),
                "unexpected io error: {source}"
            );
        }
        other => panic!("expected UpstrokeError::Io on exact partial path, got {other:?}"),
    }
    assert!(
        partial.is_file(),
        "write_copy must leave .partial in place when the file barrier fails before rename"
    );
    assert!(
        !copy.exists(),
        "write_copy must not publish .bundle when the file barrier fails"
    );
}

#[cfg(unix)]
#[test]
fn write_copy_refuses_exact_directory_barrier_failure_after_rename() {
    let (_tree, repo) = temp_repo("copy-barrier-exact-dir");
    run_git(&repo, &["switch", "-q", "-c", "upstroke/run-cb0d"]);
    let workspace = Workspace::open(&repo).expect("the workspace");
    test_fixture::ensure_run_exclusions(&workspace).expect("exclusions");
    let copies_dir = repo.join(".upstroke").join("runs").join("cb0d");
    test_fixture::create_dir_all(&copies_dir).expect("copies dir");
    test_fixture::write_file(repo.join("agent-output.txt"), "paid output\n")
        .expect("uncommitted output");
    let candidate = workspace.capture_candidate().expect("capture");
    let pin_ref = "refs/upstroke/prepared/cb0d/0-1-kept";
    let kept = workspace
        .prepare_commit_from_candidate(
            &candidate.branch_ref,
            &candidate.parent_oid,
            &candidate.tree_oid,
            "[upstroke] kept: t1 attempt 1",
            pin_ref,
        )
        .expect("kept pin");

    let partial = copies_dir.join("kept-0-1-exact.partial");
    let copy = copies_dir.join("kept-0-1-exact.bundle");
    let fault = crate::util::fail_barriers_at(&copies_dir);
    let error = workspace
        .write_copy(
            &partial,
            &copy,
            pin_ref,
            &candidate.parent_oid,
            &kept.commit_sha,
        )
        .expect_err("directory barrier fault must refuse write_copy");
    drop(fault);

    match error {
        UpstrokeError::Io { path, source } => {
            assert_eq!(
                path, copies_dir,
                "directory barrier must report the copies directory"
            );
            assert!(
                source.to_string().contains("injected barrier fault"),
                "unexpected io error: {source}"
            );
        }
        other => panic!("expected UpstrokeError::Io on copies directory, got {other:?}"),
    }
    assert!(
        copy.is_file(),
        "write_copy must rename .partial into .bundle before the directory barrier"
    );
    assert!(
        !partial.exists(),
        "write_copy must have renamed .partial away before the directory barrier"
    );
}

#[cfg(unix)]
#[test]
fn write_copy_refuses_directory_barrier_failure_after_rename_and_keeps_checkout() {
    let (_tree, repo) = temp_repo("copy-barrier-dir-half");
    run_git(&repo, &["switch", "-q", "-c", "upstroke/run-cb2"]);
    let workspace = Workspace::open(&repo).expect("the workspace");
    test_fixture::ensure_run_exclusions(&workspace).expect("exclusions");
    let copies_dir = repo.join(".upstroke").join("runs").join("cb2");
    test_fixture::create_dir_all(&copies_dir).expect("copies dir");
    let output = repo.join("agent-output.txt");
    test_fixture::write_file(&output, "paid output\n").expect("uncommitted output");

    let head = workspace.head_sha_full().expect("head");
    let pin = KeptPin {
        branch_ref: "refs/heads/upstroke/run-cb2",
        message: "[upstroke] kept: t1 attempt 1",
        pin_ref: "refs/upstroke/prepared/cb2/0-1-kept",
    };
    let copies = KeptCopies {
        directory: &copies_dir,
        stem: "kept-0-1",
    };

    let fault = crate::util::fail_barriers_at(&copies_dir);
    let error = test_fixture::discard_into_kept_pin(&workspace, &pin, &head, &copies)
        .err()
        .expect("directory barrier failure must refuse the kept copy and discard");
    drop(fault);

    match error {
        UpstrokeError::Io { path, source } => {
            assert_eq!(
                path, copies_dir,
                "the directory barrier must report the copies directory"
            );
            assert!(
                source.to_string().contains("injected barrier fault"),
                "unexpected io error: {source}"
            );
        }
        other => panic!("expected UpstrokeError::Io on directory barrier, got {other:?}"),
    }

    let (bundles, partials) = kept_copy_files(&copies_dir);
    assert!(
        partials.is_empty(),
        "no .partial file may remain after discard_into_kept_pin returns (direct write_copy test verifies pre-cleanup rename): {partials:?}"
    );
    assert_eq!(
        bundles.len(),
        1,
        "the directory barrier must run after rename publishes the .bundle: {bundles:?}"
    );
    let pin_sha = test_fixture::prepared_pin_target(&workspace, pin.pin_ref)
        .expect("read pin")
        .expect("kept pin ref");
    let listed = String::from_utf8(run_git(
        &repo,
        &[
            "bundle",
            "list-heads",
            bundles[0].to_str().expect("utf8 bundle path"),
        ],
    ))
    .expect("utf8 list-heads");
    assert_eq!(
        listed.trim(),
        format!("{pin_sha} {}", pin.pin_ref),
        "the renamed bundle must carry the kept pin commit"
    );
    assert_eq!(
        fs::read_to_string(&output).expect("uncommitted output kept"),
        "paid output\n",
        "checkout must stay untouched when the directory barrier fails"
    );

    let discard = test_fixture::discard_into_kept_pin(&workspace, &pin, &head, &copies)
        .expect("retry without barrier fault succeeds");
    let copy = discard.copy.expect("published copy path");
    assert!(copy.is_file(), "retry must publish a durable bundle");
    assert!(
        !output.exists(),
        "checkout must be discarded once both barrier halves succeed"
    );
}
