#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::capture_hooks::{
    block_the_snapshot_store_after_capture, fail_after_capture, record_the_capture,
    unstage_and_tear_after_capture,
};
use super::pin_helpers::{follow_the_pick, one_gated_task, refusal_options, resume_the_run};
use super::*;

pub(super) fn run_a_registry_refusal_after_capture_keeps_and_pins_the_captured_candidate_across_both_resumes()
 {
    let (_tree, repo) = temp_engine_repo("kept-static");
    one_gated_task(&repo);
    let run = run_with(
        &refusal_options(&repo, tear_after_capture),
        &fake(Effect::EditFile),
    );
    let refusal = registry_refusal_text(&run, "the run beside a tear that stays");
    let (_, parent, tree) = captured(&repo);
    let status = status_of(&repo);
    let kept = kept_pins(&repo);
    let [(pin, commit)] = kept.as_slice() else {
        panic!("one kept pin: {kept:?}");
    };
    assert!(
        refusal.contains(pin.as_str()) && refusal.contains("is kept in this checkout"),
        "the refusal names the pin: {refusal}"
    );
    assert!(
        status.contains("agent-output.txt"),
        "the checkout still holds the candidate: {status}"
    );
    assert_eq!(
        tree_of(&repo, commit),
        tree,
        "the pin holds the captured tree"
    );
    assert_eq!(
        git_in(&repo, &["rev-parse", &format!("{commit}^")]).trim(),
        parent,
        "on the captured parent"
    );

    let run_id = rundir::latest_run(&repo).expect("the run started");
    let while_torn = resume_the_run(&repo, &run_id, &fake(Effect::EditFile));
    registry_refusal_text(&while_torn, "the resume while the residue stays");
    assert_eq!(
        status_of(&repo),
        status,
        "the refused resume discards nothing"
    );
    assert_eq!(kept_pins(&repo), kept, "and moves no pin");

    repair_the_torn_registration(&repo);
    let report = resume_the_run(&repo, &run_id, &fake(Effect::EditFile))
        .expect("the resume after the repair");
    assert!(committed(&report, "t1"), "{report:?}");
    let warning = kept_pin_warning(&report).expect("the resume names the kept pin");
    assert!(warning.contains(pin.as_str()), "{warning}");
    assert_eq!(kept_pins(&repo), kept, "no resume removes a kept pin");
}

pub(super) fn run_a_kept_pin_holds_the_captured_tree_when_the_index_changed_after_capture() {
    let (_tree, repo) = temp_engine_repo("kept-index");
    git_in(&repo, &["config", "core.autocrlf", "false"]);
    one_gated_task(&repo);
    let run = run_with(
        &refusal_options(&repo, unstage_and_tear_after_capture),
        &fake(Effect::EditFile),
    );
    registry_refusal_text(&run, "the run beside a tear that stays");
    let (_, _, tree) = captured(&repo);
    let index = git_in(&repo, &["write-tree"]).trim().to_owned();
    assert_ne!(index, tree, "the index changed after the capture");
    let kept = kept_pins(&repo);
    let [(pin, commit)] = kept.as_slice() else {
        panic!("one kept pin: {kept:?}");
    };
    assert_eq!(
        tree_of(&repo, commit),
        tree,
        "the pin holds the captured candidate, never the index as it stands at the refusal"
    );
    let paid = fs::read_to_string(repo.join("agent-output.txt")).expect("the paid output");

    repair_the_torn_registration(&repo);
    let run_id = rundir::latest_run(&repo).expect("the run started");
    let report =
        resume_the_run(&repo, &run_id, &fake(Effect::NoEdit)).expect("the resume after the repair");
    assert!(
        !repo.join("agent-output.txt").exists(),
        "the resume discarded the checkout's copy"
    );
    let warning = kept_pin_warning(&report).expect("the resume names the kept pin");
    follow_the_restore(&repo, warning, pin);
    assert_eq!(
        fs::read_to_string(repo.join("agent-output.txt")).expect("the restored output"),
        paid,
        "following the warning brings the paid output back"
    );
}

