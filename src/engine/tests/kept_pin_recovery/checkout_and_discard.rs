#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::kept_pin_capture::*;
use super::super::*;
use super::a_pinned_refusal;

pub(super) fn a_resume_refuses_while_the_checkout_holds_more_than_its_kept_pin() {
    let (_tree, repo) = rd1_repo("rd1-x3");
    let run = bounded_run(
        "the pinned refusal",
        &repo,
        Some(tear_after_capture),
        fake(Effect::EditFile),
    );
    registry_refusal_text(&run, "the pinned refusal");
    let mut text = fs::read_to_string(repo.join("agent-output.txt")).expect("the output");
    text.push_str("the operator's own line\n");
    fs_write(repo.join("agent-output.txt"), &text).expect("an edit after the pin");
    repair_the_torn_registration(&repo);
    let first = bounded_resume(
        "the resume over the operator's edit",
        &repo,
        fake(Effect::EditFile),
    );
    let refusal = resume_refusal(&first, "the resume over the operator's edit");
    assert!(
        refusal.contains("holds otherwise") && refusal.contains("agent-output.txt"),
        "{refusal}"
    );
    assert_eq!(
        fs::read_to_string(repo.join("agent-output.txt")).expect("the output"),
        text,
        "the operator's line stays"
    );
    git_in(&repo, &["reset", "-q", "--hard"]);
    git_in(&repo, &["clean", "-qfd"]);
    let report = bounded_resume(
        "the resume after the operator's clean",
        &repo,
        fake(Effect::EditFile),
    )
    .expect("the resume");
    assert!(committed(&report, "t1"), "{report:?}");
    let (_, _, tree) = captured(&repo);
    let commit = pin_target(&repo, &kept_pin_of(&repo, 1)).expect("the pin");
    assert_eq!(
        tree_of(&repo, &commit),
        tree,
        "the pin holds the captured tree"
    );
}

pub(super) fn leftovers_with_no_attempt_in_flight_are_discarded_as_before() {
    let (_tree, repo, run_id) = parked_run("rd1-x2");
    fs_write(
        repo.join("operator-file.txt"),
        "left with no attempt in flight\n",
    )
    .expect("a leftover");
    let repo_in = repo.clone();
    let run_in = run_id.clone();
    let resumed = bounded("the answered resume", move || {
        resume_answering(&repo_in, &run_in, Effect::EditFile)
    });
    assert!(
        warning_with(&resumed, "discarded").is_some_and(|w| w.contains("operator-file.txt")),
        "the discard warning names the file: {:?}",
        resumed.warnings
    );
    assert_eq!(
        kept_pins(&repo),
        Vec::<(String, String)>::new(),
        "no kept pin is written"
    );
    assert!(kept_copies(&repo).is_empty(), "and no copy");
}

fn a_blocked_refusal(repo: &Path, adapters: impl AdapterSource + Send + 'static) -> String {
    let run = bounded_run(
        "the blocked refusal",
        repo,
        Some(block_the_kept_pin_and_tear_after_capture),
        adapters,
    );
    let refusal = registry_refusal_text(&run, "the blocked refusal");
    assert!(refusal.contains("failed"), "{refusal}");
    let pin = kept_pin_of(repo, 1);
    git_in(repo, &["update-ref", "-d", &format!("{pin}/blocker")]);
    repair_the_torn_registration(repo);
    pin
}

