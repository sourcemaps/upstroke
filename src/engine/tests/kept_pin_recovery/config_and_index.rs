#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::kept_pin_capture::*;
use super::super::*;
use super::a_pinned_refusal;

fn autocrlf_through(repo: &Path, condition: &str) {
    let settings = repo.with_file_name("autocrlf.inc");
    fs_write(&settings, "[core]\n\tautocrlf = true\n").expect("the included settings");
    let settings = settings.to_string_lossy().replace('\\', "/");
    let git_dir = git_in(repo, &["rev-parse", "--absolute-git-dir"])
        .trim()
        .to_owned();
    match condition {
        "onbranch" => {
            git_in(
                repo,
                &[
                    "config",
                    "--add",
                    "includeIf.onbranch:upstroke/**.path",
                    &settings,
                ],
            );
        }
        "gitdir-exact" => {
            git_in(
                repo,
                &[
                    "config",
                    "--add",
                    &format!("includeIf.gitdir:{git_dir}.path"),
                    &settings,
                ],
            );
        }
        "gitdir-suffix" => {
            git_in(
                repo,
                &[
                    "config",
                    "--add",
                    "includeIf.gitdir:**/.git.path",
                    &settings,
                ],
            );
        }
        "worktree-relative" => {
            git_in(repo, &["config", "extensions.worktreeConfig", "true"]);
            fs_write(
                Path::new(&git_dir).join("config.worktree"),
                "[include]\n\tpath = autocrlf-wt.inc\n",
            )
            .expect("config.worktree");
            fs_write(
                Path::new(&git_dir).join("autocrlf-wt.inc"),
                "[core]\n\tautocrlf = true\n",
            )
            .expect("the relative include");
        }
        "hasconfig" => {
            git_in(
                repo,
                &["remote", "add", "origin", "https://example.invalid/r.git"],
            );
            git_in(
                repo,
                &[
                    "config",
                    "--add",
                    "includeIf.hasconfig:remote.*.url:https://example.invalid/**.path",
                    &settings,
                ],
            );
        }
        _ => {
            let checkout = git_in(repo, &["rev-parse", "--show-toplevel"])
                .trim()
                .to_owned();
            git_in(
                repo,
                &[
                    "config",
                    "--add",
                    &format!("includeIf.gitdir:{checkout}/.upstroke/.path"),
                    &settings,
                ],
            );
        }
    }
}

fn a_condition_chooses_the_configuration(condition: &str, turns_it_on: bool) {
    let (_tree, repo) = rd1_repo(&format!("rd3-rd2-3-{condition}"));
    autocrlf_through(&repo, condition);
    let pin = a_pinned_refusal(&repo, shaping(crlf_output));
    let effective = git_in(&repo, &["config", "--get", "core.autocrlf"])
        .trim()
        .to_owned();
    assert_eq!(
        effective == "true",
        turns_it_on,
        "{condition}: the checkout's autocrlf is {effective}"
    );
    let stored: &[u8] = if turns_it_on {
        b"paid output\n"
    } else {
        b"paid output\r\n"
    };
    assert_eq!(
        blob_at(&repo, &pin, "tracked.txt"),
        Some(stored.to_vec()),
        "{condition}: the coordinator's pin, as the checkout's Git stores it"
    );
    resume_and_die_inside_the_attempt(&repo);
    let report = bounded_resume(condition, &repo, fake(Effect::EditFile))
        .unwrap_or_else(|error| panic!("{condition}: the second resume: {error:?}"));
    assert!(committed(&report, "t1"), "{condition}: {report:?}");
    assert_eq!(
        blob_at(&repo, &pin, "tracked.txt"),
        Some(stored.to_vec()),
        "{condition}: the pin holds the output"
    );
    assert_eq!(status_of(&repo), "", "{condition}: the checkout is clean");
}

pub(super) fn a_branch_conditioned_configuration_is_the_captures_configuration() {
    a_condition_chooses_the_configuration("onbranch", true);
}

pub(super) fn an_exact_gitdir_conditioned_configuration_is_the_captures_configuration() {
    a_condition_chooses_the_configuration("gitdir-exact", true);
}

pub(super) fn a_suffix_gitdir_conditioned_configuration_is_the_captures_configuration() {
    a_condition_chooses_the_configuration("gitdir-suffix", true);
}

pub(super) fn a_relative_include_in_the_worktree_configuration_is_the_captures_configuration() {
    a_condition_chooses_the_configuration("worktree-relative", true);
}

pub(super) fn a_remote_conditioned_configuration_is_read_alike() {
    a_condition_chooses_the_configuration("hasconfig", true);
}

