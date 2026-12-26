#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn completed_within_budget_does_not_ask_its_judge_about_a_reply_that_did_not_complete() {
    let tree = review_tree("review-not-completed");
    let root = tree.path().to_path_buf();
    let limited = Reply {
        cost_usd: Some(0.25),
        ..reply(OutcomeStatus::RateLimited, "yes")
    };
    let helper = scripted(vec![Call::Reply(limited)]);
    let budget = Duration::from_secs(60);
    let accept = Acceptance::CompletedWithinBudget;
    let (asked, judged) = ask_scripted(&helper, &root, budget, accept);
    let outcome = asked.expect("a reply that did not complete is not an error");
    match outcome.result {
        Asked::Unavailable {
            status: OutcomeStatus::RateLimited,
            detail,
            limit_message: None,
        } => assert_eq!(detail, "yes"),
        other => panic!("the reply's own status stands: {other:?}"),
    }
    assert_eq!(outcome.invocations, 1);
    assert_eq!(outcome.cost_usd, Some(0.25));
    assert_eq!(outcome.started, 1);
    assert_eq!(outcome.cost_reports, 1);
    assert_eq!(judged, 0, "the judge was not asked");
}

#[test]
fn completed_within_budget_refuses_a_reply_that_returned_after_the_budget_and_as_returned_takes_it()
{
    let tree = review_tree("review-late-reply");
    let root = tree.path().to_path_buf();
    let late = || reply(OutcomeStatus::Completed, "yes");
    let budget = Duration::from_secs(60);
    let elapsed = |helper: &Scripted| {
        if helper.ran.lock().expect("the calls run").is_empty() {
            Duration::ZERO
        } else {
            budget + Duration::from_secs(1)
        }
    };
    let refusal = "review pass did not return within its 60s wall-clock budget";

    let helper = scripted(vec![Call::Reply(late())]);
    let accept = Acceptance::CompletedWithinBudget;
    let clock = || elapsed(&helper);
    let (asked, judged) = ask_scripted_on(&helper, &root, budget, accept, &clock);
    let outcome = asked.expect("a late reply is not an error");
    match outcome.result {
        Asked::Unavailable {
            status: OutcomeStatus::Timeout,
            detail,
            limit_message: None,
        } => assert_eq!(detail, refusal),
        other => panic!("a reply past the budget is refused: {other:?}"),
    }
    assert_eq!(outcome.invocations, 1);
    assert_eq!(judged, 0, "the judge was not asked");
    assert_eq!(
        helper.timeouts(),
        [budget],
        "the clock read zero before the call, so the call had the whole budget"
    );

    let helper = scripted(vec![Call::Reply(late())]);
    let accept = Acceptance::AsReturned;
    let clock = || {
        assert!(
            helper.ran.lock().expect("the calls run").is_empty(),
            "AsReturned read the clock after the call"
        );
        elapsed(&helper)
    };
    let (asked, judged) = ask_scripted_on(&helper, &root, budget, accept, &clock);
    let outcome = asked.expect("as returned, a late reply is not an error");
    match outcome.result {
        Asked::Accepted(()) => {}
        other => panic!("as returned, the late reply is judged: {other:?}"),
    }
    assert_eq!(judged, 1, "the judge read the late reply");
}

