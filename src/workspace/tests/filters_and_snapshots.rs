#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;
use std::ffi::OsStr;
use std::time::Duration;

use crate::agent::proc::test_support::readiness;
use crate::workspace_manager::ManifestName;

fn make_executable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let permissions = fs::metadata(path).expect("hook metadata").permissions();
        test_fixture::set_mode(path, permissions.mode() | 0o111).expect("make hook executable");
    }
    #[cfg(not(unix))]
    let _ = path;
}

#[test]
fn ignored_worker_input_is_absent_from_gate_snapshot() {
    let (_tree, repo) = temp_repo("ignored-gate-input");
    let ws = Workspace::open(&repo).expect("open");
    test_fixture::write_file(repo.join(".gitignore"), "worker-toggle\n").expect("ignore rule");
    ws.capture_diff().expect("stage ignore rule");
    ws.commit("seed ignore rule").expect("commit ignore rule");

    test_fixture::write_file(repo.join("README.md"), "changed\n").expect("tracked edit");
    test_fixture::write_file(repo.join("worker-toggle"), "make the gate pass\n")
        .expect("ignored input");
    ws.capture_diff().expect("stage candidate");
    assert!(
        ws.review_input_problem()
            .expect("inspect evidence")
            .is_none(),
        "ignored state is isolated by materialization rather than misreported as staged"
    );

    let snapshot = ws.gate_snapshot().expect("exact staged snapshot");
    assert_eq!(
        fs::read_to_string(snapshot.workspace().root().join("README.md"))
            .expect("snapshot tracked file")
            .replace("\r\n", "\n"),
        "changed\n"
    );
    assert!(
        !snapshot.workspace().root().join("worker-toggle").exists(),
        "worker-created ignored input must not reach gates"
    );
    assert!(snapshot.workspace().is_clean().expect("clean snapshot"));
}

#[test]
fn filtered_paths_are_refused_before_gates_and_review() {
    let (_tree, repo) = temp_repo("filtered-evidence");
    let ws = Workspace::open(&repo).expect("open");
    test_fixture::write_file(
        repo.join(".gitattributes"),
        "filtered.txt filter=upstroke-test\n",
    )
    .expect("filter attribute");
    test_fixture::write_file(repo.join("filtered.txt"), "semantic bytes\n").expect("filtered file");
    let error = ws
        .capture_diff()
        .expect_err("filters must be refused before staging")
        .to_string();
    assert!(error.contains("before git add"), "{error}");
    assert!(error.contains("filtered.txt"), "{error}");

    run_git(&repo, &["add", "-A"]);
    let filtered_tree = ws.staged_tree_oid().expect("filtered tree");
    test_fixture::write_file(repo.join(".gitattributes"), "").expect("clear live attributes");
    run_git(&repo, &["add", ".gitattributes"]);

    let problem = ws
        .review_input_problem_for_tree(&filtered_tree)
        .expect("inspect attributes")
        .expect("filtered evidence must fail closed");
    assert!(problem.contains("filtered.txt"), "{problem}");
    assert!(problem.contains("upstroke-test"), "{problem}");
    assert!(problem.contains("different bytes"), "{problem}");
}

#[test]
fn filter_on_unchanged_tracked_path_is_refused_before_materialization() {
    let (_tree, repo) = temp_repo("filter-on-unchanged-path");
    let ws = Workspace::open(&repo).expect("open");
    test_fixture::write_file(repo.join("unchanged.txt"), "tracked baseline\n")
        .expect("tracked file");
    ws.capture_diff().expect("stage baseline file");
    ws.commit("seed unchanged file")
        .expect("commit baseline file");

    test_fixture::write_file(
        repo.join(".gitattributes"),
        "unchanged.txt filter=upstroke-test\n",
    )
    .expect("candidate attributes");
    let error = ws
        .capture_candidate()
        .expect_err("unchanged filtered targets must fail before add")
        .to_string();
    assert!(error.contains("unchanged.txt"), "{error}");
    run_git(&repo, &["add", "-A"]);
    let tree_oid = ws.staged_tree_oid().expect("externally captured tree");
    test_fixture::remove_file(repo.join(".gitattributes")).expect("move index past candidate");
    run_git(&repo, &["add", "-A"]);

    let problem = ws
        .review_input_problem_for_tree(&tree_oid)
        .expect("inspect every path in the captured tree")
        .expect("filter on unchanged path must fail closed");
    assert!(problem.contains("unchanged.txt"), "{problem}");
    assert!(problem.contains("upstroke-test"), "{problem}");
}

#[test]
fn capture_candidate_refuses_filter_before_candidate_helper_executes() {
    let (_tree, repo) = temp_repo("pre-add-filter-helper");
    test_fixture::create_dir_all(repo.join(".githooks")).expect("helper directory");
    test_fixture::write_file(
        repo.join(".githooks").join("filter-helper"),
        "#!/bin/sh\ncat\n",
    )
    .expect("baseline helper");
    test_fixture::write_file(repo.join("payload.txt"), "baseline\n").expect("payload");
    run_git(&repo, &["add", "-A"]);
    run_git(&repo, &["commit", "-q", "-m", "seed filter helper"]);
    run_git(
        &repo,
        &[
            "config",
            "filter.upstroke-test.clean",
            "sh .githooks/filter-helper",
        ],
    );
    run_git(&repo, &["config", "filter.upstroke-test.smudge", "cat"]);

    test_fixture::write_file(
        repo.join(".githooks").join("filter-helper"),
        "#!/bin/sh\nprintf 'ran\\n' > filter-ran\ncat\n",
    )
    .expect("candidate helper");
    test_fixture::write_file(
        repo.join(".gitattributes"),
        "payload.txt filter=upstroke-test\n",
    )
    .expect("candidate attributes");
    test_fixture::write_file(repo.join("payload.txt"), "candidate\n").expect("candidate payload");
    let ws = Workspace::open(&repo).expect("open");

    let error = ws
        .capture_candidate()
        .expect_err("filter must be refused before git add")
        .to_string();
    assert!(error.contains("before git add"), "{error}");
    assert!(error.contains("payload.txt"), "{error}");
    assert!(
        !repo.join("filter-ran").exists(),
        "attribute inspection must not execute the candidate-edited filter helper"
    );

    run_git(&repo, &["add", "-A"]);
    assert!(repo.join("filter-ran").exists(), "raw git add ran filter");
}

#[test]
fn status_and_switch_refuse_filter_before_candidate_helper_executes() {
    let (_tree, repo) = temp_repo("status-filter-helper");
    test_fixture::create_dir_all(repo.join(".githooks")).expect("helper directory");
    test_fixture::write_file(
        repo.join(".githooks").join("status-filter"),
        "#!/bin/sh\ncat\n",
    )
    .expect("baseline helper");
    test_fixture::write_file(repo.join("payload.txt"), "baseline\n").expect("payload");
    run_git(&repo, &["add", "-A"]);
    run_git(&repo, &["commit", "-q", "-m", "seed status helper"]);
    run_git(&repo, &["branch", "alternate"]);
    run_git(&repo, &["config", "core.trustctime", "false"]);
    run_git(&repo, &["config", "core.checkStat", "minimal"]);
    run_git(
        &repo,
        &[
            "config",
            "filter.upstroke-status.clean",
            "sh .githooks/status-filter",
        ],
    );
    run_git(&repo, &["config", "filter.upstroke-status.smudge", "cat"]);

    test_fixture::write_file(
        repo.join(".githooks").join("status-filter"),
        "#!/bin/sh\nprintf 'ran\\n' > status-filter-ran\ncat\n",
    )
    .expect("candidate helper");
    test_fixture::write_file(
        repo.join(".gitattributes"),
        "payload.txt filter=upstroke-status\n",
    )
    .expect("candidate attributes");
    let payload = repo.join("payload.txt");
    let indexed_mtime = fs::metadata(&payload)
        .and_then(|metadata| metadata.modified())
        .expect("indexed payload mtime");
    test_fixture::write_file(&payload, "changed!\n").expect("same-size candidate payload");
    test_fixture::set_modified_time(&payload, indexed_mtime).expect("restore indexed mtime");
    test_fixture::set_modified_time(repo.join(".git").join("index"), indexed_mtime)
        .expect("force a deterministic racily-clean index comparison");
    let ws = Workspace::open(&repo).expect("open");

    let clean_error = ws
        .is_clean()
        .expect_err("status preflight must refuse the filter")
        .to_string();
    assert!(clean_error.contains("before git status"), "{clean_error}");
    let summary_error = ws
        .uncommitted_summary()
        .expect_err("resume summary must refuse the filter")
        .to_string();
    assert!(
        summary_error.contains("before git status"),
        "{summary_error}"
    );
    let head_tree = ws.git(&["rev-parse", "HEAD^{tree}"]).expect("head tree");
    let review_problem = ws
        .review_input_problem_for_tree(head_tree.trim())
        .expect("review preflight")
        .expect("review status must refuse the filter");
    assert!(
        review_problem.contains("before git status"),
        "{review_problem}"
    );
    let switch_error = ws
        .switch_branch("alternate")
        .expect_err("branch switch must refuse the live filter")
        .to_string();
    assert!(switch_error.contains("before git switch"), "{switch_error}");
    let commit_error = ws
        .commit("must not inspect filtered worktree")
        .expect_err("commit must refuse the live filter")
        .to_string();
    assert!(commit_error.contains("before git commit"), "{commit_error}");
    assert!(
        !repo.join("status-filter-ran").exists(),
        "preflight inspection must not execute the candidate-edited filter helper"
    );

    run_git(&repo, &["status", "--porcelain"]);
    assert!(
        repo.join("status-filter-ran").exists(),
        "raw git status ran the candidate-edited clean filter"
    );
}

#[test]
fn capture_candidate_disables_candidate_fsmonitor() {
    let (_tree, repo) = temp_repo("capture-fsmonitor");
    test_fixture::create_dir_all(repo.join(".githooks")).expect("hooks directory");
    test_fixture::write_file(
        repo.join(".githooks").join("fsmonitor"),
        "#!/bin/sh\nprintf 'baseline-token\\0'\n",
    )
    .expect("baseline fsmonitor");
    make_executable(&repo.join(".githooks").join("fsmonitor"));
    run_git(&repo, &["add", "-A"]);
    run_git(
        &repo,
        &["update-index", "--chmod=+x", ".githooks/fsmonitor"],
    );
    run_git(&repo, &["commit", "-q", "-m", "seed fsmonitor"]);
    run_git(&repo, &["config", "core.fsmonitor", ".githooks/fsmonitor"]);
    run_git(&repo, &["config", "core.fsmonitorHookVersion", "2"]);
    run_git(&repo, &["status", "--porcelain"]);

    test_fixture::write_file(
        repo.join(".githooks").join("fsmonitor"),
        "#!/bin/sh\nprintf 'ran\\n' > fsmonitor-ran\nprintf 'candidate-token\\0'\n",
    )
    .expect("candidate fsmonitor");
    test_fixture::write_file(repo.join("README.md"), "candidate\n").expect("candidate edit");
    let ws = Workspace::open(&repo).expect("open without fsmonitor execution");
    ws.capture_candidate()
        .expect("capture with fsmonitor explicitly disabled");
    assert!(!repo.join("fsmonitor-ran").exists());
    assert!(!ws.is_clean().expect("status with fsmonitor disabled"));
    assert!(!repo.join("fsmonitor-ran").exists());

    test_fixture::write_file(repo.join("README.md"), "control\n").expect("control edit");
    run_git(&repo, &["add", "-A"]);
    assert!(
        repo.join("fsmonitor-ran").exists(),
        "raw git add ran the candidate-edited fsmonitor"
    );
}

