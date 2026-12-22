#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

fn budget_events(events: &[events::Event]) -> Vec<&events::BudgetExceeded> {
    events
        .iter()
        .filter_map(|event| match &event.body {
            EventBody::BudgetExceeded { data } => Some(data),
            _ => None,
        })
        .collect()
}

pub(super) fn a_run_budget_stops_the_run_exactly_once_and_survives_replay() {
    let (_tree, repo) = temp_engine_repo("budgetstop");
    seed(
        &repo,
        "## One\n<!-- upstroke: id=t1 kind=implement depends= -->\n\n\
             ## Two\n<!-- upstroke: id=t2 kind=implement depends= -->\n\n\
             ## Three\n<!-- upstroke: id=t3 kind=implement depends= -->\n",
        Some(
            "[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n\n\
                 [budgets]\nrun_usd = 0.05\n",
        ),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = fake(Effect::EditFile);
    let (report, live) = run_harness_inner(
        &opts,
        &Harness {
            adapters: &source,
            answers: None,
            sleeper: None,
        },
    )
    .expect("a budget stop is not an engine error");

    assert_eq!(report.outcome(), RunOutcome::BudgetExceeded, "{report:?}");
    assert!(committed(&report, "t1"));
    let stop = report.budget_stop.as_ref().expect("a recorded stop");
    assert_eq!(stop.budget, events::BudgetKind::Run);
    assert_eq!(stop.task, "t2", "names the task that did not start");
    assert!(stop.spent_usd >= 0.05, "spent: {}", stop.spent_usd);

    let events = events_of(&repo, &report.run_id);
    assert_eq!(
        budget_events(&events).len(),
        1,
        "{:?}",
        budget_events(&events)
    );

    assert!(matches!(task(&report, "t2").status, TaskRunStatus::Skipped));
    assert!(task(&report, "t2").attempts.is_empty());
    assert_live_equals_replay(&repo, &live, &report);
}

pub(super) fn a_task_budget_also_ends_the_run_and_says_which_ceiling_it_was() {
    let (_tree, repo) = temp_engine_repo("taskbudget");
    seed(
        &repo,
        "## One\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some(
            "[routing]\nimplement = { chain = [\"small\", \"mid\"], attempts_per = 1 }\n\n\
                 [budgets]\ntask_usd = 0.005\n",
        ),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));

    let source = source(
        vec![Effect::NoEdit, Effect::EditFile],
        vec![ReviewBehavior::Pass],
    );
    let report = run_with(&opts, &source).expect("run");
    assert_eq!(report.outcome(), RunOutcome::BudgetExceeded, "{report:?}");
    let stop = report.budget_stop.as_ref().expect("a recorded stop");
    assert_eq!(stop.budget, events::BudgetKind::Task);
    assert_eq!(stop.task, "t1");
    assert_eq!(
        task(&report, "t1").attempts.len(),
        1,
        "the escalated attempt never spawned"
    );
    let rendered = report.render();
    assert!(rendered.contains("task_usd"), "{rendered}");
    assert!(rendered.contains("upstroke resume"), "{rendered}");
    let note = RunReport::budget_stop_resume_note(Some(events::BudgetKind::Task))
        .expect("a task-ceiling stop is given a note");
    assert!(
        rendered.contains(&format!(
            "continue with:\n    upstroke resume {}\n{note}\n",
            report.run_id
        )),
        "a legacy task stop is continued with the plain command and flag-repeat note:\n{rendered}"
    );
}

