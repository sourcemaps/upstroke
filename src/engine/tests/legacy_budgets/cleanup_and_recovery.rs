#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn pr565_budget_stop_preserves_operator_notes() {
    let (_tree, repo) = temp_engine_repo("budget-kept");
    seed(
        &repo,
        "## One\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\", \"mid\"], attempts_per = 1 }\n"),
    );
    let mut start = options(&repo);
    start.after_candidate_capture = Some(|workspace, _| {
        if workspace.root().join("agent-output.txt").exists() {
            return Err(after_capture_failed(
                "injected failure after the second worker",
            ));
        }
        Ok(())
    });
    let workers = source(
        vec![Effect::NoEdit, Effect::EditFile],
        vec![ReviewBehavior::Pass],
    );
    let failure = run_with(&start, &workers).expect_err("second attempt interrupted");
    assert!(
        failure.to_string().contains("injected failure"),
        "{failure}"
    );
    assert_eq!(kept_pins(&repo).len(), 1);

    let notes = repo.join("operator-notes.txt");
    fs_write(&notes, "only copy").expect("write notes after the pin");
    let id = rundir::latest_run(&repo).expect("interrupted run");
    let mut opts = resume_options(&repo, &id);
    opts.budget_usd = Some(0.005);
    let report = resume_with(&opts, &fake(Effect::EditFile)).expect("resume");
    assert_eq!(report.outcome(), RunOutcome::BudgetExceeded);
    let warning = warning_with(&report, "remain in this checkout").expect("guarded recovery");
    assert!(warning.contains("operator-notes.txt"), "{warning}");
    assert_eq!(
        fs::read_to_string(&notes).ok().as_deref(),
        Some("only copy"),
        "pre-dispatch budget stop must preserve files left in place by guarded recovery"
    );
    // PR565-NEXT-RESUME-DELETES-PRESERVED-FILE & PR565-SKIPPED-DISCARD-LOGGED-AS-DISCARDED:
    // repeating the budget-limited resume refuses naming the uncommitted file before touching
    // the tree or event log, starts zero workers, and records zero discards in status.
    let idle = fake(Effect::EditFile);
    let again_err = resume_with(&opts, &idle).expect_err("repeat resume must refuse dirty tree");
    let again_msg = again_err.to_string();
    assert!(
        again_msg.contains("operator-notes.txt") && again_msg.contains("nothing was discarded"),
        "{again_msg}"
    );
    assert!(idle.adapter.runs().is_empty());
    assert_eq!(
        fs::read_to_string(&notes).ok().as_deref(),
        Some("only copy"),
        "repeating a budget-stopped resume must not discard preserved files before dispatch"
    );
    let status_out = crate::status::render(
        &crate::status::load(&repo, Some(&id)).expect("load status after repeat resume"),
    );
    assert!(
        !status_out.contains("uncommitted path(s) discarded"),
        "status must not report a discard that never happened:\n{status_out}"
    );

    // PR565-RAISED-BUDGET-RESUME-DELETES-PRESERVED-FILE &
    // PR565-BUDGET-STOP-KEEP-COMMITS-OPERATOR-FILES: following the report's advice with a higher
    // --budget while operator-notes.txt is still in the checkout refuses rather than deleting it
    // or staging it into the task commit; once the operator moves it out, the resume completes
    // cleanly without committing it.
    opts.budget_usd = Some(10.0);
    let raised_idle = fake(Effect::EditFile);
    let raised_err =
        resume_with(&opts, &raised_idle).expect_err("raised-budget resume must refuse dirty tree");
    let raised_msg = raised_err.to_string();
    assert!(
        raised_msg.contains("operator-notes.txt")
            && raised_msg.contains("nothing was discarded")
            && raised_msg.contains("--config")
            && !raised_msg.contains("Move, commit, or remove"),
        "{raised_msg}"
    );
    assert!(raised_idle.adapter.runs().is_empty());
    assert_eq!(
        fs::read_to_string(&notes).ok().as_deref(),
        Some("only copy"),
        "raised-budget refusal must preserve operator-notes.txt untouched"
    );

    fs_remove_file(&notes).expect("operator moves notes out of the checkout");
    let finished = resume_with(&opts, &fake(Effect::EditFile)).expect("resume after clearing tree");
    assert_eq!(finished.outcome(), RunOutcome::Complete, "{finished:?}");
    assert!(committed(&finished, "t1"), "{finished:?}");
    let committed_files = git_in(&repo, &["show", "--name-only", "--format=", "HEAD"]);
    assert!(
        !committed_files
            .lines()
            .any(|line| line.trim() == "operator-notes.txt"),
        "operator-notes.txt must not be committed as agent output:\n{committed_files}"
    );
}