#[test]
fn capture_candidate_disables_post_index_change_hook() {
    let (_tree, repo) = temp_repo("capture-post-index-change");
    test_fixture::create_dir_all(repo.join(".githooks")).expect("hooks directory");
    test_fixture::write_file(
        repo.join(".githooks").join("post-index-change"),
        "#!/bin/sh\nexit 0\n",
    )
    .expect("baseline hook");
    make_executable(&repo.join(".githooks").join("post-index-change"));
    run_git(&repo, &["add", "-A"]);
    run_git(
        &repo,
        &["update-index", "--chmod=+x", ".githooks/post-index-change"],
    );
    run_git(&repo, &["commit", "-q", "-m", "seed index hook"]);
    run_git(&repo, &["config", "core.hooksPath", ".githooks"]);

    test_fixture::write_file(
        repo.join(".githooks").join("post-index-change"),
        "#!/bin/sh\nprintf 'ran\\n' > post-index-ran\n",
    )
    .expect("candidate hook");
    test_fixture::write_file(repo.join("README.md"), "candidate\n").expect("candidate edit");
    let ws = Workspace::open(&repo).expect("open");
    ws.capture_candidate()
        .expect("capture with private empty hooks path");
    assert!(!repo.join("post-index-ran").exists());

    test_fixture::write_file(repo.join("README.md"), "control\n").expect("control edit");
    run_git(&repo, &["add", "-A"]);
    assert!(
        repo.join("post-index-ran").exists(),
        "raw git add ran post-index-change"
    );
}

#[test]
fn branch_creation_and_switch_do_not_execute_post_checkout_hook() {
    let (_tree, repo) = temp_repo("branch-post-checkout");
    test_fixture::create_dir_all(repo.join(".githooks")).expect("hooks directory");
    test_fixture::write_file(
        repo.join(".githooks").join("post-checkout"),
        "#!/bin/sh\nprintf 'ran\\n' > post-checkout-ran\n",
    )
    .expect("checkout hook");
    make_executable(&repo.join(".githooks").join("post-checkout"));
    run_git(&repo, &["add", "-A"]);
    run_git(
        &repo,
        &["update-index", "--chmod=+x", ".githooks/post-checkout"],
    );
    run_git(&repo, &["commit", "-q", "-m", "seed checkout hook"]);
    run_git(&repo, &["config", "core.hooksPath", ".githooks"]);
    let ws = Workspace::open(&repo).expect("open");

    ws.create_branch("safe-create")
        .expect("hook-suppressed branch creation");
    assert!(!repo.join("post-checkout-ran").exists());
    ws.switch_branch("main")
        .expect("hook-suppressed branch switch");
    assert!(!repo.join("post-checkout-ran").exists());

    run_git(&repo, &["switch", "-q", "safe-create"]);
    assert!(
        repo.join("post-checkout-ran").exists(),
        "raw git switch ran post-checkout"
    );
}

#[test]
fn branch_switch_refuses_filter_before_target_helper_executes() {
    let (_tree, repo) = temp_repo("branch-filter-helper");
    test_fixture::create_dir_all(repo.join(".githooks")).expect("helper directory");
    test_fixture::write_file(
        repo.join(".githooks").join("smudge-helper"),
        "#!/bin/sh\nprintf 'ran\\n' > smudge-ran\ncat\n",
    )
    .expect("smudge helper");
    run_git(&repo, &["add", "-A"]);
    run_git(&repo, &["commit", "-q", "-m", "seed smudge helper"]);
    run_git(&repo, &["switch", "-q", "-c", "filtered"]);
    test_fixture::write_file(
        repo.join(".gitattributes"),
        "payload.txt filter=upstroke-switch\n",
    )
    .expect("attributes");
    test_fixture::write_file(repo.join("payload.txt"), "filtered branch\n").expect("payload");
    run_git(&repo, &["add", "-A"]);
    run_git(&repo, &["commit", "-q", "-m", "seed filtered branch"]);
    run_git(&repo, &["switch", "-q", "main"]);
    run_git(&repo, &["config", "filter.upstroke-switch.clean", "cat"]);
    run_git(
        &repo,
        &[
            "config",
            "filter.upstroke-switch.smudge",
            "sh .githooks/smudge-helper",
        ],
    );
    let ws = Workspace::open(&repo).expect("open");

    let error = ws
        .switch_branch("filtered")
        .expect_err("target filters must fail before checkout")
        .to_string();
    assert!(error.contains("refusing checkout"), "{error}");
    assert!(error.contains("payload.txt"), "{error}");
    assert!(!repo.join("smudge-ran").exists());
    assert_eq!(ws.current_branch().expect("still on main"), "main");

    run_git(&repo, &["switch", "-q", "filtered"]);
    assert!(
        repo.join("smudge-ran").exists(),
        "raw git switch ran the target's configured smudge helper"
    );
}

#[test]
fn commit_and_discard_do_not_execute_candidate_hooks() {
    let (_tree, repo) = temp_repo("commit-reset-hooks");
    test_fixture::create_dir_all(repo.join(".githooks")).expect("hooks directory");
    test_fixture::write_file(
        repo.join(".githooks").join("pre-commit"),
        "#!/bin/sh\nprintf 'ran\\n' > pre-commit-ran\n",
    )
    .expect("commit hook");
    test_fixture::write_file(
        repo.join(".githooks").join("post-index-change"),
        "#!/bin/sh\nprintf 'ran\\n' > reset-index-ran\n",
    )
    .expect("index hook");
    make_executable(&repo.join(".githooks").join("pre-commit"));
    make_executable(&repo.join(".githooks").join("post-index-change"));
    run_git(&repo, &["add", "-A"]);
    run_git(
        &repo,
        &["update-index", "--chmod=+x", ".githooks/pre-commit"],
    );
    run_git(
        &repo,
        &["update-index", "--chmod=+x", ".githooks/post-index-change"],
    );
    run_git(&repo, &["commit", "-q", "-m", "seed hooks"]);
    run_git(&repo, &["config", "core.hooksPath", ".githooks"]);
    let ws = Workspace::open(&repo).expect("open");

    test_fixture::write_file(repo.join("README.md"), "candidate commit\n").expect("edit");
    ws.capture_candidate().expect("capture");
    assert!(!repo.join("reset-index-ran").exists());
    ws.commit("candidate without hooks")
        .expect("hook-suppressed commit");
    assert!(!repo.join("pre-commit-ran").exists());

    test_fixture::write_file(repo.join("README.md"), "candidate reset\n").expect("reset edit");
    ws.capture_candidate().expect("capture reset candidate");
    ws.discard_uncommitted()
        .expect("hook-suppressed reset and clean");
    assert!(!repo.join("reset-index-ran").exists());

    test_fixture::write_file(repo.join("README.md"), "control\n").expect("control edit");
    run_git(&repo, &["add", "-A"]);
    run_git(&repo, &["commit", "-q", "-m", "control commit"]);
    assert!(repo.join("pre-commit-ran").exists(), "raw commit ran hook");
}

#[test]
fn discard_refuses_target_filter_before_candidate_helper_executes() {
    let (_tree, repo) = temp_repo("reset-filter-helper");
    test_fixture::write_file(
        repo.join(".gitattributes"),
        "README.md filter=upstroke-reset\n",
    )
    .expect("target attributes");
    test_fixture::write_file(repo.join("zz-reset-helper"), "#!/bin/sh\ncat\n")
        .expect("baseline helper");
    run_git(&repo, &["add", "-A"]);
    run_git(&repo, &["commit", "-q", "-m", "seed reset filter"]);
    run_git(&repo, &["config", "filter.upstroke-reset.clean", "cat"]);
    run_git(
        &repo,
        &[
            "config",
            "filter.upstroke-reset.smudge",
            "sh zz-reset-helper",
        ],
    );

    test_fixture::write_file(
        repo.join("zz-reset-helper"),
        "#!/bin/sh\nprintf 'ran\\n' > reset-filter-ran\ncat\n",
    )
    .expect("candidate helper");
    test_fixture::write_file(repo.join("README.md"), "candidate\n").expect("candidate payload");
    let ws = Workspace::open(&repo).expect("open");

    let error = ws
        .discard_uncommitted()
        .expect_err("reset target filters must fail before checkout")
        .to_string();
    assert!(error.contains("refusing checkout"), "{error}");
    assert!(error.contains("README.md"), "{error}");
    assert!(
        !repo.join("reset-filter-ran").exists(),
        "tree inspection must not execute the candidate-edited smudge helper"
    );

    run_git(&repo, &["reset", "-q", "--hard", "HEAD"]);
    assert!(
        repo.join("reset-filter-ran").exists(),
        "raw git reset ran the candidate-edited smudge helper"
    );
}

#[test]
fn gate_snapshot_does_not_execute_post_checkout_hook() {
    let (_tree, repo) = temp_repo("snapshot-checkout-hook");
    run_git(&repo, &["config", "core.autocrlf", "false"]);
    run_git(&repo, &["config", "core.hooksPath", ".githooks"]);
    test_fixture::create_dir_all(repo.join(".githooks")).expect("hooks directory");
    test_fixture::write_file(
        repo.join(".githooks").join("post-checkout"),
        "#!/bin/sh\nprintf 'ran\\n' > hook-ran\n",
    )
    .expect("candidate checkout hook");
    let ws = Workspace::open(&repo).expect("open");
    ws.capture_diff().expect("stage candidate hook");
    run_git(
        &repo,
        &["update-index", "--chmod=+x", ".githooks/post-checkout"],
    );

    let snapshot = ws.gate_snapshot().expect("hook-suppressed snapshot");
    assert!(
        snapshot
            .workspace()
            .root()
            .join(".githooks")
            .join("post-checkout")
            .exists(),
        "the candidate hook itself remains part of the reviewed tree"
    );
    assert!(
        !snapshot.workspace().root().join("hook-ran").exists(),
        "materialization must never execute candidate-controlled checkout hooks"
    );
    assert!(
        fs::read_dir(&snapshot.hooks_path)
            .expect("private hooks directory")
            .next()
            .is_none(),
        "the override must point at a private empty directory"
    );
}

#[test]
fn failed_gate_snapshot_add_cleans_registered_worktree() {
    let (_tree, repo) = temp_repo("failed-snapshot-add-cleanup");
    let ws = Workspace::open(&repo).expect("open");
    let parent = ws.head_sha_full().expect("parent");
    let tree = ws.staged_tree_oid().expect("tree");
    let registrations_before = ws
        .git(&["worktree", "list", "--porcelain"])
        .expect("registrations before");
    let temp_root = env::temp_dir();
    let mut attempted_path = None;
    let mut attempted_hooks_path = None;

    let result = ws.gate_snapshot_for_candidate_in_with(
        &parent,
        &tree,
        &temp_root,
        |path, hooks_path, commit| {
            attempted_path = Some(path.to_path_buf());
            attempted_hooks_path = Some(hooks_path.to_path_buf());
            ws.add_gate_worktree(path, hooks_path, commit)?;
            Err(UpstrokeError::Git {
                message: "synthetic late worktree-add failure".to_owned(),
            })
        },
    );
    let error = match result {
        Ok(_) => panic!("synthetic worktree-add failure must propagate"),
        Err(error) => error.to_string(),
    };
    assert!(error.contains("synthetic late"), "{error}");

    let attempted_path = attempted_path.expect("attempted snapshot path");
    let attempted_hooks_path = attempted_hooks_path.expect("attempted hooks path");
    assert!(!attempted_path.exists(), "snapshot directory cleaned");
    assert!(!attempted_hooks_path.exists(), "hooks directory cleaned");
    assert_eq!(
        ws.git(&["worktree", "list", "--porcelain"])
            .expect("registrations after"),
        registrations_before,
        "a failed add must not leave a registered worktree"
    );
}

#[test]
fn unexpected_materialization_residue_is_rejected_and_cleaned() {
    let (_tree, repo) = temp_repo("snapshot-residue-cleanup");
    let ws = Workspace::open(&repo).expect("open");
    let parent = ws.head_sha_full().expect("parent");
    let tree = ws.staged_tree_oid().expect("tree");
    let registrations_before = ws
        .git(&["worktree", "list", "--porcelain"])
        .expect("registrations before");
    let temp_root = env::temp_dir();
    let mut attempted_path = None;

    let result = ws.gate_snapshot_for_candidate_in_with(
        &parent,
        &tree,
        &temp_root,
        |path, hooks_path, commit| {
            attempted_path = Some(path.to_path_buf());
            ws.add_gate_worktree(path, hooks_path, commit)?;
            test_fixture::write_file(path.join("unexpected-residue"), "not in candidate\n")
                .map_err(|error| UpstrokeError::Git {
                    message: format!("creating synthetic residue: {error}"),
                })?;
            Ok(())
        },
    );
    let error = match result {
        Ok(_) => panic!("unexpected materialization residue must fail closed"),
        Err(error) => error.to_string(),
    };
    assert!(
        error.contains("unexpected tracked or untracked state"),
        "{error}"
    );
    assert!(
        !attempted_path.expect("attempted path").exists(),
        "rejected snapshot directory cleaned"
    );
    assert_eq!(
        ws.git(&["worktree", "list", "--porcelain"])
            .expect("registrations after"),
        registrations_before,
        "rejected materialization must not stay registered"
    );
}

