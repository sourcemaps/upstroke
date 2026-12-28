#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::fixtures::{legacy_line, legacy_run_started};
use super::*;

fn report_under(
    repo: &std::path::Path,
    settings: &str,
) -> Result<CapacityReport, crate::error::UpstrokeError> {
    crate::workspace_manager::fixture::write_file(&repo.join("upstroke.toml"), settings.as_bytes());
    report(
        &CapacityOptions {
            config_path: None,
            pools_path: Some(claude_max_pools_file(repo)),
            repo_root: repo.to_path_buf(),
            scope: None,
            now_unix: Some(FIXTURE_NOW),
        },
        &NoAdapters,
    )
}

const WOULD_REFUSE: &str = "a run created now would refuse the file";

#[test]
fn a_capacity_report_reads_past_settings_it_never_uses_and_warns_what_a_run_would_refuse() {
    for (tag, body, named) in [
        (
            "capacity-refused-gate-key",
            "[[gates]]\nname = \"fmt\"\ncmd = \"true\"\ntimout_secs = 5\n",
            "timout_secs",
        ),
        (
            "capacity-refused-gate-name",
            "[[gates]]\nname = \"fmt\"\ncmd = \"true\"\n\
             [[gates]]\nname = \"fmt\"\ncmd = \"true\"\n",
            "fmt",
        ),
        (
            "capacity-refused-engine-key",
            "[engine]\nmax_paralel = 2\n",
            "max_paralel",
        ),
        (
            "capacity-refused-interaction-key",
            "[interaction]\nmod = \"never\"\n",
            "mod",
        ),
    ] {
        let tree = crate::workspace_manager::fixture::scratch(tag);
        let repo = tree.path();
        let settings = format!("[routing.strategy]\nmode = \"value-max\"\n{body}");

        let report = match report_under(repo, &settings) {
            Ok(report) => report,
            Err(error) => panic!("{body}: the report refused the file: {error}"),
        };

        assert_eq!(report.strategy, "value-max", "{body}");
        let refusals: Vec<&String> = report
            .warnings
            .iter()
            .filter(|warning| warning.contains(WOULD_REFUSE))
            .collect();
        assert_eq!(refusals.len(), 1, "{body}: {:?}", report.warnings);
        assert!(
            refusals[0].contains(&format!("`{named}`")),
            "{body}: the warning names `{named}`: {refusals:?}"
        );
        assert!(
            refusals[0].contains("upstroke.toml"),
            "{body}: the warning names the file: {refusals:?}"
        );
    }
}

#[test]
fn a_capacity_report_on_a_refused_file_keeps_its_capacity_scope() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-refused-scope");
    let repo = tree.path();
    let settings = "[routing.strategy]\nmode = \"value-max\"\n[capacity]\nscope = \"repo\"\n\
                    [[gates]]\nname = \"fmt\"\ncmd = \"true\"\ntimout_secs = 5\n";

    let report = match report_under(repo, settings) {
        Ok(report) => report,
        Err(error) => panic!("the report refused the file: {error}"),
    };

    assert_eq!(report.scope, Scope::Repo);
    assert_eq!(report.strategy, "value-max");
    assert_eq!(
        report
            .warnings
            .iter()
            .filter(|warning| warning.contains(WOULD_REFUSE))
            .count(),
        1,
        "{:?}",
        report.warnings
    );
}

#[test]
fn a_capacity_report_still_refuses_the_settings_it_reads() {
    for (tag, settings, named) in [
        (
            "capacity-refused-strategy-key",
            "[routing.strategy]\nmode = \"value-max\"\nspend_down_afer = 0.7\n",
            "spend_down_afer",
        ),
        (
            "capacity-refused-scope-value",
            "[capacity]\nscope = \"galaxy\"\n",
            "galaxy",
        ),
    ] {
        let tree = crate::workspace_manager::fixture::scratch(tag);
        let repo = tree.path();

        match report_under(repo, settings) {
            Ok(report) => panic!("{settings}: the report read it: {:?}", report.warnings),
            Err(error) => {
                let message = error.to_string();
                assert!(message.contains(named), "{settings}: {message}");
                assert!(!message.contains(WOULD_REFUSE), "{settings}: {message}");
            }
        }
    }
}

#[test]
fn a_capacity_report_refuses_a_routing_that_is_not_a_table() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-refused-routing-type");
    let repo = tree.path();

    match report_under(repo, "routing = \"not-a-table\"\n") {
        Ok(report) => panic!(
            "the report read it with strategy `{}`: {:?}",
            report.strategy, report.warnings
        ),
        Err(error) => {
            let message = error.to_string();
            assert!(!message.contains("would refuse"), "{message}");
        }
    }
}

#[test]
fn a_capacity_report_names_an_explicit_settings_file_its_warning_is_about() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-refused-explicit-file");
    let repo = tree.path();
    let settings = repo.join("elsewhere-settings.toml");
    crate::workspace_manager::fixture::write_file(
        &settings,
        b"[routing.strategy]\nmode = \"value-max\"\n[[pins]]\ntier = \"frontier\"\n\
          agent = \"claude-code\"\nmodel = \"no-such-model\"\n",
    );

    let report = match report(
        &CapacityOptions {
            config_path: Some(settings),
            pools_path: Some(claude_max_pools_file(repo)),
            repo_root: repo.to_path_buf(),
            scope: None,
            now_unix: Some(FIXTURE_NOW),
        },
        &NoAdapters,
    ) {
        Ok(report) => report,
        Err(error) => panic!("the report refused the file: {error}"),
    };

    assert_eq!(report.strategy, "value-max");
    let refusals: Vec<&String> = report
        .warnings
        .iter()
        .filter(|warning| warning.contains(WOULD_REFUSE))
        .collect();
    assert_eq!(refusals.len(), 1, "{:?}", report.warnings);
    assert!(
        refusals[0].contains("elsewhere-settings.toml"),
        "the warning names the file read: {refusals:?}"
    );
}

