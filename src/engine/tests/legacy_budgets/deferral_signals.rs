#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

const MONTH_NAMES: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn deferral_rate_limit(now: u64) -> (String, String) {
    let reset = (now + 3 * 3_600) / 60 * 60;
    let (_, month, day) = crate::util::civil_from_days(
        i64::try_from(reset / 86_400).expect("the reset's day fits an i64"),
    );
    let month = MONTH_NAMES[usize::try_from(month - 1).expect("a month runs from 1 to 12")];
    let minute_of_day = reset % 86_400 / 60;
    let (hour, minute) = (minute_of_day / 60, minute_of_day % 60);
    let minutes = if minute == 0 {
        String::new()
    } else {
        format!(":{minute:02}")
    };
    let text = format!(
        "You've hit your weekly limit · resets {month} {day}, {}{minutes}{} (UTC)",
        (hour + 11) % 12 + 1,
        if hour < 12 { "am" } else { "pm" },
    );
    (text, crate::util::rfc3339_utc(reset))
}

pub(super) fn the_deferral_rate_limit_text_names_one_reset_at_any_time_of_day() {
    let at = |year, month, day, second_of_day: i64| {
        u64::try_from(crate::util::days_from_civil(year, month, day) * 86_400 + second_of_day)
            .expect("an instant after 1970")
    };
    assert_eq!(
        deferral_rate_limit(at(2026, 11, 14, 14 * 3_600)),
        (
            "You've hit your weekly limit · resets Nov 14, 5pm (UTC)".to_owned(),
            "2026-11-14T17:00:00Z".to_owned()
        ),
        "built three hours before it, the text the deferral tests used to carry"
    );
    for built in [
        at(2026, 11, 11, 0),
        at(2027, 5, 16, 5 * 3_600 - 1),
        at(2027, 5, 16, 5 * 3_600),
        at(2026, 12, 31, 21 * 3_600 + 30 * 60),
        at(2028, 2, 29, 9 * 3_600),
    ] {
        let (text, reset) = deferral_rate_limit(built);
        for second in 0..86_400 {
            assert_eq!(
                crate::agent::reset_at_from_limit_message(&text, built + second).as_deref(),
                Some(reset.as_str()),
                "{text}, built at {built}, read {second}s later"
            );
        }
    }
}

pub(super) fn a_deferral_rate_limit_keeps_the_reset_pool_exhausted_recorded() {
    let (_tree, repo) = temp_engine_repo("poolexhaustedkeepsreset");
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
        vec![Effect::RateLimited, Effect::RateLimited, Effect::EditFile],
        vec![ReviewBehavior::Pass],
    );
    let (limit, _) = deferral_rate_limit(crate::util::unix_seconds_now());
    source.adapter.worker_rate_limit = limit.leak();
    let report = run_with(&opts, &source).expect("run");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:?}");

    let events = events_of(&repo, &report.run_id);
    let signals: Vec<&events::PoolExhausted> = events
        .iter()
        .filter_map(|e| match &e.body {
            EventBody::PoolExhausted { data, .. } => Some(data),
            _ => None,
        })
        .collect();
    assert_eq!(signals.len(), 1, "one outage, one signal: {signals:?}");
    let reset_at = signals[0]
        .reset_at
        .clone()
        .expect("the failure text named its reset");

    let rate_limited: Vec<usize> = events
        .iter()
        .enumerate()
        .filter(|(_, e)| match &e.body {
            EventBody::AttemptFinished { data, .. } => data
                .failure
                .as_ref()
                .is_some_and(|f| f.kind == FailureKind::RateLimited),
            _ => false,
        })
        .map(|(at, _)| at)
        .collect();
    assert_eq!(rate_limited.len(), 2, "two rate-limited attempts");
    let signal_at = events
        .iter()
        .position(|e| matches!(e.body, EventBody::PoolExhausted { .. }))
        .expect("the signal is in the log");
    assert!(
        rate_limited[0] < signal_at && signal_at < rate_limited[1],
        "the second rate limit falls after the signal it must not erase"
    );

    let mut warnings = Vec::new();
    let cfg = config::load(None, &repo, Some(&pools), &mut warnings).expect("pools");
    let after_the_deferral =
        capacity::estimate(&cfg.pools, &capacity::observe(&events[..=rate_limited[1]]));
    assert_eq!(
        after_the_deferral[0].remaining,
        capacity::Remaining::Exhausted
    );
    assert_eq!(
        after_the_deferral[0].reset_at.as_deref(),
        Some(reset_at.as_str()),
        "{}",
        after_the_deferral[0].describe()
    );

    let settled = capacity::estimate(&cfg.pools, &capacity::observe(&events));
    assert_ne!(
        settled[0].remaining,
        capacity::Remaining::Exhausted,
        "{}",
        settled[0].describe()
    );
}

