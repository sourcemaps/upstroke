#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::kept_pin_capture::*;
use super::super::*;
#[cfg(unix)]
use super::a_pinned_refusal;
use super::the_restore_brings_the_output_back;

pub(super) fn a_branch_moved_before_capture_and_back_keeps_the_output_through_the_first_resume() {
    for (shape, worker) in [
        ("a1", move_the_branch_then_write as Shape),
        (
            "a1t",
            move_the_branch_with_a_foreign_change_then_write as Shape,
        ),
    ] {
        let (_tree, repo) = rd1_repo(&format!("rd1-{shape}"));
        let run = bounded_run(
            shape,
            &repo,
            Some(move_back_and_tear_after_capture),
            shaping(worker),
        );
        let refusal = registry_refusal_text(&run, shape);
        assert!(refusal.contains("pinned at"), "{shape}: {refusal}");
        let (_, parent, tree) = captured(&repo);
        let kept = kept_pins(&repo);
        let [(pin, commit)] = kept.as_slice() else {
            panic!("{shape}: one kept pin: {kept:?}");
        };
        assert_eq!(
            tree_of(&repo, commit),
            tree,
            "{shape}: the pin holds the captured tree"
        );
        assert_eq!(
            git_in(&repo, &["rev-parse", &format!("{commit}^")]).trim(),
            parent,
            "{shape}: on the captured parent, the moved commit"
        );

        repair_the_torn_registration(&repo);
        let report = bounded_resume(shape, &repo, fake(Effect::EditFile))
            .unwrap_or_else(|error| panic!("{shape}: the first resume: {error:?}"));
        assert!(committed(&report, "t1"), "{shape}: {report:?}");
        assert!(
            warning_with(&report, "discarded").is_some_and(|w| w.contains("agent-output.txt")),
            "{shape}: the first resume discards the leftovers: {:?}",
            report.warnings
        );
        assert!(
            kept_pin_warning(&report)
                .is_some_and(|w| w.contains("neither HEAD nor one of its ancestors")),
            "{shape}: the warning says what a pin on a moved branch's parent restores: {:?}",
            report.warnings
        );
        the_restore_brings_the_output_back(&repo, &report, pin);
    }
}

