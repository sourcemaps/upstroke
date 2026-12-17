use super::super::tests::{schema_4_run_limited_then_drawing, schema_4_run_signalling};
use super::super::usage::UsageWindow;
use super::super::{PoolKind, Source, UsageProvider};
use super::*;

const NOON: u64 = 1_795_435_200;
const HOUR: u64 = 3_600;

fn pool() -> Pool {
    let mut pool = Pool::discovered(
        "anthropic-api",
        PoolKind::ApiKey,
        "claude-code",
        vec![Source::Signals, Source::SelfMetered],
    );
    pool.monthly_allowance = Allowance::Units(100.0);
    pool.usage = Some(UsageSource {
        provider: UsageProvider::AnthropicCost,
        token_env: Some("TOKEN".to_owned()),
        account: None,
    });
    pool
}

fn window(label: &str, used: f64, resets_at: Option<u64>) -> UsageWindow {
    UsageWindow {
        label: label.to_owned(),
        used,
        resets_at,
    }
}

/// A report as the tracker writes one for [`pool`]: its provider, the
/// variable its credential was read from, and no account.
fn stored(fetched_at: u64, windows: Vec<UsageWindow>) -> UsageReport {
    UsageReport {
        pool: "anthropic-api".to_owned(),
        provider: "anthropic-cost".to_owned(),
        account: None,
        token_env: Some("TOKEN".to_owned()),
        fetched_at,
        windows,
    }
}

/// [`pool`], reading its credential from `variable`.
fn keyed(variable: Option<&str>) -> Pool {
    Pool {
        usage: Some(UsageSource {
            provider: UsageProvider::AnthropicCost,
            token_env: variable.map(str::to_owned),
            account: None,
        }),
        ..pool()
    }
}

/// A report stored before the tracker recorded any part of its source,
/// from `provider`, of 90 of the pool's 100 drawn this month at noon.
fn stored_before_sources_were_recorded(pool: &str, provider: &str) -> String {
    serde_json::json!({
        "schema": 1,
        "pool": pool,
        "provider": provider,
        "fetched_at": crate::util::rfc3339_utc(NOON),
        "windows": [{
            "label": "month",
            "used_amount": 90.0,
            "resets_at": crate::util::rfc3339_utc(NOON + 200 * HOUR),
        }],
    })
    .to_string()
}

/// A pool whose provider reports per account, naming `account`.
fn per_account(account: Option<&str>) -> Pool {
    Pool {
        name: "copilot".to_owned(),
        usage: Some(UsageSource {
            provider: UsageProvider::GithubAiCredits,
            token_env: Some("TOKEN".to_owned()),
            account: account.map(str::to_owned),
        }),
        ..pool()
    }
}

/// That provider's report of 90 of the pool's 100 drawn this month, taken
/// at noon for `account`.
fn per_account_report(account: Option<&str>) -> UsageReport {
    UsageReport {
        pool: "copilot".to_owned(),
        provider: "github-ai-credits".to_owned(),
        account: account.map(str::to_owned),
        ..stored(NOON, vec![window("month", 90.0, Some(NOON + 200 * HOUR))])
    }
}

#[test]
fn the_tightest_window_still_open_is_the_ceiling() {
    let report = stored(
        NOON,
        vec![
            window("day", 25.0, Some(NOON + 3 * HOUR)),
            window("month", 75.0, Some(NOON + 90 * HOUR)),
        ],
    );
    let (bound, notes) = reading(&report, &pool(), NOON + HOUR);
    let bound = bound.expect("two windows are open");
    assert!((bound.remaining - 0.25).abs() < 1e-9, "{bound:?}");
    assert_eq!(bound.window, "month");
    assert_eq!(
        bound.resets_at.as_deref(),
        Some(crate::util::rfc3339_utc(NOON + 90 * HOUR).as_str())
    );
    assert_eq!(bound.fetched_at, "2026-11-23T12:00:00Z");
    assert_eq!(bound.provider, UsageProvider::AnthropicCost);
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn an_old_report_still_bounds_a_window_that_has_not_reset() {
    let report = stored(NOON, vec![window("month", 60.0, Some(NOON + 100 * HOUR))]);
    let (bound, _) = reading(&report, &pool(), NOON + 99 * HOUR);
    assert!(
        bound.is_some_and(|bound| (bound.remaining - 0.4).abs() < 1e-9),
        "usage inside one window only grows, so four days on the ceiling still holds"
    );
}

#[test]
fn a_window_that_has_reset_bounds_nothing_and_the_others_still_do() {
    let report = stored(
        NOON,
        vec![
            window("day", 90.0, Some(NOON + HOUR)),
            window("month", 50.0, Some(NOON + 90 * HOUR)),
        ],
    );
    let (bound, notes) = reading(&report, &pool(), NOON + HOUR);
    let bound = bound.expect("the month window is still open");
    assert_eq!(bound.window, "month");
    assert!((bound.remaining - 0.5).abs() < 1e-9);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes
            .iter()
            .any(|note| note.contains("`day` window") && note.contains("reset at")),
        "{notes:?}"
    );

    let (bound, notes) = reading(&report, &pool(), NOON + 90 * HOUR);
    assert_eq!(bound, None);
    assert_eq!(notes.len(), 2, "{notes:?}");
}