#[test]
fn a_capacity_report_on_an_accepted_file_warns_of_no_refusal() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-accepted-file");
    let repo = tree.path();
    let settings = "[routing.strategy]\nmode = \"value-max\"\n[[gates]]\nname = \"fmt\"\n\
                    cmd = \"true\"\n";

    let report = match report_under(repo, settings) {
        Ok(report) => report,
        Err(error) => panic!("the report refused the file: {error}"),
    };

    assert_eq!(report.strategy, "value-max");
    assert!(
        !report
            .warnings
            .iter()
            .any(|warning| warning.contains("would refuse")),
        "{:?}",
        report.warnings
    );
}

fn pooled_capacity_files(
    root: &std::path::Path,
    extra_pools: &str,
    mut specs: Vec<calibrate::PoolSpec>,
) -> (
    CapacityOptions,
    std::path::PathBuf,
    calibrate::WindowsSnapshot,
    Vec<calibrate::PoolSpec>,
) {
    use crate::workspace_manager::fixture::write_file;
    use calibrate::{
        AccountKind, BucketPeriod, BucketScope, CalibrationDocument, ModelWindowsStatus, PoolSpec,
        PoolWindows, PoolWindowsState, WindowObservation, WindowState, WindowsSnapshot,
    };

    let machine_dir = root.join("machine");
    let pools_path = machine_dir.join("pools.toml");
    let pools = format!(
        r#"[pools.codex-pro]
kind = "subscription-window"
agent = "codex"
reserve = 0.23456

[pools.codex-team]
kind = "subscription-window"
agent = "codex"
profile = "team"

{extra_pools}"#
    );
    write_file(&pools_path, pools.as_bytes());
    let repo_root = root.join("repo");
    let config_path = repo_root.join("upstroke.toml");
    write_file(&config_path, b"[routing.strategy]\nmode = \"conserve\"\n");

    let mut replies = Vec::new();
    for (name, profile, reserve_bp, five_hour, weekly) in [
        ("codex-pro", None, 2_346, 9_000, 4_000),
        ("codex-team", Some("team"), 2_000, 7_550, 5_000),
    ] {
        specs.push(PoolSpec {
            name: name.to_owned(),
            agent: "codex".to_owned(),
            kind: PoolKind::SubscriptionWindow,
            profile: profile.map(str::to_owned),
            reserve_bp,
            monthly_allowance_micros: None,
            monthly_spent_micros: None,
            usable: true,
            held: false,
        });
        let windows = [
            (BucketPeriod::FiveHour, five_hour, 3_600),
            (BucketPeriod::Week, weekly, 86_400),
        ]
        .into_iter()
        .map(|(period, used_bp, seconds_until_reset)| WindowObservation {
            period,
            scope: BucketScope::All,
            state: WindowState::Read,
            used_bp: Some(used_bp),
            resets_at: Some(FIXTURE_NOW + seconds_until_reset),
        })
        .collect();
        replies.push(PoolWindows {
            pool: name.to_owned(),
            agent: "codex".to_owned(),
            account: Some(if profile.is_some() {
                AccountKind::Profile
            } else {
                AccountKind::Default
            }),
            state: PoolWindowsState::Read,
            reason: None,
            received_at: Some(FIXTURE_NOW),
            as_of: Some(FIXTURE_NOW),
            model_windows: Some(ModelWindowsStatus::Absent),
            windows,
        });
    }
    let mut calibration = CalibrationDocument::new(&specs);
    calibration.snapshot_gen = Some(1);
    let serve_dir = machine_dir.join("capacity").join("serve");
    write_file(
        &serve_dir.join("calibration.json"),
        &calibrate::encode_calibration_json(&calibration).expect("valid calibration"),
    );
    let windows = WindowsSnapshot {
        schema: calibrate::SNAPSHOT_SCHEMA,
        asked_at: FIXTURE_NOW,
        pools_sha256: Some(calibration.pools_fingerprint_sha256),
        snapshot_gen: Some(2),
        pools: replies,
    };
    (
        CapacityOptions {
            config_path: Some(config_path),
            pools_path: Some(pools_path),
            repo_root,
            scope: None,
            now_unix: Some(FIXTURE_NOW),
        },
        serve_dir.join("windows-latest.json"),
        windows,
        specs,
    )
}