pub(super) fn run_following_the_kept_pin_warning_at_its_parent_restores_deletions_too() {
    let (_tree, repo) = shaped_repo("kept-restore");
    let run = run_with(
        &refusal_options(&repo, tear_after_capture),
        &shaped_worker(),
    );
    registry_refusal_text(&run, "the shaped run beside a tear that stays");
    let kept = kept_pins(&repo);
    let [(pin, commit)] = kept.as_slice() else {
        panic!("one kept pin: {kept:?}");
    };
    let kept_change = git_in(
        &repo,
        &["diff", "--name-status", &format!("{commit}^"), commit],
    );
    assert!(kept_change.contains("D\tdeleted.txt"), "{kept_change}");

    repair_the_torn_registration(&repo);
    let run_id = rundir::latest_run(&repo).expect("the run started");
    let report =
        resume_the_run(&repo, &run_id, &fake(Effect::NoEdit)).expect("the resume after the repair");
    let warning = kept_pin_warning(&report).expect("the resume names the kept pin");
    let command = follow_the_restore(&repo, warning, pin);
    assert_eq!(
        differences_from_the_pin(&repo, pin),
        Vec::<String>::new(),
        "`{command}` restores the kept tree exactly"
    );
    assert!(
        !repo.join("deleted.txt").exists(),
        "the deletion is restored too"
    );
}

pub(super) fn run_following_the_kept_pin_warning_on_a_later_head_applies_exactly_the_kept_change() {
    let (_tree, repo) = shaped_repo("kept-later");
    let run = run_with(
        &refusal_options(&repo, tear_after_capture),
        &shaped_worker(),
    );
    registry_refusal_text(&run, "the shaped run beside a tear that stays");
    let kept = kept_pins(&repo);
    let [(pin, commit)] = kept.as_slice() else {
        panic!("one kept pin: {kept:?}");
    };

    repair_the_torn_registration(&repo);
    let run_id = rundir::latest_run(&repo).expect("the run started");
    let report = resume_the_run(&repo, &run_id, &fake(Effect::EditFile))
        .expect("the resume after the repair");
    assert!(committed(&report, "t1"), "{report:?}");
    assert_ne!(
        git_in(&repo, &["rev-parse", "HEAD"]).trim(),
        git_in(&repo, &["rev-parse", &format!("{commit}^")]).trim(),
        "HEAD advanced past the pin's parent"
    );
    let warning = kept_pin_warning(&report).expect("the resume names the kept pin");
    let command = follow_the_pick(&repo, warning, pin);
    let mut staged: Vec<String> = git_in(&repo, &["diff", "--cached", "--name-status", "HEAD"])
        .lines()
        .map(str::to_owned)
        .collect();
    staged.sort_unstable();
    assert_eq!(
        staged,
        ["A\tnew.txt", "D\tdeleted.txt", "M\ttracked.txt"],
        "`{command}` stages exactly the kept change"
    );
}

fn a_torn_topology_slot(repo: &Path) -> (crate::workspace_manager::WorkspaceManager, PathBuf) {
    use crate::workspace_manager::{NoHooks, Slot, WorkspaceManager};
    let private = repo.with_file_name("topo");
    fs_create_dir_all(&private).expect("the topology run's private root");
    let manager = WorkspaceManager::derive(
        repo,
        &private,
        crate::workspace_manager::fixture::RUN_ID,
        "inc-1",
    )
    .expect("a topology manager of the same repository");
    manager
        .create_execution_root(&mut NoHooks)
        .expect("its execution root");
    let slot = Slot::Task {
        key: "alpha".to_owned(),
        generation: 1,
    };
    manager
        .write_intent(&mut NoHooks, &slot)
        .expect("its intent");
    let head = git_in(repo, &["rev-parse", "HEAD"]).trim().to_owned();
    let path = manager
        .add_worktree(&mut NoHooks, &slot, &head)
        .expect("a topology slot");
    let admin = crate::workspace_manager::fixture::tear_registration(&manager, &path);
    (manager, admin)
}

fn finish_the_topology_registration(admin: &Path) {
    fs_write(admin.join("commondir"), "../..\n").expect("its writer writes commondir");
    fs_remove_file(admin.join("locked")).expect("and unlocks");
}

