#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn a_rate_limit_that_names_its_reset_records_it_on_pool_exhausted() {
    let (_tree, repo) = temp_engine_repo("poolexhaustedreset");
    seed(
        &repo,
        "## One\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let pools = pools_file(&repo, CLAUDE_POOL);
    opts.pools_path = Some(pools.clone());
    let mut source = source(
        vec![Effect::RateLimited, Effect::EditFile],
        vec![ReviewBehavior::Pass],
    );
    source.adapter.worker_rate_limit = "You've hit your 5-hour limit · resets 5:30am (UTC)";
    let before = crate::util::unix_seconds_now();
    let report = run_with(&opts, &source).expect("run");
    let after = crate::util::unix_seconds_now();
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:?}");

    let events = events_of(&repo, &report.run_id);
    let signals: Vec<&events::PoolExhausted> = events
        .iter()
        .filter_map(|e| match &e.body {
            EventBody::PoolExhausted { data, .. } => Some(data),
            _ => None,
        })
        .collect();
    assert_eq!(signals.len(), 1, "{signals:?}");
    assert_eq!(signals[0].pool, "claude-max");
    assert!(
        signals[0].detail.contains("resets 5:30am (UTC)"),
        "{signals:?}"
    );
    let reset_at = signals[0]
        .reset_at
        .as_deref()
        .expect("the failure text named its reset");
    assert!(reset_at.ends_with("T05:30:00Z"), "{reset_at}");
    assert_eq!(reset_at.len(), "1970-01-01T05:30:00Z".len(), "{reset_at}");
    assert!(
        crate::util::rfc3339_utc(before.saturating_sub(43_200)).as_str() <= reset_at
            && reset_at <= crate::util::rfc3339_utc(after + 43_200).as_str(),
        "{reset_at} is the 05:30 UTC nearest the signal, which fell between \
         {before} and {after}"
    );

    let signal_at = events
        .iter()
        .position(|e| matches!(e.body, EventBody::PoolExhausted { .. }))
        .expect("the signal is in the log");
    let mut warnings = Vec::new();
    let cfg = config::load(None, &repo, Some(&pools), &mut warnings).expect("pools");
    let at_the_signal = capacity::estimate(&cfg.pools, &capacity::observe(&events[..=signal_at]));
    assert_eq!(at_the_signal[0].remaining, capacity::Remaining::Exhausted);
    assert_eq!(
        at_the_signal[0].reset_at.as_deref(),
        Some(reset_at),
        "{}",
        at_the_signal[0].describe()
    );
}