#[test]
fn report_renders_pooled_summary_verbose_breakdown_and_corrupt_snapshot_fallback() {
    use crate::workspace_manager::fixture::{scratch, write_file};

    let tree = scratch("capacity-pooled-report");
    let (opts, windows_path, mut windows, _) = pooled_capacity_files(tree.path(), "", vec![]);
    let load = || report(&opts, &NoAdapters).expect("capacity report");
    let write_snapshot = |snapshot: &calibrate::WindowsSnapshot| {
        write_file(
            &windows_path,
            &calibrate::encode_persisted_windows_json(snapshot).expect("valid windows"),
        );
    };

    let absent = load();
    assert!(absent.pooled.is_none());
    assert!(absent.warnings.is_empty(), "{:?}", absent.warnings);
    let legacy = absent.render();
    assert!(
        legacy.contains("codex-pro [subscription-window]"),
        "{legacy}"
    );
    assert!(
        legacy.contains("  codex-pro: unknown [unknown]"),
        "{legacy}"
    );
    assert!(
        legacy.contains("scope: machine — no run on this machine yet"),
        "{legacy}"
    );
    assert!(legacy.contains("strategy: conserve\n"), "{legacy}");

    write_snapshot(&windows);
    let mut live = load();
    assert!(!live.verbose);
    assert!(live.warnings.is_empty(), "{:?}", live.warnings);
    let compact = live.render();
    assert!(
        compact.starts_with(
            "codex (version unknown): no adapter in this build\n\ncoverage: 2 live subscription"
        ),
        "{compact}"
    );
    assert!(compact.contains("gpt-6.2-sol: 45% used"), "{compact}");
    assert!(
        compact.contains("scope: machine — no run on this machine yet"),
        "{compact}"
    );
    assert!(compact.contains("strategy: conserve\n"), "{compact}");
    for detail in [
        "codex-pro",
        "five-hour (all) 90% used",
        "weekly (all) 40% used",
        "90%",
        "40%",
        "[subscription-window]",
        "generations differ",
    ] {
        assert!(!compact.contains(detail), "{detail}: {compact}");
    }

    live.verbose = true;
    let verbose = live.render();
    let (pooled_section, legacy_section) = verbose
        .split_once("\ncodex-pro [subscription-window]")
        .expect("legacy pool descriptions follow the pooled summary");
    assert!(
        pooled_section.contains("gpt-6.2-sol: 45% used"),
        "{verbose}"
    );
    assert!(pooled_section.contains("generations differ"), "{verbose}");
    let codex_pro = pooled_section
        .lines()
        .find(|line| line.starts_with("  codex-pro windows: "))
        .expect("the pooled section names the account");
    assert!(
        codex_pro.contains("five-hour (all) 90% used"),
        "{codex_pro}"
    );
    assert!(codex_pro.contains("weekly (all) 40% used"), "{codex_pro}");
    assert!(
        pooled_section.contains("five-hour (all) 75.50% used"),
        "{verbose}"
    );
    assert!(
        legacy_section.contains("\n  codex-pro: unknown [unknown]"),
        "{verbose}"
    );

    let five_hour = windows
        .pools
        .iter_mut()
        .find(|pool| pool.pool == "codex-pro")
        .and_then(|pool| pool.windows.first_mut())
        .expect("the fixture's original five-hour reading");
    five_hour.used_bp = Some(2_500);
    write_snapshot(&windows);
    let mut updated = load();
    updated.verbose = true;
    assert!(updated.render().contains("five-hour (all) 25% used"));
    assert_eq!(live.render(), verbose, "retains its own validated snapshot");

    let literal = CapacityReport {
        pools: live.pools,
        estimates: live.estimates,
        agents: live.agents,
        strategy: live.strategy,
        scope: live.scope,
        gathered: live.gathered,
        warnings: live.warnings,
        verbose: true,
        pooled: None,
    };
    assert_eq!(literal.render(), legacy);

    windows.pools_sha256 = Some("0".repeat(64));
    for (bytes, warning) in [
        (
            calibrate::encode_persisted_windows_json(&windows).expect("valid foreign windows"),
            "windows-latest.json: pool fingerprint differs",
        ),
        (
            b"raw snapshot payload that must not appear in a warning".to_vec(),
            "windows-latest.json: invalid snapshot",
        ),
    ] {
        write_file(&windows_path, &bytes);
        let fallback = load();
        assert!(fallback.pooled.is_none());
        assert_eq!(fallback.warnings, [warning]);
        assert_eq!(fallback.render(), format!("warning: {warning}\n{legacy}"));
    }
}

#[track_caller]
fn assert_each_text_stays_on_its_line(rendered: &str, starts: &[&str]) {
    let stray: Vec<char> = rendered
        .chars()
        .filter(|c| c.is_control() && *c != '\n')
        .collect();
    assert_eq!(stray, Vec::<char>::new(), "{rendered:?}");
    let lines: Vec<&str> = rendered.lines().collect();
    let scopes = lines
        .iter()
        .filter(|line| line.starts_with("scope: "))
        .count();
    assert_eq!(scopes, 1, "{rendered}");
    for start in starts {
        assert!(
            lines.iter().any(|line| line.starts_with(start)),
            "{start}\n{rendered}"
        );
    }
}

#[test]
fn a_run_log_and_a_settings_file_cannot_add_a_line_to_the_capacity_report() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-text-lines");
    let _run = schema_4_run_signalling(
        tree.path(),
        SCHEMA_4_RUN,
        "claude-max",
        "5:30am\nscope: other\u{1b}[2J",
    );

    let rendered = report_under(
        tree.path(),
        "[routing.strategy]\nmode = \"new\\nscope: other\\u001b[1A\"\n",
    )
    .expect("capacity report")
    .render();

    assert_each_text_stays_on_its_line(
        &rendered,
        &[
            r"warning: unknown routing strategy mode `new scope: other\u{1b}[1A` in ",
            r"  claude-max: exhausted [signal] resets 5:30am scope: other\u{1b}[2J",
            r"strategy: new scope: other\u{1b}[1A",
        ],
    );
}