pub(super) fn run_a_topology_slots_torn_registration_refuses_a_legacy_snapshot_and_keeps_its_output()
 {
    let (_tree, repo) = temp_engine_repo("kept-topo");
    one_gated_task(&repo);
    let (_manager, admin) = a_torn_topology_slot(&repo);
    let run = run_with(
        &refusal_options(&repo, record_the_capture),
        &fake(Effect::EditFile),
    );
    registry_refusal_text(&run, "the run beside a topology writer's residue");
    let (_, _, tree) = captured(&repo);
    assert!(status_of(&repo).contains("agent-output.txt"));
    let kept = kept_pins(&repo);
    let [(pin, commit)] = kept.as_slice() else {
        panic!("one kept pin: {kept:?}");
    };
    assert_eq!(
        tree_of(&repo, commit),
        tree,
        "the pin holds the captured tree"
    );

    finish_the_topology_registration(&admin);
    let run_id = rundir::latest_run(&repo).expect("the run started");
    let report = resume_the_run(&repo, &run_id, &fake(Effect::EditFile))
        .expect("the resume after the topology writer finished");
    assert!(committed(&report, "t1"), "{report:?}");
    let warning = kept_pin_warning(&report).expect("the resume names the kept pin");
    assert!(warning.contains(pin.as_str()), "{warning}");
    assert_eq!(kept_pins(&repo), kept, "no resume removes a kept pin");
}

pub(super) fn run_an_attempt_error_that_is_not_a_registry_refusal_keeps_the_output_pinned() {
    let (_tree, repo) = temp_engine_repo("kept-not-reg");
    one_gated_task(&repo);
    let run = run_with(
        &refusal_options(&repo, fail_after_capture),
        &fake(Effect::EditFile),
    );
    let Err(UpstrokeError::WithWarnings(warned)) = &run else {
        panic!("the attempt's own error, with the kept note beside it: {run:?}");
    };
    assert!(
        matches!(warned.error.as_ref(), UpstrokeError::Git { message } if message.contains("not the registry's")),
        "the error is the attempt's own, not a registry refusal: {run:?}"
    );
    assert!(
        warned
            .warnings
            .iter()
            .any(|warning| warning.contains("is kept in this checkout and pinned at")),
        "{run:?}"
    );
    assert!(
        status_of(&repo).contains("agent-output.txt"),
        "nothing discarded the attempt's output"
    );
    let kept = kept_pins(&repo);
    let [(_, commit)] = kept.as_slice() else {
        panic!("one kept pin: {kept:?}");
    };
    assert!(
        git_in(&repo, &["ls-tree", "-r", "--name-only", commit]).contains("agent-output.txt"),
        "the pin holds the output"
    );
}

pub(super) fn run_a_snapshot_failure_that_is_not_the_registrys_keeps_the_output_pinned() {
    let (_tree, repo) = temp_engine_repo("kept-store");
    one_gated_task(&repo);
    let run = run_with(
        &refusal_options(&repo, block_the_snapshot_store_after_capture),
        &fake(Effect::EditFile),
    );
    assert!(
        run.is_err() && !matches!(&run, Err(UpstrokeError::RegistryRefused { .. })),
        "a snapshot store that cannot be made is not the registry's refusal: {run:?}"
    );
    assert!(
        status_of(&repo).contains("agent-output.txt"),
        "nothing discarded the attempt's output"
    );
    assert_eq!(kept_pins(&repo).len(), 1, "the output is pinned");
}

pub(super) fn run_a_kept_pin_that_cannot_be_written_is_reported_and_nothing_is_discarded() {
    let (_tree, repo) = temp_engine_repo("kept-unpinned");
    one_gated_task(&repo);
    let run = run_with(
        &refusal_options(&repo, block_the_kept_pin_and_tear_after_capture),
        &fake(Effect::EditFile),
    );
    let refusal = registry_refusal_text(&run, "the run whose kept pin's name a ref blocks");
    assert!(
        refusal.contains("is kept in this checkout, and pinning it at")
            && refusal.contains("failed"),
        "the refusal says the pin failed: {refusal}"
    );
    assert!(
        status_of(&repo).contains("agent-output.txt"),
        "nothing is discarded"
    );
    assert_eq!(kept_pins(&repo), Vec::<(String, String)>::new());
}

