#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::kept_pin_capture::*;
use super::super::*;
use super::a_pinned_refusal;
#[cfg(unix)]
use super::mode_bits_bind;

pub(super) fn a_kept_pin_removed_before_the_resume_is_written_again_from_the_checkout() {
    for how in ["update-ref", "fetch-prune"] {
        let (_tree, repo) = rd1_repo(&format!("rd1-f-{how}"));
        let run = bounded_run(how, &repo, Some(tear_after_capture), fake(Effect::EditFile));
        registry_refusal_text(&run, how);
        let pin = kept_pin_of(&repo, 1);
        let first = pin_target(&repo, &pin).expect("the refusal's pin");
        if how == "update-ref" {
            git_in(&repo, &["update-ref", "-d", &pin]);
        } else {
            let remote = repo.with_file_name("remote.git");
            git_in(
                repo.parent().expect("the tree"),
                &["init", "-q", "--bare", &remote.to_string_lossy()],
            );
            let (branch_ref, _, _) = captured(&repo);
            git_in(
                &repo,
                &[
                    "push",
                    "-q",
                    &remote.to_string_lossy(),
                    &format!("{branch_ref}:{branch_ref}"),
                ],
            );
            git_in(
                &repo,
                &[
                    "-c",
                    "maintenance.auto=false",
                    "-c",
                    "gc.auto=0",
                    "fetch",
                    "-q",
                    "--prune",
                    &remote.to_string_lossy(),
                    "+refs/upstroke/*:refs/upstroke/*",
                ],
            );
        }
        assert_eq!(pin_target(&repo, &pin), None, "{how}: the pin is gone");
        repair_the_torn_registration(&repo);
        let report = bounded_resume(how, &repo, fake(Effect::EditFile))
            .unwrap_or_else(|error| panic!("{how}: the resume: {error:?}"));
        assert!(committed(&report, "t1"), "{how}: {report:?}");
        let again = pin_target(&repo, &pin).expect("the resume wrote the pin again");
        assert_eq!(
            tree_of(&repo, &again),
            tree_of(&repo, &first),
            "{how}: from the checkout, which held the output"
        );
        assert!(
            kept_pin_warning(&report).is_some_and(|w| w.contains(&pin)),
            "{how}: and names it: {:?}",
            report.warnings
        );
    }
}

#[cfg(unix)]
pub(super) fn the_output_survives_a_pin_deleted_after_the_resumes_last_pin_check() {
    for (label, rule) in [
        (
            "after-list-heads",
            ShimRule {
                subcommand: "bundle",
                holding: ".partial",
                after: true,
                action: String::new(),
            },
        ),
        (
            "before-read-tree-m",
            ShimRule {
                subcommand: "read-tree",
                holding: " -m ",
                after: false,
                action: String::new(),
            },
        ),
    ] {
        let (_tree, repo) = rd1_repo(&format!("rd2-rd1-3-{label}"));
        let pin = a_pinned_refusal(&repo, fake(Effect::EditFile));
        let (_, _, tree) = captured(&repo);
        let holding = if label == "after-list-heads" {
            "list-heads"
        } else {
            rule.holding
        };
        let rule = ShimRule {
            holding,
            action: format!("  foreign -C '{}' update-ref -d '{pin}'", repo.display()),
            ..rule
        };
        let shim = git_shim(&repo, label, &[rule]);
        let child = child_engine(&repo, label);
        let report = child.run(
            label,
            &repo,
            "kept_engine_child_resumes",
            &[("PATH", &shim.path())],
        );
        assert!(
            shim.fired(0),
            "{label}: the pin was deleted: {}",
            shim.calls()
        );
        assert!(report.starts_with("ok"), "{label}: {report}");
        assert_eq!(pin_target(&repo, &pin), None, "{label}: the pin is gone");
        let copies = kept_copies(&repo);
        let [copy] = copies.as_slice() else {
            panic!("{label}: one copy: {copies:?}");
        };
        forget_every_unreferenced_object(&repo);
        restore_the_pin_from(&repo, copy, &pin);
        let commit = pin_target(&repo, &pin).expect("the pin, restored");
        assert_eq!(
            tree_of(&repo, &commit),
            tree,
            "{label}: the copy holds the output"
        );
    }
}

struct PartWay {
    #[cfg(unix)]
    directory: PathBuf,
    #[cfg(windows)]
    _held: fs::File,
}