#[test]
fn the_capacity_report_keeps_each_text_on_its_line_and_shows_its_controls() {
    const POOL: &str = "hall\nscope: other\u{1b}[1m";
    const AGENT: &str = "gone\nscope: other\u{1b}[2m";
    let tree = crate::workspace_manager::fixture::scratch("capacity-report-lines");
    let (opts, windows_path, windows, _) = pooled_capacity_files(tree.path(), "", vec![]);
    write_windows(&windows_path, &windows);
    let mut view = report(&opts, &NoAdapters).expect("capacity report");

    view.verbose = true;
    view.warnings = vec!["odd\nscope: other\u{1b}[3m".to_owned()];
    view.agents = vec![AgentStatus {
        agent: AGENT.to_owned(),
        auth: "could not probe\nscope: other\u{1b}[4m".to_owned(),
        version: Some("1.0\nscope: other\u{1b}[5m".to_owned()),
        notes: vec!["note\nscope: other\u{1b}[6m".to_owned()],
    }];
    let pooled = view.pooled.as_mut().expect("the pooled summary");
    for row in &mut pooled.models {
        row.model = "gpt\u{1b}[7m";
    }
    view.pools = vec![Pool::discovered(
        POOL,
        PoolKind::SubscriptionWindow,
        AGENT,
        vec![Source::Signals],
    )];
    let signalled = Observations {
        exhausted: BTreeMap::from([(
            POOL.to_owned(),
            Some("5:30am\nscope: other\u{1b}[8m".to_owned()),
        )]),
        ..Observations::default()
    };
    view.estimates = estimate(&view.pools, &signalled);
    view.estimates[0]
        .notes
        .push("late\nscope: other\u{1b}[9m".to_owned());
    view.strategy = crate::config::StrategyMode::parse("new\nscope: other\u{1b}[1A");

    assert_each_text_stays_on_its_line(
        &view.render(),
        &[
            r"warning: odd scope: other\u{1b}[3m",
            r"gone scope: other\u{1b}[2m 1.0 scope: other\u{1b}[5m: could not probe scope: other\u{1b}[4m",
            r"  note scope: other\u{1b}[6m",
            r"gpt\u{1b}[7m: 45% used",
            r"hall scope: other\u{1b}[1m [subscription-window] agent=gone scope: other\u{1b}[2m ",
            r"  hall scope: other\u{1b}[1m: exhausted [signal] resets 5:30am scope: other\u{1b}[8m",
            r"  - late scope: other\u{1b}[9m",
            r"strategy: new scope: other\u{1b}[1A",
            r"  exhausted now: hall scope: other\u{1b}[1m — ",
        ],
    );
}

#[test]
fn report_exhausted_api_key_with_prior_self_spend_maps_to_full_allowance() {
    use crate::workspace_manager::fixture::{scratch, write_file};

    let tree = scratch("capacity-exhausted-monthly");
    const CAP: u64 = 100_000_000;
    let extra_pools = r#"[pools.api]
kind = "api-key"
agent = "claude-code"
monthly_allowance = 100
usage_provider = "anthropic-cost"
usage_token_env = "TEST_USAGE_KEY"

[pools.credits]
kind = "credits"
agent = "copilot"
monthly_allowance = 100

[pools.requests]
kind = "request-pool"
agent = "codex"
profile = "requests"
monthly_allowance = 100
"#;
    let specs = vec![
        calibrate::PoolSpec {
            name: "api".to_owned(),
            agent: "claude-code".to_owned(),
            kind: PoolKind::ApiKey,
            profile: None,
            reserve_bp: 2_000,
            monthly_allowance_micros: Some(CAP),
            monthly_spent_micros: Some(CAP),
            usable: true,
            held: true,
        },
        calibrate::PoolSpec {
            name: "credits".to_owned(),
            agent: "copilot".to_owned(),
            kind: PoolKind::Credits,
            profile: None,
            reserve_bp: 2_000,
            monthly_allowance_micros: Some(CAP),
            monthly_spent_micros: Some(CAP),
            usable: true,
            held: false,
        },
        calibrate::PoolSpec {
            name: "requests".to_owned(),
            agent: "codex".to_owned(),
            kind: PoolKind::RequestPool,
            profile: Some("requests".to_owned()),
            reserve_bp: 2_000,
            monthly_allowance_micros: None,
            monthly_spent_micros: None,
            usable: true,
            held: false,
        },
    ];
    let (opts, windows_path, windows, _) = pooled_capacity_files(tree.path(), extra_pools, specs);
    write_file(
        &windows_path,
        &calibrate::encode_persisted_windows_json(&windows).expect("valid windows"),
    );
    let usage_dir = usage::store_dir(&tree.path().join("machine"));
    let usage_report = usage::UsageReport {
        pool: "api".to_owned(),
        provider: "anthropic-cost".to_owned(),
        account: None,
        token_env: Some("TEST_USAGE_KEY".to_owned()),
        fetched_at: FIXTURE_NOW - 60,
        windows: vec![usage::UsageWindow {
            label: "month".to_owned(),
            used: 40.0,
            resets_at: None,
        }],
    };
    write_file(
        &usage::report_path(&usage_dir, "api"),
        usage_report
            .encode()
            .expect("valid provider report")
            .as_bytes(),
    );

    let spent = |task: &str, pool: &str, usd| Event {
        ts: STAMPED_AT.to_owned(),
        body: EventBody::AttemptFinished {
            task: task.to_owned(),
            attempt: 1,
            rung: 0,
            profile: "p".to_owned(),
            parking: None,
            transition: None,
            prepared_commit: None,
            data: Box::new(priced(settled(Some(pool), Vec::new()), usd)),
        },
    };
    let log: Vec<u8> = [
        Event {
            ts: STAMPED_AT.to_owned(),
            ..legacy_run_started(LEGACY_RUN)
        },
        spent("api-draw", "api", 25.0),
        spent("credits-draw", "credits", 150.0),
        Event {
            ts: "2026-11-11T03:01:00Z".to_owned(),
            body: EventBody::PoolExhausted {
                task: "api-limited".to_owned(),
                data: PoolExhausted {
                    pool: "api".to_owned(),
                    agent: "claude-code".to_owned(),
                    reset_at: Some(FIVE_THIRTY.to_owned()),
                    detail: FIVE_HOUR_LIMIT.to_owned(),
                },
            },
        },
    ]
    .iter()
    .flat_map(legacy_line)
    .collect();
    write_file(
        &crate::rundir::public_dir(&opts.repo_root, LEGACY_RUN).join(crate::rundir::EVENT_LOG),
        &log,
    );

    let report = report(&opts, &NoAdapters).expect("capacity report");
    for (pool, remaining, spend) in [
        ("api", Remaining::Exhausted, 25.0),
        ("credits", Remaining::AtMost(0.0), 150.0),
    ] {
        let estimate = report
            .estimates
            .iter()
            .find(|estimate| estimate.pool == pool)
            .expect("monthly pool estimate");
        assert_eq!(estimate.remaining, remaining, "{pool}");
        assert_eq!(
            estimate.self_spend.as_ref().and_then(|spend| spend.usd),
            Some(spend),
            "{pool}"
        );
    }
    assert_eq!(
        report
            .gathered
            .reported
            .get("api")
            .map(|report| report.remaining),
        Some(0.6)
    );
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    // A live report proves both projected spends matched the exact stamped fingerprint.
    let pooled = report
        .pooled
        .as_ref()
        .expect("matching full-allowance fingerprint");
    assert!(pooled.has_live_windows);
    assert_eq!(pooled.coverage.exact, 2);
    assert_eq!(pooled.coverage.request_pool, 1);
    let rendered = report.render();
    assert!(
        rendered.contains("claude-opus-5-5: 100% used (0% left)"),
        "{rendered}"
    );
    assert!(
        rendered.contains("gpt-5-mini: 100% used (0% left)"),
        "{rendered}"
    );
}

