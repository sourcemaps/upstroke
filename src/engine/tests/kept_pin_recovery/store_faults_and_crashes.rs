#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::kept_pin_capture::*;
use super::super::*;
use super::the_restore_brings_the_output_back;
#[cfg(unix)]
use super::{a_pinned_refusal, mode_bits_bind};

#[cfg(unix)]
pub(super) fn one_storage_fault_that_refuses_the_snapshot_and_the_pin_loses_nothing() {
    let (_tree, repo) = rd1_repo("rd1-b1");
    let run = bounded_run(
        "the run under one storage fault",
        &repo,
        Some(make_the_store_read_only_after_capture),
        fake(Effect::EditFile),
    );
    let git = repo.join(".git");
    let binds = mode_bits_bind(&git) && mode_bits_bind(&git.join("refs"));
    mode_of(&git, 0o755).expect("the fault healed");
    mode_of(&git.join("refs"), 0o755).expect("the fault healed");
    assert!(
        binds,
        "prerequisite not met: the mode bits did not bind (root, or CAP_DAC_OVERRIDE)"
    );
    let refusal = registry_refusal_text(&run, "the run under one storage fault");
    assert!(
        refusal.contains("pinning it at") && refusal.contains("failed"),
        "the pin failed too: {refusal}"
    );
    assert!(
        status_of(&repo).contains("agent-output.txt"),
        "nothing discarded the output"
    );
    assert_eq!(kept_pins(&repo), Vec::<(String, String)>::new());

    let report = bounded_resume(
        "the resume once the fault healed",
        &repo,
        fake(Effect::EditFile),
    )
    .expect("the resume");
    assert!(committed(&report, "t1"), "{report:?}");
    let (_, _, tree) = captured(&repo);
    let pin = kept_pin_of(&repo, 1);
    let commit = pin_target(&repo, &pin).expect("the resume wrote the kept pin");
    assert_eq!(
        tree_of(&repo, &commit),
        tree,
        "the pin holds the captured tree"
    );
    assert!(
        kept_pin_warning(&report).is_some_and(|w| w.contains(&pin)),
        "and names it: {:?}",
        report.warnings
    );
}

#[cfg(unix)]
pub(super) fn a_resume_refuses_while_the_ref_store_cannot_take_the_kept_pin() {
    let (_tree, repo) = rd1_repo("rd1-b2");
    let run = bounded_run(
        "the run whose ref store is read-only",
        &repo,
        Some(make_the_refs_read_only_and_tear_after_capture),
        fake(Effect::EditFile),
    );
    let refs = repo.join(".git").join("refs");
    let binds = mode_bits_bind(&refs);
    if !binds {
        mode_of(&refs, 0o755).expect("writable again");
    }
    assert!(
        binds,
        "prerequisite not met: the mode bit did not bind (root, or CAP_DAC_OVERRIDE)"
    );
    let refusal = registry_refusal_text(&run, "the run whose ref store is read-only");
    assert!(refusal.contains("failed"), "the pin failed: {refusal}");
    repair_the_torn_registration(&repo);
    let before = status_of(&repo);
    let first = bounded_resume(
        "the resume while the refs are read-only",
        &repo,
        fake(Effect::EditFile),
    );
    mode_of(&refs, 0o755).expect("the fault healed");
    let refusal = resume_refusal(&first, "the resume while the refs are read-only");
    assert!(
        refusal.contains("keeping them before the discard stopped"),
        "{refusal}"
    );
    assert_eq!(status_of(&repo), before, "nothing discarded");
    assert_eq!(
        kept_pins(&repo),
        Vec::<(String, String)>::new(),
        "and no pin"
    );

    let report = bounded_resume("the resume once healed", &repo, fake(Effect::EditFile))
        .expect("the resume once healed");
    assert!(committed(&report, "t1"), "{report:?}");
    assert!(
        pin_target(&repo, &kept_pin_of(&repo, 1)).is_some(),
        "the resume pinned the leftovers"
    );
}