impl PartWay {
    fn hold(repo: &Path, file: &str) -> Self {
        let path = repo.join(file);
        #[cfg(unix)]
        {
            let directory = path.parent().expect("the file's directory").to_path_buf();
            mode_of(&directory, 0o555).expect("a directory nothing can write");
            let binds = mode_bits_bind(&directory);
            if !binds {
                mode_of(&directory, 0o755).expect("writable again");
            }
            assert!(
                binds,
                "prerequisite not met: the mode bit did not bind (root, or CAP_DAC_OVERRIDE)"
            );
            Self { directory }
        }
        #[cfg(windows)]
        {
            Self {
                _held: open_read_share_read(&path),
            }
        }
    }

    fn heal(self) {
        #[cfg(unix)]
        mode_of(&self.directory, 0o755).expect("writable again");
    }
}

#[cfg(any(unix, windows))]
pub(super) fn a_discard_stopped_part_way_finishes_on_the_next_resume_without_operator_cleanup() {
    for (form, shape, held) in [
        (
            "unlink",
            paid_output_in_a_new_directory as Shape,
            "newdir/inner.txt",
        ),
        ("write", paid_edit_to_a_tracked_file as Shape, "sub/t.txt"),
    ] {
        let (_tree, repo) = rd1_repo(&format!("rd2-greset-{form}"));
        let pin = a_pinned_refusal(&repo, shaping(shape));
        let (_, _, tree) = captured(&repo);
        let fault = PartWay::hold(&repo, held);
        let first = bounded_resume(form, &repo, fake(Effect::EditFile));
        fault.heal();
        assert!(
            first.is_err(),
            "{form}: the fault stops the first resume: {first:?}"
        );
        let report = bounded_resume(form, &repo, fake(Effect::EditFile))
            .unwrap_or_else(|error| panic!("{form}: the second resume: {error:?}"));
        assert!(committed(&report, "t1"), "{form}: {report:?}");
        assert_eq!(status_of(&repo), "", "{form}: the tree is clean");
        let commit = pin_target(&repo, &pin).expect("the pin");
        assert_eq!(
            tree_of(&repo, &commit),
            tree,
            "{form}: the pin holds the output"
        );
    }
}

fn sha256_of(path: &Path) -> String {
    use sha2::Digest;
    format!(
        "{:x}",
        sha2::Sha256::digest(fs::read(path).expect("a copy"))
    )
}

fn restored_warning(report: &RunReport) -> Option<&String> {
    warning_with(report, "was put back from its copy")
}

fn a_first_resume_stopped_part_way(repo: &Path) -> PathBuf {
    let fault = PartWay::hold(repo, "newdir/inner.txt");
    let first = bounded_resume("the first resume", repo, fake(Effect::EditFile));
    fault.heal();
    let refusal = resume_refusal(&first, "the first resume");
    assert!(refusal.contains("stopped part-way"), "{refusal}");
    let copies = kept_copies(repo);
    let [copy] = copies.as_slice() else {
        panic!("the first resume wrote one copy: {copies:?}");
    };
    copy.clone()
}

#[cfg(any(unix, windows))]
pub(super) fn a_retry_after_a_deleted_pin_restores_it_from_the_untouched_copy() {
    let (_tree, repo) = rd1_repo("rd3-rd2-1");
    let pin = a_pinned_refusal(&repo, shaping(paid_output_in_a_new_directory));
    let (_, _, tree) = captured(&repo);
    let original = pin_target(&repo, &pin).expect("the refusal's pin");
    let copy = a_first_resume_stopped_part_way(&repo);
    let copied = sha256_of(&copy);
    git_in(&repo, &["update-ref", "-d", &pin]);
    let report = bounded_resume("the second resume", &repo, fake(Effect::EditFile))
        .expect("the second resume completes");
    assert!(committed(&report, "t1"), "{report:?}");
    assert_eq!(sha256_of(&copy), copied, "the first copy is byte-identical");
    assert_eq!(
        pin_target(&repo, &pin),
        Some(original.clone()),
        "the kept ref is the original commit again"
    );
    assert_eq!(tree_of(&repo, &original), tree, "holding the output");
    let restored = restored_warning(&report).expect("the restored warning");
    assert!(
        restored.contains(&copy.display().to_string()),
        "it names the copy the pin came back from: {restored}"
    );
    git_in(&repo, &["update-ref", "-d", &pin]);
    forget_every_unreferenced_object(&repo);
    restore_the_pin_from(&repo, &copy, &pin);
    assert_eq!(
        tree_of(&repo, &pin_target(&repo, &pin).expect("restored")),
        tree,
        "the output still restores after every reflog expired and gc --prune=now"
    );
}