#[test]
fn a_window_naming_no_reset_is_believed_briefly_and_then_dropped() {
    let report = stored(NOON, vec![window("month", 0.0, None)]);
    let limit = UNDATED_WINDOW_MAX_AGE.as_secs();
    let (fresh, _) = reading(&report, &pool(), NOON + limit);
    assert!(fresh.is_some_and(|bound| bound.remaining == 1.0 && bound.resets_at.is_none()));
    let (stale, notes) = reading(&report, &pool(), NOON + limit + 1);
    assert_eq!(stale, None);
    assert!(
        notes.iter().any(|note| note.contains("names no reset")),
        "{notes:?}"
    );
}

#[test]
fn an_amount_becomes_a_ceiling_only_against_a_known_allowance() {
    let report = stored(NOON, vec![window("month", 25.0, Some(NOON + 200 * HOUR))]);
    let (bound, notes) = reading(&report, &pool(), NOON);
    assert!(bound.is_some_and(|bound| (bound.remaining - 0.75).abs() < 1e-9));
    assert!(notes.is_empty(), "{notes:?}");

    let mut unsized_pool = pool();
    unsized_pool.monthly_allowance = Allowance::Auto;
    let (unpriced, notes) = reading(&report, &unsized_pool, NOON);
    assert_eq!(
        unpriced, None,
        "25 of an unknown allowance is not a fraction"
    );
    assert!(
        notes.iter().any(|note| note.contains("\"auto\"")),
        "{notes:?}"
    );

    let overspent = stored(NOON, vec![window("month", 250.0, Some(NOON + 200 * HOUR))]);
    let (bound, _) = reading(&overspent, &pool(), NOON);
    assert!(
        bound.is_some_and(|bound| bound.remaining == 0.0),
        "more drawn than the allowance holds is nothing left, never a negative share"
    );
}

#[test]
fn a_report_from_another_provider_or_from_the_future_bounds_nothing() {
    let open = vec![window("month", 50.0, Some(NOON + 3 * HOUR))];
    let mut other = stored(NOON, open.clone());
    other.provider = "openai-cost".to_owned();
    let (bound, notes) = reading(&other, &pool(), NOON);
    assert_eq!(bound, None);
    assert!(
        notes.iter().any(|note| note.contains("`openai-cost`")),
        "{notes:?}"
    );

    let skew = CLOCK_SKEW_ALLOWANCE.as_secs();
    let ahead = stored(NOON + skew + 1, open.clone());
    let (bound, notes) = reading(&ahead, &pool(), NOON);
    assert_eq!(bound, None);
    assert!(
        notes
            .iter()
            .any(|note| note.contains("ahead of this machine's clock")),
        "{notes:?}"
    );
    let within = stored(NOON + skew, open);
    assert!(reading(&within, &pool(), NOON).0.is_some());

    let mut unasked = pool();
    unasked.usage = None;
    assert_eq!(
        reading(&within, &unasked, NOON),
        (None, Vec::new()),
        "a pool that names no provider reads no report"
    );
}