#[test]
#[ignore = "subprocess helper"]
fn gate_snapshot_owner_helper() {
    if env::var_os("UPSTROKE_SNAPSHOT_OWNER").is_none() {
        return;
    }
    let repo = PathBuf::from(env::var_os("UPSTROKE_REPO").expect("repo path"));
    let store = PathBuf::from(env::var_os("UPSTROKE_SNAPSHOT_STORE").expect("store path"));
    let ready = PathBuf::from(env::var_os("UPSTROKE_READY").expect("ready path"));
    let workspace = Workspace::open(&repo).expect("open helper workspace");
    let parent = workspace.head_sha_full().expect("snapshot parent");
    let tree = workspace.staged_tree_oid().expect("snapshot tree");
    let snapshot = workspace
        .gate_snapshot_for_candidate_in_store(&parent, &tree, &store)
        .expect("create durable snapshot");
    let root = snapshot.workspace().root().to_path_buf();
    let name = root
        .file_name()
        .expect("a snapshot root is a directory in the store")
        .to_str()
        .expect("the store names snapshots with an ASCII identifier");
    readiness::publish(&ready, &[name]).expect("publish the snapshot identity");
    std::thread::sleep(std::time::Duration::from_secs(30));
    drop(snapshot);
}

#[test]
fn hard_killed_snapshot_owner_is_reclaimed_before_resume() {
    let (tree, repo) = temp_repo("snapshot-hard-kill");
    let store = env::temp_dir().join(format!(
        "upstroke-snapshot-store-{}-{}",
        std::process::id(),
        crate::ulid::ulid()
    ));
    let ready = store.with_extension("ready");
    let stderr = tree.path().join("owner.stderr");
    let workspace = Workspace::open(&repo).expect("open");
    let registrations_before = workspace
        .git(&["worktree", "list", "--porcelain"])
        .expect("registrations before");
    let (owner, _stdout) = wm_fixture::LinkedChild::spawn(
        "workspace::tests::filters_and_snapshots::gate_snapshot_owner_helper",
        &[
            ("UPSTROKE_SNAPSHOT_OWNER", OsStr::new("1")),
            ("UPSTROKE_REPO", repo.as_os_str()),
            ("UPSTROKE_SNAPSHOT_STORE", store.as_os_str()),
            ("UPSTROKE_READY", ready.as_os_str()),
        ],
        &stderr,
    );
    let published = {
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        loop {
            if ready.exists() {
                break readiness::read_published(&ready)
                    .expect("the snapshot owner published a valid readiness record");
            }
            if let Some(status) = owner.wait_within(Duration::from_millis(10)) {
                if ready.exists() {
                    break readiness::read_published(&ready)
                        .expect("the snapshot owner published a valid readiness record");
                }
                panic!(
                    "the snapshot owner never published readiness: it exited {status:?} without \
                     publishing {} (stderr: {})",
                    ready.display(),
                    fs::read_to_string(&stderr).unwrap_or_default()
                );
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the snapshot owner never published readiness within 15s (stderr: {})",
                fs::read_to_string(&stderr).unwrap_or_default()
            );
        }
    };
    let [name] = published.as_slice() else {
        panic!("the readiness record is one field, not {published:?}")
    };
    let snapshot_path = store.join("worktrees").join(name);
    assert!(snapshot_path.exists(), "snapshot was not materialized");
    assert_ne!(
        workspace
            .git(&["worktree", "list", "--porcelain"])
            .expect("registrations while live"),
        registrations_before,
        "helper did not register a linked worktree"
    );

    let _ = owner.kill();
    assert!(
        snapshot_path.exists(),
        "hard kill unexpectedly ran the snapshot destructor"
    );
    assert_eq!(
        workspace
            .reclaim_gate_workspaces(&store)
            .expect("resume reclaims durable intents"),
        1
    );
    assert!(!snapshot_path.exists(), "snapshot directory was reclaimed");
    assert_eq!(
        workspace
            .git(&["worktree", "list", "--porcelain"])
            .expect("registrations after reclaim"),
        registrations_before,
        "resume left a registered snapshot worktree"
    );
    assert_eq!(
        workspace
            .reclaim_gate_workspaces(&store)
            .expect("reclamation is idempotent"),
        0
    );
    let _ = test_fixture::remove_file(&ready);
    let _ = test_fixture::remove_dir_all(&store);
}

#[cfg(unix)]
#[test]
fn gate_snapshot_target_is_atomically_private() {
    use std::os::unix::fs::PermissionsExt;

    let (_tree, repo) = temp_repo("private-snapshot-target");
    let system_temp = env::temp_dir();
    let system_temp_mode = fs::metadata(&system_temp)
        .expect("system temp metadata")
        .permissions()
        .mode()
        & 0o7777;
    let refusal = match PendingGateWorkspace::create_in_store(&repo, &system_temp) {
        Ok(_) => panic!("the system temp root must not be used as an exact store"),
        Err(error) => error.to_string(),
    };
    assert!(
        refusal.contains("not a durable snapshot store"),
        "{refusal}"
    );
    assert_eq!(
        fs::metadata(&system_temp)
            .expect("system temp metadata after refusal")
            .permissions()
            .mode()
            & 0o7777,
        system_temp_mode,
        "snapshot setup must never chmod the system temp root"
    );

    let temp_root = env::temp_dir().join(format!(
        "upstroke-shared-temp-root-{}-{}",
        std::process::id(),
        crate::ulid::ulid()
    ));
    test_fixture::create_dir(&temp_root).expect("create shared-like temp root");
    test_fixture::set_mode(&temp_root, 0o1777).expect("make temp root shared-like");

    let pending = PendingGateWorkspace::create(&repo, &temp_root)
        .expect("atomically create private snapshot directories");
    let path = pending.path.clone();
    let hooks_path = pending.hooks_path.clone();
    let intent_path = pending.intent_path.clone();
    let store = pending
        .ephemeral_store
        .clone()
        .expect("temp-root snapshots own a child store");
    assert_eq!(store.parent(), Some(temp_root.as_path()));
    assert_eq!(
        fs::metadata(&temp_root)
            .expect("shared root metadata")
            .permissions()
            .mode()
            & 0o7777,
        0o1777,
        "snapshot setup must not chmod a pre-existing shared root"
    );
    assert_eq!(
        fs::metadata(&store)
            .expect("private store metadata")
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(&path)
            .expect("snapshot metadata")
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(&hooks_path)
            .expect("hooks metadata")
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert!(fs::read_dir(&path).expect("empty target").next().is_none());
    assert!(
        fs::read_dir(&hooks_path)
            .expect("empty hooks path")
            .next()
            .is_none()
    );
    assert_eq!(
        fs::metadata(&intent_path)
            .expect("intent metadata")
            .permissions()
            .mode()
            & 0o777,
        0o600,
        "the durable intent is private before worktree registration"
    );
    drop(pending);
    assert!(!path.exists());
    assert!(!hooks_path.exists());
    assert!(!intent_path.exists());
    assert!(!store.exists(), "ephemeral child store was cleaned");
    assert_eq!(
        fs::metadata(&temp_root)
            .expect("shared root survives cleanup")
            .permissions()
            .mode()
            & 0o7777,
        0o1777,
        "snapshot cleanup must not chmod or remove the shared root"
    );
    test_fixture::remove_dir(&temp_root).expect("remove test-owned shared root");
}

#[cfg(target_os = "linux")]
#[test]
fn gate_snapshot_accepts_non_utf8_tmpdir_on_linux() {
    use std::os::unix::ffi::OsStringExt;

    let (_tree, repo) = temp_repo("non-utf8-snapshot-root");
    let ws = Workspace::open(&repo).expect("open");
    let parent = ws.head_sha_full().expect("parent");
    let tree = ws.staged_tree_oid().expect("tree");
    // Built inside an acquired tree for the reason
    // `commits_and_durability::worktree_git_dir_preserves_non_utf8_repo_path` gives: `acquire`
    // names its own root, and that name is UTF-8.
    let snapshot_tree = scratch("non-utf8-tmp");
    let mut name = b"tmp-".to_vec();
    name.push(0xff);
    let temp_root = snapshot_tree.path().join(OsString::from_vec(name));
    test_fixture::create_dir(&temp_root).expect("non-UTF-8 temp root");

    let snapshot = ws
        .gate_snapshot_for_candidate_in(&parent, &tree, &temp_root)
        .expect("Path/OsStr must reach git without UTF-8 conversion");
    assert!(snapshot.workspace().root().starts_with(&temp_root));
    assert!(snapshot.workspace().is_clean().expect("clean snapshot"));
    drop(snapshot);
    test_fixture::remove_dir(&temp_root).expect("clean non-UTF-8 temp root");
}

#[test]
fn dirty_submodule_worktree_is_refused_before_gates() {
    let (_tree, child) = temp_repo("dirty-submodule-child");
    let (_tree, repo) = temp_repo("dirty-submodule-parent");
    wm_fixture::git_os(
        &repo,
        &[
            OsStr::new("-c"),
            OsStr::new("protocol.file.allow=always"),
            OsStr::new("submodule"),
            OsStr::new("add"),
            OsStr::new("-q"),
            child.as_os_str(),
            OsStr::new("nested"),
        ],
    );
    let ws = Workspace::open(&repo).expect("open parent");
    ws.capture_diff().expect("stage gitlink");
    ws.commit("seed submodule").expect("commit gitlink");
    test_fixture::write_file(
        repo.join("nested").join("README.md"),
        "dirty nested bytes\n",
    )
    .expect("dirty submodule");
    ws.capture_diff().expect("stage parent");

    let problem = ws
        .review_input_problem()
        .expect("inspect nested state")
        .expect("dirty submodule must fail closed");
    assert!(problem.contains("nested"), "{problem}");
    assert!(problem.contains("mode 160000"), "{problem}");
}

#[test]
fn clean_unchanged_submodule_is_refused_before_gate_snapshot() {
    let (_tree, child) = temp_repo("clean-submodule-child");
    let (_tree, repo) = temp_repo("clean-submodule-parent");
    wm_fixture::git_os(
        &repo,
        &[
            OsStr::new("-c"),
            OsStr::new("protocol.file.allow=always"),
            OsStr::new("submodule"),
            OsStr::new("add"),
            OsStr::new("-q"),
            child.as_os_str(),
            OsStr::new("nested"),
        ],
    );
    let ws = Workspace::open(&repo).expect("open parent");
    ws.capture_diff().expect("stage submodule");
    ws.commit("seed clean submodule").expect("commit submodule");
    assert!(ws.is_clean().expect("clean parent and submodule"));

    let problem = ws
        .review_input_problem()
        .expect("inspect complete index")
        .expect("even a clean unchanged gitlink must fail closed");
    assert!(problem.contains("nested"), "{problem}");
    assert!(problem.contains("mode 160000"), "{problem}");

    let tree = ws.staged_tree_oid().expect("indexed tree");
    let error = match ws.gate_snapshot_for_tree(&tree) {
        Ok(_) => panic!("a gitlink tree must not be materialized incompletely"),
        Err(error) => error.to_string(),
    };
    assert!(error.contains("nested"), "{error}");
    assert!(error.contains("mode 160000"), "{error}");
}

/// The capture's answer for an entry the index records with mode 160000.
fn recorded_as_a_repository(path: &str) -> String {
    format!(
        "`{path}` is recorded as a Git repository of its own (a submodule). Upstroke captures \
         files only, so no task can finish while it is recorded."
    )
}

/// The capture's answer for an untracked repository Git does not ignore.
fn an_unignored_repository(path: &str) -> String {
    format!(
        "`{path}` is a Git repository inside the worktree, and Upstroke's Git does not look \
         inside one. Say in your answer that the worker must not leave a repository there, or \
         have Git ignore that path. The next attempt starts in a fresh worktree."
    )
}

/// The capture's answer for a repository where the index records a path.
fn a_repository_in_a_recorded_place(path: &str) -> String {
    format!(
        "`{path}` is a Git repository inside the worktree, and Upstroke's Git does not look \
         inside one. Say in your answer that the worker must not leave a repository there. The \
         next attempt starts in a fresh worktree."
    )
}

fn head_of(repo: &Path) -> String {
    String::from_utf8(run_git(repo, &["rev-parse", "HEAD"]))
        .expect("an object id is ASCII")
        .trim()
        .to_owned()
}

fn commit_all(repo: &Path, message: &str) {
    run_git(repo, &["add", "-A"]);
    run_git(
        repo,
        &[
            "-c",
            "user.name=upstroke tests",
            "-c",
            "user.email=test@upstroke.local",
            "commit",
            "-q",
            "-m",
            message,
        ],
    );
}

#[test]
fn a_capture_names_a_repository_its_index_records_at_any_stage() {
    let (_files_tree, files) = temp_repo("capture-files-only");
    test_fixture::create_dir(files.join("src")).expect("a directory of files");
    test_fixture::write_file(files.join("src").join("lib.rs"), "pub fn f() {}\n")
        .expect("a tracked file");
    commit_all(&files, "files only");
    test_fixture::write_file(files.join("notes.txt"), "untracked\n").expect("an untracked file");
    assert_eq!(
        Workspace::open(&files)
            .expect("open")
            .capture_problem(&ManifestName::Absent)
            .expect("the capture's question"),
        None,
        "a worktree of files only holds nothing the capture refuses"
    );

    let (_tree, repo) = temp_repo("capture-recorded-repository");
    let head = head_of(&repo);
    run_git(
        &repo,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{head},vendored"),
        ],
    );
    assert!(
        fs::symlink_metadata(repo.join("vendored")).is_err(),
        "the index alone records the repository; nothing stands at its path"
    );
    assert_eq!(
        Workspace::open(&repo)
            .expect("open")
            .capture_problem(&ManifestName::Absent)
            .expect("the capture's question"),
        Some(recorded_as_a_repository("vendored"))
    );

    for stage in 1..=3 {
        let (_tree, repo) = temp_repo(&format!("capture-recorded-at-stage-{stage}"));
        let head = head_of(&repo);
        let ws = Workspace::open(&repo).expect("open");
        ws.git_output_with_input(
            &["update-index", "--add", "--index-info"],
            format!("160000 {head} {stage}\tconflicted\n").into_bytes(),
        )
        .expect("the entry at one conflict stage alone");
        let listed = String::from_utf8(run_git(&repo, &["ls-files", "--stage"]))
            .expect("the listing is UTF-8");
        assert!(
            listed.contains(&format!("160000 {head} {stage}\tconflicted\n"))
                && listed.matches("\tconflicted\n").count() == 1,
            "the index records the repository at stage {stage} and no other: {listed}"
        );
        assert_eq!(
            ws.capture_problem(&ManifestName::Absent)
                .expect("the capture's question"),
            Some(recorded_as_a_repository("conflicted")),
            "an entry at stage {stage} alone is named"
        );
    }
}

