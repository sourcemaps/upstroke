#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn an_unmeasured_pool_is_unknown_never_full() {
    let estimates = estimate(&[pool("claude-max")], &Observations::default());
    assert_eq!(estimates[0].remaining, Remaining::Unknown);
    assert_eq!(estimates[0].confidence, Confidence::Unknown);
    assert!(
        estimates[0].notes.iter().any(|n| n.contains("not full")),
        "notes: {:?}",
        estimates[0].notes
    );
}

#[test]
fn margins_apply_multiplicatively_then_subtract_the_reserve() {
    let pool = pool("claude-max");
    assert!((effective_remaining(0.5, &pool) - 0.225).abs() < 1e-9);
    assert_eq!(effective_remaining(0.1, &pool), 0.0);
    assert!((effective_remaining(2.0, &pool) - 0.65).abs() < 1e-9);
    assert_eq!(effective_remaining(f64::NAN, &pool), 0.0);

    let mut generous = pool.clone();
    generous.safety_margin = 0.0;
    generous.reserve = 0.0;
    assert!((effective_remaining(0.5, &generous) - 0.5).abs() < 1e-9);
}

#[test]
fn a_self_metered_estimate_is_conservative_end_to_end() {
    let mut p = pool("api");
    p.kind = PoolKind::ApiKey;
    p.monthly_allowance = Allowance::Units(100.0);
    let mut obs = Observations::default();
    obs.self_spend.insert(
        "api".to_owned(),
        Spend {
            usd: Some(50.0),
            attempts: 4,
            unpriced: 0,
        },
    );
    let estimates = estimate(&[p], &obs);
    assert_eq!(estimates[0].confidence, Confidence::SelfMetered);
    let Remaining::AtMost(left) = estimates[0].remaining else {
        panic!("expected an upper bound: {:?}", estimates[0].remaining);
    };
    assert!((left - 0.225).abs() < 1e-9, "left: {left}");
    assert!(
        estimates[0].describe().contains("≤22%"),
        "{}",
        estimates[0].describe()
    );
    assert!(
        estimates[0]
            .notes
            .iter()
            .any(|n| n.contains("a ceiling, not a measurement")),
        "notes: {:?}",
        estimates[0].notes
    );
}

#[test]
fn self_metering_cannot_talk_an_exhausted_pool_back_up() {
    let mut p = pool("claude-max");
    p.monthly_allowance = Allowance::Units(100.0);
    let mut obs = Observations::default();
    obs.exhausted.insert(
        "claude-max".to_owned(),
        Some("2026-08-09T18:00:00Z".to_owned()),
    );
    obs.self_spend.insert(
        "claude-max".to_owned(),
        Spend {
            usd: Some(1.0),
            attempts: 1,
            unpriced: 0,
        },
    );
    let estimates = estimate(&[p], &obs);
    assert_eq!(estimates[0].remaining, Remaining::Exhausted);
    assert_eq!(estimates[0].confidence, Confidence::Signal);
    assert_eq!(
        estimates[0].reset_at.as_deref(),
        Some("2026-08-09T18:00:00Z")
    );
    assert_eq!(
        estimates[0].self_spend.as_ref().map(|s| s.attempts),
        Some(1)
    );
}

#[test]
fn an_unknown_allowance_reports_the_draw_without_inventing_a_ceiling() {
    let mut obs = Observations::default();
    obs.self_spend.insert(
        "claude-max".to_owned(),
        Spend {
            usd: Some(3.0),
            attempts: 2,
            unpriced: 1,
        },
    );
    let estimates = estimate(&[pool("claude-max")], &obs);
    assert_eq!(estimates[0].remaining, Remaining::Unknown);
    assert!(
        estimates[0].describe().contains("$3.0000?"),
        "{}",
        estimates[0].describe()
    );
}

#[test]
fn unread_sources_get_a_note_rather_than_a_pretend_estimate() {
    let mut p = pool("claude-max");
    p.sources = vec![Source::Signals, Source::SelfMetered, Source::LocalLogs];
    let estimates = estimate(&[p], &Observations::default());
    assert!(
        estimates[0]
            .notes
            .iter()
            .any(|n| n.contains("local-logs") && n.contains("not read")),
        "notes: {:?}",
        estimates[0].notes
    );
}