#[cfg(unix)]
pub(super) fn a_foreign_index_reset_during_the_resumes_capture_cannot_change_the_kept_tree() {
    let (_tree, repo) = rd1_repo("rd2-rd1-1");
    let pin = a_blocked_refusal(&repo, fake(Effect::EditFile));
    let (_, _, tree) = captured(&repo);
    let shim = git_shim(
        &repo,
        "rd1-1",
        &[ShimRule {
            subcommand: "write-tree",
            holding: "write-tree",
            after: false,
            action: format!("  foreign -C '{}' reset -q HEAD -- .", repo.display()),
        }],
    );
    let child = child_engine(&repo, "rd1-1");
    let report = child.run(
        "the resume whose capture another client's reset meets",
        &repo,
        "kept_engine_child_resumes",
        &[("PATH", &shim.path())],
    );
    assert!(
        shim.fired(0),
        "the foreign reset ran before the capture's write-tree"
    );
    assert!(report.starts_with("ok"), "{report}");
    let commit = pin_target(&repo, &pin).expect("the resume pinned the leftovers");
    assert_eq!(
        tree_of(&repo, &commit),
        tree,
        "the pin holds the captured tree, whatever the foreign reset did to the index"
    );
    assert_eq!(
        blob_at(&repo, &commit, "agent-output.txt"),
        Some(b"edited: 0\n".to_vec()),
        "and the output is restorable from it"
    );
}

pub(super) fn an_assume_unchanged_entry_holding_output_is_kept_before_the_discard() {
    let (_tree, repo) = shaped_repo("rd2-rd1-2");
    let pin = a_blocked_refusal(&repo, shaped_worker());
    git_in(&repo, &["reset", "-q", "HEAD", "--", "tracked.txt"]);
    git_in(
        &repo,
        &["update-index", "--assume-unchanged", "tracked.txt"],
    );
    let report = bounded_resume(
        "the resume over an assume-unchanged entry",
        &repo,
        fake(Effect::EditFile),
    )
    .expect("the resume");
    assert!(committed(&report, "t1"), "{report:?}");
    let commit = pin_target(&repo, &pin).expect("the resume pinned the leftovers");
    assert_eq!(
        blob_at(&repo, &commit, "tracked.txt"),
        Some(b"paid edit\n".to_vec()),
        "the pin's tracked.txt is the paid content"
    );
}

pub(super) fn an_ignore_rule_that_changes_with_the_discard_exposes_nothing_to_it() {
    for (variant, shape, kept) in [
        ("rd1-4-v1", "rd1-4-v1", "newdir/paid-output.txt"),
        ("rd1-4-v3", "rd1-4-v3", "paid-new.txt"),
    ] {
        let (_tree, repo) = rd1_repo(&format!("rd2-{variant}"));
        let before = file_bytes(&repo, kept);
        assert_eq!(before, None, "{variant}: not there before the worker");
        die_inside_an_attempt(&repo, shape);
        let written = file_bytes(&repo, kept).expect("the worker's ignored output");
        let report = bounded_resume(variant, &repo, fake(Effect::EditFile))
            .unwrap_or_else(|error| panic!("{variant}: the resume: {error:?}"));
        assert!(committed(&report, "t1"), "{variant}: {report:?}");
        assert_eq!(
            file_bytes(&repo, kept),
            Some(written),
            "{variant}: the resume leaves the file the rule covered"
        );
    }
}

pub(super) fn an_interrupted_text_write_does_not_stop_the_resume() {
    let (_tree, repo) = rd1_repo("rd2-rd1-5");
    die_inside_an_attempt(&repo, "rd1-5");
    let report = bounded_resume(
        "the resume over an interrupted text write",
        &repo,
        fake(Effect::EditFile),
    )
    .expect("the resume completes");
    assert!(committed(&report, "t1"), "{report:?}");
    assert_eq!(status_of(&repo), "", "and the checkout is clean");
    let commit = pin_target(&repo, &kept_pin_of(&repo, 1)).expect("the kept pin");
    assert_eq!(
        blob_at(&repo, &commit, "tracked.txt"),
        Some(b"paid text cut mid-character \xe2\x82".to_vec()),
        "the kept pin holds the bytes exactly"
    );
}