#[test]
fn a_report_binds_only_while_the_pool_names_the_account_it_was_fetched_for() {
    let report = per_account_report(Some("account-a"));
    let (bound, notes) = reading(&report, &per_account(Some("account-a")), NOON + HOUR);
    assert!(
        bound.is_some_and(|bound| (bound.remaining - 0.1).abs() < 1e-9),
        "the pool still names the account the report was fetched for, so its reading stands"
    );
    assert!(notes.is_empty(), "{notes:?}");

    let (bound, notes) = reading(&report, &per_account(Some("account-b")), NOON + HOUR);
    assert_eq!(
        bound, None,
        "account-a's reading says nothing about account-b"
    );
    assert_eq!(
        notes,
        vec![
            "the stored provider report came from account `account-a` and the pool now names \
                 `account-b`, so it bounds nothing; `upstroke capacity --refresh` replaces it"
                .to_owned()
        ]
    );

    let (bound, notes) = reading(&report, &per_account(None), NOON + HOUR);
    assert_eq!(
        bound, None,
        "a pool that names no account names none of the report's"
    );
    assert!(
        notes.iter().any(|note| {
            note.contains("came from account `account-a`")
                && note.contains("the pool now names no `usage_account`")
        }),
        "{notes:?}"
    );
}

#[test]
fn an_old_report_with_no_account_bounds_nothing_where_the_provider_reads_one() {
    let stored_before = serde_json::json!({
        "schema": 1,
        "pool": "copilot",
        "provider": "github-ai-credits",
        "fetched_at": crate::util::rfc3339_utc(NOON),
        "windows": [{
            "label": "month",
            "used_amount": 90.0,
            "resets_at": crate::util::rfc3339_utc(NOON + 200 * HOUR),
        }],
    })
    .to_string();
    let report = UsageReport::decode(stored_before.as_bytes())
        .expect("a report stored before accounts were recorded still decodes");
    assert_eq!(
        report,
        UsageReport {
            token_env: None,
            ..per_account_report(None)
        },
        "and records no account, nor the variable its credential was read from"
    );

    let (bound, notes) = reading(&report, &per_account(Some("account-a")), NOON + HOUR);
    assert_eq!(bound, None, "there is no telling which account it measured");
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].contains("predates account recording")
            && notes[0].ends_with("`upstroke capacity --refresh` replaces it"),
        "{notes:?}"
    );

    let per_key = UsageReport::decode(
        stored_before
            .replacen("github-ai-credits", "anthropic-cost", 1)
            .as_bytes(),
    )
    .expect("a per-key provider's report from before decodes too");
    let (bound, notes) = reading(&per_key, &pool(), NOON + HOUR);
    assert_eq!(
        bound, None,
        "a provider that reports per key has no account to record, and a report from before \
             records no variable either, so which key it was fetched with is not known"
    );
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].contains("predates recording which variable its credential was read from")
            && notes[0].ends_with("`upstroke capacity --refresh` replaces it"),
        "{notes:?}"
    );
}

/// Finding PR409-USAGE-CACHE-MISSING-ACCOUNT's first witness, ported into
/// the crate. A GitHub report stored before accounts were recorded holds
/// no account, and a pool that names no `usage_account` has none either.
/// The two compared equal, `None` to `None`, so a report of no known
/// account bound as the pool's ceiling, although a refresh skips that
/// pool and so would never replace it.
#[test]
fn missing_identity_invalidates_legacy_github_report() {
    let legacy = UsageReport::decode(
        stored_before_sources_were_recorded("copilot", "github-ai-credits").as_bytes(),
    )
    .expect("a legacy report still decodes");
    assert_eq!(
        (legacy.account.as_deref(), legacy.token_env.as_deref()),
        (None, None)
    );
    let unnamed = per_account(None);
    let expected = vec![
        "the stored provider report predates account recording and the pool names no \
             `usage_account`, so which account it measured is not known and it bounds nothing; \
             `upstroke capacity --refresh` will not run for this pool until it names one"
            .to_owned(),
    ];

    let (bound, notes) = reading(&legacy, &unnamed, NOON + HOUR);
    assert_eq!(
        bound, None,
        "a report of no known account is no account's ceiling"
    );
    assert_eq!(notes, expected);

    let keyed_only = UsageReport {
        token_env: Some("TOKEN".to_owned()),
        ..legacy
    };
    assert_eq!(
        reading(&keyed_only, &unnamed, NOON + HOUR),
        (None, expected),
        "the pool's own variable does not stand in for the account the provider reads"
    );
}