pub(super) fn a_resume_writes_the_kept_pin_a_blocked_name_refused_and_refuses_while_it_is_blocked()
{
    let shapes: [(&str, super::options::AfterCandidateCapture); 3] = [
        ("below", block_the_kept_pin_and_tear_after_capture),
        ("above", block_above_the_kept_pin_and_tear_after_capture),
        (
            "symbolic",
            make_the_kept_name_symbolic_and_tear_after_capture,
        ),
    ];
    for (shape, after_capture) in shapes {
        let (_tree, repo) = rd1_repo(&format!("rd1-c-{shape}"));
        let run = bounded_run(shape, &repo, Some(after_capture), fake(Effect::EditFile));
        let refusal = registry_refusal_text(&run, shape);
        assert!(
            refusal.contains("pinning it at") && refusal.contains("failed"),
            "{shape}: the pin failed: {refusal}"
        );
        repair_the_torn_registration(&repo);
        let before = status_of(&repo);
        let first = bounded_resume(shape, &repo, fake(Effect::EditFile));
        assert!(
            matches!(&first, Err(UpstrokeError::Resume { .. })),
            "{shape}: the resume refuses while the name is blocked: {first:?}"
        );
        assert_eq!(status_of(&repo), before, "{shape}: nothing discarded");

        let pin = kept_pin_of(&repo, 1);
        let run_id = rundir::latest_run(&repo).expect("the run");
        match shape {
            "below" => {
                git_in(&repo, &["update-ref", "-d", &format!("{pin}/blocker")]);
            }
            "above" => {
                git_in(
                    &repo,
                    &[
                        "update-ref",
                        "-d",
                        &format!("refs/upstroke/prepared/{run_id}"),
                    ],
                );
            }
            _ => {
                git_in(&repo, &["symbolic-ref", "--delete", &pin]);
            }
        }
        let report = bounded_resume(shape, &repo, fake(Effect::EditFile))
            .unwrap_or_else(|error| panic!("{shape}: the resume once unblocked: {error:?}"));
        assert!(committed(&report, "t1"), "{shape}: {report:?}");
        let (_, _, tree) = captured(&repo);
        let commit = pin_target(&repo, &pin)
            .unwrap_or_else(|| panic!("{shape}: the resume wrote the kept pin"));
        assert_eq!(tree_of(&repo, &commit), tree, "{shape}: holding the output");
    }
}

pub(super) fn a_foreign_ref_at_the_kept_name_is_neither_trusted_nor_named_as_the_output() {
    let (_tree, repo) = rd1_repo("rd1-c3");
    let run = bounded_run(
        "the run whose kept name a foreign ref holds",
        &repo,
        Some(plant_a_foreign_ref_at_the_kept_name_and_tear_after_capture),
        fake(Effect::EditFile),
    );
    let refusal = registry_refusal_text(&run, "the run whose kept name a foreign ref holds");
    assert!(refusal.contains("already exists"), "{refusal}");
    repair_the_torn_registration(&repo);
    let pin = kept_pin_of(&repo, 1);
    let foreign = pin_target(&repo, &pin).expect("the foreign ref");
    let before = status_of(&repo);
    let first = bounded_resume(
        "the resume beside the foreign ref",
        &repo,
        fake(Effect::EditFile),
    );
    let refusal = resume_refusal(&first, "the resume beside the foreign ref");
    assert!(
        refusal.contains("is not upstroke's kept commit of this attempt"),
        "{refusal}"
    );
    assert_eq!(status_of(&repo), before, "nothing discarded");

    git_in(&repo, &["update-ref", "-d", &pin]);
    let report = bounded_resume(
        "the resume once the ref is gone",
        &repo,
        fake(Effect::EditFile),
    )
    .expect("the resume");
    assert!(committed(&report, "t1"), "{report:?}");
    let commit = pin_target(&repo, &pin).expect("the resume wrote the kept pin");
    assert_ne!(commit, foreign);
    let (_, _, tree) = captured(&repo);
    assert_eq!(tree_of(&repo, &commit), tree, "the pin holds the output");
}