#[cfg(unix)]
pub(super) fn an_unreadable_leftover_and_a_nested_repository_are_left_in_place_and_named() {
    let (_tree, repo) = rd1_repo("rd2-x10");
    die_inside_an_attempt(&repo, "x10");
    let locked = repo.join("locked.txt");
    let binds = fs::read(&locked).is_err();
    if !binds {
        mode_of(&locked, 0o644).expect("readable again");
    }
    assert!(binds, "prerequisite not met: mode 0 did not bind (root)");
    let resumed = bounded_resume("the resume", &repo, fake(Effect::EditFile));
    mode_of(&locked, 0o644).expect("readable again");
    assert!(
        matches!(&resumed, Err(error) if error.to_string().contains("git add -A failed")),
        "the resumed attempt's own capture meets what the discard left: {resumed:?}"
    );
    let run_id = rundir::latest_run(&repo).expect("the run");
    let log = fs::read_to_string(paths_of(&repo, &run_id).events()).expect("the log");
    let resumed_line = log
        .lines()
        .find(|line| line.contains("\"run_resumed\""))
        .expect("the guarded discard completed and the resume was recorded");
    assert!(
        resumed_line.contains("agent-output.txt")
            && !resumed_line.contains("locked.txt")
            && !resumed_line.contains("nested"),
        "the record names what was discarded, not what was left: {resumed_line}"
    );
    assert!(
        repo.join("nested").join(".git").is_dir(),
        "the nested repository stays"
    );
    assert_eq!(
        file_bytes(&repo, "locked.txt"),
        Some(b"paid, unreadable\n".to_vec())
    );
    let commit = pin_target(&repo, &kept_pin_of(&repo, 1)).expect("the kept pin");
    assert_eq!(
        blob_at(&repo, &commit, "agent-output.txt"),
        Some(b"paid output\n".to_vec()),
        "the pin holds the output"
    );
}

pub(super) fn an_operators_new_file_after_a_pinned_refusal_stays_in_the_checkout() {
    let (_tree, repo) = rd1_repo("rd2-x16");
    a_pinned_refusal(&repo, fake(Effect::EditFile));
    fs_write(
        repo.join("operator-notes.txt"),
        "the operator's own notes\n",
    )
    .expect("a new file");
    let report = bounded_resume("the resume", &repo, fake(Effect::EditFile)).expect("the resume");
    assert!(committed(&report, "t1"), "{report:?}");
    assert_eq!(
        file_bytes(&repo, "operator-notes.txt"),
        Some(b"the operator's own notes\n".to_vec()),
        "the file stays"
    );
    assert!(
        warning_with(&report, "remain in this checkout")
            .is_some_and(|w| w.contains("operator-notes.txt")),
        "named: {:?}",
        report.warnings
    );
}

pub(super) fn the_discard_reads_the_checkouts_per_worktree_ignore_rules() {
    let (_tree, repo) = rd1_repo("rd2-x18");
    git_in(&repo, &["config", "extensions.worktreeConfig", "true"]);
    let excludes = repo.with_file_name("worktree-excludes");
    fs_write(&excludes, "cache.bin\n").expect("the worktree's excludes");
    git_in(
        &repo,
        &[
            "config",
            "--worktree",
            "core.excludesFile",
            &excludes.to_string_lossy(),
        ],
    );
    die_inside_an_attempt(&repo, "x18");
    let report = bounded_resume("the resume", &repo, fake(Effect::EditFile)).expect("the resume");
    assert!(committed(&report, "t1"), "{report:?}");
    assert_eq!(
        file_bytes(&repo, "cache.bin"),
        Some(b"ignored by this worktree's own rules\n".to_vec()),
        "cache.bin stays"
    );
    for (pin, commit) in kept_pins(&repo) {
        assert_eq!(
            blob_at(&repo, &commit, "cache.bin"),
            None,
            "and no pin holds it: {pin}"
        );
    }
}