#[test]
fn a_report_binds_only_while_the_pool_names_the_variable_it_was_fetched_with() {
    let report = UsageReport {
        token_env: Some("ORG_A_ADMIN_KEY".to_owned()),
        ..stored(NOON, vec![window("month", 90.0, Some(NOON + 200 * HOUR))])
    };
    let (bound, notes) = reading(&report, &keyed(Some("ORG_A_ADMIN_KEY")), NOON + HOUR);
    assert!(
        bound.is_some_and(|bound| (bound.remaining - 0.1).abs() < 1e-9),
        "the pool still reads its credential from the variable the report was fetched with"
    );
    assert!(notes.is_empty(), "{notes:?}");

    let (bound, notes) = reading(&report, &keyed(Some("ORG_B_ADMIN_KEY")), NOON + HOUR);
    assert_eq!(
        bound, None,
        "the key in ORG_A_ADMIN_KEY measured its own organization, not ORG_B_ADMIN_KEY's"
    );
    assert_eq!(
        notes,
        vec![
            "the stored provider report was fetched with the credential in \
                 `ORG_A_ADMIN_KEY` and the pool's `usage_token_env` now names \
                 `ORG_B_ADMIN_KEY`, so it bounds nothing; `upstroke capacity --refresh` \
                 replaces it"
                .to_owned()
        ]
    );

    let (bound, notes) = reading(&report, &keyed(None), NOON + HOUR);
    assert_eq!(
        bound, None,
        "a pool that names no variable names none of the report's"
    );
    assert_eq!(
        notes,
        vec![
            "the stored provider report was fetched with the credential in \
                 `ORG_A_ADMIN_KEY` and the pool now names no `usage_token_env`, so it bounds \
                 nothing; `upstroke capacity --refresh` will not run for this pool until it \
                 names one"
                .to_owned()
        ]
    );

    let unkeyed = UsageReport {
        token_env: None,
        ..report
    };
    let (bound, notes) = reading(&unkeyed, &keyed(None), NOON + HOUR);
    assert_eq!(
        bound, None,
        "a report of no known variable is not the report of a pool that names none"
    );
    assert_eq!(
        notes,
        vec![
            "the stored provider report predates recording which variable its credential \
                 was read from and the pool names no `usage_token_env`, so whose usage it \
                 measured is not known and it bounds nothing; `upstroke capacity --refresh` \
                 will not run for this pool until it names one"
                .to_owned()
        ]
    );

    let other_token = Pool {
        usage: Some(UsageSource {
            provider: UsageProvider::GithubAiCredits,
            token_env: Some("OTHER_TOKEN".to_owned()),
            account: Some("account-a".to_owned()),
        }),
        ..per_account(Some("account-a"))
    };
    let (bound, notes) = reading(
        &per_account_report(Some("account-a")),
        &other_token,
        NOON + HOUR,
    );
    assert_eq!(
        bound, None,
        "the variable is held for a provider that reports per account too"
    );
    assert!(
        notes.len() == 1
            && notes[0].contains("fetched with the credential in `TOKEN`")
            && notes[0].contains("now names `OTHER_TOKEN`"),
        "{notes:?}"
    );
}