#[test]
fn started_counts_a_call_that_ran_and_whose_output_was_lost_and_an_error_keeps_the_first_calls_cost()
 {
    use crate::error::ProcessFate;

    let tree = review_tree("review-started");
    let root = tree.path().to_path_buf();
    let budget = Duration::from_secs(60);
    let accept = Acceptance::AsReturned;
    let first = || {
        Call::Reply(Reply {
            cost_usd: Some(0.25),
            session: Some("s-1"),
            ..reply(OutcomeStatus::Completed, "no")
        })
    };

    let gone = scripted(vec![Call::Fails(ProcessFate::Gone)]);
    let (asked, _) = ask_scripted(&gone, &root, budget, accept);
    let outcome = asked.expect("(a) a call whose output was lost is unavailable");
    match outcome.result {
        Asked::Unavailable {
            status: OutcomeStatus::AgentError,
            detail,
            limit_message: None,
        } => assert!(detail.starts_with("review process failed: "), "{detail}"),
        other => panic!("(a) unexpected result: {other:?}"),
    }
    assert_eq!(outcome.invocations, 0);
    assert_eq!(outcome.started, 1, "(a) the call ran");
    assert!(!outcome.never_started);

    let unresolved = scripted(vec![first(), Call::Fails(ProcessFate::Unresolved)]);
    let (asked, _) = ask_scripted(&unresolved, &root, budget, accept);
    let failed = asked.expect_err("(b) a call that may still run is the caller's error");
    assert!(
        matches!(
            failed.error,
            UpstrokeError::Runner {
                fate: ProcessFate::Unresolved,
                ..
            }
        ),
        "{failed:?}"
    );
    assert_eq!(failed.started, 2);
    assert_eq!(failed.cost_usd, Some(0.25), "(b) the first call's cost");
    assert_eq!(failed.cost_reports, 1);

    let second = Call::Reply(reply(OutcomeStatus::Completed, "no"));
    let unanswered = scripted(vec![first(), second]);
    let (asked, _) = ask_scripted(&unanswered, &root, budget, accept);
    let outcome = asked.expect("(c) two refused answers are not an error");
    assert!(matches!(outcome.result, Asked::Unanswered), "{outcome:?}");
    assert_eq!(outcome.invocations, 2);
    assert_eq!(outcome.started, 2);
    assert_eq!(outcome.cost_usd, Some(0.25));
    assert_eq!(outcome.cost_reports, 1);

    let never = scripted(vec![first(), Call::Fails(ProcessFate::NeverStarted)]);
    let (asked, _) = ask_scripted(&never, &root, budget, accept);
    let outcome = asked.expect("(d) a call that never started is unavailable");
    match outcome.result {
        Asked::Unavailable {
            status: OutcomeStatus::AgentError,
            detail,
            limit_message: None,
        } => assert!(detail.starts_with("review process failed: "), "{detail}"),
        other => panic!("(d) unexpected result: {other:?}"),
    }
    assert!(outcome.never_started);
    assert_eq!(outcome.invocations, 1);
    assert_eq!(outcome.started, 1);
    assert_eq!(outcome.cost_usd, Some(0.25));
}