pub(super) fn a_nested_repository_with_a_commit_does_not_wedge_the_resume() {
    let (_tree, repo) = rd1_repo("rd2-x20");
    die_inside_an_attempt(&repo, "x20");
    let nested_head = git_in(&repo.join("nested"), &["rev-parse", "HEAD"])
        .trim()
        .to_owned();
    let run_id = rundir::latest_run(&repo).expect("a run to resume");
    let log = paths_of(&repo, &run_id).events();
    let recorded = fs::read(&log).expect("the event log");
    let writable = fs::metadata(&log).expect("the event log").permissions();
    let mut read_only = writable.clone();
    read_only.set_readonly(true);
    fs_set_permissions(&log, read_only).expect("the event log made read-only");
    let first = bounded_resume("the first resume", &repo, fake(Effect::EditFile));
    fs_set_permissions(&log, writable).expect("the event log made writable again");
    match &first {
        Err(UpstrokeError::Resume { message, .. }) => {
            panic!("the first resume does not refuse: {message}")
        }
        Err(_) => {}
        Ok(report) => panic!(
            "prerequisite not met: the read-only event log took a write (root, or \
             CAP_DAC_OVERRIDE): {report:?}"
        ),
    }
    assert_eq!(
        fs::read(&log).expect("the event log"),
        recorded,
        "the first resume recorded nothing, so the second finds the same attempt in flight"
    );
    assert!(
        repo.join("nested").join(".git").is_dir(),
        "the repository stays"
    );
    let report = bounded_resume(
        "the second resume, over the same attempt",
        &repo,
        fake(Effect::EditFile),
    )
    .expect("the second resume does not refuse");
    assert!(
        repo.join("nested").join(".git").is_dir(),
        "the repository stays: {:?}",
        report.warnings
    );
    assert_eq!(
        git_in(&repo.join("nested"), &["rev-parse", "HEAD"]).trim(),
        nested_head,
        "and the nested repository stays as it was"
    );
}

fn the_newest_copy_holds(repo: &Path, pin: &str, path: &str, bytes: &[u8]) {
    let copy = kept_copies(repo).into_iter().max().expect("a copy");
    let kept = pin_target(repo, pin).expect("the pin");
    git_in(repo, &["update-ref", "-d", pin]);
    forget_every_unreferenced_object(repo);
    restore_the_pin_from(repo, &copy, pin);
    assert_eq!(
        pin_target(repo, pin),
        Some(kept),
        "the copy names the pin's commit"
    );
    assert_eq!(
        blob_at(repo, pin, path),
        Some(bytes.to_vec()),
        "the copy holds {path}"
    );
}

pub(super) fn an_ignored_directory_where_head_has_a_file_is_pinned_before_the_discard() {
    let (_tree, repo) = rd1_repo("rd3-rd2-2");
    die_inside_an_attempt(&repo, "rd2-2");
    let report = bounded_resume("the resume", &repo, fake(Effect::EditFile)).expect("the resume");
    assert!(committed(&report, "t1"), "{report:?}");
    assert_eq!(
        file_bytes(&repo, "tracked.txt"),
        Some(b"base\n".to_vec()),
        "HEAD's file"
    );
    let pin = kept_pin_of(&repo, 1);
    assert_eq!(
        blob_at(&repo, &pin, "tracked.txt/paid.txt"),
        Some(b"paid and ignored\n".to_vec()),
        "the pin holds paid.txt"
    );
    the_newest_copy_holds(&repo, &pin, "tracked.txt/paid.txt", b"paid and ignored\n");
}

pub(super) fn an_ignored_file_where_head_has_a_directory_is_pinned_before_the_discard() {
    let (_tree, repo) = rd1_repo("rd3-rd2-2r");
    die_inside_an_attempt(&repo, "rd2-2r");
    let report = bounded_resume("the resume", &repo, fake(Effect::EditFile)).expect("the resume");
    assert!(committed(&report, "t1"), "{report:?}");
    assert_eq!(
        file_bytes(&repo, "sub/t.txt"),
        Some(b"sub base\n".to_vec()),
        "HEAD's directory"
    );
    let pin = kept_pin_of(&repo, 1);
    assert_eq!(
        blob_at(&repo, &pin, "sub"),
        Some(b"paid, a file where a directory was\n".to_vec()),
        "the pin holds the file"
    );
    the_newest_copy_holds(&repo, &pin, "sub", b"paid, a file where a directory was\n");
}