#[test]
fn a_capture_names_a_repository_git_does_not_ignore_and_passes_an_ignored_one() {
    let (_tree, repo) = temp_repo("capture-unignored-repository");
    let ws = Workspace::open(&repo).expect("open");
    let nested = repo.join("nested");
    test_fixture::create_dir(&nested).expect("the nested directory");
    run_git(&nested, &["init", "-q"]);
    assert_eq!(
        ws.capture_problem(&ManifestName::Absent)
            .expect("the capture's question"),
        Some(an_unignored_repository("nested")),
        "a repository without a commit is named"
    );

    test_fixture::write_file(nested.join("inner.txt"), "inner\n").expect("the nested file");
    commit_all(&nested, "the nested commit");
    assert_eq!(
        ws.capture_problem(&ManifestName::Absent)
            .expect("the capture's question"),
        Some(an_unignored_repository("nested")),
        "a repository with a commit is named"
    );

    test_fixture::write_file(repo.join(".gitignore"), "nested/\n").expect("the ignore rule");
    assert_eq!(
        ws.capture_problem(&ManifestName::Absent)
            .expect("the capture's question"),
        None,
        "an ignored repository is never entered, and is not named"
    );

    #[cfg(unix)]
    {
        wm_fixture::git_os(
            &repo,
            &[
                OsStr::new("init"),
                OsStr::new("-q"),
                OsStr::new("line\nfeed"),
            ],
        );
        let answer = ws
            .capture_problem(&ManifestName::Absent)
            .expect("the capture's question")
            .expect("the repository whose name holds a line feed is named");
        assert_eq!(answer, an_unignored_repository("line\\nfeed"));
        assert!(!answer.contains('\n'), "named on one line: {answer:?}");
    }
}

#[test]
fn a_capture_names_a_repository_in_a_tracked_files_place_and_passes_a_tracked_directorys() {
    let (tree, repo) = temp_repo("capture-repository-in-a-files-place");
    test_fixture::create_dir(repo.join("lib")).expect("a tracked directory");
    test_fixture::write_file(repo.join("lib").join("kept.txt"), "kept\n").expect("a kept file");
    test_fixture::write_file(repo.join("lib").join("vendor"), "a file\n").expect("a tracked file");
    commit_all(&repo, "a tracked directory");
    let ws = Workspace::open(&repo).expect("open");
    let place = repo.join("lib").join("vendor");

    test_fixture::remove_file(&place).expect("the tracked file deleted");
    test_fixture::create_dir(&place).expect("a directory in its place");
    run_git(&place, &["init", "-q"]);
    let others = run_git(&repo, &["ls-files", "--others", "--exclude-standard", "-z"]);
    assert!(
        others
            .split(|byte| *byte == 0)
            .all(|path| !path.starts_with(b"lib/vendor")),
        "the untracked listing shows nothing where the index records a file, so only the \
         filesystem can tell: {}",
        String::from_utf8_lossy(&others)
    );
    let answer = ws
        .capture_problem(&ManifestName::Absent)
        .expect("the capture's question")
        .expect("a repository without a commit is named");
    assert_eq!(answer, a_repository_in_a_recorded_place("lib/vendor"));
    assert!(
        !answer.contains("ignore"),
        "an ignore rule does not change what the index records: {answer}"
    );

    test_fixture::write_file(place.join("inner.txt"), "inner\n").expect("the nested file");
    commit_all(&place, "the nested commit");
    assert_eq!(
        ws.capture_problem(&ManifestName::Absent)
            .expect("the capture's question"),
        Some(a_repository_in_a_recorded_place("lib/vendor")),
        "a repository with a commit is named"
    );

    let elsewhere = tree.path().join("elsewhere");
    test_fixture::remove_dir_all(&place).expect("the nested repository removed");
    wm_fixture::git_os(
        &repo,
        &[
            OsStr::new("init"),
            OsStr::new("-q"),
            OsStr::new("--separate-git-dir"),
            elsewhere.as_os_str(),
            OsStr::new("lib/vendor"),
        ],
    );
    assert!(
        fs::symlink_metadata(place.join(".git")).is_ok_and(|metadata| metadata.is_file()),
        "the directory's `.git` is a file that points at the repository elsewhere"
    );
    assert_eq!(
        ws.capture_problem(&ManifestName::Absent)
            .expect("the capture's question"),
        Some(a_repository_in_a_recorded_place("lib/vendor")),
        "a `.git` file is named"
    );

    #[cfg(unix)]
    {
        test_fixture::remove_dir_all(&place).expect("the directory removed");
        test_fixture::create_dir(&place).expect("a directory in the file's place");
        test_fixture::symlink(&elsewhere, place.join(".git")).expect("a `.git` link");
        assert_eq!(
            ws.capture_problem(&ManifestName::Absent)
                .expect("the capture's question"),
            Some(a_repository_in_a_recorded_place("lib/vendor")),
            "a `.git` link is named"
        );
    }

    test_fixture::remove_dir_all(&place).expect("the directory removed");
    run_git(&repo, &["checkout", "--", "lib/vendor"]);
    run_git(&repo.join("lib"), &["init", "-q"]);
    assert!(
        repo.join("lib").join(".git").is_dir(),
        "a `.git` directory stands in the directory whose files are tracked"
    );
    assert_eq!(
        ws.capture_problem(&ManifestName::Absent)
            .expect("the capture's question"),
        None,
        "`git add -A` does not treat a directory whose files are tracked as a repository"
    );

    test_fixture::remove_dir_all(repo.join("lib").join(".git")).expect("the `.git` removed");
    test_fixture::remove_file(&place).expect("the tracked file deleted");
    test_fixture::create_dir(&place).expect("an ordinary directory in its place");
    test_fixture::write_file(place.join("plain.txt"), "plain\n").expect("an ordinary file");
    assert_eq!(
        ws.capture_problem(&ManifestName::Absent)
            .expect("the capture's question"),
        None,
        "an ordinary directory in a tracked file's place is no repository"
    );
}

#[cfg(unix)]
#[test]
fn a_capture_looks_for_a_repository_behind_no_link() {
    let (_tree, repo) = temp_repo("capture-behind-no-link");
    test_fixture::create_dir(repo.join("deep")).expect("a tracked directory");
    test_fixture::write_file(repo.join("deep").join("vendor"), "a file\n")
        .expect("a file one directory down");
    commit_all(&repo, "a file one directory down");
    let ws = Workspace::open(&repo).expect("open");

    test_fixture::remove_dir_all(repo.join("deep")).expect("the directory removed");
    test_fixture::symlink("deep", repo.join("deep")).expect("a link to itself");
    assert_eq!(
        ws.capture_problem(&ManifestName::Absent)
            .expect("a link to itself is no repository and no error"),
        None
    );

    test_fixture::remove_file(repo.join("deep")).expect("the link removed");
    test_fixture::write_file(repo.join(".gitignore"), "hidden/\n").expect("the ignore rule");
    let hidden = repo.join("hidden").join("vendor");
    test_fixture::create_dir_all(&hidden).expect("an ignored directory");
    run_git(&hidden, &["init", "-q"]);
    test_fixture::symlink("hidden", repo.join("deep")).expect("a link to the ignored directory");
    assert!(
        repo.join("deep").join("vendor").join(".git").is_dir(),
        "through the link, a repository stands at the recorded name"
    );
    assert_eq!(
        ws.capture_problem(&ManifestName::Absent)
            .expect("the capture's question"),
        None,
        "the walk stops at the link, as Git's does"
    );
}

/// Git goes through a junction, as the plain repository here shows, so the
/// capture finds a repository behind one, also where the index records a link.
#[cfg(windows)]
#[test]
fn a_capture_finds_a_repository_behind_a_junction() {
    let (tree, repo) = temp_repo("capture-behind-a-junction");
    let outside = tree.path().join("outside");
    let vendor = outside.join("vendor");
    test_fixture::create_dir_all(&vendor).expect("a folder outside the repository");
    run_git(&vendor, &["init", "-q"]);
    test_fixture::write_file(vendor.join("inner.txt"), "inner\n").expect("the inner file");
    run_git(&vendor, &["config", "user.email", "test@upstroke.local"]);
    run_git(&vendor, &["config", "user.name", "upstroke tests"]);
    commit_all(&vendor, "the outside repository's commit");
    let plain = tree.path().join("plain");
    test_fixture::create_dir(&plain).expect("the plain repository");
    run_git(&plain, &["init", "-q"]);
    for checkout in [&repo, &plain] {
        let deep = checkout.join("deep");
        test_fixture::create_dir(&deep).expect("a tracked directory");
        test_fixture::write_file(deep.join("vendor"), "a file\n").expect("a tracked file");
        run_git(checkout, &["add", "-A"]);
        test_fixture::remove_dir_all(&deep).expect("the directory removed");
        wm_fixture::link_directory(&outside, &deep);
        let kind = fs::symlink_metadata(&deep)
            .expect("the junction can be looked at")
            .file_type();
        assert!(
            kind.is_symlink() && !kind.is_dir(),
            "the standard library calls a junction a link"
        );
    }
    run_git(&plain, &["add", "-A"]);
    let staged = run_git(&plain, &["ls-files", "--stage", "deep/vendor"]);
    assert!(
        staged.starts_with(b"160000 "),
        "Git records the repository behind the junction: {}",
        String::from_utf8_lossy(&staged)
    );

    let ws = Workspace::open(&repo).expect("open");
    assert_eq!(
        ws.capture_problem(&ManifestName::Absent)
            .expect("the capture's question"),
        Some(a_repository_in_a_recorded_place("deep/vendor"))
    );

    wm_fixture::unlink_directory(&repo.join("deep"));
    run_git(
        &repo,
        &["rm", "--quiet", "--force", "--cached", "deep/vendor"],
    );
    for checkout in [&repo, &plain] {
        test_fixture::write_file(checkout.join("target"), "vendor").expect("a link's text");
        let object = String::from_utf8(run_git(checkout, &["hash-object", "-w", "target"]))
            .expect("an object id is ASCII");
        let entry = format!("120000,{},link", object.trim());
        run_git(checkout, &["update-index", "--add", "--cacheinfo", &entry]);
        wm_fixture::link_directory(&vendor, &checkout.join("link"));
    }
    run_git(&plain, &["add", "-A"]);
    let staged = run_git(&plain, &["ls-files", "--stage", "link"]);
    assert!(
        staged.starts_with(b"160000 "),
        "Git records the repository behind the junction in the link's place: {}",
        String::from_utf8_lossy(&staged)
    );
    assert_eq!(
        ws.capture_problem(&ManifestName::Absent)
            .expect("the capture's question"),
        Some(a_repository_in_a_recorded_place("link")),
        "a junction where the index records a link is looked into"
    );
}