#[test]
fn a_second_judge_drives_the_same_two_invocations_with_its_own_reask_text() {
    let tree = review_tree("review-second-judge");
    let root = tree.path().to_path_buf();
    let profile = profile_for("scripted", "test-model", "review", Effort::High);
    let transcript = root.join("judge-review.json");
    let reask_transcript = root.join("judge-review-reask.json");
    for (accept, session) in [
        (Acceptance::AsReturned, Some("s-1")),
        (Acceptance::AsReturned, None),
        (Acceptance::CompletedWithinBudget, Some("s-1")),
        (Acceptance::CompletedWithinBudget, None),
    ] {
        let reasked = match session {
            Some(_) => "second judge: answer yes",
            None => "first prompt\nsecond judge: answer yes",
        };
        let first = Reply {
            session,
            ..reply(OutcomeStatus::Completed, "no")
        };
        let yes = reply(OutcomeStatus::Completed, "yes");
        let helper = scripted(vec![Call::Reply(first), Call::Reply(yes)]);
        let ask = Ask {
            adapter: &helper,
            profile: &profile,
            workspace: &root,
            settings_dir: &root,
            settings_stem: "judge-review",
            transcripts: [&transcript, &reask_transcript],
            timeout: Duration::from_secs(60),
            clock: &|| {
                if helper.ran.lock().expect("the calls run").is_empty() {
                    Duration::ZERO
                } else {
                    Duration::from_secs(10)
                }
            },
            noun: "review",
            pass: "review pass",
            accept,
            spent: None,
        };
        let mut judge = |answer: &str| match answer {
            "yes" => Judged::Accepted(()),
            "no" => Judged::Reask("second judge: answer yes".to_owned()),
            other => panic!("{accept:?} {session:?}: the second judge read {other:?}"),
        };
        let outcome = ask_twice(&ask, &helper, &review_ids(), "first prompt", &mut judge)
            .expect("the second judge's acceptance is not an error");
        match outcome.result {
            Asked::Accepted(()) => {}
            other => panic!("{accept:?} {session:?}: the second judge accepts yes: {other:?}"),
        }
        assert_eq!(outcome.invocations, 2, "{accept:?} {session:?}");
        assert_eq!(
            *helper.built.lock().expect("the built commands"),
            [
                ("first prompt".to_owned(), None),
                (reasked.to_owned(), session.map(str::to_owned)),
            ],
            "{accept:?} {session:?}"
        );
        assert_eq!(
            helper
                .ran
                .lock()
                .expect("the calls run")
                .iter()
                .map(|call| call.invocation.as_str())
                .collect::<Vec<_>>(),
            ["k0.g0.a1.review_pass0.o0", "k0.g0.a1.review_reask0.o0"],
            "{accept:?} {session:?}"
        );
        assert_eq!(
            helper.timeouts(),
            [Duration::from_secs(60), Duration::from_secs(50)],
            "{accept:?} {session:?}: the re-ask gets what the first call left"
        );
    }
}

#[test]
fn completed_within_budget_does_not_ask_its_judge_about_a_capture_marked_timed_out_or_limited() {
    let tree = review_tree("review-marked-capture");
    let root = tree.path().to_path_buf();
    let budget = Duration::from_secs(60);
    for (timed_out, output_limited, status, refusal) in [
        (
            true,
            false,
            OutcomeStatus::Timeout,
            "review pass did not return within its 60s wall-clock budget",
        ),
        (
            false,
            true,
            OutcomeStatus::AgentError,
            "review pass exceeded the stdout/stderr output limit",
        ),
    ] {
        let marked = || Reply {
            timed_out,
            output_limited,
            ..reply(OutcomeStatus::Completed, "yes")
        };

        let helper = scripted(vec![Call::Reply(marked())]);
        let accept = Acceptance::CompletedWithinBudget;
        let (asked, judged) = ask_scripted(&helper, &root, budget, accept);
        let outcome = asked.expect("a marked capture is not an error");
        match outcome.result {
            Asked::Unavailable {
                status: refused,
                detail,
                limit_message: None,
            } => assert_eq!((refused, detail.as_str()), (status, refusal)),
            other => panic!("{refusal}: the marked capture is refused: {other:?}"),
        }
        assert_eq!(outcome.invocations, 1, "{refusal}");
        assert_eq!(judged, 0, "{refusal}: the judge was not asked");

        let helper = scripted(vec![Call::Reply(marked())]);
        let (asked, judged) = ask_scripted(&helper, &root, budget, Acceptance::AsReturned);
        let outcome = asked.expect("as returned, a marked capture is not an error");
        match outcome.result {
            Asked::Accepted(()) => {}
            other => panic!("{refusal}: as returned, the capture is judged: {other:?}"),
        }
        assert_eq!(outcome.invocations, 1, "{refusal}");
        assert_eq!(judged, 1, "{refusal}: the judge read the capture once");
    }
}