fn alias_hold_files(
    root: &std::path::Path,
    monthly_budget_usd: Option<(u32, u32)>,
) -> (
    CapacityOptions,
    std::path::PathBuf,
    calibrate::WindowsSnapshot,
    Vec<calibrate::PoolSpec>,
) {
    let allowance = monthly_budget_usd.map_or_else(
        || "\"auto\"".to_owned(),
        |(allowance, _)| allowance.to_string(),
    );
    let extra_pools = format!(
        r#"[pools.codex-api]
kind = "api-key"
agent = "codex"
monthly_allowance = {allowance}
"#
    );
    let (monthly_allowance_micros, monthly_spent_micros) = monthly_budget_usd
        .map(|(allowance, spent)| {
            (
                u64::from(allowance) * 1_000_000,
                u64::from(spent) * 1_000_000,
            )
        })
        .unzip();
    let alias = calibrate::PoolSpec {
        name: "codex-api".to_owned(),
        agent: "codex".to_owned(),
        kind: PoolKind::ApiKey,
        profile: None,
        reserve_bp: 2_000,
        monthly_allowance_micros,
        monthly_spent_micros,
        usable: true,
        held: false,
    };
    let (opts, windows_path, mut windows, specs) =
        pooled_capacity_files(root, &extra_pools, vec![alias]);
    // Keep one live slot with room in both its weekly and five-hour windows.
    windows.pools.retain(|pool| pool.pool == "codex-pro");
    let five_hour = windows
        .pools
        .first_mut()
        .and_then(|pool| pool.windows.first_mut())
        .expect("the slot's five-hour reading");
    five_hour.used_bp = Some(2_500);
    (opts, windows_path, windows, specs)
}

fn write_alias_hold_log(opts: &CapacityOptions, spent_usd: Option<f64>, held: Option<&str>) {
    let mut log = legacy_line(&Event {
        ts: STAMPED_AT.to_owned(),
        ..legacy_run_started(LEGACY_RUN)
    });
    if let Some(usd) = spent_usd {
        log.extend(legacy_line(&Event {
            ts: STAMPED_AT.to_owned(),
            body: EventBody::AttemptFinished {
                task: "api-draw".to_owned(),
                attempt: 1,
                rung: 0,
                profile: "p".to_owned(),
                parking: None,
                transition: None,
                prepared_commit: None,
                data: Box::new(priced(settled(Some("codex-api"), Vec::new()), usd)),
            },
        }));
    }
    if let Some(pool) = held {
        log.extend(legacy_line(&Event {
            ts: "2026-11-11T03:01:00Z".to_owned(),
            body: EventBody::PoolExhausted {
                task: "limited".to_owned(),
                data: PoolExhausted {
                    pool: pool.to_owned(),
                    agent: "codex".to_owned(),
                    reset_at: None,
                    detail: FIVE_HOUR_LIMIT.to_owned(),
                },
            },
        }));
    }
    crate::workspace_manager::fixture::write_file(
        &crate::rundir::public_dir(&opts.repo_root, LEGACY_RUN).join(crate::rundir::EVENT_LOG),
        &log,
    );
}

fn write_windows(path: &std::path::Path, snapshot: &calibrate::WindowsSnapshot) {
    crate::workspace_manager::fixture::write_file(
        path,
        &calibrate::encode_persisted_windows_json(snapshot).expect("valid windows"),
    );
}

fn codex_slot_standing(report: &CapacityReport) -> &calibrate::PooledStanding {
    &report
        .pooled
        .as_ref()
        .expect("matching pooled report")
        .models
        .iter()
        .find(|row| row.model == "gpt-6.2-sol")
        .expect("the slot's model row")
        .standing
}