pub(super) fn an_obstruction_a_refusals_pin_lacks_is_refused_and_kept() {
    let (_tree, repo) = rd1_repo("rd3-rd2-2p");
    a_pinned_refusal(&repo, shaping(ignored_directory_where_head_has_a_file));
    let resumed = bounded_resume("the resume", &repo, fake(Effect::EditFile));
    let refusal = resume_refusal(&resumed, "the resume");
    assert!(
        refusal.contains("`tracked.txt/paid.txt`") && refusal.contains("move them out of the way"),
        "{refusal}"
    );
    assert_eq!(
        file_bytes(&repo, "tracked.txt/paid.txt"),
        Some(b"paid and ignored\n".to_vec()),
        "the checkout keeps it"
    );
}

#[cfg(unix)]
pub(super) fn an_unreadable_file_in_the_discards_way_is_refused_and_kept() {
    let (_tree, repo) = rd1_repo("rd3-rd2-2u");
    die_inside_an_attempt(&repo, "rd2-2u");
    let locked = repo.join("tracked.txt").join("locked.txt");
    let binds = fs::read(&locked).is_err();
    let first = bounded_resume("the first resume", &repo, fake(Effect::EditFile));
    let second = bounded_resume("the second resume", &repo, fake(Effect::EditFile));
    mode_of(&locked, 0o644).expect("readable again");
    assert!(binds, "prerequisite not met: mode 0 did not bind (root)");
    for (which, resumed) in [("first", &first), ("second", &second)] {
        let refusal = resume_refusal(resumed, which);
        assert!(
            refusal.contains("keeping them before the discard stopped"),
            "{which}: {refusal}"
        );
    }
    assert_eq!(
        file_bytes(&repo, "tracked.txt/paid.txt"),
        Some(b"paid and ignored\n".to_vec())
    );
    assert_eq!(
        file_bytes(&repo, "tracked.txt/locked.txt"),
        Some(b"paid, unreadable\n".to_vec())
    );
}

pub(super) fn a_nested_repository_in_the_discards_way_is_refused_and_kept() {
    let (_tree, repo) = rd1_repo("rd3-rd2-2n");
    die_inside_an_attempt(&repo, "rd2-2n");
    let nested = repo.join("tracked.txt").join("nested");
    let nested_head = git_in(&nested, &["rev-parse", "HEAD"]).trim().to_owned();
    for which in ["first", "second"] {
        let resumed = bounded_resume(which, &repo, fake(Effect::EditFile));
        let refusal = resume_refusal(&resumed, which);
        assert!(refusal.contains("stopped part-way"), "{which}: {refusal}");
    }
    let pin = kept_pin_of(&repo, 1);
    assert_eq!(
        blob_at(&repo, &pin, "tracked.txt/paid.txt"),
        Some(b"paid and ignored\n".to_vec()),
        "the pin holds the paid file"
    );
    assert_eq!(
        git_in(&nested, &["rev-parse", "HEAD"]).trim(),
        nested_head,
        "the nested repository stays"
    );
}