pub(super) fn pr565_multi_retry_budget_stop_hands_back_a_clean_tree() {
    let (_tree, repo) = temp_engine_repo("budget-multi-retry");
    seed(
        &repo,
        "## One\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 3 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    // Each rejected EditFile attempt spends 0.06 (0.05 worker + 0.01 review): attempt 1 dirties
    // agent-output.txt (0.06 < 0.10), attempt 2 appends to the same path (0.12 >= 0.10).
    opts.budget_usd = Some(0.10);
    let rejected = source(
        vec![Effect::EditFile, Effect::EditFile],
        vec![ReviewBehavior::Fail, ReviewBehavior::Fail],
    );
    let stopped = run_with(&opts, &rejected).expect("run stops at budget after two retries");
    assert_eq!(stopped.outcome(), RunOutcome::BudgetExceeded, "{stopped:?}");
    assert_eq!(rejected.adapter.runs().len(), 2);

    let workspace = Workspace::open(&repo).expect("open");
    let left = workspace.uncommitted_summary().expect("status");
    assert!(
        left.is_empty(),
        "budget stop after repeated resumed retries must clean rejected output: {left:?}"
    );
}

pub(super) fn pr565_retry_budget_stop_preserves_operator_notes() {
    let (_tree, repo) = temp_engine_repo("budget-kept-retry");
    seed(
        &repo,
        "## One\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\", \"mid\"], attempts_per = 3 }\n"),
    );
    let mut start = options(&repo);
    start.after_candidate_capture = Some(|workspace, _| {
        if workspace.root().join("agent-output.txt").exists() {
            return Err(after_capture_failed(
                "injected failure after the second worker",
            ));
        }
        Ok(())
    });
    let workers = source(
        vec![Effect::NoEdit, Effect::EditFile],
        vec![ReviewBehavior::Pass],
    );
    let failure = run_with(&start, &workers).expect_err("second attempt interrupted");
    assert!(
        failure.to_string().contains("injected failure"),
        "{failure}"
    );
    assert_eq!(kept_pins(&repo).len(), 1);

    let notes = repo.join("operator-notes.txt");
    fs_write(&notes, "only copy").expect("write notes after the pin");
    let id = rundir::latest_run(&repo).expect("interrupted run");
    let mut opts = resume_options(&repo, &id);
    opts.budget_usd = Some(0.015);
    let worker = fake(Effect::Error);
    let report = resume_with(&opts, &worker).expect("resume");
    assert_eq!(worker.adapter.runs().len(), 1);
    assert_eq!(report.outcome(), RunOutcome::BudgetExceeded);
    let warning = warning_with(&report, "remain in this checkout").expect("guarded recovery");
    assert!(warning.contains("operator-notes.txt"), "{warning}");
    assert_eq!(
        fs::read_to_string(&notes).ok().as_deref(),
        Some("only copy"),
        "same-session retry budget stop must preserve files left in place by guarded recovery"
    );
}

pub(super) fn pr565_preserved_retry_budget_stop_names_rejected_output() {
    let (_tree, repo) = temp_engine_repo("budget-kept-retry-edit");
    seed(
        &repo,
        "## One\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\", \"mid\"], attempts_per = 3 }\n"),
    );
    let mut start = options(&repo);
    start.after_candidate_capture = Some(|workspace, _| {
        if workspace.root().join("agent-output.txt").exists() {
            return Err(after_capture_failed(
                "injected failure after the second worker",
            ));
        }
        Ok(())
    });
    let workers = source(
        vec![Effect::NoEdit, Effect::EditFile],
        vec![ReviewBehavior::Pass],
    );
    let failure = run_with(&start, &workers).expect_err("second attempt interrupted");
    assert!(
        failure.to_string().contains("injected failure"),
        "{failure}"
    );

    let notes = repo.join("operator-notes.txt");
    fs_write(&notes, "only copy").expect("write notes after the pin");
    let id = rundir::latest_run(&repo).expect("interrupted run");
    let mut opts = resume_options(&repo, &id);
    // Prior NoEdit spent 0.01; one rejected EditFile attempt spends 0.06 (total 0.07 >= 0.05).
    opts.budget_usd = Some(0.05);
    let rejected = source(vec![Effect::EditFile], vec![ReviewBehavior::Fail]);
    let report = resume_with(&opts, &rejected).expect("resume");
    assert_eq!(rejected.adapter.runs().len(), 1);
    assert_eq!(report.outcome(), RunOutcome::BudgetExceeded, "{report:?}");
    let retry_warn = warning_with(&report, "rejected retry").expect("rejected retry warning");
    assert!(
        retry_warn.contains("agent-output.txt") && retry_warn.contains("operator-notes.txt"),
        "rejected retry warning must name both rejected output and operator file: {retry_warn}"
    );
    assert_eq!(
        fs::read_to_string(&notes).ok().as_deref(),
        Some("only copy"),
        "operator-notes.txt must remain preserved"
    );

    opts.budget_usd = Some(10.0);
    let next_err = resume_with(&opts, &fake(Effect::EditFile))
        .expect_err("next resume must refuse naming both files");
    let next_msg = next_err.to_string();
    assert!(
        next_msg.contains("agent-output.txt")
            && next_msg.contains("operator-notes.txt")
            && next_msg.contains("rejected retry")
            && next_msg.contains("--config"),
        "{next_msg}"
    );
}