pub(super) fn a_condition_only_a_private_directory_meets_changes_no_byte() {
    let (_tree, repo) = rd1_repo("rd3-rd2-3p");
    autocrlf_through(&repo, "private-only");
    assert_ne!(
        git_in(&repo, &["config", "--get", "core.autocrlf"]).trim(),
        "true",
        "the checkout itself does not meet the condition"
    );
    die_inside_an_attempt(&repo, "crlf");
    let report = bounded_resume("the resume", &repo, fake(Effect::EditFile)).expect("the resume");
    assert!(committed(&report, "t1"), "{report:?}");
    assert_eq!(
        blob_at(&repo, &kept_pin_of(&repo, 1), "tracked.txt"),
        Some(b"paid output\r\n".to_vec()),
        "the resume's pin holds the CRLF bytes exactly"
    );
}

fn status_reads(repo: &Path) -> bool {
    let status = TestCommand::new("git")
        .arg("-C")
        .arg(repo)
        .args(["status", "--porcelain"])
        .output()
        .expect("run git status");
    let listed = TestCommand::new("git")
        .arg("-C")
        .arg(repo)
        .args(["ls-files"])
        .output()
        .expect("run git ls-files");
    status.status.success() && listed.status.success()
}

fn split_the_checkouts_index(repo: &Path, through_config: bool) {
    if through_config {
        git_in(repo, &["config", "core.splitIndex", "true"]);
    }
    git_in(repo, &["config", "splitIndex.sharedIndexExpire", "now"]);
    git_in(repo, &["update-index", "--split-index"]);
    assert!(
        !shared_indexes_of(repo).is_empty(),
        "the checkout's index is split"
    );
}

pub(super) fn a_capture_leaves_a_split_index_readable_and_pins() {
    let (_tree, repo) = rd1_repo("rd4-rd3-1");
    split_the_checkouts_index(&repo, true);
    let run = bounded_run(
        "N1's arm on a split index",
        &repo,
        Some(record_shared_indexes_and_fail_after_capture),
        fake(Effect::EditFile),
    );
    let after = shared_indexes_of(&repo).join("\n");
    let at_the_arm = fs::read_to_string(shared_indexes_marker(&repo)).expect("the arm's record");
    let Err(UpstrokeError::WithWarnings(warned)) = &run else {
        panic!("the attempt's error, with the kept note: {run:?}");
    };
    assert!(
        warned
            .warnings
            .iter()
            .any(|warning| warning.contains("is kept in this checkout and pinned at")),
        "{run:?}"
    );
    assert_eq!(
        after, at_the_arm,
        "the arm adds and removes no shared index"
    );
    assert!(
        status_reads(&repo),
        "git ls-files and git status read the checkout's index"
    );
    let commit = pin_target(&repo, &kept_pin_of(&repo, 1)).expect("the kept pin");
    assert_eq!(
        blob_at(&repo, &commit, "agent-output.txt"),
        Some(b"edited: 0\n".to_vec()),
        "the output is pinned"
    );
    let report =
        bounded_resume("the resume", &repo, fake(Effect::EditFile)).expect("a resume completes");
    assert!(committed(&report, "t1"), "{report:?}");
    assert!(status_reads(&repo));
}

pub(super) fn a_resume_capture_leaves_a_split_index_readable() {
    let (_tree, repo) = rd1_repo("rd4-rd3-1g");
    split_the_checkouts_index(&repo, true);
    a_pinned_refusal(&repo, fake(Effect::EditFile));
    let report =
        bounded_resume("the resume", &repo, fake(Effect::EditFile)).expect("the resume completes");
    assert!(committed(&report, "t1"), "{report:?}");
    assert!(status_reads(&repo), "git status reads the checkout's index");
}

pub(super) fn an_inherited_split_index_variable_expires_nothing() {
    let (_tree, repo) = rd1_repo("rd4-rd3-1e");
    split_the_checkouts_index(&repo, false);
    let forced = std::ffi::OsStr::new("1");
    let child = child_engine(&repo, "rd3-1e-run");
    let report = child.run(
        "N1's arm under an inherited GIT_TEST_SPLIT_INDEX",
        &repo,
        "kept_engine_child_runs_and_fails_after_capture",
        &[("GIT_TEST_SPLIT_INDEX", forced)],
    );
    assert!(
        report.contains("is kept in this checkout and pinned at"),
        "{report}"
    );
    assert!(status_reads(&repo), "the checkout's index stays readable");
    let pin = kept_pin_of(&repo, 1);
    assert!(
        blob_at(&repo, &pin, "agent-output.txt").is_some(),
        "and the output pinned"
    );
    let child = child_engine(&repo, "rd3-1e-resume");
    let report = child.run(
        "the resume's capture under an inherited GIT_TEST_SPLIT_INDEX",
        &repo,
        "kept_engine_child_resumes",
        &[("GIT_TEST_SPLIT_INDEX", forced)],
    );
    assert!(report.starts_with("ok"), "{report}");
    assert!(status_reads(&repo), "and after the resume's capture too");
}