pub(super) fn a_limit_on_stderr_beside_an_unrelated_result_records_its_reset_on_pool_exhausted() {
    let (_tree, repo) = temp_engine_repo("poolexhaustedstderrreset");
    seed(
        &repo,
        "## One\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts.pools_path = Some(pools_file(&repo, CLAUDE_POOL));
    let mut source = source(
        vec![Effect::RateLimited, Effect::EditFile],
        vec![ReviewBehavior::Pass],
    );
    // The fake worker echoes this through the native shell (see
    // `echo_operand`), so `-` stands in for the real message's `·`, which
    // `cmd` would write in the console's code page. The parser reads any
    // non-alphanumeric run between the limit and `resets`, and needs the
    // ` (UTC)` that `echo_operand` keeps.
    source.adapter.worker_limit_on_stderr =
        Some("You've hit your 5-hour limit - resets 5:30am (UTC)");
    let report = run_with(&opts, &source).expect("run");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:?}");

    let events = events_of(&repo, &report.run_id);
    let reasons: Vec<&str> = events
        .iter()
        .filter_map(|e| match &e.body {
            EventBody::AttemptFinished { data, .. } => data
                .failure
                .as_ref()
                .filter(|f| f.kind == FailureKind::RateLimited)
                .map(|f| f.reason.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        reasons,
        ["pool rate-limited: request failed"],
        "stderr classified the attempt and the JSON result is still its reason"
    );

    let signals: Vec<&events::PoolExhausted> = events
        .iter()
        .filter_map(|e| match &e.body {
            EventBody::PoolExhausted { data, .. } => Some(data),
            _ => None,
        })
        .collect();
    assert_eq!(signals.len(), 1, "{signals:?}");
    assert_eq!(signals[0].pool, "claude-max");
    assert_eq!(signals[0].agent, "claude-code");
    assert_eq!(
        signals[0].detail, "pool rate-limited: request failed",
        "{signals:?}"
    );
    let reset_at = signals[0]
        .reset_at
        .as_deref()
        .expect("the limit on stderr named its reset");
    assert!(reset_at.ends_with("T05:30:00Z"), "{reset_at}");
    assert_eq!(reset_at.len(), "1970-01-01T05:30:00Z".len(), "{reset_at}");
}

pub(super) fn a_limit_on_stderr_outranks_an_unrelated_reset_in_the_result_on_pool_exhausted() {
    const REASON: &str = "pool rate-limited: MCP cache resets 9am (UTC)";
    assert_eq!(
        crate::agent::reset_at_from_limit_message(REASON, crate::util::unix_seconds_now()),
        None,
        "the reason's reset follows no limit, so it is not read even alone"
    );

    let (_tree, repo) = temp_engine_repo("poolexhaustedstderroutranksreason");
    seed(
        &repo,
        "## One\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts.pools_path = Some(pools_file(&repo, CLAUDE_POOL));
    let mut source = source(
        vec![Effect::RateLimited, Effect::EditFile],
        vec![ReviewBehavior::Pass],
    );
    source.adapter.worker_limit_result = CLAUDE_UNRELATED_RESET;
    source.adapter.worker_limit_on_stderr =
        Some("You've hit your 5-hour limit - resets 5:30am (UTC)");
    let report = run_with(&opts, &source).expect("run");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:?}");

    let events = events_of(&repo, &report.run_id);
    let reasons: Vec<&str> = events
        .iter()
        .filter_map(|e| match &e.body {
            EventBody::AttemptFinished { data, .. } => data
                .failure
                .as_ref()
                .filter(|f| f.kind == FailureKind::RateLimited)
                .map(|f| f.reason.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        reasons,
        [REASON],
        "stderr classified the attempt and the JSON result is still its reason"
    );

    let signals: Vec<&events::PoolExhausted> = events
        .iter()
        .filter_map(|e| match &e.body {
            EventBody::PoolExhausted { data, .. } => Some(data),
            _ => None,
        })
        .collect();
    assert_eq!(signals.len(), 1, "{signals:?}");
    assert_eq!(signals[0].pool, "claude-max");
    assert_eq!(signals[0].detail, REASON, "{signals:?}");
    let reset_at = signals[0]
        .reset_at
        .as_deref()
        .expect("the limit on stderr named its reset");
    assert!(
        reset_at.ends_with("T05:30:00Z"),
        "the limit's own reset, not the reason's 09:00: {reset_at}"
    );
    assert_eq!(reset_at.len(), "1970-01-01T05:30:00Z".len(), "{reset_at}");
}

pub(super) fn an_unreadable_reset_on_stderr_is_not_replaced_by_the_results_on_pool_exhausted() {
    const LIMITED_RESULT: &str = r#"{"type":"result","is_error":true,"result":"You've hit your weekly limit - resets 9am (UTC)","session_id":"s-limit"}"#;
    for (name, result, reason) in [
        (
            "poolexhaustedstderrunreadable",
            CLAUDE_UNRELATED_RESET,
            "pool rate-limited: MCP cache resets 9am (UTC)",
        ),
        (
            "poolexhaustedstderrunreadablelimited",
            LIMITED_RESULT,
            "pool rate-limited: You've hit your weekly limit - resets 9am (UTC)",
        ),
    ] {
        let (_tree, repo) = temp_engine_repo(name);
        seed(
            &repo,
            "## One\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
            Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
        );
        let mut opts = options(&repo);
        opts.config_path = Some(repo.join("upstroke.toml"));
        opts.pools_path = Some(pools_file(&repo, CLAUDE_POOL));
        let mut source = source(
            vec![Effect::RateLimited, Effect::EditFile],
            vec![ReviewBehavior::Pass],
        );
        source.adapter.worker_limit_result = result;
        // `-` for the real message's `·`, as in the tests above.
        source.adapter.worker_limit_on_stderr =
            Some("You've hit your 5-hour limit - resets 5:30am (Europe/London)");
        let report = run_with(&opts, &source).expect("run");
        assert_eq!(report.outcome(), RunOutcome::Complete, "{report:?}");

        let events = events_of(&repo, &report.run_id);
        let reasons: Vec<&str> = events
            .iter()
            .filter_map(|e| match &e.body {
                EventBody::AttemptFinished { data, .. } => data
                    .failure
                    .as_ref()
                    .filter(|f| f.kind == FailureKind::RateLimited)
                    .map(|f| f.reason.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            reasons,
            [reason],
            "stderr classified the attempt and the JSON result is still its reason"
        );

        let signals: Vec<&events::PoolExhausted> = events
            .iter()
            .filter_map(|e| match &e.body {
                EventBody::PoolExhausted { data, .. } => Some(data),
                _ => None,
            })
            .collect();
        assert_eq!(signals.len(), 1, "{signals:?}");
        assert_eq!(signals[0].pool, "claude-max");
        assert_eq!(signals[0].detail, reason, "{signals:?}");
        assert_eq!(
            signals[0].reset_at, None,
            "the limit on stderr gave a reset in another zone, and no reset in the \
             result stands in for it: {signals:?}"
        );
    }
}

pub(super) fn a_reviewers_limit_on_stderr_beside_an_unrelated_result_records_its_reset_on_pool_exhausted()
 {
    let (_tree, repo) = temp_engine_repo("poolexhaustedreviewerstderr");
    seed(
        &repo,
        "## One\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts.pools_path = Some(pools_file(&repo, CLAUDE_POOL));
    let mut source = source(
        vec![Effect::EditFile],
        vec![ReviewBehavior::RateLimited, ReviewBehavior::Pass],
    );
    // `-` for the real message's `·`, as in the worker's test above.
    source.adapter.review_limit_on_stderr =
        Some("You've hit your 5-hour limit - resets 5:30am (UTC)");
    let report = run_with(&opts, &source).expect("run");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:?}");

    let t1 = task(&report, "t1");
    assert_eq!(t1.attempts.len(), 2, "{report:?}");
    let refused = t1.attempts[0]
        .failure
        .as_ref()
        .expect("the first attempt's reviewer was refused");
    assert_eq!(refused.kind, FailureKind::RateLimited);
    assert_eq!(refused.origin, FailureOrigin::Reviewer);
    assert_eq!(
        refused.reason, "reviewer unavailable: request failed",
        "stderr classified the review and the JSON result is still its reason"
    );

    let events = events_of(&repo, &report.run_id);
    let signals: Vec<&events::PoolExhausted> = events
        .iter()
        .filter_map(|e| match &e.body {
            EventBody::PoolExhausted { data, .. } => Some(data),
            _ => None,
        })
        .collect();
    assert_eq!(signals.len(), 1, "{signals:?}");
    assert_eq!(signals[0].pool, "claude-max");
    assert_eq!(signals[0].agent, "claude-code");
    assert_eq!(
        signals[0].detail, "reviewer unavailable: request failed",
        "{signals:?}"
    );
    let reset_at = signals[0]
        .reset_at
        .as_deref()
        .expect("the reviewer's limit on stderr named its reset");
    assert!(reset_at.ends_with("T05:30:00Z"), "{reset_at}");
    assert_eq!(reset_at.len(), "1970-01-01T05:30:00Z".len(), "{reset_at}");
}

// `-` for the real message's `·`, as in the tests above.
const LIMIT_PAST_THE_HEAD: &str = concat!(
    r#"{"type":"result","is_error":true,"result":"MCP cache resets 9am (UTC). "#,
    "mcp server docs: tool list refreshed in 812ms, 14 tools registered, 2 skipped as duplicates. ",
    "mcp server docs: tool list refreshed in 815ms, 14 tools registered, 2 skipped as duplicates. ",
    "mcp server docs: tool list refreshed in 818ms, 14 tools registered, 2 skipped as duplicates. ",
    "mcp server docs: tool list refreshed in 821ms, 14 tools registered, 2 skipped as duplicates. ",
    "mcp server docs: tool list refreshed in 824ms, 14 tools registered, 2 skipped as duplicates. ",
    r#"You've hit your 5-hour limit - resets 5:30am (UTC)","session_id":"fake-review-session","fake":"UPSTROKE-FAKE-REVIEW"}"#,
);

pub(super) fn a_reviewers_limit_in_the_result_past_the_reasons_head_records_its_reset_on_pool_exhausted()
 {
    let payload: serde_json::Value =
        serde_json::from_str(LIMIT_PAST_THE_HEAD).expect("the reviewer's result is JSON");
    let result = payload["result"]
        .as_str()
        .expect("the payload has a result");
    let limit = result
        .find("You've hit your 5-hour limit")
        .expect("the result holds the limit");
    assert!(
        limit > 400,
        "the limit starts past the reason's head: {limit}"
    );
    let reason = format!("reviewer unavailable: {}", crate::util::head(result, 400));
    assert_eq!(
        crate::agent::reset_at_from_limit_message(&reason, crate::util::unix_seconds_now()),
        None,
        "the head holds only the unrelated reset, so the reason alone gives none"
    );

    let (_tree, repo) = temp_engine_repo("poolexhaustedreviewerresult");
    seed(
        &repo,
        "## One\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts.pools_path = Some(pools_file(&repo, CLAUDE_POOL));
    let mut source = source(
        vec![Effect::EditFile],
        vec![ReviewBehavior::RateLimited, ReviewBehavior::Pass],
    );
    source.adapter.review_limit_result = LIMIT_PAST_THE_HEAD;
    source.adapter.review_limit_on_stderr = Some("request failed");
    let report = run_with(&opts, &source).expect("run");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:?}");

    let t1 = task(&report, "t1");
    assert_eq!(t1.attempts.len(), 2, "{report:?}");
    let refused = t1.attempts[0]
        .failure
        .as_ref()
        .expect("the first attempt's reviewer was refused");
    assert_eq!(refused.kind, FailureKind::RateLimited);
    assert_eq!(refused.origin, FailureOrigin::Reviewer);
    assert_eq!(
        refused.reason, reason,
        "the displayed reason is still the result's 400-byte head"
    );

    let events = events_of(&repo, &report.run_id);
    let signals: Vec<&events::PoolExhausted> = events
        .iter()
        .filter_map(|e| match &e.body {
            EventBody::PoolExhausted { data, .. } => Some(data),
            _ => None,
        })
        .collect();
    assert_eq!(signals.len(), 1, "{signals:?}");
    assert_eq!(signals[0].pool, "claude-max");
    assert_eq!(signals[0].agent, "claude-code");
    assert_eq!(
        signals[0].detail,
        crate::util::head(&reason, 400),
        "{signals:?}"
    );
    let reset_at = signals[0]
        .reset_at
        .as_deref()
        .expect("the reviewer's limit in its result named its reset");
    assert!(reset_at.ends_with("T05:30:00Z"), "{reset_at}");
    assert_eq!(reset_at.len(), "1970-01-01T05:30:00Z".len(), "{reset_at}");
}

pub(super) fn a_reviewers_quota_limit_in_the_result_outranks_a_generic_limit_on_stderr_on_pool_exhausted()
 {
    const GENERIC_LIMIT: &str = "HTTP 429: rate limit";
    assert!(
        crate::agent::looks_rate_limited(GENERIC_LIMIT),
        "the stderr signals a limit"
    );
    assert!(
        !crate::agent::names_a_quota_limit(GENERIC_LIMIT),
        "the stderr names no quota limit"
    );
    let payload: serde_json::Value =
        serde_json::from_str(LIMIT_PAST_THE_HEAD).expect("the reviewer's result is JSON");
    let result = payload["result"]
        .as_str()
        .expect("the payload has a result");
    let limit = result
        .find("You've hit your 5-hour limit")
        .expect("the result holds the limit");
    assert!(
        limit > 400,
        "the limit starts past the reason's head: {limit}"
    );
    let reason = format!("reviewer unavailable: {}", crate::util::head(result, 400));
    assert!(
        !crate::agent::names_a_quota_limit(&reason),
        "the reason's head names no quota limit, so only the whole result can give the reset"
    );

    let (_tree, repo) = temp_engine_repo("poolexhaustedreviewergeneric");
    seed(
        &repo,
        "## One\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts.pools_path = Some(pools_file(&repo, CLAUDE_POOL));
    let mut source = source(
        vec![Effect::EditFile],
        vec![ReviewBehavior::RateLimited, ReviewBehavior::Pass],
    );
    source.adapter.review_limit_result = LIMIT_PAST_THE_HEAD;
    source.adapter.review_limit_on_stderr = Some(GENERIC_LIMIT);
    let report = run_with(&opts, &source).expect("run");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:?}");

    let t1 = task(&report, "t1");
    assert_eq!(t1.attempts.len(), 2, "{report:?}");
    let refused = t1.attempts[0]
        .failure
        .as_ref()
        .expect("the first attempt's reviewer was refused");
    assert_eq!(refused.kind, FailureKind::RateLimited);
    assert_eq!(refused.origin, FailureOrigin::Reviewer);
    assert_eq!(
        refused.reason, reason,
        "the displayed reason is still the result's 400-byte head"
    );

    let events = events_of(&repo, &report.run_id);
    let signals: Vec<&events::PoolExhausted> = events
        .iter()
        .filter_map(|e| match &e.body {
            EventBody::PoolExhausted { data, .. } => Some(data),
            _ => None,
        })
        .collect();
    assert_eq!(signals.len(), 1, "{signals:?}");
    assert_eq!(signals[0].pool, "claude-max");
    assert_eq!(signals[0].agent, "claude-code");
    assert_eq!(
        signals[0].detail,
        crate::util::head(&reason, 400),
        "{signals:?}"
    );
    let reset_at = signals[0]
        .reset_at
        .as_deref()
        .expect("the quota limit in the result, not the generic stderr, named the reset");
    assert!(reset_at.ends_with("T05:30:00Z"), "{reset_at}");
    assert_eq!(reset_at.len(), "1970-01-01T05:30:00Z".len(), "{reset_at}");
}