pub(super) fn a_budget_stop_hands_back_a_clean_tree() {
    let (_tree, repo) = temp_engine_repo("budgetdirty");
    seed(
        &repo,
        "## One\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 2 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));

    opts.budget_usd = Some(0.05);
    let rejected = source(vec![Effect::EditFile], vec![ReviewBehavior::Fail]);
    let stopped = run_with(&opts, &rejected).expect("run");
    assert_eq!(stopped.outcome(), RunOutcome::BudgetExceeded, "{stopped:?}");

    let workspace = Workspace::open(&repo).expect("open");
    let left = workspace.uncommitted_summary().expect("status");
    assert!(
        left.is_empty(),
        "a clean stop left the rejected attempt in the operator's tree: {left:?}"
    );

    let mut resume_opts = resume_options(&repo, &stopped.run_id);
    resume_opts.budget_usd = Some(10.0);
    let accepted = source(vec![Effect::EditFile], vec![ReviewBehavior::Pass]);
    let resumed = resume_harness(
        &resume_opts,
        &Harness {
            adapters: &accepted,
            answers: None,
            sleeper: None,
        },
    )
    .expect("resume");
    assert_eq!(resumed.outcome(), RunOutcome::Complete, "{resumed:?}");
    assert!(committed(&resumed, "t1"));
    assert!(
        !resumed
            .warnings
            .iter()
            .any(|w| w.contains("discarded") && w.contains("uncommitted")),
        "nothing should have been left for the resume to discard: {:?}",
        resumed.warnings
    );
}

pub(super) fn a_budget_stop_survives_a_git_that_cannot_clean_the_tree() {
    let (_tree, repo) = temp_engine_repo("budgetjam");
    seed(
        &repo,
        "## One\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 2 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts.budget_usd = Some(0.05);
    let rejected = source(
        vec![Effect::JamCleanupAfterReview],
        vec![ReviewBehavior::Fail],
    );
    let stopped = run_with(&opts, &rejected).expect("the ceiling still ends the run");

    assert_eq!(
        stopped.outcome(),
        RunOutcome::BudgetExceeded,
        "a failed cleanup relabelled the stop: {stopped:?}"
    );
    let stop = stopped
        .budget_stop
        .as_ref()
        .expect("the ceiling is on the record even when the cleanup failed");
    assert_eq!(stop.budget, events::BudgetKind::Run);

    assert!(
        stopped
            .warnings
            .iter()
            .any(|w| w.contains("could not be cleaned")),
        "the dirty tree went unmentioned: {:?}",
        stopped.warnings
    );
}

pub(super) fn a_budget_stop_survives_a_stale_decline_file() {
    let (_tree, repo) = temp_engine_repo("budgetdecline");
    seed(
        &repo,
        "## One\n<!-- upstroke: id=t1 kind=implement depends= -->\n\n\
             ## Two\n<!-- upstroke: id=t2 kind=implement depends= -->\n",
        Some(
            "[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n\n\
                 [budgets]\nrun_usd = 0.05\n",
        ),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = fake(Effect::EditFile);
    let report = run_with(&opts, &source).expect("run");
    assert_eq!(report.outcome(), RunOutcome::BudgetExceeded, "{report:?}");
    assert!(report.halted_at.is_none(), "nothing failed: {report:?}");
}