#[test]
fn the_budget_is_measured_from_the_callers_instant() {
    let tree = review_tree("review-callers-instant");
    let root = tree.path().to_path_buf();
    let profile = profile_for("scripted", "test-model", "review", Effort::High);
    let transcript = root.join("instant-review.json");
    let reask_transcript = root.join("instant-review-reask.json");
    let yes = Call::Reply(reply(OutcomeStatus::Completed, "yes"));
    let helper = scripted(vec![yes]);
    let ask = Ask {
        adapter: &helper,
        profile: &profile,
        workspace: &root,
        settings_dir: &root,
        settings_stem: "instant-review",
        transcripts: [&transcript, &reask_transcript],
        timeout: Duration::from_secs(10),
        clock: &|| Duration::from_secs(8),
        noun: "review",
        pass: "review pass",
        accept: Acceptance::AsReturned,
        spent: None,
    };
    let mut judged = 0;
    let mut judge = |answer: &str| {
        judged += 1;
        if answer == "yes" {
            Judged::Accepted(())
        } else {
            Judged::Reask("answer yes".to_owned())
        }
    };
    let asked = ask_twice(&ask, &helper, &review_ids(), "first prompt", &mut judge);
    let outcome = asked.expect("an accepted answer is not an error");
    match outcome.result {
        Asked::Accepted(()) => {}
        other => panic!("the caller's budget still had room: {other:?}"),
    }
    assert_eq!(judged, 1, "the judge read the answer once");
    assert_eq!(
        helper.timeouts(),
        [Duration::from_secs(2)],
        "the call had two seconds: the ten-second budget less the caller's eight"
    );
}

#[test]
fn the_clock_is_read_when_the_call_returns_so_slow_parsing_cannot_make_a_reply_late() {
    let tree = review_tree("review-slow-parse");
    let root = tree.path().to_path_buf();
    let slow = Reply {
        after: Duration::ZERO,
        parse_after: Duration::from_millis(3500),
        ..reply(OutcomeStatus::Completed, "yes")
    };
    let helper = scripted(vec![Call::Reply(slow)]);
    let budget = Duration::from_secs(3);
    let accept = Acceptance::CompletedWithinBudget;
    let start = std::cell::OnceCell::new();
    let clock = || {
        start
            .get_or_init(crate::util::test_ambient::instant_now)
            .elapsed()
    };
    let (asked, judged) = ask_scripted_on(&helper, &root, budget, accept, &clock);
    let outcome = asked.expect("a slowly parsed reply is not an error");
    match outcome.result {
        Asked::Accepted(()) => {}
        other => panic!("the reply returned within its budget: {other:?}"),
    }
    assert_eq!(outcome.invocations, 1);
    assert_eq!(judged, 1, "the judge read the reply once");
}

#[test]
fn a_transcript_write_that_outlasts_the_budget_cannot_make_a_returned_reply_late() {
    let tree = review_tree("review-write-window");
    let root = tree.path().to_path_buf();
    let transcript = root.join("scripted-review.json");
    let budget = Duration::from_secs(60);
    let clock = || {
        if transcript.is_file() {
            budget + Duration::from_secs(1)
        } else {
            Duration::ZERO
        }
    };
    let yes = Call::Reply(reply(OutcomeStatus::Completed, "yes"));
    let helper = scripted(vec![yes]);
    let accept = Acceptance::CompletedWithinBudget;
    assert!(
        !transcript.is_file(),
        "before the call, the transcript is not a file"
    );
    let (asked, judged) = ask_scripted_on(&helper, &root, budget, accept, &clock);
    let outcome = asked.expect("a reply whose write outlasts the budget is not an error");
    match outcome.result {
        Asked::Accepted(()) => {}
        other => panic!("the clock is read before the transcript write: {other:?}"),
    }
    assert_eq!(outcome.invocations, 1, "one invocation, no re-ask");
    assert_eq!(judged, 1, "the judge read the reply once");
    assert!(
        transcript.is_file(),
        "after the call, the transcript is a file"
    );
    assert!(
        clock() > budget,
        "after the write, the same clock reads past the budget"
    );
}