#[test]
fn a_report_whose_provider_variable_and_account_all_match_still_binds() {
    let written = per_account_report(Some("account-a"))
        .encode()
        .expect("the report the tracker writes encodes");
    let report = UsageReport::decode(written.as_bytes()).expect("and reads back");
    assert_eq!(
        (
            report.provider.as_str(),
            report.token_env.as_deref(),
            report.account.as_deref()
        ),
        ("github-ai-credits", Some("TOKEN"), Some("account-a"))
    );
    let (bound, notes) = reading(&report, &per_account(Some("account-a")), NOON + HOUR);
    let bound = bound.expect("every part of the source it records is the pool's own");
    assert!((bound.remaining - 0.1).abs() < 1e-9, "{bound:?}");
    assert_eq!(bound.provider, UsageProvider::GithubAiCredits);
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn a_per_key_report_binds_while_its_account_free_fields_match() {
    for provider in [UsageProvider::AnthropicCost, UsageProvider::OpenaiCost] {
        let report = UsageReport {
            provider: provider.to_string(),
            ..stored(NOON, vec![window("month", 90.0, Some(NOON + 200 * HOUR))])
        };
        for account in [None, Some("octo-cat"), Some("another-org")] {
            let configured = Pool {
                usage: Some(UsageSource {
                    provider,
                    token_env: Some("TOKEN".to_owned()),
                    account: account.map(str::to_owned),
                }),
                ..pool()
            };
            let (bound, notes) = reading(&report, &configured, NOON + HOUR);
            assert!(
                bound.is_some_and(|bound| (bound.remaining - 0.1).abs() < 1e-9),
                "`{provider}` reads no account, so with its provider and its variable the \
                     pool's own the report binds whatever `usage_account` is ({account:?}): \
                     {notes:?}"
            );
            assert!(notes.is_empty(), "{notes:?}");
        }
    }
}

#[test]
fn a_report_stored_before_variables_were_recorded_decodes_and_bounds_nothing() {
    let per_key = UsageReport::decode(
        stored_before_sources_were_recorded("anthropic-api", "anthropic-cost").as_bytes(),
    )
    .expect("an old-format report still decodes");
    assert_eq!(
        per_key,
        UsageReport {
            token_env: None,
            ..stored(NOON, vec![window("month", 90.0, Some(NOON + 200 * HOUR))])
        },
        "and records no variable"
    );
    let (bound, notes) = reading(&per_key, &pool(), NOON + HOUR);
    assert_eq!(
        bound, None,
        "which key, and so whose organization, it measured is not known"
    );
    assert_eq!(
        notes,
        vec![
            "the stored provider report predates recording which variable its credential \
                 was read from, so whose usage it measured is not known and it bounds nothing; \
                 `upstroke capacity --refresh` replaces it"
                .to_owned()
        ]
    );

    let account_only = UsageReport {
        token_env: None,
        ..per_account_report(Some("account-a"))
    };
    let (bound, notes) = reading(&account_only, &per_account(Some("account-a")), NOON + HOUR);
    assert_eq!(
        bound, None,
        "a report that records its account and not its variable is of no known credential"
    );
    assert_eq!(
        notes.len(),
        1,
        "its account matches, so only the variable is said: {notes:?}"
    );
    assert!(
        notes[0].contains("predates recording which variable its credential was read from"),
        "{notes:?}"
    );
}

#[test]
fn a_provider_that_reports_per_key_is_held_to_no_account() {
    let ignored = Pool {
        usage: Some(UsageSource {
            provider: UsageProvider::AnthropicCost,
            token_env: Some("TOKEN".to_owned()),
            account: Some("octo-cat".to_owned()),
        }),
        ..pool()
    };
    let open = vec![window("month", 50.0, Some(NOON + 3 * HOUR))];
    let (bound, notes) = reading(&stored(NOON, open.clone()), &ignored, NOON);
    assert!(
        bound.is_some(),
        "a `usage_account` the provider does not read changes nothing about its report: \
             {notes:?}"
    );

    let recorded = UsageReport {
        account: Some("octo-cat".to_owned()),
        ..stored(NOON, open)
    };
    let (bound, notes) = reading(&recorded, &ignored, NOON);
    assert_eq!(
        bound, None,
        "the tracker records no account for this provider"
    );
    assert!(
        notes
            .iter()
            .any(|note| note.contains("`anthropic-cost` reports per key")),
        "{notes:?}"
    );
}

#[test]
fn a_report_with_no_window_says_so() {
    let (bound, notes) = reading(&stored(NOON, Vec::new()), &pool(), NOON);
    assert_eq!(bound, None);
    assert!(
        notes
            .iter()
            .any(|note| note.contains("names no quota window")),
        "{notes:?}"
    );
}

#[test]
fn the_month_starts_at_midnight_utc_on_the_first() {
    assert_eq!(
        crate::util::rfc3339_utc(month_start(NOON)),
        "2026-11-01T00:00:00Z"
    );
    let first = month_start(NOON);
    assert_eq!(month_start(first), first);
    assert_eq!(
        crate::util::rfc3339_utc(month_start(first - 1)),
        "2026-10-01T00:00:00Z"
    );
    assert_eq!(month_start(0), 0);
}

#[test]
fn a_log_is_attributed_to_the_repository_four_levels_above_it() {
    let log = Path::new("/work/alpha/.upstroke/runs/01RUN/events.jsonl");
    assert_eq!(repository_of(log), Path::new("/work/alpha"));
    let short = Path::new("events.jsonl");
    assert_eq!(repository_of(short), short);
}

const COPIED_RUN: &str = "01CAPACITYCOPIED0000000001";
const FIVE_THIRTY: &str = "2026-11-11T05:30:00Z";

/// `run_id`'s log in `repo`, as `gather` lists it from that repository:
/// by its canonical path, and named by no owner record.
fn listed(repo: &Path, run_id: &str) -> (PathBuf, RunLog) {
    let run = RunLog {
        run_id: run_id.to_owned(),
        repo_root: repo.to_path_buf(),
        named_by_owner: false,
    };
    let log = std::fs::canonicalize(run.log()).expect("the fixture run's log");
    (log, run)
}

/// Two logs of one run and no owner record naming either, which `gather`
/// does not meet today: of the two logs it can find, one is always the
/// one the record names. The shorter log is the first by path, so it is
/// the count of events that decides, and it decides alike whichever log
/// is given first.
#[test]
fn with_no_owner_record_the_log_holding_more_events_is_folded() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-copies-unowned");
    let shorter = tree.path().join("a");
    let longer = tree.path().join("b");
    drop(schema_4_run_signalling(
        &shorter,
        COPIED_RUN,
        "limited",
        FIVE_THIRTY,
    ));
    drop(schema_4_run_limited_then_drawing(
        &longer,
        COPIED_RUN,
        ("limited", FIVE_THIRTY),
        ("api", 20.0),
    ));
    let (short_log, short_run) = listed(&shorter, COPIED_RUN);
    let (long_log, long_run) = listed(&longer, COPIED_RUN);
    assert!(short_log < long_log);
    let drawn = evidence_in(&long_run).expect("the longer log").evidence;
    assert_ne!(
        drawn,
        evidence_in(&short_run).expect("the shorter log").evidence
    );

    for copies in [
        vec![listed(&shorter, COPIED_RUN), listed(&longer, COPIED_RUN)],
        vec![listed(&longer, COPIED_RUN), listed(&shorter, COPIED_RUN)],
    ] {
        let mut warnings = Vec::new();
        assert_eq!(
            log_to_fold(COPIED_RUN, copies, &mut warnings),
            Some((long_log.clone(), drawn.clone()))
        );
        assert_eq!(
            warnings,
            vec![format!(
                "run {COPIED_RUN} is folded once, from {}, the log holding more events; {} \
                     logs it too, with other events, and nothing from that log is shown",
                long_log.display(),
                short_log.display()
            )]
        );
    }
}