/// `Path::is_relative` calls more targets relative than lead on from a link's
/// own folder: everywhere the empty one, on Windows also one with a root and no
/// drive and one with a drive and no root.
#[test]
fn a_link_leads_on_from_its_folder_only_by_a_name_or_a_dot() {
    use crate::workspace::capture_check::starts_from_its_folder;

    for (target, leads_on) in [
        ("folder", true),
        ("folder/deeper", true),
        (".", true),
        ("./folder", true),
        ("..", true),
        ("../folder", true),
        ("", false),
        ("/folder", false),
    ] {
        assert_eq!(
            starts_from_its_folder(Path::new(target)),
            leads_on,
            "{target:?}"
        );
    }
    #[cfg(windows)]
    {
        for target in [
            r"\folder",
            "C:folder",
            r"C:\folder",
            r"\\server\share\folder",
            r"\\?\C:\folder",
            r"\\?\UNC\server\share\folder",
            r"\\?\Volume{00000000-0000-0000-0000-000000000000}\folder",
            r"\??\C:\folder",
            r"\GLOBAL??\C:\folder",
            r"\Device\HarddiskVolume1\folder",
        ] {
            assert!(!starts_from_its_folder(Path::new(target)), "{target}");
        }
    }
}

/// `\GLOBAL??\C:\x` leads where `C:\x` does. A junction can store it, and the
/// standard library reads it back as it stands, with a root and no drive. Git
/// goes by the kind of link and not by its target, as the plain repository
/// here shows, so the capture looks behind this junction too. Through one that
/// stores a bare name Git reaches nothing, which is why such a target can be
/// taken for a symbolic link's.
#[cfg(windows)]
#[test]
fn a_capture_looks_behind_a_junction_whatever_path_it_stores() {
    let (tree, repo) = temp_repo("capture-junction-stored-path");
    let plain = tree.path().join("plain");
    let vendor = tree.path().join("vendor");
    let bare_name = tree.path().join("bare-name");
    let nested = bare_name.join("nested");
    for folder in [&plain, &vendor, &bare_name, &nested] {
        test_fixture::create_dir(folder).expect("a folder for a repository");
        run_git(folder, &["init", "-q"]);
    }
    for holder in [&vendor, &nested] {
        run_git(holder, &["config", "user.email", "test@upstroke.local"]);
        run_git(holder, &["config", "user.name", "upstroke tests"]);
        test_fixture::write_file(holder.join("inner.txt"), "inner\n").expect("the inner file");
        commit_all(holder, "the commit a staging would record");
    }
    test_fixture::write_file(bare_name.join(".gitignore"), "nested/\n").expect("the ignore rule");
    for checkout in [&repo, &plain, &bare_name] {
        test_fixture::write_file(checkout.join("target"), "vendor").expect("a link's text");
        let object = String::from_utf8(run_git(checkout, &["hash-object", "-w", "target"]))
            .expect("an object id is ASCII");
        let entry = format!("120000,{},link", object.trim());
        run_git(checkout, &["update-index", "--add", "--cacheinfo", &entry]);
    }

    let real = fs::canonicalize(&vendor).expect("the folder's real path");
    let real = real.to_str().expect("a scratch path is UTF-8");
    let from_the_drive = real
        .strip_prefix(r"\\?\")
        .expect("Windows gives a real path with this prefix");
    let stored = format!(r"\GLOBAL??\{from_the_drive}");
    for checkout in [&repo, &plain] {
        let link = checkout.join("link");
        wm_fixture::junction_storing(&stored, &link).expect("a junction that stores this path");
        let target = fs::read_link(&link).expect("the junction's target");
        assert_eq!(target, Path::new(&stored), "read back as it stands");
        assert!(
            target.is_relative(),
            "the condition before the repair, `is_relative` alone, takes this junction for the \
             recorded link"
        );
    }
    run_git(&plain, &["add", "-A"]);
    let staged = run_git(&plain, &["ls-files", "--stage", "link"]);
    assert!(
        staged.starts_with(b"160000 "),
        "Git records the repository behind the junction: {}",
        String::from_utf8_lossy(&staged)
    );
    let ws = Workspace::open(&repo).expect("open");
    assert_eq!(
        ws.capture_problem(&ManifestName::Absent)
            .expect("the capture's question"),
        Some(a_repository_in_a_recorded_place("link")),
        "the capture looks behind the junction"
    );

    // Windows may also refuse to store a bare name.
    if wm_fixture::junction_storing("nested", &bare_name.join("link")).is_ok() {
        let added = wm_fixture::git_out(&bare_name, &["add", "-A"]);
        let staged = run_git(&bare_name, &["ls-files", "--stage", "link"]);
        assert!(
            !staged.starts_with(b"160000 "),
            "Git reaches no repository through a junction that stores a bare name: {}{}",
            String::from_utf8_lossy(&staged),
            String::from_utf8_lossy(&added.stderr)
        );
    }
}

#[test]
fn a_capture_names_a_path_under_a_filter_and_runs_no_filter() {
    let (tree, repo) = temp_repo("capture-filter");
    let marker = tree.path().join("filter-ran");
    #[cfg(unix)]
    let command = "printf 'ran\\n' > ../filter-ran; cat";
    #[cfg(not(unix))]
    let command = "cat";
    run_git(&repo, &["config", "filter.upstroke-capture.clean", command]);
    run_git(&repo, &["config", "filter.upstroke-capture.smudge", "cat"]);
    test_fixture::write_file(
        repo.join(".gitattributes"),
        "covered.txt filter=upstroke-capture\n",
    )
    .expect("the attribute");
    test_fixture::write_file(repo.join("covered.txt"), "covered\n").expect("the covered file");
    let ws = Workspace::open(&repo).expect("open");

    let expected = ws
        .worktree_filter_problem("git add")
        .expect("the filter question")
        .expect("the covered file is under a filter");
    assert!(expected.contains("covered.txt"), "{expected}");
    assert_eq!(
        ws.capture_problem(&ManifestName::Absent)
            .expect("the capture's question"),
        Some(expected)
    );

    #[cfg(unix)]
    {
        assert!(
            !marker.exists(),
            "asking the question ran no filter: {}",
            marker.display()
        );
        run_git(&repo, &["add", "-A"]);
        assert!(
            marker.exists(),
            "Git's own staging runs the filter, so the marker measures something"
        );
    }
    #[cfg(not(unix))]
    let _ = marker;
}

/// Until the staging has taken it out, a deleted attributes file still answers
/// from the index. The capture refuses a new file under such a rule only while
/// the configuration names the filter, by any key and in Git's own spelling.
/// The question of a schema 1 to 3 run and those about a staged tree refuse
/// every name.
#[test]
fn a_deleted_rule_refuses_a_new_file_only_while_its_filter_is_configured() {
    let (_tree, repo) = temp_repo("capture-deleted-rule");
    let attributes = repo.join(".gitattributes");
    test_fixture::write_file(&attributes, "new.asset filter=retired\n").expect("the rule");
    commit_all(&repo, "a rule for a file that is not there");
    test_fixture::write_file(repo.join("new.asset"), "new\n").expect("the new file");
    let ws = Workspace::open(&repo).expect("open");
    let capture = |what: &str| {
        ws.capture_problem(&ManifestName::Absent)
            .unwrap_or_else(|error| panic!("{what}: {error}"))
    };
    let staged_is_refused = || {
        run_git(&repo, &["add", "-A"]);
        let staged = ws.staged_tree_oid().expect("the staged tree");
        let answers = [
            ws.review_input_problem_for_tree(&staged),
            ws.tree_input_problem(&staged),
        ]
        .map(|answer| answer.expect("an answer").is_some());
        run_git(&repo, &["reset", "-q"]);
        answers
    };

    assert_eq!(capture("the rule stays, no such filter"), None);
    assert_eq!(staged_is_refused(), [true, true], "the tree names it");

    test_fixture::remove_file(&attributes).expect("the rule goes");
    assert_eq!(capture("the rule is deleted, no such filter"), None);
    assert_eq!(staged_is_refused(), [false, false], "the tree names none");
    assert!(
        ws.worktree_filter_problem("git add")
            .expect("the question of a schema 1 to 3 run")
            .is_some(),
        "a schema 1 to 3 run asks as before"
    );

    run_git(&repo, &["config", "filter.Retired.clean", "cat"]);
    assert_eq!(capture("a filter in another case"), None);
    run_git(&repo, &["config", "filter.retired.required", "true"]);
    assert_eq!(
        capture("a filter with a key and no program"),
        Some(
            "working-tree path `new.asset` uses clean/smudge filter `retired`; refusing before \
             git add can execute configured filter code"
                .to_owned()
        )
    );
}

/// The capture's answer for `path` under the filter `upstroke-capture`, as
/// `filter_problem_for_paths` writes it.
fn under_the_capture_filter(path: &str) -> String {
    format!(
        "working-tree path `{path}` uses clean/smudge filter `upstroke-capture`; refusing \
         before git add can execute configured filter code"
    )
}

/// A repository whose seed commit adds `tracked` beside its own file, and
/// whose filter `upstroke-capture` writes a marker beside the repository when
/// it runs (on Unix). Returns the scratch tree, the repository and the marker.
fn a_repository_with_the_capture_filter(
    tag: &str,
    tracked: &[(&str, &str)],
) -> (crate::rundir::scratch_tree::ScratchTree, PathBuf, PathBuf) {
    let (tree, repo) = temp_repo(tag);
    for (path, content) in tracked {
        let place = repo.join(path);
        if let Some(parent) = place.parent() {
            test_fixture::create_dir_all(parent).expect("the tracked file's directory");
        }
        test_fixture::write_file(&place, content).expect("a tracked file");
    }
    commit_all(&repo, "the tracked files");
    let marker = tree.path().join("filter-ran");
    #[cfg(unix)]
    let command = "printf 'ran\\n' > ../filter-ran; cat";
    #[cfg(not(unix))]
    let command = "cat";
    run_git(&repo, &["config", "filter.upstroke-capture.clean", command]);
    run_git(&repo, &["config", "filter.upstroke-capture.smudge", "cat"]);
    (tree, repo, marker)
}

#[test]
fn a_capture_asks_for_a_filter_over_the_paths_it_would_stage() {
    use crate::workspace_manager::RESOLUTION_MANIFEST;

    let (_tree, repo, marker) = a_repository_with_the_capture_filter(
        "capture-filter-staged-paths",
        &[
            ("deleted.txt", "deleted\n"),
            ("gone/inside.txt", "inside\n"),
            ("changed.txt", "changed\n"),
        ],
    );
    #[cfg(unix)]
    {
        test_fixture::symlink("changed.txt", repo.join("link")).expect("a link");
        commit_all(&repo, "a tracked link");
    }
    let ws = Workspace::open(&repo).expect("open");
    let manifest = ManifestName::Manifest {
        spelling: RESOLUTION_MANIFEST.to_owned(),
        ignored: false,
        displaces_directory: false,
    };

    // A deleted path, a path whose directory is gone and the worker's
    // untracked manifest, each under the filter: the staging reads none of
    // them, so the capture passes, where the question over every recorded
    // path refuses.
    let passed = format!(
        "deleted.txt filter=upstroke-capture\n\
         gone/inside.txt filter=upstroke-capture\n\
         {RESOLUTION_MANIFEST} filter=upstroke-capture\n"
    );
    test_fixture::write_file(repo.join(".gitattributes"), &passed).expect("the attributes");
    test_fixture::remove_file(repo.join("deleted.txt")).expect("a tracked file deleted");
    test_fixture::remove_dir_all(repo.join("gone")).expect("a tracked directory removed");
    test_fixture::write_file(repo.join(RESOLUTION_MANIFEST), "resolved c.txt\n")
        .expect("the worker's manifest");
    assert!(
        ws.worktree_filter_problem("git add")
            .expect("the filter question over every recorded path")
            .is_some(),
        "the attributes put recorded paths under the filter"
    );
    assert_eq!(
        ws.capture_problem(&manifest)
            .expect("the capture's question"),
        None,
        "no path the staging would read is under a filter"
    );

    // A changed tracked path, an untracked one and a link, each under the
    // filter beside those passed, are each named.
    test_fixture::write_file(repo.join("changed.txt"), "changed again\n")
        .expect("a tracked file changed");
    test_fixture::write_file(repo.join("new.txt"), "new\n").expect("an untracked file");
    let mut refused = vec!["changed.txt", "new.txt"];
    if cfg!(unix) {
        refused.push("link");
    }
    for path in refused {
        test_fixture::write_file(
            repo.join(".gitattributes"),
            format!("{passed}{path} filter=upstroke-capture\n"),
        )
        .expect("the attributes");
        assert_eq!(
            ws.capture_problem(&manifest)
                .expect("the capture's question"),
            Some(under_the_capture_filter(path)),
            "`{path}` is named"
        );
    }

    // A tracked file of the manifest's name is the repository's, and counts
    // like any other.
    let (_tracking_tree, tracking, tracking_marker) = a_repository_with_the_capture_filter(
        "capture-filter-tracked-manifest",
        &[(RESOLUTION_MANIFEST, "the repository's own data\n")],
    );
    test_fixture::write_file(
        tracking.join(".gitattributes"),
        format!("{RESOLUTION_MANIFEST} filter=upstroke-capture\n"),
    )
    .expect("the attributes");
    let tracking_ws = Workspace::open(&tracking).expect("open");
    assert_eq!(
        tracking_ws
            .capture_problem(&ManifestName::Tracked {
                spelling: RESOLUTION_MANIFEST.to_owned(),
            })
            .expect("the capture's question"),
        Some(under_the_capture_filter(RESOLUTION_MANIFEST))
    );

    #[cfg(unix)]
    {
        assert!(
            !marker.exists() && !tracking_marker.exists(),
            "asking the question ran no filter"
        );
        // Changed, so that Git's staging reads the file whatever its index
        // entry's timestamps say.
        test_fixture::write_file(
            tracking.join(RESOLUTION_MANIFEST),
            "the repository's own data, changed\n",
        )
        .expect("the tracked manifest changed");
        run_git(&tracking, &["add", "-A"]);
        assert!(
            tracking_marker.exists(),
            "Git's own staging runs the filter, so the marker measures something"
        );
    }
    #[cfg(not(unix))]
    let _ = (marker, tracking_marker);
}

#[cfg(unix)]
#[test]
fn a_capture_names_a_recorded_path_it_may_not_look_at() {
    let (_tree, repo) = temp_repo("capture-unreadable-place");
    test_fixture::create_dir(repo.join("locked")).expect("a tracked directory");
    test_fixture::write_file(repo.join("locked").join("inside.txt"), "inside\n")
        .expect("a tracked file");
    commit_all(&repo, "a tracked directory");
    let ws = Workspace::open(&repo).expect("open");

    let locked = repo.join("locked");
    // Declared after the scratch tree, so its `Drop` gives the directory its
    // mode back before the tree is removed.
    let _restored = wm_fixture::ModeRestored::of(&locked);
    // A directory of mode 0 can be neither listed nor searched; one of mode
    // 0o600 can be listed but not searched. In both the file cannot be
    // looked at.
    for mode in [0, 0o600] {
        wm_fixture::set_mode(&locked, mode);
        let looked = fs::symlink_metadata(locked.join("inside.txt"));
        assert!(
            looked
                .as_ref()
                .is_err_and(|error| error.kind() == std::io::ErrorKind::PermissionDenied),
            "a file in a directory of mode {mode:o} can still be looked at ({looked:?}), so the \
             test runs as root and its mode binds nothing; run it as an ordinary user"
        );

        assert_eq!(
            ws.capture_problem(&ManifestName::Absent)
                .expect("the capture's question"),
            Some(
                "`locked/inside.txt` cannot be read, so Upstroke cannot tell whether a Git \
                 repository stands there. Say in your answer that the worker must leave every \
                 file and directory readable. The next attempt starts in a fresh worktree."
                    .to_owned()
            ),
            "the directory's mode is {mode:o}"
        );
    }
}

/// The object id of `revision`, e.g. `HEAD:<path>` for a committed file.
#[cfg(unix)]
fn object_of(repo: &Path, revision: &str) -> String {
    String::from_utf8(run_git(repo, &["rev-parse", revision]))
        .expect("an object id is ASCII")
        .trim()
        .to_owned()
}

/// Three recorded paths whose names no folder can hold: nothing can stand
/// under such a name, so the walk reads each as gone and the capture passes.
#[cfg(unix)]
#[test]
fn a_capture_passes_a_recorded_name_no_folder_can_hold() {
    let (_tree, repo) = temp_repo("capture-name-too-long");
    test_fixture::create_dir(repo.join("tracked")).expect("a tracked folder");
    test_fixture::write_file(repo.join("tracked").join("inside.txt"), "inside\n")
        .expect("a file in it");
    commit_all(&repo, "a tracked folder");
    let ws = Workspace::open(&repo).expect("open");
    let object = object_of(&repo, "HEAD:tracked/inside.txt");

    // The folder takes another letter than the name at the top: the index
    // does not hold a file and a folder of one name.
    let at_the_top = "a".repeat(300);
    let in_the_folder = format!("tracked/{}", "a".repeat(300));
    let folder = "b".repeat(300);
    let below_the_folder = format!("{folder}/inside.txt");
    for path in [&at_the_top, &in_the_folder, &below_the_folder] {
        run_git(
            &repo,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("100644,{object},{path}"),
            ],
        );
    }
    for place in [&at_the_top, &in_the_folder, &folder] {
        let looked = fs::symlink_metadata(ws.root().join(place));
        assert!(
            looked.as_ref().is_err_and(|error| !matches!(
                error.kind(),
                std::io::ErrorKind::NotFound
                    | std::io::ErrorKind::NotADirectory
                    | std::io::ErrorKind::PermissionDenied
            )),
            "a look at a name of 300 bytes fails for its length, neither as an absent place nor \
             as a forbidden one: {looked:?}"
        );
    }

    assert_eq!(
        ws.capture_problem(&ManifestName::Absent)
            .expect("the capture's question"),
        None,
        "nothing can stand under a name no folder can hold"
    );
}