#[test]
fn a_local_pool_is_unmetered_by_shape_not_by_measurement() {
    let mut p = Pool::discovered("local", PoolKind::Unmetered, "aider", vec![Source::Signals]);
    p.usable = false;
    let estimates = estimate(&[p], &Observations::default());
    assert_eq!(estimates[0].remaining, Remaining::Unmetered);
    assert_eq!(estimates[0].confidence, Confidence::Assumed);
    assert!(
        estimates[0].notes.iter().any(|n| n.contains("no adapter")),
        "notes: {:?}",
        estimates[0].notes
    );
}

#[test]
fn pool_selection_is_first_match_in_file_order() {
    let pools = vec![pool("claude-max-a"), pool("claude-max-b")];
    assert_eq!(
        pool_for("claude-code", &pools).map(|p| p.name.as_str()),
        Some("claude-max-a")
    );
    assert!(pool_for("copilot", &pools).is_none());
}

#[test]
fn durations_round_trip_through_their_own_spellings() {
    for (text, secs) in [
        ("5h", 18_000u64),
        ("30m", 1800),
        ("7d", 604_800),
        ("90s", 90),
    ] {
        let parsed = parse_duration(text).expect(text);
        assert_eq!(parsed.as_secs(), secs);
        assert_eq!(render_duration(parsed), text);
    }
    for bad in [
        "",
        "h",
        "5",
        "5 hours",
        "-1h",
        "5x",
        "999999999999999999999h",
    ] {
        assert!(parse_duration(bad).is_none(), "should reject: {bad:?}");
    }
}

#[test]
fn every_strategy_preview_says_it_changes_nothing() {
    use crate::config::StrategyMode;

    for mode in ["conserve", "value-max", "deadline", "something-else"] {
        let parsed = StrategyMode::parse(mode);
        let lines = strategy_preview(&parsed, &[]);
        assert!(
            lines.iter().any(|l| l.contains("read-only")),
            "{mode}: {lines:?}"
        );
    }
}

#[test]
fn the_strategy_preview_names_the_failover_for_an_exhausted_pool() {
    use crate::config::StrategyMode;

    let mut obs = Observations::default();
    obs.exhausted.insert("claude-max".to_owned(), None);
    let estimates = estimate(&[pool("claude-max")], &obs);
    let lines = strategy_preview(&StrategyMode::Conserve, &estimates);
    let today = "today a rate limit only defers the task that hit it, except that a \
                 schema-4 run runs a worker's task again at once on another candidate pool \
                 of the same agent it does not hold exhausted (§19)";
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("exhausted now: claude-max — ") && l.ends_with(today)),
        "{lines:?}"
    );
}

fn reported(remaining: f64) -> Reported {
    Reported {
        remaining,
        window: "month".to_owned(),
        resets_at: Some("2026-12-01T00:00:00Z".to_owned()),
        fetched_at: "2026-11-23T12:00:00Z".to_owned(),
        provider: UsageProvider::AnthropicCost,
    }
}

fn gathered(pool: &str, remaining: Option<f64>, drawn_usd: Option<f64>) -> Gathered {
    let mut gathered = Gathered {
        basis: Basis::Machine,
        ..Gathered::default()
    };
    if let Some(remaining) = remaining {
        gathered
            .reported
            .insert(pool.to_owned(), reported(remaining));
    }
    if let Some(usd) = drawn_usd {
        gathered.observations.self_spend.insert(
            pool.to_owned(),
            Spend {
                usd: Some(usd),
                attempts: 1,
                unpriced: 0,
            },
        );
    }
    gathered
}

#[test]
fn a_provider_report_sets_a_ceiling_where_nothing_else_has_one() {
    let estimates = estimate_gathered(&[api_pool(100.0)], &gathered("api", Some(0.5), None));
    assert_eq!(estimates[0].confidence, Confidence::Reported);
    let Remaining::AtMost(left) = estimates[0].remaining else {
        panic!("expected a ceiling: {:?}", estimates[0].remaining);
    };
    assert!(
        (left - 0.225).abs() < 1e-9,
        "half left, then the pool's margin and reserve like any other source: {left}"
    );
    assert_eq!(
        estimates[0].reset_at.as_deref(),
        Some("2026-12-01T00:00:00Z")
    );
    assert_eq!(
        estimates[0].describe(),
        "api: ≤22% [provider-reported] resets 2026-12-01T00:00:00Z"
    );
    assert!(
        estimates[0].notes.iter().any(|note| {
            note.starts_with("`anthropic-cost` reported its month window at 2026-11-23T12:00:00Z")
                && note.contains("a ceiling, not a measurement")
        }),
        "{:?}",
        estimates[0].notes
    );
    assert!(
        !estimates[0]
            .notes
            .iter()
            .any(|note| note.contains("not full")),
        "a reported pool is not an unmeasured one: {:?}",
        estimates[0].notes
    );
}