#[cfg(unix)]
pub(super) fn the_output_survives_its_pin_deleted_after_the_restore() {
    let (_tree, repo) = rd1_repo("rd3-rd2-1b");
    let pin = a_pinned_refusal(&repo, shaping(paid_output_in_a_new_directory));
    let (_, _, tree) = captured(&repo);
    a_first_resume_stopped_part_way(&repo);
    git_in(&repo, &["update-ref", "-d", &pin]);
    let shim = git_shim(
        &repo,
        "rd2-1b",
        &[ShimRule {
            subcommand: "read-tree",
            holding: " -m ",
            after: false,
            action: format!("  foreign -C '{}' update-ref -d '{pin}'", repo.display()),
        }],
    );
    let child = child_engine(&repo, "rd2-1b");
    let report = child.run(
        "the second resume",
        &repo,
        "kept_engine_child_resumes",
        &[("PATH", &shim.path())],
    );
    assert!(shim.fired(0), "the pin was deleted again after its restore");
    assert!(report.starts_with("ok"), "{report}");
    assert_eq!(pin_target(&repo, &pin), None);
    forget_every_unreferenced_object(&repo);
    for copy in kept_copies(&repo) {
        restore_the_pin_from(&repo, &copy, &pin);
        assert_eq!(
            tree_of(&repo, &pin_target(&repo, &pin).expect("restored")),
            tree,
            "the copy {} alone holds the output",
            copy.display()
        );
        git_in(&repo, &["update-ref", "-d", &pin]);
    }
}

#[cfg(any(unix, windows))]
pub(super) fn a_kept_pin_moved_from_its_copy_refuses_and_discards_nothing() {
    let (_tree, repo) = rd1_repo("rd3-rd2-1m");
    let pin = a_pinned_refusal(&repo, shaping(paid_output_in_a_new_directory));
    let (branch_ref, _, _) = captured(&repo);
    let copy = a_first_resume_stopped_part_way(&repo);
    let run_id = rundir::latest_run(&repo).expect("the run");
    let other_name = format!(
        "{}{}",
        super::coordinator::prepared_pin_ref(&run_id, 0, 9),
        crate::workspace::KEPT_PIN_SUFFIX
    );
    let head = git_in(&repo, &["rev-parse", "HEAD"]).trim().to_owned();
    let head_tree = tree_of(&repo, &head);
    let other = Workspace::open(&repo)
        .expect("the workspace")
        .prepare_commit_from_candidate(
            &branch_ref,
            &head,
            &head_tree,
            "[upstroke] kept: t1 attempt 1",
            &other_name,
        )
        .expect("another kept-looking commit")
        .commit_sha;
    git_in(&repo, &["update-ref", &pin, &other]);
    git_in(&repo, &["update-ref", "-d", &other_name]);
    let before = status_of(&repo);
    let second = bounded_resume("the second resume", &repo, fake(Effect::EditFile));
    let refusal = resume_refusal(&second, "the second resume");
    assert!(
        refusal.contains(&format!("`{pin}` names {other}, but its copy"))
            && refusal.contains(&copy.display().to_string()),
        "the refusal names the pin and the copy: {refusal}"
    );
    assert_eq!(status_of(&repo), before, "the checkout keeps what it held");
}

fn plant_a_copy(repo: &Path, pin: &str, suffix: &str) -> PathBuf {
    let run_id = rundir::latest_run(repo).expect("the run");
    let head = git_in(repo, &["rev-parse", "HEAD"]).trim().to_owned();
    let planted = paths_of(repo, &run_id)
        .public
        .join(format!("kept-0-1-{}{suffix}", crate::ulid::ulid()));
    git_in(
        repo,
        &[
            "bundle",
            "create",
            &planted.to_string_lossy(),
            pin,
            &format!("^{head}"),
        ],
    );
    planted
}

fn cut_to_half(path: &Path) {
    let bytes = fs::read(path).expect("the file");
    fs_write(path, bytes.get(..bytes.len() / 2).expect("its first half")).expect("cut short");
}