fn move_the_branch_with_a_foreign_change_then_write(root: &Path) -> std::io::Result<()> {
    let index = root.with_file_name("foreign-index");
    let foreign = |args: &[&str]| -> std::io::Result<String> {
        let out = TestCommand::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .env("GIT_INDEX_FILE", &index)
            .output()?;
        if !out.status.success() {
            return Err(std::io::Error::other(format!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    foreign(&["read-tree", "HEAD"])?;
    let blob_file = root.with_file_name("foreign-blob.txt");
    fs_write(&blob_file, "a foreign change\n")?;
    let blob = foreign(&["hash-object", "-w", &blob_file.to_string_lossy()])?;
    foreign(&[
        "update-index",
        "--cacheinfo",
        &format!("100644,{blob},tracked.txt"),
    ])?;
    let tree = foreign(&["write-tree"])?;
    let moved = git_from_a_shape(
        root,
        &[
            "commit-tree",
            &tree,
            "-p",
            "HEAD",
            "-m",
            "moved, with a foreign change",
        ],
    )?;
    let branch = git_from_a_shape(root, &["symbolic-ref", "HEAD"])?;
    git_from_a_shape(root, &["update-ref", &branch, &moved])?;
    paid_output(root)
}

pub(super) fn a_branch_moved_before_capture_and_reset_hard_back_keeps_the_output_in_the_pin() {
    let (_tree, repo) = rd1_repo("rd1-a1h");
    let run = bounded_run(
        "the run whose branch went and was reset back",
        &repo,
        Some(reset_hard_back_and_tear_after_capture),
        shaping(move_the_branch_then_write),
    );
    let refusal = registry_refusal_text(&run, "the run whose branch was reset back");
    assert!(refusal.contains("pinned at"), "{refusal}");
    assert_eq!(status_of(&repo), "", "the reset emptied the checkout");
    let (_, _, tree) = captured(&repo);
    let kept = kept_pins(&repo);
    let [(pin, commit)] = kept.as_slice() else {
        panic!("one kept pin, the only copy: {kept:?}");
    };
    assert_eq!(
        tree_of(&repo, commit),
        tree,
        "the pin holds the captured tree"
    );

    repair_the_torn_registration(&repo);
    let report = bounded_resume("the resume", &repo, fake(Effect::EditFile)).expect("the resume");
    assert!(committed(&report, "t1"), "{report:?}");
    the_restore_brings_the_output_back(&repo, &report, pin);
}

pub(super) fn a_branch_moved_after_capture_keeps_the_output_pinned_at_its_captured_identity() {
    let (_tree, repo) = rd1_repo("rd1-a2");
    let run = bounded_run(
        "the run whose branch moved after capture",
        &repo,
        Some(move_head_and_tear_after_capture),
        fake(Effect::EditFile),
    );
    let refusal = registry_refusal_text(&run, "the run whose branch moved after capture");
    assert!(refusal.contains("pinned at"), "{refusal}");
    let (branch_ref, parent, tree) = captured(&repo);
    let moved = git_in(&repo, &["rev-parse", &branch_ref]).trim().to_owned();
    assert_ne!(moved, parent, "the branch moved");
    let kept = kept_pins(&repo);
    let [(pin, commit)] = kept.as_slice() else {
        panic!("one kept pin: {kept:?}");
    };
    assert_eq!(
        git_in(&repo, &["rev-parse", &format!("{commit}^")]).trim(),
        parent,
        "the pin's parent is the captured parent, not HEAD's moved commit"
    );
    assert_eq!(
        tree_of(&repo, commit),
        tree,
        "and its tree the captured tree"
    );

    repair_the_torn_registration(&repo);
    let before = status_of(&repo);
    let first = bounded_resume(
        "the resume on the moved branch",
        &repo,
        fake(Effect::EditFile),
    );
    let refusal = resume_refusal(&first, "the resume on the moved branch");
    assert!(
        refusal.contains(&format!("git update-ref {branch_ref} {parent}")),
        "the refusal names the command that moves the branch back: {refusal}"
    );
    assert_eq!(
        status_of(&repo),
        before,
        "the refused resume discards nothing"
    );

    git_in(&repo, &["reset", "-q", "--hard", &parent]);
    let report = bounded_resume("the resume after the reset", &repo, fake(Effect::EditFile))
        .expect("the resume after the operator's reset");
    assert!(committed(&report, "t1"), "{report:?}");
    the_restore_brings_the_output_back(&repo, &report, pin);
}

pub(super) fn a_kept_pin_is_written_whatever_head_is_when_the_snapshot_is_refused() {
    let shapes: [(&str, super::options::AfterCandidateCapture); 4] = [
        ("detached", detach_and_tear_after_capture),
        ("other-branch", switch_away_and_tear_after_capture),
        ("branch-deleted", delete_the_branch_and_tear_after_capture),
        (
            "branch-symbolic",
            make_the_branch_symbolic_and_tear_after_capture,
        ),
    ];
    for (shape, after_capture) in shapes {
        let (_tree, repo) = rd1_repo(&format!("rd1-a3-{shape}"));
        let run = bounded_run(shape, &repo, Some(after_capture), fake(Effect::EditFile));
        let refusal = registry_refusal_text(&run, shape);
        assert!(refusal.contains("pinned at"), "{shape}: {refusal}");
        let (branch_ref, parent, tree) = captured(&repo);
        let kept = kept_pins(&repo);
        let [(pin, commit)] = kept.as_slice() else {
            panic!("{shape}: one kept pin: {kept:?}");
        };
        assert_eq!(tree_of(&repo, commit), tree, "{shape}: the captured tree");
        assert_eq!(
            git_in(&repo, &["rev-parse", &format!("{commit}^")]).trim(),
            parent,
            "{shape}: on the captured parent"
        );
        let branch = branch_ref.trim_start_matches("refs/heads/");
        repair_the_torn_registration(&repo);
        match shape {
            "detached" | "other-branch" => {
                git_in(&repo, &["switch", "-q", branch]);
            }
            "branch-deleted" => {
                git_in(&repo, &["update-ref", &branch_ref, &parent]);
            }
            _ => {
                git_in(&repo, &["symbolic-ref", "--delete", &branch_ref]);
                git_in(&repo, &["update-ref", &branch_ref, &parent]);
            }
        }
        let report = bounded_resume(shape, &repo, fake(Effect::EditFile))
            .unwrap_or_else(|error| panic!("{shape}: the resume: {error:?}"));
        assert!(committed(&report, "t1"), "{shape}: {report:?}");
        assert!(
            warning_with(&report, "discarded").is_some_and(|w| w.contains("agent-output.txt")),
            "{shape}: the resume discards: {:?}",
            report.warnings
        );
        assert!(
            kept_pin_warning(&report).is_some_and(|w| w.contains(pin.as_str())),
            "{shape}: and names the pin: {:?}",
            report.warnings
        );
    }
}

#[cfg(unix)]
pub(super) fn a_branch_moved_during_the_capture_keeps_the_output_pinned() {
    for put_back in ["update-ref", "reset-hard"] {
        let (_tree, repo) = rd1_repo(&format!("rd2-n1c-{put_back}"));
        let recorded = git_in(&repo, &["rev-parse", "HEAD"]).trim().to_owned();
        let move_it = format!(
            "  r='{}'\n  b=$(foreign -C \"$r\" symbolic-ref HEAD)\n  m=$(foreign -C \"$r\" commit-tree HEAD^{{tree}} -p HEAD -m moved-during-capture)\n  foreign -C \"$r\" update-ref \"$b\" \"$m\"",
            repo.display()
        );
        let shim = git_shim(
            &repo,
            put_back,
            &[ShimRule {
                subcommand: "diff",
                holding: "--no-textconv",
                after: false,
                action: move_it,
            }],
        );
        let child = child_engine(&repo, put_back);
        let report = child.run(
            put_back,
            &repo,
            "kept_engine_child_runs",
            &[("PATH", &shim.path())],
        );
        assert_the_shim_fired(
            &shim,
            &child,
            &report,
            &[repo.join(".git").join("HEAD")],
            format_args!("{put_back}: the branch moved during the capture"),
        );
        assert!(
            report.contains("while capturing the candidate")
                && report.contains("is kept in this checkout and pinned at"),
            "{put_back}: the capture's refusal, with the kept note: {report}"
        );
        let pin = kept_pin_of(&repo, 1);
        let commit = pin_target(&repo, &pin).expect("the kept pin");
        assert_eq!(
            blob_at(&repo, &commit, "agent-output.txt"),
            Some(b"edited: 0\n".to_vec()),
            "{put_back}: the pin holds the output"
        );
        let branch = git_in(&repo, &["symbolic-ref", "HEAD"]).trim().to_owned();
        if put_back == "update-ref" {
            git_in(&repo, &["update-ref", &branch, &recorded]);
            assert!(
                status_of(&repo).contains("agent-output.txt"),
                "the checkout keeps it"
            );
        } else {
            git_in(&repo, &["reset", "-q", "--hard", &recorded]);
            assert_eq!(status_of(&repo), "", "the pin is the only copy");
        }
        let resumed = bounded_resume(put_back, &repo, fake(Effect::EditFile))
            .unwrap_or_else(|error| panic!("{put_back}: the resume: {error:?}"));
        assert!(committed(&resumed, "t1"), "{put_back}: {resumed:?}");
        assert!(
            kept_pin_warning(&resumed).is_some_and(|w| w.contains(&pin)),
            "{put_back}: the resume names the pin: {:?}",
            resumed.warnings
        );
        assert_eq!(
            pin_target(&repo, &pin),
            Some(commit),
            "{put_back}: and keeps it"
        );
    }
}

pub(super) fn a_reviewed_candidate_refused_on_a_moved_head_is_kept_and_pinned() {
    for put_back in ["kept", "reset-hard"] {
        let (_tree, repo) = rd1_repo(&format!("rd2-n2a-{put_back}"));
        let run = bounded_run(
            put_back,
            &repo,
            Some(advance_the_branch_after_capture),
            fake(Effect::EditFile),
        );
        let Err(UpstrokeError::WithWarnings(warned)) = &run else {
            panic!("{put_back}: the publication's refusal, with the kept note: {run:?}");
        };
        assert!(
            warned.error.to_string().contains("HEAD moved"),
            "{put_back}: {run:?}"
        );
        assert!(
            warned.warnings.iter().any(|warning| warning.contains(
                "the reviewed candidate of attempt 1 of `t1` is kept in this checkout and pinned at"
            )),
            "{put_back}: {run:?}"
        );
        let (_, parent, tree) = captured(&repo);
        let pin = kept_pin_of(&repo, 1);
        let commit = pin_target(&repo, &pin).expect("the kept pin");
        assert_eq!(
            tree_of(&repo, &commit),
            tree,
            "{put_back}: the captured tree"
        );
        if put_back == "kept" {
            assert!(
                status_of(&repo).contains("agent-output.txt"),
                "the checkout keeps it"
            );
        } else {
            git_in(&repo, &["reset", "-q", "--hard", &parent]);
            assert_eq!(status_of(&repo), "", "only the pin holds it");
            assert_eq!(
                blob_at(&repo, &commit, "agent-output.txt"),
                Some(b"edited: 0\n".to_vec())
            );
        }
    }
}

fn switch_away_then_write(root: &Path) -> std::io::Result<()> {
    git_from_a_shape(root, &["switch", "-q", "-c", "elsewhere"])?;
    paid_output(root)
}

pub(super) fn a_candidate_captured_on_another_branch_is_kept_and_pinned() {
    let (_tree, repo) = rd1_repo("rd2-n2b");
    let run = bounded_run(
        "the run whose worker switched branches",
        &repo,
        None,
        shaping(switch_away_then_write),
    );
    let Err(UpstrokeError::WithWarnings(warned)) = &run else {
        panic!("the publication's refusal, with the kept note: {run:?}");
    };
    assert!(
        warned.error.to_string().contains("refusing publication"),
        "{run:?}"
    );
    assert!(
        warned
            .warnings
            .iter()
            .any(|warning| warning.contains("is kept in this checkout and pinned at")),
        "{run:?}"
    );
    let commit = pin_target(&repo, &kept_pin_of(&repo, 1)).expect("the kept pin");
    assert_eq!(
        blob_at(&repo, &commit, "agent-output.txt"),
        Some(b"paid output\n".to_vec()),
        "the pin holds the candidate"
    );
    assert_eq!(
        file_bytes(&repo, "agent-output.txt"),
        Some(b"paid output\n".to_vec()),
        "and the checkout keeps it"
    );
}

#[cfg(unix)]
pub(super) fn a_branch_moved_during_the_discard_refuses_with_the_output_kept() {
    let (_tree, repo) = rd1_repo("rd2-x19");
    let pin = a_pinned_refusal(&repo, fake(Effect::EditFile));
    let (branch_ref, _, tree) = captured(&repo);
    let shim = git_shim(
        &repo,
        "x19",
        &[ShimRule {
            subcommand: "read-tree",
            holding: " -m ",
            after: false,
            action: format!(
                "  r='{}'\n  m=$(foreign -C \"$r\" commit-tree HEAD^{{tree}} -p HEAD -m moved-during-discard)\n  foreign -C \"$r\" update-ref '{branch_ref}' \"$m\"",
                repo.display()
            ),
        }],
    );
    let child = child_engine(&repo, "x19");
    let report = child.run(
        "the resume",
        &repo,
        "kept_engine_child_resumes",
        &[("PATH", &shim.path())],
    );
    assert!(shim.fired(0), "the branch moved before the revert");
    assert!(
        report.starts_with("err") && report.contains("during the discard"),
        "the resume refuses naming the move: {report}"
    );
    let commit = pin_target(&repo, &pin).expect("the pin");
    assert_eq!(tree_of(&repo, &commit), tree, "the pin holds the output");
    let copies = kept_copies(&repo);
    let [copy] = copies.as_slice() else {
        panic!("one copy: {copies:?}");
    };
    git_in(&repo, &["update-ref", "-d", &pin]);
    forget_every_unreferenced_object(&repo);
    restore_the_pin_from(&repo, copy, &pin);
    assert_eq!(
        tree_of(&repo, &pin_target(&repo, &pin).expect("restored")),
        tree,
        "and so does its copy"
    );
}