#[test]
fn completed_within_budget_refuses_a_timeout_before_a_failed_status_and_a_failed_status_before_the_output_limit()
 {
    let tree = review_tree("review-refusal-order");
    let root = tree.path().to_path_buf();
    let budget = Duration::from_secs(60);
    let accept = Acceptance::CompletedWithinBudget;
    let refusal = "review pass did not return within its 60s wall-clock budget";

    let marked = Reply {
        timed_out: true,
        output_limited: true,
        ..reply(OutcomeStatus::AgentError, "yes")
    };
    let helper = scripted(vec![Call::Reply(marked)]);
    let (asked, judged) = ask_scripted(&helper, &root, budget, accept);
    let outcome = asked.expect("a marked capture with a failed status is not an error");
    match outcome.result {
        Asked::Unavailable {
            status: OutcomeStatus::Timeout,
            detail,
            limit_message: None,
        } => assert_eq!(detail, refusal, "the budget's refusal, not the status's"),
        other => panic!("a timeout is refused before a failed status: {other:?}"),
    }
    assert_eq!(outcome.invocations, 1, "one invocation, no re-ask");
    assert_eq!(judged, 0, "the judge was not asked about the timeout");

    let limited = Reply {
        output_limited: true,
        ..reply(OutcomeStatus::AgentError, "yes")
    };
    let helper = scripted(vec![Call::Reply(limited)]);
    let (asked, judged) = ask_scripted(&helper, &root, budget, accept);
    let outcome = asked.expect("a limited capture with a failed status is not an error");
    match outcome.result {
        Asked::Unavailable {
            status: OutcomeStatus::AgentError,
            detail,
            limit_message: None,
        } => assert_eq!(detail, "yes", "the outcome's own detail, not the limit's"),
        other => panic!("a failed status is refused before the limit: {other:?}"),
    }
    assert_eq!(outcome.invocations, 1, "one invocation, no re-ask");
    assert_eq!(judged, 0, "the judge was not asked about the failure");
}

fn priced(detail: &'static str, cost_usd: Option<f64>) -> Call {
    Call::Reply(Reply {
        cost_usd,
        ..reply(OutcomeStatus::Completed, detail)
    })
}

#[test]
fn an_unusable_price_counts_as_unknown_in_either_call() {
    let tree = review_tree("review-unusable-price");
    let root = tree.path().to_path_buf();
    let first = root.join("price-review.json");
    let reask = root.join("price-review-reask.json");
    let unwritable = root.join("absent").join("price-review.json");
    let ask = |prices: [f64; 2], transcripts: [&Path; 2]| {
        let [asked_first, re_asked] = prices.map(Some);
        let helper = scripted(vec![priced("no", asked_first), priced("yes", re_asked)]);
        let (asked, judged) = ask_scripted_watched(&helper, &root, transcripts, &|_| {});
        let outcome = asked.expect("a price is not an error");
        let answer = (format!("{:?}", outcome.result), outcome.invocations, judged);
        ((outcome.cost_usd, outcome.cost_reports), answer)
    };
    let good = 0.25;

    let both_written = [first.as_path(), reask.as_path()];
    let (_, (accepted, ..)) = ask([good, good], both_written);
    assert_eq!(accepted, "Accepted(())", "the re-ask's yes is accepted");
    let reask_unwritable = [first.as_path(), unwritable.as_path()];
    let (_, (failed, ..)) = ask([good, good], reask_unwritable);
    assert!(failed.contains("transcript write failed"), "{failed}");

    for unusable in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.25] {
        for transcripts in [both_written, reask_unwritable] {
            let context = format!("{unusable} with {transcripts:?}");
            let (cost, answer) = ask([good, good], transcripts);
            assert_eq!(cost, (Some(0.5), 2), "{context}: two good prices");
            for (prices, expected) in [
                ([unusable, good], (Some(0.25), 1)),
                ([good, unusable], (Some(0.25), 1)),
                ([unusable, unusable], (None, 0)),
            ] {
                let (cost, same) = ask(prices, transcripts);
                assert_eq!(cost, expected, "{context}: {prices:?}");
                assert_eq!(same, answer, "{context}: {prices:?} changes nothing else");
            }
        }

        let first_unwritable = [unwritable.as_path(), reask.as_path()];
        let (cost, answer) = ask([good, good], first_unwritable);
        assert_eq!(cost, (Some(0.25), 1), "only the first call ran");
        let (cost, same) = ask([unusable, good], first_unwritable);
        assert_eq!(cost, (None, 0), "{unusable} in a first call not written");
        assert_eq!(same, answer, "{unusable} changes nothing else");
    }
}