pub(super) fn a_copy_cut_short_before_its_rename_is_never_taken_for_the_copy() {
    let (_tree, repo) = rd1_repo("rd3-rd2-1c");
    let pin = a_pinned_refusal(&repo, fake(Effect::EditFile));
    let (_, _, tree) = captured(&repo);
    let partial = plant_a_copy(&repo, &pin, ".partial");
    cut_to_half(&partial);
    let report = bounded_resume("the resume", &repo, fake(Effect::EditFile)).expect("the resume");
    assert!(committed(&report, "t1"), "{report:?}");
    let copies = kept_copies(&repo);
    let [copy] = copies.as_slice() else {
        panic!("the resume wrote one copy of its own: {copies:?}");
    };
    git_in(&repo, &["update-ref", "-d", &pin]);
    forget_every_unreferenced_object(&repo);
    restore_the_pin_from(&repo, copy, &pin);
    assert_eq!(
        tree_of(&repo, &pin_target(&repo, &pin).expect("restored")),
        tree,
        "the output restores from the new copy"
    );
}

#[cfg(unix)]
pub(super) fn a_copy_cut_short_is_never_restored_from() {
    let (_tree, repo) = rd1_repo("rd4-rd2-1cr");
    let pin = a_pinned_refusal(&repo, fake(Effect::EditFile));
    let (_, _, tree) = captured(&repo);
    let crash = format!(
        "  r='{}'\n  f=''\n  take=''\n  for a in \"$@\"; do\n    if [ -n \"$take\" ]; then f=\"$a\"; break; fi\n    [ \"$a\" = create ] && take=1\n  done\n  size=$(wc -c < \"$r/$f\")\n  head -c $((size / 2)) \"$r/$f\" > \"$r/$f.cut\"\n  mv \"$r/$f.cut\" \"$r/$f\"\n  kill -KILL $PPID\n  exit 1",
        repo.display()
    );
    let shim = git_shim(
        &repo,
        "rd2-1cr",
        &[ShimRule {
            subcommand: "bundle",
            holding: " create ",
            after: true,
            action: crash,
        }],
    );
    let child = child_engine(&repo, "rd2-1cr");
    let mut command = this_test_binary("kept_engine_child_resumes");
    command
        .env("UPSTROKE_KEPT_ENGINE_REPO", &repo)
        .env("UPSTROKE_KEPT_ENGINE_REPORT", &child.report)
        .env("PATH", shim.path());
    let (status, log) = bounded_child(
        "the resume that dies after its bundle create",
        command,
        &child.log,
    );
    assert!(
        shim.fired(0),
        "the resume died right after `bundle create`: {log}"
    );
    assert!(status.code().is_none(), "by a signal: {status:?}");
    assert!(
        kept_copies(&repo).is_empty(),
        "the crash left no final name, only the copy it cut short"
    );
    git_in(&repo, &["update-ref", "-d", &pin]);
    let report = bounded_resume("the next resume", &repo, fake(Effect::EditFile))
        .expect("the next resume pins afresh and completes");
    assert!(committed(&report, "t1"), "{report:?}");
    assert!(
        restored_warning(&report).is_none(),
        "nothing was restored from the cut copy"
    );
    let commit = pin_target(&repo, &pin).expect("pinned afresh");
    assert_eq!(
        tree_of(&repo, &commit),
        tree,
        "from the checkout, which held the output"
    );
    assert_eq!(kept_copies(&repo).len(), 1, "and copied");
}

#[cfg(unix)]
fn listing_at_the_first_revert(repo: &Path, label: &str) -> (GitShim, PathBuf) {
    let run_id = rundir::latest_run(repo).expect("the run");
    let public = paths_of(repo, &run_id).public;
    let listing = repo.with_file_name(format!("{label}-listing.txt"));
    let shim = git_shim(
        repo,
        label,
        &[ShimRule {
            subcommand: "read-tree",
            holding: " -m ",
            after: false,
            action: format!("  ls '{}' > '{}'", public.display(), listing.display()),
        }],
    );
    (shim, listing)
}

#[cfg(unix)]
fn copies_listed(listing: &Path) -> (Vec<String>, Vec<String>) {
    let text = fs::read_to_string(listing).expect("the listing at the first read-tree -m");
    let copies = text
        .lines()
        .filter(|name| name.starts_with("kept-0-1-") && name.ends_with(".bundle"))
        .map(str::to_owned)
        .collect();
    let partials = text
        .lines()
        .filter(|name| name.ends_with(".partial"))
        .map(str::to_owned)
        .collect();
    (copies, partials)
}