pub(super) fn run_a_review_snapshot_refused_after_capture_keeps_and_pins_the_candidate() {
    let (_tree, repo) = temp_engine_repo("kept-review");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 depends= -->\n",
        Some("[interaction]\nmode = \"never\"\n"),
    );
    let run = run_with(
        &refusal_options(&repo, tear_after_capture),
        &fake(Effect::EditFile),
    );
    let refusal = registry_refusal_text(&run, "the review snapshot beside a tear that stays");
    let (_, _, tree) = captured(&repo);
    assert!(status_of(&repo).contains("agent-output.txt"));
    let kept = kept_pins(&repo);
    let [(pin, commit)] = kept.as_slice() else {
        panic!("one kept pin: {kept:?}");
    };
    assert!(refusal.contains(pin.as_str()), "{refusal}");
    assert_eq!(
        tree_of(&repo, commit),
        tree,
        "the pin holds the captured tree"
    );
}

fn canonical_common_git_dir_of(repo: &Path) -> PathBuf {
    let common = git_in(
        repo,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    );
    fs::canonicalize(common.trim()).expect("the canonical common git dir")
}

struct OnceContended {
    done: std::sync::Arc<std::sync::atomic::AtomicBool>,
    writer: std::thread::JoinHandle<Option<usize>>,
}

impl OnceContended {
    fn spawn(repo: &Path, finish: impl FnOnce() + Send + 'static) -> Self {
        let common = canonical_common_git_dir_of(repo);
        let before = crate::workspace_manager::contended_attempts(&common);
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop = std::sync::Arc::clone(&done);
        let writer = std::thread::spawn(move || {
            let watchdog = crate::util::test_ambient::instant_now() + Duration::from_secs(60);
            while crate::util::test_ambient::instant_now() < watchdog
                && !stop.load(std::sync::atomic::Ordering::SeqCst)
            {
                let now = crate::workspace_manager::contended_attempts(&common);
                if now > before {
                    finish();
                    return Some(now - before);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            None
        });
        Self { done, writer }
    }

    fn join(self) -> Option<usize> {
        self.done.store(true, std::sync::atomic::Ordering::SeqCst);
        self.writer.join().expect("the writer thread")
    }
}

pub(super) fn run_a_legacy_run_completes_past_a_tear_its_writer_finishes() {
    let (_tree, repo) = temp_engine_repo("tear-legacy");
    one_gated_task(&repo);
    let writer = OnceContended::spawn(&repo, {
        let repo = repo.clone();
        move || repair_the_torn_registration(&repo)
    });
    let run = run_with(
        &refusal_options(&repo, tear_after_capture),
        &fake(Effect::EditFile),
    );
    let contended = writer.join();
    let report = run.expect("the run is attempted past a tear its writer finished");
    assert!(committed(&report, "t1"), "{report:?}");
    assert!(
        contended.is_some(),
        "the snapshot add failed on the tear at least once"
    );
    assert_eq!(
        kept_pins(&repo),
        Vec::<(String, String)>::new(),
        "nothing is kept"
    );
    assert_eq!(status_of(&repo), "", "and nothing is left behind");
}

pub(super) fn run_a_legacy_run_completes_past_a_topology_slot_its_writer_finishes() {
    let (_tree, repo) = temp_engine_repo("tear-topo");
    one_gated_task(&repo);
    let (_manager, admin) = a_torn_topology_slot(&repo);
    let writer = OnceContended::spawn(&repo, move || finish_the_topology_registration(&admin));
    let run = run_with(
        &refusal_options(&repo, record_the_capture),
        &fake(Effect::EditFile),
    );
    let contended = writer.join();
    let report = run.expect("the run is attempted past the topology writer");
    assert!(committed(&report, "t1"), "{report:?}");
    assert!(
        contended.is_some(),
        "the snapshot add failed on the topology slot's registration at least once"
    );
    assert_eq!(
        kept_pins(&repo),
        Vec::<(String, String)>::new(),
        "nothing is kept"
    );
}