pub(super) fn a_different_later_reset_writes_one_more_pool_exhausted() {
    let (_tree, repo) = temp_engine_repo("poolexhaustedlaterreset");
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
        vec![Effect::RateLimited, Effect::RateLimited, Effect::EditFile],
        vec![ReviewBehavior::Pass],
    );
    source.adapter.worker_rate_limits = vec![
        "You've hit your 5-hour limit · resets 5:30am (UTC)",
        "You've hit your weekly limit · resets Nov 14, 5pm (UTC)",
    ];
    let report = run_with(&opts, &source).expect("run");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:?}");

    let events = events_of(&repo, &report.run_id);
    let signals: Vec<(usize, &events::PoolExhausted)> = events
        .iter()
        .enumerate()
        .filter_map(|(at, e)| match &e.body {
            EventBody::PoolExhausted { data, .. } => Some((at, data)),
            _ => None,
        })
        .collect();
    assert_eq!(
        signals.len(),
        2,
        "a later refusal naming a different reset is one more fact: {signals:?}"
    );
    assert!(
        signals
            .iter()
            .all(|(_, signal)| signal.pool == "claude-max"),
        "{signals:?}"
    );
    let five_hour = signals[0]
        .1
        .reset_at
        .clone()
        .expect("the five-hour text named its reset");
    assert!(five_hour.ends_with("T05:30:00Z"), "{five_hour}");
    let weekly = signals[1]
        .1
        .reset_at
        .clone()
        .expect("the weekly text named its reset");
    assert!(weekly.ends_with("-11-14T17:00:00Z"), "{weekly}");
    assert!(signals[1].1.detail.contains("weekly limit"), "{signals:?}");

    let rate_limited: Vec<usize> = events
        .iter()
        .enumerate()
        .filter(|(_, e)| match &e.body {
            EventBody::AttemptFinished { data, .. } => data
                .failure
                .as_ref()
                .is_some_and(|f| f.kind == FailureKind::RateLimited),
            _ => false,
        })
        .map(|(at, _)| at)
        .collect();
    assert_eq!(rate_limited.len(), 2, "two rate-limited attempts");
    assert!(
        rate_limited[0] < signals[0].0
            && signals[0].0 < rate_limited[1]
            && rate_limited[1] < signals[1].0,
        "each signal follows the refusal it was read from"
    );

    let mut warnings = Vec::new();
    let cfg = config::load(None, &repo, Some(&pools), &mut warnings).expect("pools");
    let through_both = capacity::estimate(&cfg.pools, &capacity::observe(&events[..=signals[1].0]));
    assert_eq!(through_both[0].remaining, capacity::Remaining::Exhausted);
    assert_eq!(
        through_both[0].reset_at.as_deref(),
        Some(weekly.as_str()),
        "the latest signal's reset, not the five-hour one it replaced: {}",
        through_both[0].describe()
    );
}

pub(super) fn a_rate_limit_after_a_success_retired_its_pool_writes_pool_exhausted_again() {
    let (_tree, repo) = temp_engine_repo("poolexhaustedafterretire");
    seed(
        &repo,
        "## One\n<!-- upstroke: id=t1 kind=implement depends= -->\n\n\
             ## Two\n<!-- upstroke: id=t2 kind=implement depends=t1 -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let pools = pools_file(&repo, CLAUDE_POOL);
    opts.pools_path = Some(pools.clone());
    let mut source = source(
        vec![
            Effect::RateLimited,
            Effect::EditFile,
            Effect::RateLimited,
            Effect::EditFile,
        ],
        vec![ReviewBehavior::Pass],
    );
    let (limit, reset) = deferral_rate_limit(crate::util::unix_seconds_now());
    source.adapter.worker_rate_limit = limit.leak();
    let report = run_with(&opts, &source).expect("run");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:?}");

    let events = events_of(&repo, &report.run_id);
    let signals: Vec<(usize, &events::PoolExhausted)> = events
        .iter()
        .enumerate()
        .filter_map(|(at, e)| match &e.body {
            EventBody::PoolExhausted { data, .. } => Some((at, data)),
            _ => None,
        })
        .collect();
    assert_eq!(
        signals.len(),
        2,
        "the success between the outages retired the first, so the second is news: {signals:?}"
    );
    let first = signals[0]
        .1
        .reset_at
        .clone()
        .expect("the weekly text named its reset");
    assert_eq!(first, reset, "{first}");
    assert_eq!(
        signals[1].1.reset_at.as_deref(),
        Some(first.as_str()),
        "the same reset as before, which the remembered one used to swallow: {signals:?}"
    );
    assert_eq!(signals[0].1.pool, "claude-max");
    assert_eq!(signals[1].1.pool, "claude-max");

    let finished: Vec<(usize, &str, bool)> = events
        .iter()
        .enumerate()
        .filter_map(|(at, e)| match &e.body {
            EventBody::AttemptFinished { task, data, .. } => Some((
                at,
                task.as_str(),
                data.failure
                    .as_ref()
                    .is_some_and(|f| f.kind == FailureKind::RateLimited),
            )),
            _ => None,
        })
        .collect();
    let shape: Vec<(&str, bool)> = finished
        .iter()
        .map(|(_, task, limited)| (*task, *limited))
        .collect();
    assert_eq!(
        shape,
        [("t1", true), ("t1", false), ("t2", true), ("t2", false)],
        "t1 is refused then served, and t2 is refused on the same pool after"
    );
    let retired_at = finished[1].0;
    assert!(
        signals[0].0 < retired_at && retired_at < finished[2].0 && finished[2].0 < signals[1].0,
        "the second signal follows t2's refusal, after t1's success retired the first"
    );

    let mut warnings = Vec::new();
    let cfg = config::load(None, &repo, Some(&pools), &mut warnings).expect("pools");
    let after_success = capacity::estimate(&cfg.pools, &capacity::observe(&events[..=retired_at]));
    assert_ne!(
        after_success[0].remaining,
        capacity::Remaining::Exhausted,
        "{}",
        after_success[0].describe()
    );
    let through_second =
        capacity::estimate(&cfg.pools, &capacity::observe(&events[..=signals[1].0]));
    assert_eq!(through_second[0].remaining, capacity::Remaining::Exhausted);
    assert_eq!(
        through_second[0].reset_at.as_deref(),
        Some(first.as_str()),
        "the fold reports the reset again, not \"unknown\": {}",
        through_second[0].describe()
    );
}