#[cfg(unix)]
pub(super) fn the_discard_never_queries_the_checkouts_fsmonitor() {
    use std::os::unix::fs::PermissionsExt;
    let (_tree, repo) = rd1_repo("rd4-rd3-1f");
    let hook = repo.with_file_name("fsmonitor-hook.sh");
    let log = repo.with_file_name("fsmonitor-hook.log");
    fs_write(
        &hook,
        format!(
            "#!/bin/sh\necho \"$(pwd -P) $*\" >> '{}'\nprintf 'upstroke-%s\\0/\\0' \"$(date +%s)\"\n",
            log.display()
        ),
    )
    .expect("the hook");
    fs_set_permissions(&hook, fs::Permissions::from_mode(0o755)).expect("an executable hook");
    git_in(
        &repo,
        &["config", "core.fsmonitor", &hook.to_string_lossy()],
    );
    git_in(&repo, &["config", "core.fsmonitorHookVersion", "2"]);
    git_in(&repo, &["status", "--porcelain"]);
    let checkout = fs::canonicalize(&repo)
        .expect("the checkout")
        .display()
        .to_string();
    let calls_on_the_checkout = || {
        fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .filter(|line| line.split(' ').next() == Some(checkout.as_str()))
            .count()
    };
    let by_the_user = calls_on_the_checkout();
    assert!(by_the_user > 0, "the hook is live for the checkout");
    a_pinned_refusal(&repo, fake(Effect::EditFile));
    let report =
        bounded_resume("the resume", &repo, fake(Effect::EditFile)).expect("the resume completes");
    assert!(committed(&report, "t1"), "{report:?}");
    assert_eq!(
        calls_on_the_checkout(),
        by_the_user,
        "no engine child queried the checkout's fsmonitor"
    );
}

#[cfg(unix)]
pub(super) fn a_hostile_repository_keeps_its_index_readable_and_its_monitor_unqueried() {
    use std::os::unix::fs::PermissionsExt;
    let (_tree, repo) = rd1_repo("rd4-hostile");
    let hook = repo.with_file_name("fsmonitor-hook.sh");
    let log = repo.with_file_name("fsmonitor-hook.log");
    fs_write(
        &hook,
        format!(
            "#!/bin/sh\necho \"$(pwd -P) $*\" >> '{}'\nprintf 'upstroke-%s\\0/\\0' \"$(date +%s)\"\n",
            log.display()
        ),
    )
    .expect("the hook");
    fs_set_permissions(&hook, fs::Permissions::from_mode(0o755)).expect("an executable hook");
    for (key, value) in [
        ("core.untrackedCache", "true"),
        ("core.fsmonitor", &*hook.to_string_lossy()),
        ("core.fsmonitorHookVersion", "2"),
    ] {
        git_in(&repo, &["config", key, value]);
    }
    split_the_checkouts_index(&repo, true);
    git_in(&repo, &["status", "--porcelain"]);
    let checkout = fs::canonicalize(&repo)
        .expect("the checkout")
        .display()
        .to_string();
    let calls_on_the_checkout = || {
        fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .filter(|line| line.split(' ').next() == Some(checkout.as_str()))
            .count()
    };
    let by_the_user = calls_on_the_checkout();
    assert!(by_the_user > 0, "the hook is live for the checkout");
    let run = bounded_run(
        "N1's arm in the hostile repository",
        &repo,
        Some(record_shared_indexes_and_fail_after_capture),
        fake(Effect::EditFile),
    );
    let during_the_run = calls_on_the_checkout() - by_the_user;
    let after = shared_indexes_of(&repo).join("\n");
    let at_the_arm = fs::read_to_string(shared_indexes_marker(&repo)).expect("the arm's record");
    assert!(
        format!("{run:?}").contains("is kept in this checkout and pinned at"),
        "{run:?}"
    );
    assert_eq!(
        after, at_the_arm,
        "the pin adds and removes no shared index"
    );
    assert!(status_reads(&repo), "the index reads after the pin");
    let before_the_resume = calls_on_the_checkout();
    let report =
        bounded_resume("the resume", &repo, fake(Effect::EditFile)).expect("the resume completes");
    let during_the_resume = calls_on_the_checkout() - before_the_resume;
    assert!(committed(&report, "t1"), "{report:?}");
    assert!(status_reads(&repo), "and after the resume");
    assert_eq!(
        (during_the_run, during_the_resume),
        (0, 0),
        "no engine child queried the checkout's fsmonitor"
    );
}