#[cfg(unix)]
pub(super) fn a_file_written_after_the_capture_is_never_written_over() {
    let (_tree, repo) = rd1_repo("rd3-rd2-2b");
    die_inside_an_attempt(&repo, "rd2-2b");
    let shim = git_shim(
        &repo,
        "rd2-2b",
        &[ShimRule {
            subcommand: "read-tree",
            holding: " -m ",
            after: false,
            action: format!(
                "  printf 'new uncaptured paid bytes\\n' > '{}'",
                repo.join("deleted.txt").display()
            ),
        }],
    );
    let child = child_engine(&repo, "rd2-2b");
    let report = child.run(
        "the first resume",
        &repo,
        "kept_engine_child_resumes",
        &[("PATH", &shim.path())],
    );
    assert_the_shim_fired(
        &shim,
        &child,
        &report,
        &[
            repo.join("deleted.txt"),
            repo.with_file_name("dies-inside.log"),
        ],
        format_args!("the late write ran before the revert"),
    );
    assert!(
        report.starts_with("err")
            && report.contains("stopped part-way")
            && report.contains("deleted.txt"),
        "{report}"
    );
    assert_eq!(
        file_bytes(&repo, "deleted.txt"),
        Some(b"new uncaptured paid bytes\n".to_vec()),
        "the bytes written after the capture stay"
    );
    let next = bounded_resume("the next resume", &repo, fake(Effect::EditFile));
    let refusal = resume_refusal(&next, "the next resume");
    assert!(
        refusal.contains("holds otherwise"),
        "X3's refusal: {refusal}"
    );
    assert_eq!(
        file_bytes(&repo, "deleted.txt"),
        Some(b"new uncaptured paid bytes\n".to_vec())
    );
}

pub(super) fn every_kind_of_change_is_pinned_and_an_ignored_file_survives() {
    let (_tree, repo) = rd1_repo("rd1-x4");
    die_inside_an_attempt(&repo, "x4");
    let report = bounded_resume("the resume", &repo, fake(Effect::EditFile)).expect("the resume");
    assert!(committed(&report, "t1"), "{report:?}");
    assert_eq!(
        file_bytes(&repo, "ignored.flag"),
        Some(b"ignored, never captured, never discarded\n".to_vec()),
        "the ignored file survives the discard"
    );
    let pin = kept_pin_of(&repo, 1);
    for (path, bytes) in [
        ("tracked.txt", &b"paid edit\n"[..]),
        ("new.txt", b"paid new file\n"),
        ("newdir/inner.txt", b"paid, in a new directory\n"),
    ] {
        assert_eq!(blob_at(&repo, &pin, path), Some(bytes.to_vec()), "{path}");
    }
    assert!(
        blob_at(&repo, &pin, "deleted.txt").is_none(),
        "the deletion"
    );
    assert!(
        blob_at(&repo, &pin, "ignored.flag").is_none(),
        "no ignored file"
    );
    #[cfg(unix)]
    {
        let listing = recorded(&repo, &["ls-tree", "-r", "--full-tree", &pin]);
        assert!(
            listing
                .lines()
                .any(|line| line.starts_with("100755 ") && line.ends_with("\tsub/t.txt")),
            "the executable bit: {listing}"
        );
        assert!(
            listing
                .lines()
                .any(|line| line.starts_with("120000 ") && line.ends_with("\tlink")),
            "the symbolic link: {listing}"
        );
    }
    let warning = kept_pin_warning(&report).expect("the resume names the pin");
    follow_the_restore(&repo, warning, &pin);
    let differences = recorded(&repo, &["diff", "--name-status", &pin, "--"]);
    assert_eq!(
        differences, "",
        "the restore reproduces the pin, modes included"
    );
}

#[cfg(target_os = "linux")]
pub(super) fn a_leftover_whose_name_is_not_utf8_is_pinned_then_reverted() {
    use std::os::unix::ffi::OsStrExt;
    let (_tree, repo) = rd1_repo("rd1-x17");
    die_inside_an_attempt(&repo, "x17");
    let report = bounded_resume("the resume", &repo, fake(Effect::EditFile)).expect("the resume");
    assert!(committed(&report, "t1"), "{report:?}");
    assert!(
        !repo
            .join(std::ffi::OsStr::from_bytes(b"caf\xe9.txt"))
            .exists(),
        "reverted"
    );
    let pin = kept_pin_of(&repo, 1);
    let out = TestCommand::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["ls-tree", "-r", "-z", "--name-only", &pin])
        .output()
        .expect("run git ls-tree");
    assert!(
        out.stdout
            .split(|byte| *byte == 0)
            .any(|name| name == b"caf\xe9.txt"),
        "the pin holds the name's own bytes"
    );
}