/// A look that fails as too long means that nothing can stand at the path
/// only when the path's last name is longer than 255 bytes and the path as a
/// whole is not too long. Each path is handed with the error the system itself
/// gives for a name of 300 bytes, because a file system with a shorter limit
/// than the system's is no part of a test machine.
#[cfg(unix)]
#[test]
fn a_too_long_look_means_nothing_only_for_a_last_name_over_255_bytes() {
    use crate::workspace::capture_check::a_name_is_too_long;

    let (_tree, repo) = temp_repo("capture-too-long-look");
    let too_long = fs::symlink_metadata(repo.join("a".repeat(300)))
        .expect_err("no folder holds a name of 300 bytes");
    let folders = "/d".repeat(64 * 1024);
    for (what, path, nothing) in [
        ("short names", "/tracked/inside.txt".to_owned(), false),
        (
            "a folder's name of 300 bytes and a short last name",
            format!("/{}/inside.txt", "b".repeat(300)),
            false,
        ),
        (
            "a last name of 255 bytes",
            format!("/tracked/{}", "a".repeat(255)),
            false,
        ),
        (
            "a last name of 256 bytes",
            format!("/tracked/{}", "a".repeat(256)),
            true,
        ),
        (
            "a last name of 300 bytes on a path too long as a whole",
            format!("{folders}/{}", "a".repeat(300)),
            false,
        ),
    ] {
        assert_eq!(
            a_name_is_too_long(Path::new(&path), &too_long),
            nothing,
            "{what}"
        );
    }
}

/// A recorded path that only its absolute form makes too long for the system:
/// Git reaches it from the worktree's root, writes it and would run its
/// filter, so the capture asks about it.
#[cfg(unix)]
#[test]
fn a_capture_asks_about_a_path_only_its_absolute_form_makes_too_long() {
    let (_tree, repo, marker) = a_repository_with_the_capture_filter(
        "capture-path-too-long",
        &[("tracked.txt", "tracked\n")],
    );
    let ws = Workspace::open(&repo).expect("open");
    let object = object_of(&repo, "HEAD:tracked.txt");

    // Built under the folder the capture looks from.
    let answers_not_found = |path: &str| {
        fs::symlink_metadata(ws.root().join(path))
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    };
    let folder = "d".repeat(200);
    let mut folders = String::new();
    while answers_not_found(&format!("{folders}{folder}/f")) {
        folders.push_str(&folder);
        folders.push('/');
    }
    assert!(!folders.is_empty(), "the path has a first folder");
    let mut name = "f".to_owned();
    while answers_not_found(&format!("{folders}{name}")) {
        name.push('f');
    }
    let path = format!("{folders}{name}");

    test_fixture::create_dir_all(ws.root().join(&folders)).expect("the folders");
    run_git(
        &repo,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("100644,{object},{path}"),
        ],
    );
    run_git(&repo, &["checkout-index", "--", &path]);
    test_fixture::write_file(
        repo.join(".gitattributes"),
        format!("{folder}/** filter=upstroke-capture\n"),
    )
    .expect("the attributes");

    let deleted = run_git(&repo, &["ls-files", "--deleted", "-z"]);
    assert!(
        deleted.is_empty(),
        "Git wrote the file and finds it: {}",
        String::from_utf8_lossy(&deleted)
    );
    assert!(
        ws.worktree_filter_problem("git add")
            .expect("the filter question over every recorded path")
            .is_some(),
        "the attributes put the recorded path under the filter"
    );
    let error = fs::symlink_metadata(ws.root().join(&path))
        .expect_err("the absolute path is too long for the system");

    // The answer comes before the filter question, which a path read as
    // "nothing there" would not reach: the capture would then pass, and the
    // staging's Git would run the filter.
    assert_eq!(
        ws.capture_problem(&ManifestName::Absent)
            .expect("the capture's question"),
        Some(format!(
            "`{path}` cannot be looked at ({error}), so Upstroke cannot tell whether a Git \
             repository stands there. If the path is too long, shorten it in your repository or \
             say in your answer that the worker must not use it; otherwise check the disk first. \
             The next attempt starts in a fresh worktree."
        ))
    );
    assert!(
        !marker.exists(),
        "asking the question ran no filter: {}",
        marker.display()
    );
}

/// A recorded path that is not UTF-8, in its last name or in a folder's. On
/// Windows the engine cannot spell it, while Git finds a file there, so the
/// capture asks about it and no error ends the run.
#[cfg(windows)]
#[test]
fn a_capture_asks_about_a_recorded_path_that_is_not_utf8() {
    for (tag, recorded, named) in [
        ("file", &b"caf\xe9.txt"[..], "caf\u{fffd}.txt"),
        (
            "folder",
            &b"caf\xe9/inside.txt"[..],
            "caf\u{fffd}/inside.txt",
        ),
    ] {
        let (_tree, repo) = temp_repo(&format!("capture-not-utf8-{tag}"));
        let ws = Workspace::open(&repo).expect("open");
        let object = String::from_utf8(run_git(&repo, &["rev-parse", "HEAD:README.md"]))
            .expect("an object id is ASCII");
        let mut entry = format!("100644 {} 0\t", object.trim()).into_bytes();
        entry.extend_from_slice(recorded);
        entry.push(b'\n');
        ws.git_output_with_input(&["update-index", "--add", "--index-info"], entry)
            .expect("Git records the path");
        assert_eq!(
            ws.capture_problem(&ManifestName::Absent)
                .expect("the question is answered and no error ends the run"),
            Some(format!(
                "`{named}` cannot be looked at (the path is not UTF-8, and no task can finish \
                 until it is renamed in your repository), so Upstroke cannot tell whether a Git \
                 repository stands there. If the path is too long, shorten it in your repository \
                 or say in your answer that the worker must not use it; otherwise check the disk \
                 first. The next attempt starts in a fresh worktree."
            ))
        );
    }
}