pub(super) fn a_run_that_dies_after_its_capture_loses_nothing_on_resume() {
    let (_tree, repo) = rd1_repo("rd1-e1");
    let mut command = this_test_binary("kept_capture_child_dies_after_its_capture");
    command.env("UPSTROKE_KEPT_CHILD_REPO", &repo);
    let (status, log) = bounded_child(
        "the run that dies after its capture",
        command,
        &repo.with_file_name("dies-after-capture.log"),
    );
    assert_eq!(status.code(), Some(CRASH_EXIT_CODE), "{log}");
    assert!(
        status_of(&repo).contains("agent-output.txt"),
        "the leftovers"
    );
    assert_eq!(
        kept_pins(&repo),
        Vec::<(String, String)>::new(),
        "no pin yet"
    );
    let leftovers = file_bytes(&repo, "agent-output.txt").expect("the leftovers' bytes");

    let report = bounded_resume("the resume", &repo, fake(Effect::EditFile)).expect("the resume");
    assert!(committed(&report, "t1"), "{report:?}");
    let pin = kept_pin_of(&repo, 1);
    let commit = pin_target(&repo, &pin).expect("attempt 1's kept pin");
    assert_eq!(
        blob_at(&repo, &commit, "agent-output.txt"),
        Some(leftovers),
        "the pin holds the leftovers"
    );
    the_restore_brings_the_output_back(&repo, &report, &pin);
}

#[cfg(unix)]
pub(super) fn a_run_that_dies_between_its_pins_commit_and_its_ref_loses_nothing_on_resume() {
    let (_tree, repo) = rd1_repo("rd1-e2");
    let shim = git_shim(
        &repo,
        "e2",
        &[ShimRule {
            subcommand: "update-ref",
            holding: "-kept",
            after: false,
            action: "  kill -KILL $PPID\n  exit 1".to_owned(),
        }],
    );
    let child = child_engine(&repo, "e2");
    let mut command = this_test_binary("kept_engine_child_runs_and_tears_after_capture");
    command
        .env("UPSTROKE_KEPT_ENGINE_REPO", &repo)
        .env("UPSTROKE_KEPT_ENGINE_REPORT", &child.report)
        .env("PATH", shim.path());
    let (status, log) = bounded_child("the run killed at its pin's ref", command, &child.log);
    assert_the_shim_fired(
        &shim,
        &child,
        "a sentinel, not the child's report: this test reads no report bytes of its own, and \
         the report's actual bytes are in the bounded observation of the report file's path below",
        std::slice::from_ref(&child.report),
        format_args!(
            "the shim killed the run at the pin's update-ref. The child ended {status:?}; its \
             stdout and stderr, {} B when it ended, are the child's log, observed below by its \
             path, not the engine's report; the report file is observed below by its path, and \
             the child's report line holds a sentinel, not report bytes",
            log.len()
        ),
    );
    assert!(
        status.code().is_none(),
        "the run died by a signal: {status:?}"
    );
    assert!(
        status_of(&repo).contains("agent-output.txt"),
        "the leftovers"
    );
    assert_eq!(
        kept_pins(&repo),
        Vec::<(String, String)>::new(),
        "a commit, no ref"
    );

    repair_the_torn_registration(&repo);
    let report = bounded_resume("the resume", &repo, fake(Effect::EditFile)).expect("the resume");
    assert!(committed(&report, "t1"), "{report:?}");
    let pin = kept_pin_of(&repo, 1);
    let (_, _, tree) = captured(&repo);
    let commit = pin_target(&repo, &pin).expect("the resume wrote the kept pin");
    assert_eq!(tree_of(&repo, &commit), tree, "holding the output");
}

#[cfg(unix)]
fn modes_under(directory: &Path, mode: u32) -> std::io::Result<()> {
    mode_of(directory, mode)?;
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path.is_dir() && !path.is_symlink() {
            modes_under(&path, mode)?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn make_the_objects_read_only_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    tear_after_capture(workspace, candidate)?;
    modes_under(&workspace.root().join(".git").join("objects"), 0o555).map_err(after_capture_failed)
}

#[cfg(unix)]
fn make_the_reflogs_read_only_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    tear_after_capture(workspace, candidate)?;
    git_after_capture(
        workspace.root(),
        &["config", "core.logAllRefUpdates", "always"],
    )?;
    let logs = workspace.root().join(".git").join("logs");
    fs_create_dir_all(&logs).map_err(after_capture_failed)?;
    modes_under(&logs, 0o555).map_err(after_capture_failed)
}