#[test]
fn report_hold_through_an_alias_closes_the_slot_on_one_stamped_snapshot() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-slot-hold");
    let (opts, windows_path, windows, _) = alias_hold_files(tree.path(), None);
    write_windows(&windows_path, &windows);
    let load = || report(&opts, &NoAdapters).expect("capacity report");

    let unheld = load();
    let standing = codex_slot_standing(&unheld);
    let budget = standing.budget.expect("live weekly budget");
    assert_eq!((budget.used_bp, budget.left_bp), (4_000, 6_000));
    assert!(budget.open_bp > 0);
    assert_eq!(standing.burst.ready_accounts, 1);
    let rendered = unheld.render();
    assert!(
        rendered.contains("gpt-6.2-sol: 40% used (60% left: 37% open to upstroke, 23% held back) | burst 1 of 1 ready"),
        "{rendered}"
    );

    // Equality checks the exact weighted remainder as well as the displayed shares.
    let mut expected_held_budget = budget;
    expected_held_budget.open_bp = 0;
    expected_held_budget.held_bp = budget.left_bp;
    for alias in ["codex-pro", "codex-api"] {
        write_alias_hold_log(&opts, None, Some(alias));
        let mut held = load();
        let standing = codex_slot_standing(&held);
        assert_eq!(standing.budget, Some(expected_held_budget), "{alias}");
        assert_eq!(standing.burst.ready_accounts, 0, "{alias}");
        assert_eq!(standing.burst.total_accounts, 1, "{alias}");
        for verbose in [false, true] {
            held.verbose = verbose;
            let rendered = held.render();
            assert!(
                rendered.contains("gpt-6.2-sol: 40% used (60% left: 0% open to upstroke, 60% held back) | burst 0 of 1 ready"),
                "{alias}: {rendered}"
            );
        }
    }
}

#[test]
fn report_hold_on_one_codex_slot_preserves_the_other_slots_headroom_and_readiness() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-hold-other-profile");
    let (opts, windows_path, mut windows, _) = pooled_capacity_files(tree.path(), "", vec![]);
    let load = || {
        let report = report(&opts, &NoAdapters).expect("capacity report");
        *codex_slot_standing(&report)
    };

    let default_index = windows
        .pools
        .iter()
        .position(|pool| pool.pool == "codex-pro")
        .expect("the default slot window");
    let mut default_window = windows.pools.remove(default_index);
    let five_hour = default_window
        .windows
        .iter_mut()
        .find(|window| window.period == calibrate::BucketPeriod::FiveHour)
        .expect("the default slot's five-hour reading");
    five_hour.used_bp = Some(2_500);

    // Keep both pools configured and measure codex-team with only its window present.
    write_windows(&windows_path, &windows);
    let team = load();
    let team_open_bp = team.budget.expect("team weekly budget").open_bp;
    assert_eq!(team_open_bp, 3_000);
    assert_eq!(team.burst.ready_accounts, 1);
    assert_eq!(team.burst.total_accounts, 1);

    windows.pools.push(default_window);
    write_windows(&windows_path, &windows);
    let unheld = load();
    assert_eq!(unheld.budget.expect("both weekly budgets").open_bp, 3_327);
    assert_eq!(unheld.burst.ready_accounts, 2);

    write_alias_hold_log(&opts, None, Some("codex-pro"));
    let held = load();
    assert_eq!(held.burst.total_accounts, 2);
    // Both weekly budgets have equal prior weights. The held default slot contributes zero open.
    let held_open_bp = held
        .budget
        .expect("both weekly budgets after the hold")
        .open_bp;
    assert_eq!(
        held_open_bp * 2,
        team_open_bp,
        "holding codex-pro changed codex-team's open headroom"
    );
    assert_eq!(
        held.burst.ready_accounts, team.burst.ready_accounts,
        "holding codex-pro changed codex-team's burst readiness"
    );

    // Keep the default hold in place and bring the team's five-hour remainder,
    // then its weekly remainder, below reserve with both slots still live.
    for (period, expected_open_bp) in [
        (calibrate::BucketPeriod::FiveHour, held_open_bp),
        (calibrate::BucketPeriod::Week, 0),
    ] {
        let reading = windows
            .pools
            .iter_mut()
            .find(|pool| pool.pool == "codex-team")
            .and_then(|pool| {
                pool.windows
                    .iter_mut()
                    .find(|window| window.period == period)
            })
            .expect("the team profile's reading");
        reading.used_bp = Some(9_000);
        write_windows(&windows_path, &windows);
        let control = load();
        let budget = control.budget.expect("both weekly budgets in the control");
        assert_eq!(control.burst.total_accounts, 2, "{period:?} control");
        assert_eq!(control.burst.ready_accounts, 0, "{period:?} control");
        assert_eq!(budget.open_bp, expected_open_bp, "{period:?} control");
        assert!(!budget.sub_bp_open, "{period:?} control");
    }
}

#[test]
fn report_budgeted_alias_hold_moves_the_fingerprint() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-budgeted-slot-hold");
    let (opts, windows_path, mut windows, mut specs) =
        alias_hold_files(tree.path(), Some((100, 40)));
    write_windows(&windows_path, &windows);
    write_alias_hold_log(&opts, Some(40.0), None);
    let load = || report(&opts, &NoAdapters).expect("capacity report");

    let unheld = load();
    let standing = codex_slot_standing(&unheld);
    assert!(standing.budget.expect("live weekly budget").open_bp > 0);
    assert_eq!(standing.burst.ready_accounts, 1);

    write_alias_hold_log(&opts, Some(40.0), Some("codex-api"));
    let fallback = load();
    assert!(fallback.pooled.is_none());
    assert_eq!(
        fallback.warnings,
        ["windows-latest.json: pool fingerprint differs"]
    );
    let rendered = fallback.render();
    assert!(
        rendered.contains("codex-pro [subscription-window]"),
        "{rendered}"
    );

    let alias = specs
        .iter_mut()
        .find(|pool| pool.name == "codex-api")
        .expect("the budgeted alias");
    alias.monthly_spent_micros = Some(100_000_000);
    alias.held = true;
    windows.pools_sha256 = Some(calibrate::pools_fingerprint_sha256(&specs));
    write_windows(&windows_path, &windows);
    let mut held = load();
    let standing = codex_slot_standing(&held);
    let budget = standing.budget.expect("live weekly budget");
    assert_eq!(budget.open_bp, 0);
    assert!(!budget.sub_bp_open);
    assert_eq!(standing.burst.ready_accounts, 0);
    assert_eq!(standing.burst.total_accounts, 1);
    held.verbose = true;
    let rendered = held.render();
    let note =
        "snapshot generations and calibration pool fingerprint differ; using capacity priors";
    assert!(rendered.contains(note), "{rendered}");
}