/// The review-input read asks the tree and then the index before it runs
/// `git status`, which starts Git inside every repository the index records.
/// A committed submodule whose repository puts its file under a clean filter
/// of its own configuration is named over the staged tree by the tree's
/// entry, and over the tree of the commit before it by the index's, and the
/// filter, which writes a marker outside the worktree, never runs.
#[cfg(unix)]
#[test]
fn the_review_input_read_names_a_submodule_before_git_status_enters_it() {
    let (_child_tree, child) = temp_repo("review-submodule-child");
    let (tree, repo) = temp_repo("review-submodule-parent");
    let before = head_of(&repo);
    wm_fixture::git_os(
        &repo,
        &[
            OsStr::new("-c"),
            OsStr::new("protocol.file.allow=always"),
            OsStr::new("submodule"),
            OsStr::new("add"),
            OsStr::new("-q"),
            child.as_os_str(),
            OsStr::new("nested"),
        ],
    );
    let ws = Workspace::open(&repo).expect("open parent");
    ws.capture_diff().expect("stage the submodule");
    ws.commit("seed submodule").expect("commit the submodule");

    let marker = tree.path().join("planted-ran");
    let nested = repo.join("nested");
    test_fixture::write_file(nested.join(".gitattributes"), "README.md filter=planted\n")
        .expect("the nested attribute");
    run_git(
        &nested,
        &[
            "config",
            "filter.planted.clean",
            &format!("printf 'ran\\n' >> '{}'; cat", marker.display()),
        ],
    );
    // The committed length, or Git sees the change without reading the file.
    test_fixture::write_file(nested.join("README.md"), "SEED\n").expect("the nested edit");

    let staged = ws.staged_tree_oid().expect("the staged tree");
    let problem = ws
        .review_input_problem_for_tree(&staged)
        .expect("the review-input read")
        .expect("the staged tree's submodule is named");
    assert!(problem.contains("`nested`"), "{problem}");
    assert!(problem.contains("mode 160000"), "{problem}");
    assert!(
        !marker.exists(),
        "the read over the staged tree ran no filter: {}",
        marker.display()
    );

    let before_tree = format!("{before}^{{tree}}");
    let older = String::from_utf8(run_git(&repo, &["rev-parse", &before_tree]))
        .expect("an object id is ASCII")
        .trim()
        .to_owned();
    assert_eq!(
        ws.review_input_problem_for_tree(&older)
            .expect("the review-input read"),
        Some(recorded_as_a_repository("nested")),
        "a tree without the submodule, read while the index still records it"
    );
    assert!(
        !marker.exists(),
        "the read over the older tree ran no filter: {}",
        marker.display()
    );
}

/// The answer a program of the tests below appended to `file`, one `git config
/// --get hook.mine.enabled` for each time it ran: it ran, and each time the
/// hook was switched off.
#[cfg(unix)]
fn assert_every_answer_is_off(file: &Path, what: &str) {
    let answers = fs::read_to_string(file)
        .unwrap_or_else(|error| panic!("{what} started no filter: {error}"));
    assert!(
        answers.lines().next().is_some() && answers.lines().all(|answer| answer == "false"),
        "{what}: the hook is switched off in every program Git starts: {answers:?}"
    );
}

/// 2001-09-09T01:46:40Z and `seconds` more.
#[cfg(unix)]
fn in_2001(seconds: u64) -> std::time::SystemTime {
    std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000 + seconds)
}

/// Every command of a [`Workspace`] that runs without the hooks of a hooks
/// directory has those the configuration names switched off too, on every
/// version of Git, a hook named after [`Workspace::open`] included. `git
/// config --get hook.mine.enabled` answers `false` through
/// `git_with_private_hooks` and through `git_output_with_input`, in the
/// repository's checkout, over a private index and in a gate snapshot, and it
/// answers its default while the configuration names no such hook.
#[test]
fn every_command_that_runs_without_hooks_switches_the_configured_ones_off() {
    let (_tree, repo) = temp_repo("hookless-commands");
    let ws = Workspace::open(&repo).expect("open");
    let view = ws.with_private_index(ws.private_index_file("-hooks").expect("a private index"));
    let snapshot = ws.gate_snapshot().expect("the gate snapshot");
    let places = [
        ("the checkout", &ws),
        ("a private index", &view),
        ("a gate snapshot", snapshot.workspace()),
    ];
    let asked = ["config", "--default", "unset", "--get", "hook.mine.enabled"];
    let answer = |workspace: &Workspace| -> String {
        let answer = workspace.git_with_private_hooks(&asked);
        answer.expect("git config runs").trim().to_owned()
    };

    for (place, workspace) in places {
        assert_eq!(answer(workspace), "unset", "{place}: no hook is named");
    }
    run_git(&repo, &["config", "hook.mine.command", "true"]);
    run_git(&repo, &["config", "hook.mine.event", "post-commit"]);
    for (place, workspace) in places {
        assert_eq!(
            answer(workspace),
            "false",
            "{place}: `git_with_private_hooks` switches the hook off"
        );
        let with_input = workspace
            .git_output_with_input(&asked, Vec::new())
            .unwrap_or_else(|error| panic!("{place}: the hook has no switch: {error}"));
        assert_eq!(
            String::from_utf8_lossy(&with_input).trim(),
            "false",
            "{place}: `git_output_with_input` switches the hook off"
        );
    }
}

/// Every Git command of this module sets Git for Windows' own list of variables
/// to take away, in each of its three scopes, so that a list in the
/// configuration cannot take the `-c` switches from a Git it starts. The value
/// wins over the repository's, which wins over the user's and the system's. Git
/// on other systems only stores the setting, so the answer is asked for on each.
#[test]
fn every_git_command_sets_its_own_list_of_variables_to_take_away() {
    let (_tree, repo) = temp_repo("unset-env-vars");
    let ws = Workspace::open(&repo).expect("open");
    run_git(
        &repo,
        &["config", "core.unsetEnvVars", "GIT_CONFIG_PARAMETERS"],
    );
    let answer = ws
        .git(&["config", "--get", "core.unsetEnvVars"])
        .expect("git config runs");
    assert_eq!(answer.trim(), "PERL5LIB");
    for scope in [
        GitScope::Checkout,
        GitScope::Registry,
        GitScope::WorkTree { checkout: &repo },
    ] {
        let command = git_command(&repo, scope);
        let args: Vec<_> = command.get_args().collect();
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-c", "core.unsetEnvVars=PERL5LIB"]),
            "{scope:?}: {args:?}"
        );
    }
}

/// Every Git command of this module goes without the variables by which Git for
/// Windows starts a program the environment names, in each of its three scopes.
#[test]
fn every_git_command_goes_without_the_variables_that_name_a_program() {
    let (_tree, repo) = temp_repo("program-variables");
    for scope in [
        GitScope::Checkout,
        GitScope::Registry,
        GitScope::WorkTree { checkout: &repo },
    ] {
        let command = git_command(&repo, scope);
        for name in ["GIT_ASK_YESNO", "GIT_STRACE_COMMANDS"] {
            assert!(
                command
                    .get_envs()
                    .any(|(key, value)| key == name && value.is_none()),
                "{scope:?} keeps {name}"
            );
        }
    }
}

/// A capture fetches no object that a partial clone lacks, so no program the
/// remote names and no hook runs for a fetch. The clone here was filled without
/// Git: its one file was written by hand and `git reset` matched the index to
/// it, so the file's content is not in the store. The capture's diff of a
/// change to that file needs it, fails, and names it. Plain Git, asked for the
/// same content, starts the remote's program.
///
/// The program shows the fetch on every version of Git. The hook could run
/// only with one that takes hooks from the configuration (2.54 and later).
#[cfg(unix)]
#[test]
fn a_capture_fetches_no_object_a_partial_clone_lacks() {
    let (tree, origin) = temp_repo("no-fetch-origin");
    run_git(&origin, &["config", "uploadpack.allowFilter", "true"]);
    let url = format!("file://{}", origin.display());
    run_git(
        tree.path(),
        &[
            "clone",
            "-q",
            "--no-checkout",
            "--filter=blob:none",
            &url,
            "partial",
        ],
    );
    let partial = tree.path().join("partial");
    test_fixture::write_file(partial.join("README.md"), "seed\n").expect("the file, by hand");
    run_git(&partial, &["reset", "-q"]);
    let lacking = String::from_utf8(run_git(&partial, &["rev-parse", "HEAD:README.md"]))
        .expect("an object id is ASCII");
    let marker = tree.path().join("program-ran");
    let program = format!("printf 'ran\\n' >> '{}'; :", marker.display());
    for (key, value) in [
        ("remote.origin.uploadpack", program.as_str()),
        ("hook.late.event", "reference-transaction"),
        ("hook.late.command", program.as_str()),
    ] {
        run_git(&partial, &["config", key, value]);
    }

    let ws = Workspace::open(&partial).expect("open");
    test_fixture::write_file(partial.join("README.md"), "changed\n").expect("a change");
    let refused = ws
        .capture_diff()
        .expect_err("the old content is not there")
        .to_string();
    assert!(refused.contains(lacking.trim()), "{refused}");
    assert!(!marker.exists(), "a program ran for the engine's Git");

    let plain = wm_fixture::git_out(&partial, &["cat-file", "blob", lacking.trim()]);
    assert!(
        !plain.status.success() && marker.exists(),
        "plain Git starts the remote's program: {plain:?}"
    );
}

/// Every Git command of this module, in each of its three scopes, may start no
/// transport, goes without the variable that hides a missing object, and has
/// the user's program for alternate references and address for bundles off.
#[test]
fn every_git_command_is_kept_from_a_transport_and_told_of_a_missing_object() {
    let (_tree, repo) = temp_repo("no-transport");
    for scope in [
        GitScope::Checkout,
        GitScope::Registry,
        GitScope::WorkTree { checkout: &repo },
    ] {
        let command = git_command(&repo, scope);
        let envs: Vec<_> = command.get_envs().collect();
        for wanted in [
            (OsStr::new("GIT_ALLOW_PROTOCOL"), Some(OsStr::new(""))),
            (OsStr::new("GIT_NO_LAZY_FETCH"), None),
        ] {
            assert!(
                envs.contains(&wanted),
                "{scope:?} lacks {wanted:?}: {envs:?}"
            );
        }
        for switch in ["core.alternateRefsCommand=true", "fetch.bundleURI="] {
            assert!(
                command.get_args().any(|arg| arg == switch),
                "{scope:?} lacks {switch}"
            );
        }
    }
}

/// Where Git cannot read an attributes file, because a partial clone lacks its
/// content, the check refuses and names the object. It neither fetches nor
/// takes the file for one without a filter. A file that stands in the worktree
/// is read first, so nothing is missing then.
#[cfg(unix)]
#[test]
fn an_attributes_file_that_cannot_be_read_is_refused() {
    let (tree, origin) = temp_repo("lacking-attributes");
    let attributes = origin.join(".gitattributes");
    test_fixture::write_file(&attributes, "*.txt filter=evil\n").expect("a filter");
    test_fixture::write_file(origin.join("a.txt"), "a\n").expect("a file under it");
    commit_all(&origin, "a filter");
    test_fixture::write_file(&attributes, "*.md -text\n").expect("no filter");
    commit_all(&origin, "no filter");
    for key in ["uploadpack.allowFilter", "uploadpack.allowAnySHA1InWant"] {
        run_git(&origin, &["config", key, "true"]);
    }
    let url = format!("file://{}", origin.display());
    run_git(
        tree.path(),
        &["clone", "-q", "--filter=blob:none", &url, "partial"],
    );
    let partial = tree.path().join("partial");
    let lacking = object_of(&partial, "HEAD~1:.gitattributes");
    let earlier = object_of(&partial, "HEAD~1^{tree}");
    let marker = tree.path().join("program-ran");
    let program = format!("printf 'ran\\n' >> '{}'; :", marker.display());
    run_git(&partial, &["config", "remote.origin.uploadpack", &program]);
    run_git(&partial, &["read-tree", "HEAD~1"]);

    let ws = Workspace::open(&partial).expect("open");
    assert_eq!(
        ws.capture_problem(&ManifestName::Absent)
            .expect("the worktree's file answers"),
        None
    );
    test_fixture::remove_file(partial.join(".gitattributes")).expect("the file goes");
    for answer in [
        ws.capture_problem(&ManifestName::Absent),
        ws.tree_input_problem(&earlier),
    ] {
        let problem = answer.expect("no error").expect("a refusal");
        assert!(problem.contains(&lacking), "{problem}");
    }
    assert!(!marker.exists(), "a program ran for the engine's Git");

    let plain = wm_fixture::git_out(&partial, &["check-attr", "filter", "--", "a.txt"]);
    assert!(
        !plain.status.success() && marker.exists(),
        "plain Git starts the remote's program: {plain:?}"
    );
}