#[test]
fn a_provider_report_lowers_a_self_metered_ceiling_and_never_raises_one() {
    let pool = api_pool(100.0);

    let lower = estimate_gathered(
        std::slice::from_ref(&pool),
        &gathered("api", Some(0.3), Some(20.0)),
    );
    assert_eq!(lower[0].confidence, Confidence::Reported);
    assert_eq!(
        lower[0].remaining,
        Remaining::AtMost(effective_remaining(0.3, &pool)),
        "the provider saw more drawn than this machine did, and both are ceilings"
    );

    let higher = estimate_gathered(
        std::slice::from_ref(&pool),
        &gathered("api", Some(0.95), Some(20.0)),
    );
    assert_eq!(higher[0].confidence, Confidence::SelfMetered);
    assert_eq!(
        higher[0].remaining,
        Remaining::AtMost(effective_remaining(0.8, &pool)),
        "a report that allows more than what upstroke itself drew cannot talk the ceiling up"
    );
    assert_eq!(higher[0].reset_at, None, "nor lend it its reset");
    assert!(
        higher[0]
            .notes
            .iter()
            .any(|note| note.contains("only ever lowers an estimate")),
        "{:?}",
        higher[0].notes
    );

    let equal = estimate_gathered(
        std::slice::from_ref(&pool),
        &gathered("api", Some(0.8), Some(20.0)),
    );
    assert_eq!(
        equal[0].confidence,
        Confidence::SelfMetered,
        "at a tie the higher-ranked source keeps the estimate"
    );
}

#[test]
fn a_provider_report_never_speaks_over_a_signal_or_about_an_unmetered_pool() {
    let pool = api_pool(100.0);
    let mut signalled = gathered("api", Some(0.9), None);
    signalled
        .observations
        .exhausted
        .insert("api".to_owned(), Some("2026-11-23T17:00:00Z".to_owned()));
    let estimates = estimate_gathered(std::slice::from_ref(&pool), &signalled);
    assert_eq!(estimates[0].remaining, Remaining::Exhausted);
    assert_eq!(estimates[0].confidence, Confidence::Signal);
    assert_eq!(
        estimates[0].reset_at.as_deref(),
        Some("2026-11-23T17:00:00Z"),
        "the signal's reset, not the report's"
    );
    assert!(
        estimates[0]
            .notes
            .iter()
            .any(|note| note.contains("a rate-limit signal outranks a provider report")),
        "{:?}",
        estimates[0].notes
    );

    let mut local = api_pool(100.0);
    local.kind = PoolKind::Unmetered;
    let estimates = estimate_gathered(&[local], &gathered("api", Some(0.1), None));
    assert_eq!(estimates[0].remaining, Remaining::Unmetered);
    assert_eq!(estimates[0].confidence, Confidence::Assumed);
}

#[test]
fn a_report_of_everything_drawn_is_a_ceiling_of_zero_and_never_the_word_exhausted() {
    let estimates = estimate_gathered(&[api_pool(100.0)], &gathered("api", Some(0.0), None));
    assert_eq!(estimates[0].remaining, Remaining::AtMost(0.0));
    assert_eq!(estimates[0].confidence, Confidence::Reported);
    assert!(
        estimates[0]
            .describe()
            .starts_with("api: ≤0% [provider-reported]"),
        "only a rate-limit signal says exhausted (§13): {}",
        estimates[0].describe()
    );
    let lines = strategy_preview(&crate::config::StrategyMode::Conserve, &estimates);
    assert!(
        !lines.iter().any(|line| line.starts_with("exhausted now:")),
        "{lines:?}"
    );
    assert!(
        !lines
            .iter()
            .any(|line| line.contains("no pool has a measured estimate")),
        "a provider's reading is a measurement, of the provider's: {lines:?}"
    );
}