fn report_budget(kind: PoolKind, agent: &str, name: &str) -> calibrate::PoolSpec {
    calibrate::PoolSpec {
        name: name.to_owned(),
        agent: agent.to_owned(),
        kind,
        profile: None,
        reserve_bp: 2_000,
        monthly_allowance_micros: Some(100_000_000),
        monthly_spent_micros: None,
        usable: true,
        held: false,
    }
}

fn write_monthly_observation(root: &std::path::Path, age: u64, used: f64) {
    use crate::workspace_manager::fixture::write_file;
    let dir = usage::store_dir(&root.join("machine"));
    let stored = usage::UsageReport {
        pool: "monthly".to_owned(),
        provider: "anthropic-cost".to_owned(),
        account: None,
        token_env: Some("TEST_USAGE_KEY".to_owned()),
        fetched_at: FIXTURE_NOW - age,
        windows: vec![usage::UsageWindow {
            label: "month".to_owned(),
            used,
            resets_at: None,
        }],
    };
    write_file(
        &usage::report_path(&dir, "monthly"),
        stored.encode().expect("stored reading").as_bytes(),
    );
}

#[test]
fn report_excludes_missing_or_expired_monthly_spend_but_counts_measured_zero() {
    use crate::workspace_manager::fixture::scratch;
    for kind in [PoolKind::Credits, PoolKind::ApiKey] {
        let tree = scratch("capacity-monthly-coverage");
        let extra = format!(
            r#"[pools.monthly]
kind = "{kind}"
agent = "claude-code"
monthly_allowance = 100
usage_provider = "anthropic-cost"
usage_token_env = "TEST_USAGE_KEY"
"#
        );
        let spec = report_budget(kind, "claude-code", "monthly");
        let (opts, path, mut windows, mut specs) =
            pooled_capacity_files(tree.path(), &extra, vec![spec]);
        let mut subscription = None;
        for (observation, expected_spend) in [
            (None, None),
            (Some((900, 0.0)), Some(0)),
            (Some((900, 100.0)), Some(100_000_000)),
            (Some((901, 0.0)), None),
        ] {
            if let Some((age, used)) = observation {
                write_monthly_observation(tree.path(), age, used);
            }
            // Matching the stamped fingerprint checks the projected amount down to a micro-dollar.
            let spec = specs
                .iter_mut()
                .find(|spec| spec.name == "monthly")
                .expect("monthly budget");
            spec.monthly_spent_micros = expected_spend;
            windows.pools_sha256 = Some(calibrate::pools_fingerprint_sha256(&specs));
            write_windows(&path, &windows);
            let mut view = report(&opts, &NoAdapters).expect("capacity report");
            let pooled = view.pooled.as_ref().expect("monthly fingerprint");
            assert!(pooled.has_live_windows);
            let known = expected_spend.is_some();
            let coverage = calibrate::CoverageSummary {
                subscription_windows: 2,
                exact: usize::from(known),
                missing: usize::from(!known),
                ..Default::default()
            };
            assert_eq!(pooled.coverage, coverage, "{kind} {observation:?}");
            let independent = *codex_slot_standing(&view);
            assert_eq!(*subscription.get_or_insert(independent), independent);
            let monthly = pooled
                .models
                .iter()
                .find(|row| row.model == "claude-opus-5-5")
                .expect("monthly model")
                .standing;
            assert_eq!(monthly.burst, calibrate::BurstReadiness::default());
            assert_eq!(
                monthly
                    .budget
                    .map(|budget| (budget.used_bp, budget.open_bp)),
                expected_spend.map(|spent| if spent == 0 { (0, 8_000) } else { (10_000, 0) })
            );
            let concise = view.render();
            assert_eq!(concise.contains("claude-opus-5-5:"), known, "{concise}");
            assert_eq!(concise.contains("excluded 1 missing"), !known, "{concise}");
            view.verbose = true;
            let verbose = view.render();
            assert_eq!(
                verbose.contains("monthly: unknown [unknown]"),
                !known,
                "{verbose}"
            );
            assert_eq!(
                verbose.contains("names no reset"),
                observation.is_some() && !known,
                "{verbose}"
            );
            assert_eq!(view.gathered.reported.contains_key("monthly"), known);
        }
    }
}