pub(super) fn resuming_with_a_higher_ceiling_continues_the_run_the_budget_stopped() {
    let (_tree, repo) = temp_engine_repo("budgetresume");
    seed(
        &repo,
        "## One\n<!-- upstroke: id=t1 kind=implement depends= -->\n\n\
             ## Two\n<!-- upstroke: id=t2 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts.budget_usd = Some(0.05);
    let source = fake(Effect::EditFile);
    let stopped = run_with(&opts, &source).expect("run");
    assert_eq!(stopped.outcome(), RunOutcome::BudgetExceeded);
    assert!(!committed(&stopped, "t2"));

    let mut resume_opts = resume_options(&repo, &stopped.run_id);
    resume_opts.budget_usd = Some(10.0);
    let source = fake(Effect::EditFile);
    let resumed = resume_harness(
        &resume_opts,
        &Harness {
            adapters: &source,
            answers: None,
            sleeper: None,
        },
    )
    .expect("a budget stop is exactly what resume is for");
    assert_eq!(resumed.outcome(), RunOutcome::Complete, "{resumed:?}");
    assert!(committed(&resumed, "t2"));
    assert!(
        resumed.budget_stop.is_none(),
        "the stop the resume got past must not still be reported"
    );
}

pub(super) fn a_resume_that_does_not_raise_the_ceiling_stops_again_rather_than_running_past_it() {
    let (_tree, repo) = temp_engine_repo("budgetresumelow");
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
    let stopped = run_with(&opts, &source).expect("run");
    assert_eq!(stopped.outcome(), RunOutcome::BudgetExceeded);

    let source = fake(Effect::EditFile);
    let again = resume_harness(
        &resume_options(&repo, &stopped.run_id),
        &Harness {
            adapters: &source,
            answers: None,
            sleeper: None,
        },
    )
    .expect("resume");
    assert_eq!(again.outcome(), RunOutcome::BudgetExceeded, "{again:?}");
    assert!(!committed(&again, "t2"));
}

pub(super) fn legacy_resume_with_a_higher_budget_flag_continues_past_configured_run_ceiling() {
    let (_tree, repo) = temp_engine_repo("legacybudgetflag");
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
    let stopped = run_with(&opts, &source).expect("run");
    assert_eq!(stopped.outcome(), RunOutcome::BudgetExceeded, "{stopped:?}");
    assert!(!committed(&stopped, "t2"));

    let mut resume_opts = resume_options(&repo, &stopped.run_id);
    resume_opts.budget_usd = Some(10.0);
    let source = fake(Effect::EditFile);
    let resumed = resume_harness(
        &resume_opts,
        &Harness {
            adapters: &source,
            answers: None,
            sleeper: None,
        },
    )
    .expect("resume with higher --budget");
    assert_eq!(resumed.outcome(), RunOutcome::Complete, "{resumed:?}");
    assert!(committed(&resumed, "t2"));
    assert!(
        resumed.budget_stop.is_none(),
        "the stop the raised --budget cleared must not still be reported"
    );
}

pub(super) fn legacy_resume_honors_a_budget_flag_when_no_run_ceiling_is_configured() {
    let (_tree, repo) = temp_engine_repo("legacybudgetenforce");
    seed(
        &repo,
        "## One\n<!-- upstroke: id=t1 kind=implement depends= -->\n\n\
             ## Two\n<!-- upstroke: id=t2 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts.budget_usd = Some(0.05);
    let source = fake(Effect::EditFile);
    let stopped = run_with(&opts, &source).expect("run");
    assert_eq!(stopped.outcome(), RunOutcome::BudgetExceeded, "{stopped:?}");
    assert!(!committed(&stopped, "t2"));

    let mut same_ceiling = resume_options(&repo, &stopped.run_id);
    same_ceiling.budget_usd = Some(0.05);
    let source = fake(Effect::EditFile);
    let again = resume_harness(
        &same_ceiling,
        &Harness {
            adapters: &source,
            answers: None,
            sleeper: None,
        },
    )
    .expect("resume at same --budget");
    assert_eq!(again.outcome(), RunOutcome::BudgetExceeded, "{again:?}");
    assert!(!committed(&again, "t2"));
    assert_eq!(
        again.budget_stop.as_ref().map(|stop| stop.limit_usd),
        Some(0.05)
    );

    let mut higher_ceiling = resume_options(&repo, &stopped.run_id);
    higher_ceiling.budget_usd = Some(10.0);
    let source = fake(Effect::EditFile);
    let resumed = resume_harness(
        &higher_ceiling,
        &Harness {
            adapters: &source,
            answers: None,
            sleeper: None,
        },
    )
    .expect("resume with higher --budget");
    assert_eq!(resumed.outcome(), RunOutcome::Complete, "{resumed:?}");
    assert!(committed(&resumed, "t2"));
    assert!(resumed.budget_stop.is_none());
}

pub(super) fn legacy_resume_refuses_an_invalid_budget_flag() {
    let (_tree, repo) = temp_engine_repo("legacybudgetbad");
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
    let stopped = run_with(&opts, &source).expect("run");
    assert_eq!(stopped.outcome(), RunOutcome::BudgetExceeded, "{stopped:?}");
    let log_path = rundir::public_dir(&repo, &stopped.run_id).join(rundir::EVENT_LOG);
    let log_before = fs::read(&log_path).expect("read event log");

    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let mut resume_opts = resume_options(&repo, &stopped.run_id);
        resume_opts.budget_usd = Some(bad);
        let source = fake(Effect::EditFile);
        let err = resume_harness(
            &resume_opts,
            &Harness {
                adapters: &source,
                answers: None,
                sleeper: None,
            },
        )
        .expect_err("invalid --budget must be refused");
        assert!(
            matches!(err, UpstrokeError::Refused { ref message } if message.contains("--budget")),
            "expected Refused naming --budget for {bad:?}, got {err:?}"
        );
    }
    assert_eq!(
        fs::read(&log_path).expect("read event log after refusals"),
        log_before,
        "refused resumes must not mutate the event log"
    );

    let mut valid = resume_options(&repo, &stopped.run_id);
    valid.budget_usd = Some(10.0);
    let source = fake(Effect::EditFile);
    let resumed = resume_harness(
        &valid,
        &Harness {
            adapters: &source,
            answers: None,
            sleeper: None,
        },
    )
    .expect("valid resume succeeds after refused attempts");
    assert_eq!(resumed.outcome(), RunOutcome::Complete, "{resumed:?}");
    assert!(committed(&resumed, "t2"));
}

pub(super) fn pr565_legacy_task_stop_hint() {
    let follow = |repeat_budget: bool| {
        let (tree, repo) = temp_engine_repo("hint");
        seed(
            &repo,
            "## A\n<!-- upstroke: id=t1 kind=implement depends= -->\n\n\
             ## B\n<!-- upstroke: id=t2 kind=implement depends=t1 -->\n",
            None,
        );
        let config = tree.path().join("budget.toml");
        let settings = |limit| {
            format!(
                "[routing]\nimplement = {{ chain = [\"small\", \"mid\"], attempts_per = 1 }}\n\
                 [budgets]\ntask_usd = {limit}\n"
            )
        };
        fs_write(&config, settings(0.005)).expect("external config");
        let mut start = options(&repo);
        start.config_path = Some(config.clone());
        start.budget_usd = Some(0.005);
        let stopped = run_with(&start, &fake(Effect::NoEdit)).expect("legacy run");
        assert_eq!(
            stopped.budget_stop.as_ref().map(|s| s.budget),
            Some(events::BudgetKind::Run)
        );

        let mut resumed = resume_options(&repo, &stopped.run_id);
        resumed.budget_usd = Some(0.05);
        let task_stop = resume_with(&resumed, &fake(Effect::EditFile)).expect("raise run ceiling");
        assert_eq!(
            task_stop.budget_stop.as_ref().map(|s| s.budget),
            Some(events::BudgetKind::Task)
        );
        let advice = task_stop.render();
        assert!(advice.contains(&format!(
            "continue with:\n    upstroke resume {}\n",
            stopped.run_id
        )));
        fs_write(&config, settings(1.0)).expect("raise only the external task ceiling");
        if !repeat_budget {
            resumed.budget_usd = None;
        }
        let end = resume_with(&resumed, &fake(Effect::EditFile)).expect("follow advice");
        (advice, end)
    };
    let (_, kept) = follow(true);
    assert_eq!(kept.outcome(), RunOutcome::BudgetExceeded);
    assert!(!committed(&kept, "t2"));
    let (advice, plain) = follow(false);
    assert_eq!(plain.outcome(), RunOutcome::Complete);
    assert!(committed(&plain, "t2"));
    assert!(
        advice.contains("earlier command line"),
        "plain command committed t2 at ${:.2} total; repeating --budget 0.05 stopped before t2 \
         at ${:.2}\n{advice}",
        plain.total_cost_usd,
        kept.total_cost_usd
    );
}

pub(super) fn pr565_invalid_budget_while_worktree_is_held() {
    let (_tree4, repo4) = temp_engine_repo("budget4lock");
    seed(&repo4, ONE_ATTEMPT_PLAN, Some(ONE_ATTEMPT_ROUTING));
    let source4 = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let mut start4 = topology_options(&repo4);
    start4.budget_usd = Some(0.015);
    let stopped4 = run_with(&start4, &source4).expect("schema 4 run");
    until_released(&repo4, &stopped4.run_id);
    let mut opts4 = resume_options(&repo4, &stopped4.run_id);
    opts4.private_root = None;
    opts4.budget_usd = Some(0.0);
    let _hold4 = WorktreeLock::acquire(&repo4).expect("competing lease");
    let err4 = resume_with(&opts4, &source4).expect_err("invalid budget");
    assert!(
        matches!(&err4, UpstrokeError::Refused { message } if message.contains("--budget")),
        "{err4}"
    );

    let (_tree3, repo3, id) = parked_run("budget3lock");
    let _hold3 = WorktreeLock::acquire(&repo3).expect("competing lease");
    let mut opts3 = resume_options(&repo3, &id);
    opts3.budget_usd = Some(0.0);
    let err3 = resume_with(&opts3, &fake(Effect::EditFile)).expect_err("invalid budget");
    assert!(
        matches!(&err3, UpstrokeError::Refused { message } if message.contains("--budget")),
        "schema 4: {err4}\nlegacy: {err3}"
    );
}

pub(super) fn pr565_run_stop_needs_config_reminder() {
    let follow = |repeat_config: bool| {
        let (tree, repo) = temp_engine_repo("runcfg");
        let initial = "[routing]\nimplement = { chain = [\"small\", \"mid\"], attempts_per = 1 }\n\
                       [budgets]\nrun_usd = 0.005\n";
        seed(
            &repo,
            "## A\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
            Some(initial),
        );
        let first = run_with(&options(&repo), &fake(Effect::NoEdit)).expect("legacy run");
        assert_eq!(
            first.budget_stop.as_ref().map(|s| s.budget),
            Some(events::BudgetKind::Run)
        );

        let alternate = tree.path().join("limits.toml");
        fs_write(&alternate, format!("{initial}task_usd = 0.005\n")).expect("alternate config");
        let mut opts = resume_options(&repo, &first.run_id);
        opts.config_path = Some(alternate);
        let stopped = resume_with(&opts, &fake(Effect::EditFile)).expect("resume with task limit");
        assert_eq!(
            stopped.budget_stop.as_ref().map(|s| s.budget),
            Some(events::BudgetKind::Run)
        );
        let report = stopped.render();
        let (_, advice) = report
            .rsplit_once("continue with:\n")
            .expect("resume advice");
        assert!(advice.contains("--budget <usd>"));

        opts.budget_usd = Some(1.0);
        if !repeat_config {
            opts.config_path = None;
        }
        let end = resume_with(&opts, &fake(Effect::EditFile)).expect("raise run limit");
        (
            advice.to_owned(),
            end.budget_stop.as_ref().map(|s| s.budget),
            committed(&end, "t1"),
            end.total_cost_usd,
        )
    };
    let (advice, printed_stop, printed_commit, printed_spend) = follow(false);
    let (_, kept_stop, kept_commit, kept_spend) = follow(true);
    assert!(!kept_commit, "kept_stop={kept_stop:?} spend={kept_spend}");
    assert!(
        !printed_commit || advice.contains("--config"),
        "task limit dropped (printed_stop={printed_stop:?} spend={printed_spend}):\n{advice}"
    );
}

pub(super) fn the_budget_flag_is_validated_like_the_config_key() {
    let (_tree, repo) = temp_engine_repo("budgetflag");
    seed(
        &repo,
        "## One\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    for bad in [0.0, -5.0, f64::NAN] {
        let mut opts = options(&repo);
        opts.config_path = Some(repo.join("upstroke.toml"));
        opts.budget_usd = Some(bad);
        let source = fake(Effect::EditFile);
        let err = run_with(&opts, &source).expect_err("a meaningless ceiling must refuse");
        assert!(
            err.to_string().contains("not a spendable ceiling"),
            "--budget {bad}: {err}"
        );
    }

    let branch = git_in(&repo, &["rev-parse", "--abbrev-ref", "HEAD"]);
    assert_eq!(branch.trim(), "main", "refused before branching");
}