#[cfg(unix)]
pub(super) fn a_store_fault_at_the_pins_objects_or_its_reflog_loses_nothing() {
    let faults: [(&str, super::options::AfterCandidateCapture, &str); 2] = [
        (
            "objects",
            make_the_objects_read_only_and_tear_after_capture,
            "objects",
        ),
        (
            "reflog",
            make_the_reflogs_read_only_and_tear_after_capture,
            "logs",
        ),
    ];
    for (fault, after_capture, directory) in faults {
        let (_tree, repo) = rd1_repo(&format!("rd1-b-{fault}"));
        let run = bounded_run(fault, &repo, Some(after_capture), fake(Effect::EditFile));
        let store = repo.join(".git").join(directory);
        let binds = mode_bits_bind(&store);
        modes_under(&store, 0o755).expect("the fault healed");
        assert!(
            binds,
            "{fault}: prerequisite not met: the mode bit did not bind (root, or CAP_DAC_OVERRIDE)"
        );
        let ended = format!("{run:?}");
        assert!(
            run.is_err() && ended.contains("pinning it at") && ended.contains("failed"),
            "{fault}: the run ends with the checkout kept and the pin failed: {ended}"
        );
        assert_eq!(
            kept_pins(&repo),
            Vec::<(String, String)>::new(),
            "{fault}: no pin"
        );
        assert!(
            status_of(&repo).contains("agent-output.txt"),
            "{fault}: nothing discarded"
        );
        repair_the_torn_registration(&repo);
        let report = bounded_resume(fault, &repo, fake(Effect::EditFile))
            .unwrap_or_else(|error| panic!("{fault}: the resume once healed: {error:?}"));
        assert!(committed(&report, "t1"), "{fault}: {report:?}");
        let (_, _, tree) = captured(&repo);
        let commit = pin_target(&repo, &kept_pin_of(&repo, 1))
            .unwrap_or_else(|| panic!("{fault}: the resume wrote the kept pin"));
        assert_eq!(tree_of(&repo, &commit), tree, "{fault}: holding the output");
    }
}

#[cfg(unix)]
pub(super) fn a_resume_that_dies_before_its_revert_is_finished_by_the_next() {
    let (_tree, repo) = rd1_repo("rd1-x6");
    let pin = a_pinned_refusal(&repo, fake(Effect::EditFile));
    let (_, _, tree) = captured(&repo);
    let shim = git_shim(
        &repo,
        "x6",
        &[ShimRule {
            subcommand: "read-tree",
            holding: " -m ",
            after: false,
            action: "  kill -KILL $PPID\n  exit 1".to_owned(),
        }],
    );
    let child = child_engine(&repo, "x6");
    let mut command = this_test_binary("kept_engine_child_resumes");
    command
        .env("UPSTROKE_KEPT_ENGINE_REPO", &repo)
        .env("UPSTROKE_KEPT_ENGINE_REPORT", &child.report)
        .env("PATH", shim.path());
    let (status, log) = bounded_child(
        "the resume that dies before its revert",
        command,
        &child.log,
    );
    assert!(
        shim.fired(0),
        "the resume died at its revert's first child: {log}"
    );
    assert!(status.code().is_none(), "by a signal: {status:?}");
    assert_eq!(kept_copies(&repo).len(), 1, "after its copy");
    assert!(
        status_of(&repo).contains("agent-output.txt"),
        "nothing reverted"
    );
    let report = bounded_resume("the next resume", &repo, fake(Effect::EditFile))
        .expect("the next resume completes");
    assert!(committed(&report, "t1"), "{report:?}");
    assert_eq!(
        kept_copies(&repo).len(),
        2,
        "it wrote a fresh copy of its own before its revert"
    );
    assert_eq!(
        tree_of(&repo, &pin_target(&repo, &pin).expect("the pin")),
        tree,
        "the pin holds the output"
    );
}