/// With no owner record and as many events in each, the first log by path
/// is folded; and logs that hold the same events fold once with nothing
/// said.
#[test]
fn with_no_owner_record_and_as_many_events_the_first_log_by_path_is_folded() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-copies-even");
    let first = tree.path().join("a");
    let other = tree.path().join("b");
    let same = tree.path().join("c");
    drop(schema_4_run_signalling(
        &first,
        COPIED_RUN,
        "limited",
        FIVE_THIRTY,
    ));
    drop(schema_4_run_signalling(
        &other,
        COPIED_RUN,
        "elsewhere",
        FIVE_THIRTY,
    ));
    drop(schema_4_run_signalling(
        &same,
        COPIED_RUN,
        "limited",
        FIVE_THIRTY,
    ));
    let (first_log, first_run) = listed(&first, COPIED_RUN);
    let (other_log, _) = listed(&other, COPIED_RUN);
    let signalled = evidence_in(&first_run).expect("the first log").evidence;

    let mut warnings = Vec::new();
    let copies = vec![listed(&other, COPIED_RUN), listed(&first, COPIED_RUN)];
    assert_eq!(
        log_to_fold(COPIED_RUN, copies, &mut warnings),
        Some((first_log.clone(), signalled.clone()))
    );
    assert_eq!(
        warnings,
        vec![format!(
            "run {COPIED_RUN} is folded once, from {}, the first by path; {} logs it too, \
                 with other events, and nothing from that log is shown",
            first_log.display(),
            other_log.display()
        )]
    );

    let mut warnings = Vec::new();
    let copies = vec![listed(&same, COPIED_RUN), listed(&first, COPIED_RUN)];
    assert_eq!(
        log_to_fold(COPIED_RUN, copies, &mut warnings),
        Some((first_log, signalled))
    );
    assert_eq!(
        warnings,
        Vec::<String>::new(),
        "two logs that hold the same events are one run seen twice"
    );
}

#[test]
fn scope_spellings_round_trip() {
    for scope in [Scope::Machine, Scope::Repo] {
        assert_eq!(Scope::parse(&scope.to_string()), Some(scope));
    }
    assert_eq!(Scope::parse(" MACHINE "), Some(Scope::Machine));
    assert_eq!(Scope::parse("global"), None);
    assert_eq!(Scope::default(), Scope::Machine);
}