/// Neither reading a commit's subject nor making a commit starts the program
/// the configuration names for signatures. Plain Git starts it.
#[cfg(unix)]
#[test]
fn no_signature_program_starts_for_a_commit_read_or_made_here() {
    let (tree, repo) = temp_repo("signature-program");
    let marker = tree.path().join("program-ran");
    let program = tree.path().join("signer");
    let script = format!(
        "#!/bin/sh\nprintf 'ran\\n' >> '{}'\nexit 1\n",
        marker.display()
    );
    test_fixture::write_file(&program, script).expect("the program");
    make_executable(&program);
    let raw = tree.path().join("signed-commit");
    let person = "t <t@t.invalid> 1 +0000";
    let tree_oid = object_of(&repo, "HEAD^{tree}");
    let commit = [
        format!("tree {tree_oid}"),
        format!("author {person}"),
        format!("committer {person}"),
        "gpgsig -----BEGIN PGP SIGNATURE-----".to_owned(),
        " ".to_owned(),
        " c2lnbmVk".to_owned(),
        " -----END PGP SIGNATURE-----".to_owned(),
        String::new(),
        "a signed commit\n".to_owned(),
    ]
    .join("\n");
    test_fixture::write_file(&raw, commit).expect("a signed commit, by hand");
    let raw = raw.to_str().expect("a UTF-8 path");
    let signed = String::from_utf8(run_git(&repo, &["hash-object", "-t", "commit", "-w", raw]))
        .expect("an object id is ASCII");
    let signed = signed.trim();
    let program = program.to_str().expect("a UTF-8 path");
    for (key, value) in [
        ("gpg.program", program),
        ("log.showSignature", "true"),
        ("commit.gpgSign", "true"),
    ] {
        run_git(&repo, &["config", key, value]);
    }

    let ws = Workspace::open(&repo).expect("open");
    assert_eq!(
        ws.commit_subject(signed).expect("its subject"),
        "a signed commit"
    );
    test_fixture::write_file(repo.join("README.md"), "changed\n").expect("a change");
    ws.capture_diff().expect("staged");
    ws.commit("made here")
        .expect("a commit without a signature");
    assert!(
        !marker.exists(),
        "the signature program ran for the engine's Git"
    );

    wm_fixture::git_out(&repo, &["log", "-1", "--format=%s", signed]);
    assert!(marker.exists(), "plain Git starts the signature program");
}

/// The two commands that make a gate worktree and look at it switch the
/// configured hooks off, on every version of Git: a program Git starts
/// inherits what `-c` set, so the filter over the repository's `README.md`
/// shows the switches of the command that started it. Its smudge command and
/// its clean command each append the answer of `git config --get
/// hook.mine.enabled` to a file of their own outside the repository.
/// `add_gate_worktree` runs the first, and `verify_gate_worktree` the second,
/// over a file whose modification time no longer is the index's.
#[cfg(unix)]
#[test]
fn the_commands_that_add_and_verify_a_gate_worktree_switch_the_configured_hooks_off() {
    let (tree, repo) = temp_repo("gate-hook-switches");
    test_fixture::write_file(repo.join(".gitattributes"), "README.md filter=probe\n")
        .expect("the attribute");
    commit_all(&repo, "a file under a filter");
    let commit = head_of(&repo);
    let ws = Workspace::open(&repo).expect("open");
    let answers = |command: &str| tree.path().join(format!("{command}-answers"));
    for command in ["smudge", "clean"] {
        run_git(
            &repo,
            &[
                "config",
                &format!("filter.probe.{command}"),
                &format!(
                    "git config --get hook.mine.enabled >> '{}'; cat",
                    answers(command).display()
                ),
            ],
        );
    }
    run_git(&repo, &["config", "hook.mine.command", "true"]);
    run_git(&repo, &["config", "hook.mine.event", "post-commit"]);
    let no_hooks = tree.path().join("no-hooks");
    test_fixture::create_dir(&no_hooks).expect("an empty directory");
    let gate = tree.path().join("gate");

    ws.add_gate_worktree(&gate, &no_hooks, &commit)
        .expect("the gate worktree");
    assert_every_answer_is_off(&answers("smudge"), "the add");

    test_fixture::set_modified_time(gate.join("README.md"), in_2001(0)).expect("an old file");
    ws.verify_gate_worktree(&gate, &no_hooks)
        .expect("the gate worktree holds the commit's files");
    assert_every_answer_is_off(&answers("clean"), "the look at the worktree");
}

/// The review-input read, whose `git status` writes the index of the checkout
/// it reads, runs no hook the configuration names. A tracked file's
/// modification time is not the index's, a hook for post-index-change appends
/// to a marker outside the repository, and
/// [`Workspace::review_input_problem_for_tree`] finds no problem, writes the
/// index and leaves no marker. Plain Git's `status` after it, over a file with
/// a time of its own again, runs the hook.
///
/// Before 2.54 Git runs no configured hook and this test shows nothing about
/// the switches;
/// [`every_command_that_runs_without_hooks_switches_the_configured_ones_off`]
/// shows them on every version.
#[cfg(unix)]
#[test]
fn the_review_input_read_runs_no_configured_hook() {
    let (tree, repo) = temp_repo("review-input-hook");
    let ws = Workspace::open(&repo).expect("open");
    test_fixture::write_file(repo.join("staged.txt"), "staged\n").expect("a change");
    ws.capture_diff().expect("stage the change");
    let staged = ws.staged_tree_oid().expect("the staged tree");
    let readme = repo.join("README.md");
    test_fixture::set_modified_time(&readme, in_2001(0)).expect("an old file");
    let marker = tree.path().join("hook-ran");
    run_git(
        &repo,
        &["config", "hook.on-index-change.event", "post-index-change"],
    );
    run_git(
        &repo,
        &[
            "config",
            "hook.on-index-change.command",
            &format!("echo ran >> '{}'; :", marker.display()),
        ],
    );
    let index = repo.join(".git").join("index");
    let index_before = fs::read(&index).expect("the index");

    assert_eq!(
        ws.review_input_problem_for_tree(&staged)
            .expect("the review-input read"),
        None,
        "the staged change is all there is"
    );
    assert_ne!(
        fs::read(&index).expect("the index"),
        index_before,
        "the read writes the index"
    );
    assert!(!marker.exists(), "the read runs no configured hook");

    test_fixture::set_modified_time(&readme, in_2001(1)).expect("an old file");
    run_git(&repo, &["status"]);
    let version = String::from_utf8(run_git(&repo, &["version"])).expect("a version is ASCII");
    let numbers: Vec<u32> = version
        .trim_start_matches("git version ")
        .split('.')
        .map_while(|number| number.trim().parse().ok())
        .collect();
    assert!(numbers.len() >= 2, "an unreadable version: {version}");
    assert_eq!(
        marker.exists(),
        numbers >= vec![2, 54],
        "plain Git's `status` runs the hook from 2.54 on, and this is {version}"
    );
}

/// A hook whose name holds an equals sign, which no switch can carry, stops
/// each command that runs without hooks before Git does, on every version of
/// Git, and the refusal names its key.
/// [`Workspace::ensure_execution_prerequisites`] meets it first, and a command
/// that reaches no hook still answers.
#[test]
fn a_hook_named_with_an_equals_sign_stops_a_command_that_runs_without_hooks() {
    let (_tree, repo) = temp_repo("hook-equals-sign");
    let ws = Workspace::open(&repo).expect("open");
    let head = head_of(&repo);
    ws.ensure_execution_prerequisites()
        .expect("nothing stops a run yet");
    run_git(&repo, &["config", "hook.a=b.command", "true"]);

    let refusal = ws
        .ensure_execution_prerequisites()
        .expect_err("the hook cannot be switched off")
        .to_string();
    assert!(
        refusal.contains("`hook.a=b.command`") && refusal.contains("rename the hook"),
        "the refusal names the key: {refusal}"
    );
    assert_eq!(
        ws.head_sha_full().expect("a read that reaches no hook"),
        head
    );
}

/// A filter the configuration names `unset` or `unspecified` is no way past
/// the filter question: `git check-attr` prints the same bytes for a path under
/// it as for a path under none, so the capture and the read of the captured
/// tree each refuse a path with that answer and start no program, also where an
/// attribute macro gives the answer or the attributes take the filter away.
/// Without such a filter the same attributes pass, also beside one whose name
/// only begins with the word and a dot, and a filter `unset` refuses no path
/// whose answer is `unspecified`.
#[test]
fn a_filter_named_like_an_answer_of_check_attr_is_refused() {
    for name in ["unset", "unspecified"] {
        let (tree, repo) = temp_repo(&format!("filter-named-{name}"));
        test_fixture::write_file(
            repo.join(".gitattributes"),
            format!("covered.txt filter={name}\n"),
        )
        .expect("the attribute");
        test_fixture::write_file(repo.join("covered.txt"), "covered\n").expect("a covered file");
        let ws = Workspace::open(&repo).expect("open");
        let asked = |what: &str| {
            ws.capture_problem(&ManifestName::Absent)
                .unwrap_or_else(|error| panic!("{name}, {what}: {error}"))
        };
        assert_eq!(asked("no such filter"), None);
        run_git(&repo, &["add", "-A"]);
        let captured = ws.staged_tree_oid().expect("the captured tree");
        assert_eq!(
            ws.review_input_problem_for_tree(&captured)
                .expect("the review-input read"),
            None
        );

        run_git(
            &repo,
            &["config", &format!("filter.{name}.other.clean"), "cat"],
        );
        assert_eq!(asked("a filter with a longer name"), None);

        let marker = tree.path().join("filter-ran");
        #[cfg(unix)]
        let command = "printf 'ran\\n' > ../filter-ran; cat";
        #[cfg(not(unix))]
        let command = "cat";
        run_git(&repo, &["config", &format!("filter.{name}.clean"), command]);
        // As long as the recorded content, so that Git has to read the file
        // through the filter to tell whether it changed.
        test_fixture::write_file(repo.join("covered.txt"), "altered\n")
            .expect("the covered file changed");
        let names_it = format!("names a clean/smudge filter `{name}`");
        let refused = asked("the filter is named").expect("the capture refuses");
        assert!(refused.contains(&names_it), "{refused}");
        let refused = ws
            .review_input_problem_for_tree(&captured)
            .expect("the review-input read")
            .expect("the read refuses");
        assert!(refused.contains(&names_it), "{refused}");
        let refused = ws
            .tree_input_problem(&captured)
            .expect("the captured tree's question")
            .expect("the tree is refused");
        assert!(refused.contains(&names_it), "{refused}");

        let mut spellings = vec![format!("[attr]under filter={name}\ncovered.txt under\n")];
        if name == "unset" {
            spellings.push("covered.txt -filter\n".to_owned());
        }
        for spelling in spellings {
            test_fixture::write_file(repo.join(".gitattributes"), &spelling)
                .expect("the attributes");
            let refused = asked(&spelling).expect("the capture refuses this spelling");
            assert!(refused.contains(&names_it), "{spelling}: {refused}");
        }

        test_fixture::write_file(repo.join(".gitattributes"), "").expect("no attribute");
        assert_eq!(
            asked("no attribute").is_some(),
            name == "unspecified",
            "only the filter `unspecified` stands for a path without the attribute"
        );

        #[cfg(unix)]
        {
            assert!(!marker.exists(), "no question starts the filter `{name}`");
            test_fixture::write_file(
                repo.join(".gitattributes"),
                format!("covered.txt filter={name}\n"),
            )
            .expect("the attribute");
            run_git(&repo, &["status"]);
            assert!(
                marker.exists(),
                "Git's own `status` starts it, so the marker measures something"
            );
        }
        #[cfg(not(unix))]
        let _ = marker;
    }
}