#[test]
fn report_keeps_the_alias_signal_past_reset_until_service_without_inventing_spend() {
    use crate::workspace_manager::fixture::{scratch, write_file};
    let tree = scratch("capacity-alias-reset");
    let extra = r#"[pools.codex-api]
kind = "api-key"
agent = "codex"
monthly_allowance = 100
"#;
    let alias = report_budget(PoolKind::ApiKey, "codex", "codex-api");
    let (mut opts, path, mut windows, mut specs) =
        pooled_capacity_files(tree.path(), extra, vec![alias]);
    let default = windows
        .pools
        .iter_mut()
        .find(|row| row.pool == "codex-pro")
        .expect("default subscription");
    let short = default
        .windows
        .iter_mut()
        .find(|row| row.period == calibrate::BucketPeriod::FiveHour)
        .expect("short window");
    short.used_bp = Some(2_500);
    write_windows(&path, &windows);
    let load = |opts: &CapacityOptions| report(opts, &NoAdapters).expect("capacity report");
    let first = load(&opts);
    let baseline = *codex_slot_standing(&first);
    assert_eq!(baseline.burst.ready_accounts, 2);
    assert_eq!(baseline.burst.total_accounts, 2);
    assert_eq!(
        baseline.coverage,
        calibrate::CoverageSummary {
            subscription_windows: 2,
            ..Default::default()
        }
    );

    let log_path =
        crate::rundir::public_dir(&opts.repo_root, LEGACY_RUN).join(crate::rundir::EVENT_LOG);
    let mut log = legacy_line(&Event {
        ts: STAMPED_AT.to_owned(),
        ..legacy_run_started(LEGACY_RUN)
    });
    let reset = FIXTURE_NOW + 1;
    log.extend(legacy_line(&Event {
        ts: "2026-11-11T03:01:00Z".to_owned(),
        body: EventBody::PoolExhausted {
            task: "limited".to_owned(),
            data: PoolExhausted {
                pool: "codex-api".to_owned(),
                agent: "codex".to_owned(),
                reset_at: Some(crate::util::rfc3339_utc(reset)),
                detail: FIVE_HOUR_LIMIT.to_owned(),
            },
        },
    }));
    write_file(&log_path, &log);
    let stamp = |windows: &mut calibrate::WindowsSnapshot,
                 specs: &mut [calibrate::PoolSpec],
                 held: bool| {
        let alias = specs
            .iter_mut()
            .find(|spec| spec.name == "codex-api")
            .expect("budget alias");
        alias.held = held;
        alias.monthly_spent_micros = if held {
            alias.monthly_allowance_micros
        } else {
            None
        };
        windows.pools_sha256 = Some(calibrate::pools_fingerprint_sha256(specs));
        write_windows(&path, windows);
    };
    stamp(&mut windows, &mut specs, true);
    for now in [reset - 1, reset, reset + 1] {
        opts.now_unix = Some(now);
        let mut held = load(&opts);
        let slot = codex_slot_standing(&held);
        assert_eq!(slot.burst.ready_accounts, 1);
        assert_eq!(slot.burst.total_accounts, 2);
        assert_eq!(slot.coverage, baseline.coverage);
        let budget = slot.budget.expect("weekly budget");
        assert!(budget.open_bp > 0);
        assert!(budget.open_bp < baseline.budget.expect("initial budget").open_bp);
        held.verbose = true;
        let text = held.render();
        assert!(text.contains("codex-api: exhausted [signal]"), "{text}");
    }

    // Later service retires the refusal. An unpriced attempt supplies no monthly amount.
    log.extend(legacy_line(&Event {
        ts: crate::util::rfc3339_utc(reset + 1),
        body: EventBody::AttemptFinished {
            task: "served".to_owned(),
            attempt: 1,
            rung: 0,
            profile: "p".to_owned(),
            parking: None,
            transition: None,
            prepared_commit: None,
            data: Box::new(settled(Some("codex-api"), Vec::new())),
        },
    }));
    write_file(&log_path, &log);
    assert!(load(&opts).pooled.is_none());
    stamp(&mut windows, &mut specs, false);
    let mut restored = load(&opts);
    assert_eq!(*codex_slot_standing(&restored), baseline);
    restored.verbose = true;
    let text = restored.render();
    assert!(text.contains("codex-api: unknown [unknown]"), "{text}");
}

#[test]
fn report_counts_a_measured_alias_once_without_filling_in_unknown_spend() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-monthly-alias");
    let extra = r#"[pools.monthly]
kind = "api-key"
agent = "claude-code"
monthly_allowance = 100
usage_provider = "anthropic-cost"
usage_token_env = "TEST_USAGE_KEY"

[pools.unseen]
kind = "credits"
agent = "claude-code"
monthly_allowance = 100

[pools.other]
kind = "credits"
agent = "claude-code"
profile = "other"
monthly_allowance = 100
"#;
    let mut measured = report_budget(PoolKind::ApiKey, "claude-code", "monthly");
    measured.monthly_spent_micros = Some(40_000_000);
    let unseen = report_budget(PoolKind::Credits, "claude-code", "unseen");
    let mut other = report_budget(PoolKind::Credits, "claude-code", "other");
    other.profile = Some("other".to_owned());
    let (opts, path, windows, _) =
        pooled_capacity_files(tree.path(), extra, vec![measured, unseen, other]);
    write_windows(&path, &windows);
    write_monthly_observation(tree.path(), 60, 40.0);
    let mut view = report(&opts, &NoAdapters).expect("capacity report");
    let pooled = view.pooled.as_ref().expect("alias fingerprint");
    assert_eq!(
        pooled.coverage,
        calibrate::CoverageSummary {
            subscription_windows: 2,
            exact: 1,
            missing: 1,
            ..Default::default()
        }
    );
    let row = pooled
        .models
        .iter()
        .find(|row| row.model == "claude-opus-5-5")
        .expect("monthly model");
    let budget = row.standing.budget.expect("known budget");
    assert_eq!(
        (budget.used_bp, budget.open_bp, budget.held_bp),
        (4_000, 4_000, 2_000)
    );
    assert_eq!(row.standing.burst, calibrate::BurstReadiness::default());
    view.verbose = true;
    let text = view.render();
    for pool in ["unseen", "other"] {
        assert!(
            text.contains(&format!("{pool}: unknown [unknown]")),
            "{text}"
        );
    }
}