#[test]
fn a_caller_that_is_told_no_cost_leaves_out_an_unusable_price_too() {
    let tree = review_tree("review-untold-cost");
    let root = tree.path().to_path_buf();
    let helper = scripted(vec![priced("no", Some(0.25)), priced("yes", Some(-0.25))]);
    let budget = Duration::from_secs(60);
    let (asked, judged) = ask_scripted(&helper, &root, budget, Acceptance::AsReturned);
    let outcome = asked.expect("a price is not an error");
    assert!(
        matches!(outcome.result, Asked::Accepted(())),
        "the re-ask's yes is accepted: {outcome:?}"
    );
    assert_eq!((outcome.invocations, judged), (2, 2), "both replies count");
    assert_eq!(
        (outcome.cost_usd, outcome.cost_reports),
        (Some(0.25), 1),
        "the re-ask's price is no amount, so the first reply's is the only one"
    );
}

#[test]
fn a_pass_tells_its_cost_after_each_reply_and_before_a_re_ask_that_never_returns() {
    use crate::error::ProcessFate;

    let tree = review_tree("review-told-cost");
    let root = tree.path().to_path_buf();
    let first = root.join("told-review.json");
    let reask = root.join("told-review-reask.json");
    let unwritable = root.join("absent").join("told-review.json");
    let written = [first.as_path(), reask.as_path()];
    // Each total the pass told, with the number of calls that had run by then.
    let watch = |calls: Vec<Call>, transcripts: [&Path; 2]| {
        let helper = scripted(calls);
        let told = std::cell::RefCell::new(Vec::new());
        let spent = |total: Option<f64>| {
            let ran = helper.ran.lock().expect("the calls run").len();
            told.borrow_mut().push((ran, total));
        };
        let (asked, _) = ask_scripted_watched(&helper, &root, transcripts, &spent);
        (asked, told.take())
    };

    let never_returns = || Call::Fails(ProcessFate::Unresolved);
    let (asked, told) = watch(vec![priced("no", Some(0.25)), never_returns()], written);
    let failed = asked.expect_err("a re-ask that may still run is the caller's error");
    assert_eq!(told, [(1, Some(0.25))], "told once, before the re-ask ran");
    assert_eq!(failed.cost_usd, Some(0.25), "the error carries it too");

    for transcripts in [written, [first.as_path(), unwritable.as_path()]] {
        let two = vec![priced("no", Some(0.25)), priced("yes", Some(0.25))];
        let (asked, told) = watch(two, transcripts);
        let outcome = asked.expect("two priced replies are not an error");
        assert_eq!(told, [(1, Some(0.25)), (2, Some(0.5))], "{transcripts:?}");
        assert_eq!(outcome.cost_usd, Some(0.5), "{transcripts:?}");
    }

    let (asked, told) = watch(vec![priced("no", None), never_returns()], written);
    let failed = asked.expect_err("without a price, the re-ask is the caller's error still");
    assert_eq!(told, [(1, None)], "a reply without a price is told as well");
    assert_eq!(failed.cost_usd, None);

    let unpriced_first = vec![priced("no", None), priced("yes", Some(0.25))];
    let (_, told) = watch(unpriced_first, written);
    assert_eq!(told, [(1, None), (2, Some(0.25))]);

    let (_, told) = watch(vec![Call::Fails(ProcessFate::Gone)], written);
    assert!(told.is_empty(), "no reply, nothing to tell: {told:?}");
}