#[cfg(unix)]
pub(super) fn a_resume_writes_and_syncs_its_own_copy_before_the_revert() {
    let (_tree, repo) = rd1_repo("rd4-rd3-2");
    let pin = a_pinned_refusal(&repo, fake(Effect::EditFile));
    let planted = plant_a_copy(&repo, &pin, ".bundle");
    let planted_bytes = sha256_of(&planted);
    let planted_name = planted
        .file_name()
        .and_then(|name| name.to_str())
        .expect("a name")
        .to_owned();
    let (shim, listing) = listing_at_the_first_revert(&repo, "rd3-2");
    let child = child_engine(&repo, "rd3-2");
    let report = child.run(
        "the resume",
        &repo,
        "kept_engine_child_resumes",
        &[("PATH", &shim.path())],
    );
    assert!(report.starts_with("ok"), "{report}");
    assert!(shim.fired(0), "the revert ran");
    let (copies, partials) = copies_listed(&listing);
    let [first, second] = copies.as_slice() else {
        panic!("at the first read-tree -m, the planted copy and one more: {copies:?}");
    };
    assert_eq!(first, &planted_name, "the planted copy");
    assert!(
        second > first,
        "a second copy, under a newer name: {copies:?}"
    );
    assert!(
        partials.is_empty(),
        "renamed into place before the revert: {partials:?}"
    );
    assert_eq!(
        sha256_of(&planted),
        planted_bytes,
        "the planted copy is byte-identical"
    );
    let fresh = planted.with_file_name(second);
    let heads = git_in(&repo, &["bundle", "list-heads", &fresh.to_string_lossy()]);
    assert!(
        heads.trim().ends_with(&pin),
        "the new copy names the pin: {heads}"
    );
}

#[cfg(unix)]
pub(super) fn a_pin_restored_from_a_copy_is_copied_afresh_before_the_revert() {
    let (_tree, repo) = rd1_repo("rd4-rd3-2r");
    let pin = a_pinned_refusal(&repo, fake(Effect::EditFile));
    let planted = plant_a_copy(&repo, &pin, ".bundle");
    git_in(&repo, &["update-ref", "-d", &pin]);
    let (shim, listing) = listing_at_the_first_revert(&repo, "rd3-2r");
    let child = child_engine(&repo, "rd3-2r");
    let report = child.run(
        "the resume",
        &repo,
        "kept_engine_child_resumes",
        &[("PATH", &shim.path())],
    );
    assert!(report.starts_with("ok"), "{report}");
    let (copies, _) = copies_listed(&listing);
    assert_eq!(
        copies.len(),
        2,
        "the new copy exists at the first read-tree -m: {copies:?}"
    );
    let restored = report
        .lines()
        .find(|line| line.contains("was put back from its copy"))
        .unwrap_or_else(|| panic!("the restored warning: {report}"));
    assert!(
        restored.contains(&planted.display().to_string()),
        "{restored}"
    );
    let fresh = copies.iter().max().expect("the newer copy");
    let copied = report
        .lines()
        .find(|line| line.contains("copied outside every ref"))
        .unwrap_or_else(|| panic!("the copy warning: {report}"));
    assert!(
        copied.contains(fresh.as_str()),
        "the copy warning names the new copy: {copied}"
    );
    assert!(pin_target(&repo, &pin).is_some(), "the pin is back");
}

#[cfg(unix)]
pub(super) fn a_resume_that_cannot_write_its_own_copy_refuses_and_discards_nothing() {
    let (_tree, repo) = rd1_repo("rd4-rd3-2p");
    let pin = a_pinned_refusal(&repo, fake(Effect::EditFile));
    plant_a_copy(&repo, &pin, ".bundle");
    let run_id = rundir::latest_run(&repo).expect("the run");
    let public = paths_of(&repo, &run_id).public;
    let before = status_of(&repo);
    mode_of(&public, 0o555).expect("a run directory that takes no new file");
    let binds = mode_bits_bind(&public);
    let first = if binds {
        Some(bounded_resume("the resume", &repo, fake(Effect::EditFile)))
    } else {
        None
    };
    mode_of(&public, 0o755).expect("writable again");
    let first = first.expect("prerequisite not met: the mode bit did not bind (root)");
    let refusal = resume_refusal(&first, "the resume");
    assert!(
        refusal.contains("keeping them before the discard stopped") && refusal.contains("bundle"),
        "the copy's own failure: {refusal}"
    );
    assert_eq!(status_of(&repo), before, "nothing discarded");
    let report =
        bounded_resume("the next resume", &repo, fake(Effect::EditFile)).expect("it completes");
    assert!(committed(&report, "t1"), "{report:?}");
}