#[test]
fn what_a_stored_report_could_not_say_is_a_note_on_its_pool() {
    let mut unusable = gathered("api", None, None);
    unusable.report_notes.insert(
        "api".to_owned(),
        vec!["the `month` window of the report reset".to_owned()],
    );
    let estimates = estimate_gathered(&[api_pool(100.0)], &unusable);
    assert_eq!(estimates[0].remaining, Remaining::Unknown);
    assert_eq!(
        estimates[0].notes,
        vec![
            "the `month` window of the report reset".to_owned(),
            "nothing has measured this pool, so what is left is unknown — not full (§13)"
                .to_owned(),
        ]
    );
}

#[test]
fn the_trust_order_puts_a_provider_report_below_self_metering_and_above_a_shape() {
    let mut ranked = [
        Confidence::Signal,
        Confidence::Reported,
        Confidence::Unknown,
        Confidence::SelfMetered,
        Confidence::Assumed,
    ];
    ranked.sort();
    assert_eq!(
        ranked,
        [
            Confidence::Unknown,
            Confidence::Assumed,
            Confidence::Reported,
            Confidence::SelfMetered,
            Confidence::Signal,
        ]
    );
}

#[test]
fn each_basis_says_whose_draw_it_counted_and_what_it_could_not_see() {
    let pool = api_pool(100.0);
    let cases = [
        (
            Basis::Run,
            "this run drew $50.0000 over 1 attempt(s)",
            "in this run, so earlier runs, other repositories, and your own",
        ),
        (
            Basis::Repository,
            "this repository's runs drew, this month, $50.0000 over 1 attempt(s)",
            "in this repository this calendar month (UTC), so other repositories, other machines",
        ),
        (
            Basis::Machine,
            "upstroke on this machine drew, this month, $50.0000 over 1 attempt(s)",
            "on this machine this calendar month (UTC), so other machines and your own",
        ),
    ];
    for (basis, drew, unseen) in cases {
        let mut folded = gathered("api", None, Some(50.0));
        folded.basis = basis;
        let estimates = estimate_gathered(std::slice::from_ref(&pool), &folded);
        let line = estimates[0].describe();
        assert!(line.ends_with(drew), "{basis:?}: {line}");
        let note = estimates[0]
            .notes
            .iter()
            .find(|note| note.starts_with("a ceiling, not a measurement: "))
            .unwrap_or_else(|| panic!("{basis:?}: {:?}", estimates[0].notes));
        assert!(note.contains(unseen), "{basis:?}: {note}");
        for text in estimates[0].notes.iter().chain(std::iter::once(&line)) {
            assert!(
                !text.contains("  "),
                "{basis:?}: a string continued across lines lost its continuation and \
                 kept its indentation: {text:?}"
            );
        }
    }
    let machine = estimate_gathered(
        std::slice::from_ref(&pool),
        &gathered("api", None, Some(50.0)),
    );
    assert!(
        !machine[0]
            .notes
            .iter()
            .any(|note| note.contains("other repositories")),
        "the machine basis folds other repositories, so it must not list them as unseen: {:?}",
        machine[0].notes
    );
    assert_eq!(
        estimate(std::slice::from_ref(&pool), &Observations::default())[0].basis,
        Basis::Run,
        "one run's own fold is the run basis"
    );
}

#[test]
fn a_listed_provider_endpoint_is_unread_until_the_pool_names_a_provider() {
    let mut listed = pool("claude-max");
    listed.sources = vec![Source::Signals, Source::ProviderEndpoint];
    let estimates = estimate(std::slice::from_ref(&listed), &Observations::default());
    assert!(
        estimates[0].notes.iter().any(|note| {
            note.contains("source(s) provider-endpoint are parsed but not read")
                && note.contains("once the pool names a `usage_provider`")
        }),
        "{:?}",
        estimates[0].notes
    );

    let mut named = api_pool(100.0);
    named.sources = vec![Source::Signals, Source::ProviderEndpoint, Source::LocalLogs];
    let estimates = estimate(std::slice::from_ref(&named), &Observations::default());
    let unread: Vec<&String> = estimates[0]
        .notes
        .iter()
        .filter(|note| note.contains("parsed but not read"))
        .collect();
    assert_eq!(unread.len(), 1, "{:?}", estimates[0].notes);
    assert!(
        unread[0].starts_with("source(s) local-logs are parsed but not read")
            && !unread[0].contains("usage_provider"),
        "a pool that names its provider has that source read: {unread:?}"
    );
}
