#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;
use std::path::{MAIN_SEPARATOR, Path};

use super::harness::{
    accounts, answer, answered, ask_under, ask_with, claude_pool, credential_profiles, directory,
    environment, output, percent, pool, profiled, received, received_at, states, under,
};
use super::*;
use crate::agent::claude::ADAPTER_ID;
use crate::runner::AgentId;

const SENTINEL: &str = "HOST-ROLES-GET-EVERY-AMBIENT-CREDENTIAL";

const CHECKED: [(&str, &str); 7] = [
    ("PATH", "/sentinel/bin"),
    ("CODEX_HOME", "/sentinel/codex"),
    ("OPENAI_API_KEY", SENTINEL),
    ("CLAUDE_CONFIG_DIR", "/sentinel/claude"),
    ("CLAUDE_TRACE", "1"),
    ("CLAUDEX", "1"),
    ("ANTHROPIC_BASE_URL", "https://sentinel.example"),
];

fn values_of(pairs: &[(OsString, OsString)], name: &str) -> Vec<OsString> {
    pairs
        .iter()
        .filter(|(held, _)| held == name)
        .map(|(_, value)| value.clone())
        .collect()
}

pub(super) fn each_account_is_asked_once_and_pools_on_one_directory_share_the_reading() {
    let src = directory(&["src"]);
    let mut pools = profiled(&["src", "docs", "src"]);
    pools.push(claude_pool("default", None));
    let inherited = [("CLAUDE_CONFIG_DIR", src.as_str())];
    let asked = ask_with(&pools, &inherited, KeyCase::Sensitive, answered(2), 1);
    let document = asked.result.expect("the four pools are read");
    let expected = under(&["src", "docs"]);
    assert_eq!(credential_profiles(&asked.requests), expected);
    let expected = [ASKED_AT + 1, ASKED_AT + 2, ASKED_AT + 1, ASKED_AT + 1];
    assert_eq!(received(&document), expected);
    assert_eq!(document.pools[0].state, document.pools[2].state);
    assert_eq!(document.pools[0].state, document.pools[3].state);
    let expected = [
        Some(Account::Profile),
        Some(Account::Profile),
        Some(Account::Profile),
        Some(Account::Default),
    ];
    assert_eq!(accounts(&document), expected);
    assert_eq!(document.asked_at, ASKED_AT);
}

pub(super) fn alias_order_survives_an_unasked_profile() {
    let src = directory(&["src"]);
    let docs = directory(&["docs"]);
    let a = ("A", src.as_str());
    let a2 = ("A2", src.as_str());
    let b = ("B", docs.as_str());
    let x = ("X", "src");

    let read = |inputs: [(&str, &str); 4], requested: [&str; 2]| {
        let pools = inputs.map(|(name, profile)| claude_pool(name, Some(profile)));
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, answered(2), 1);
        let document = asked.result.expect("the reader lists all four pools");
        assert_eq!(document.asked_at, ASKED_AT);
        assert_eq!(credential_profiles(&asked.requests), under(&requested));

        let rows: [PoolReading; 4] = document.pools.try_into().expect("one row per pool");
        for (row, (name, _)) in rows.iter().zip(inputs) {
            assert_eq!(row.pool, name);
            assert_eq!(row.agent, ADAPTER_ID);
            assert_eq!(row.account, Some(Account::Profile));
        }
        let [first, skipped, third, fourth] = rows;
        assert_eq!(
            skipped.state,
            PoolState::NotAsked(Reason::ProfileNotAbsolute)
        );
        [first, third, fourth]
    };

    let [a_row, b_row, a2_row] = read([a, x, b, a2], ["src", "docs"]);
    assert_eq!(a_row.state, a2_row.state);
    assert_eq!(received_at(&a_row), ASKED_AT + 1);
    assert_eq!(received_at(&b_row), ASKED_AT + 2);
    assert_eq!(received_at(&a2_row), ASKED_AT + 1);

    let [b_row, a2_row, a_row] = read([b, x, a2, a], ["docs", "src"]);
    assert_eq!(a2_row.state, a_row.state);
    assert_eq!(received_at(&b_row), ASKED_AT + 1);
    assert_eq!(received_at(&a2_row), ASKED_AT + 2);
    assert_eq!(received_at(&a_row), ASKED_AT + 2);
}

pub(super) fn placement_preserves_pool_slots_and_first_names() {
    fn check(
        pools: &[Pool],
        variables: &[(&str, &str)],
        readings: &[PoolReading],
        slots: &[Option<usize>],
        keys: &[(&str, Option<&OsStr>, &str)],
    ) {
        let empty = || Ambient {
            overridden: false,
            inherited: None,
        };
        let snapshot = Snapshot {
            claude: Ambient::of(
                &environment(variables),
                KeyCase::Sensitive,
                &[],
                Some("CLAUDE_CONFIG_DIR"),
            ),
            codex: empty(),
            antigravity: empty(),
        };
        let placed = place_pools(pools, RunnerKind::Host, &snapshot);
        assert_eq!(placed.readings, readings);
        assert_eq!(placed.slots, slots);
        let actual: Vec<_> = placed
            .keys
            .iter()
            .map(|(agent, path, name)| (*agent, path.as_deref().map(Path::as_os_str), *name))
            .collect();
        assert_eq!(actual, keys);
    }

    let src = directory(&["src"]);
    let docs = directory(&["docs"]);
    let a = || claude_pool("A", Some(&src));
    let a2 = || claude_pool("A2", Some(&src));
    let b = || claude_pool("B", Some(&docs));
    let x = || claude_pool("X", Some("src"));
    let pending = |name, account| {
        let state = PoolState::Unavailable(Reason::CliNotStarted);
        pool(name, ADAPTER_ID, Some(account), state)
    };
    let profile = |name| pending(name, Account::Profile);
    let refused = || {
        let state = PoolState::NotAsked(Reason::ProfileNotAbsolute);
        pool("X", ADAPTER_ID, Some(Account::Profile), state)
    };
    let src_key = |name| (ADAPTER_ID, Some(OsStr::new(&src)), name);
    let docs_key = (ADAPTER_ID, Some(OsStr::new(&docs)), "B");
    check(
        &[a(), x(), b(), a2()],
        &[],
        &[profile("A"), refused(), profile("B"), profile("A2")],
        &[Some(0), None, Some(1), Some(0)],
        &[src_key("A"), docs_key],
    );
    check(
        &[b(), x(), a2(), a()],
        &[],
        &[profile("B"), refused(), profile("A2"), profile("A")],
        &[Some(0), None, Some(1), Some(1)],
        &[docs_key, src_key("A2")],
    );

    let pools = [a(), x(), claude_pool("D", None)];
    let rows = [profile("A"), refused(), pending("D", Account::Default)];
    check(
        &pools,
        &[("CLAUDE_CONFIG_DIR", &src)],
        &rows,
        &[Some(0), None, Some(0)],
        &[src_key("A")],
    );
    check(
        &pools,
        &[],
        &rows,
        &[Some(0), None, Some(1)],
        &[src_key("A"), (ADAPTER_ID, None, "D")],
    );
}

pub(super) fn placement_keeps_schema_one_output_for_unavailable_aliases() {
    let src = directory(&["src"]);
    let docs = directory(&["docs"]);
    let pools = [
        claude_pool("A", Some(&src)),
        claude_pool("X", Some("src")),
        claude_pool("B", Some(&docs)),
        claude_pool("A2", Some(&src)),
    ];
    let outcomes = vec![
        Ok(output(Some(1), "")),
        Ok(output(Some(0), &answer(ASKED_AT))),
    ];
    let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
    let requested: Vec<_> = asked
        .requests
        .iter()
        .map(|request| request.credential_profile.as_deref().map(Path::as_os_str))
        .collect();
    assert_eq!(requested, [Some(OsStr::new(&src)), Some(OsStr::new(&docs))]);

    let read = PoolState::Read(Reading {
        received_at: ASKED_AT + 2,
        as_of: Some(ASKED_AT),
        windows: Windows {
            five_hour: percent(70.into(), Some(ASKED_AT + 3_600)),
            week: percent(74.into(), Some(ASKED_AT + 604_800)),
        },
        model_windows: ModelWindows::Absent,
    });
    let row = |name, state| pool(name, ADAPTER_ID, Some(Account::Profile), state);
    let expected = Document {
        asked_at: ASKED_AT,
        pools: vec![
            row("A", PoolState::Unavailable(Reason::CliFailed)),
            row("X", PoolState::NotAsked(Reason::ProfileNotAbsolute)),
            row("B", read),
            row("A2", PoolState::Unavailable(Reason::CliFailed)),
        ],
    };
    let document = asked.result.expect("a failed exit leaves a document");
    assert_eq!(document, expected);
    let actual = document.render_json().expect("the reader output prints");
    assert_eq!(parse(&actual)["schema"], 1);
    assert!(actual.ends_with("}\n"));
    let expected = r#"{
  "schema": 1,
  "asked_at": "2026-12-02T12:21:00Z",
  "pools": [
    {
      "pool": "A",
      "agent": "claude-code",
      "account": "profile",
      "state": "unavailable",
      "reason": "cli-failed",
      "received_at": null,
      "as_of": null,
      "age_seconds": null,
      "model_windows": null,
      "windows": []
    },
    {
      "pool": "X",
      "agent": "claude-code",
      "account": "profile",
      "state": "not-asked",
      "reason": "profile-not-absolute",
      "received_at": null,
      "as_of": null,
      "age_seconds": null,
      "model_windows": null,
      "windows": []
    },
    {
      "pool": "B",
      "agent": "claude-code",
      "account": "profile",
      "state": "read",
      "reason": null,
      "received_at": "2026-12-02T12:21:02Z",
      "as_of": "2026-12-02T12:21:00Z",
      "age_seconds": 2,
      "model_windows": "absent",
      "windows": [
        {
          "window": "five_hour",
          "model": null,
          "state": "read",
          "used_percent": 70,
          "resets_at": "2026-12-02T13:21:00Z"
        },
        {
          "window": "week",
          "model": null,
          "state": "read",
          "used_percent": 74,
          "resets_at": "2026-12-09T12:21:00Z"
        }
      ]
    },
    {
      "pool": "A2",
      "agent": "claude-code",
      "account": "profile",
      "state": "unavailable",
      "reason": "cli-failed",
      "received_at": null,
      "as_of": null,
      "age_seconds": null,
      "model_windows": null,
      "windows": []
    }
  ]
}
"#;
    assert_eq!(actual, expected);
}

pub(super) fn a_pool_is_asked_under_its_profile_and_a_default_pool_under_the_inherited_directory_or_none()
 {
    let src = directory(&["src"]);
    let docs = directory(&["docs"]);
    let pools = [
        claude_pool("profiled", Some(src.as_str())),
        claude_pool("default", None),
    ];
    let inherited = [("CLAUDE_CONFIG_DIR", docs.as_str())];
    let asked = ask_with(&pools, &inherited, KeyCase::Sensitive, answered(2), 1);
    let document = asked.result.expect("both pools are read");
    assert_eq!(received(&document), [ASKED_AT + 1, ASKED_AT + 2]);
    let expected = under(&["src", "docs"]);
    assert_eq!(credential_profiles(&asked.requests), expected);
    let agent = Some(AgentId::new(ADAPTER_ID));
    for request in &asked.requests {
        assert_eq!(request.agent, agent);
    }
    let expected = [Some(Account::Profile), Some(Account::Default)];
    assert_eq!(accounts(&document), expected);
    let asked = ask_with(&pools, &[], KeyCase::Sensitive, answered(2), 1);
    let document = asked.result.expect("both pools are read");
    assert_eq!(received(&document), [ASKED_AT + 1, ASKED_AT + 2]);
    let expected = [Some(PathBuf::from(src.as_str())), None];
    assert_eq!(credential_profiles(&asked.requests), expected);
}

pub(super) fn each_accounts_request_has_its_own_invocation_identity() {
    let pools = profiled(&["src", "docs", "design"]);
    let asked = ask_with(&pools, &[], KeyCase::Sensitive, answered(3), 1);
    let document = asked.result.expect("the three pools are read");
    let expected = [ASKED_AT + 1, ASKED_AT + 2, ASKED_AT + 3];
    assert_eq!(received(&document), expected);
    assert_eq!(asked.requests.len(), 3);
    let identities: BTreeSet<_> = asked
        .requests
        .iter()
        .map(|request| &request.invocation)
        .collect();
    assert_eq!(identities.len(), 3);
}

pub(super) fn each_accounts_request_carries_its_own_directory() {
    let pools = profiled(&["src", "docs", "src", "design"]);
    let asked = ask_with(&pools, &[], KeyCase::Sensitive, answered(3), 1);
    let document = asked.result.expect("the four pools are read");
    let expected = under(&["src", "docs", "design"]);
    assert_eq!(credential_profiles(&asked.requests), expected);
    let expected = [ASKED_AT + 1, ASKED_AT + 2, ASKED_AT + 1, ASKED_AT + 3];
    assert_eq!(received(&document), expected);
}

pub(super) fn no_pool_is_asked_and_no_runner_is_built_while_an_override_variable_is_present() {
    let src = directory(&["src"]);
    let pools = [
        claude_pool("profiled", Some(src.as_str())),
        claude_pool("default", None),
    ];
    let overridden = PoolState::NotAsked(Reason::OverrideVariableSet);
    let expected = [
        pool(
            "profiled",
            ADAPTER_ID,
            Some(Account::Profile),
            overridden.clone(),
        ),
        pool("default", ADAPTER_ID, Some(Account::Default), overridden),
    ];
    let cases = [
        ("CLAUDE_CODE_OAUTH_TOKEN", "set", KeyCase::Sensitive),
        ("CLAUDE_CODE_OAUTH_TOKEN", "", KeyCase::Sensitive),
        ("ANTHROPIC_API_KEY", "set", KeyCase::Sensitive),
        ("ANTHROPIC_API_KEY", "", KeyCase::Sensitive),
        ("CLAUDE_SECURESTORAGE_CONFIG_DIR", "set", KeyCase::Sensitive),
        ("CLAUDE_SECURESTORAGE_CONFIG_DIR", "", KeyCase::Sensitive),
        ("claude_code_oauth_token", "", KeyCase::Insensitive),
        ("anthropic_api_key", "", KeyCase::Insensitive),
        ("claude_securestorage_config_dir", "", KeyCase::Insensitive),
    ];
    for (name, value, case) in cases {
        let variables = [(name, value)];
        let asked = ask_with(&pools, &variables, case, answered(2), 1);
        let document = asked.result.expect("the read succeeds");
        let label = format!("{name}={value:?} under {case:?}");
        assert_eq!(document.pools, expected, "{label}");
        assert!(asked.started.is_empty(), "{label}");
        assert!(asked.requests.is_empty(), "{label}");
    }
}

pub(super) fn the_runner_is_built_on_the_checked_snapshot_less_every_claude_and_anthropic_name() {
    let src = directory(&["src"]);
    let pools = [claude_pool("profiled", Some(src.as_str()))];
    let asked = ask_with(&pools, &CHECKED, KeyCase::Sensitive, answered(1), 1);
    let document = asked.result.expect("the pool is read");
    assert_eq!(received(&document), [ASKED_AT + 1]);
    assert_eq!(asked.started, [environment(&CHECKED[..1])]);
}

pub(super) fn what_the_host_runner_composes_for_the_cli_holds_no_claude_or_anthropic_name_but_its_directory()
 {
    let src = directory(&["src"]);
    let pools = [claude_pool("profiled", Some(src.as_str()))];
    let asked = ask_with(&pools, &CHECKED, KeyCase::Sensitive, answered(1), 1);
    let document = asked.result.expect("the pool is read");
    assert_eq!(received(&document), [ASKED_AT + 1]);
    assert_eq!(asked.started.len(), 1);
    assert_eq!(asked.requests.len(), 1);
    let request = &asked.requests[0];
    let runner = host_runner(asked.started[0].clone());
    let role = &request.role;
    let agent = request.agent.as_ref();
    let profile = request.credential_profile.as_deref();
    let composed = runner.environment().compose(role, agent, profile, &[]);
    let composed = composed.expect("the host runner composes the environment");
    let names: Vec<String> = composed
        .iter()
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .filter(|name| name.starts_with("CLAUDE") || name.starts_with("ANTHROPIC"))
        .collect();
    assert_eq!(names, ["CLAUDE_CONFIG_DIR"]);
    let config = values_of(&composed, "CLAUDE_CONFIG_DIR");
    assert_eq!(config, [OsString::from(src.as_str())]);
    let path = values_of(&composed, "PATH");
    assert_eq!(path, [OsString::from("/sentinel/bin")]);
    assert!(values_of(&composed, "OPENAI_API_KEY").is_empty());
    assert!(values_of(&composed, "CODEX_HOME").is_empty());
}

pub(super) fn variable_names_are_matched_as_the_host_runner_matches_them() {
    let docs = directory(&["docs"]);
    let pools = [claude_pool("default", None)];
    let token = ("claude_code_oauth_token", "set");
    let lower = [
        ("PATH", "/sentinel/bin"),
        ("anthropic_base_url", "https://sentinel.example"),
        ("claude_trace", "1"),
        ("claude_config_dir", docs.as_str()),
    ];
    let overridden = [token, lower[0]];
    let asked = ask_with(&pools, &overridden, KeyCase::Insensitive, Vec::new(), 1);
    let document = asked.result.expect("the read succeeds");
    let expected = [PoolState::NotAsked(Reason::OverrideVariableSet)];
    assert_eq!(states(&document), expected);
    assert!(asked.started.is_empty());
    assert!(asked.requests.is_empty());
    let asked = ask_with(&pools, &lower, KeyCase::Insensitive, answered(1), 1);
    let document = asked.result.expect("the pool is read");
    assert_eq!(received(&document), [ASKED_AT + 1]);
    assert_eq!(asked.started, [environment(&lower[..1])]);
    let expected = [Some(PathBuf::from(docs.as_str()))];
    assert_eq!(credential_profiles(&asked.requests), expected);
    let sensitive = [token, lower[0], lower[1], lower[2], lower[3]];
    let asked = ask_with(&pools, &sensitive, KeyCase::Sensitive, answered(1), 1);
    let document = asked.result.expect("the pool is read");
    assert_eq!(received(&document), [ASKED_AT + 1]);
    assert_eq!(asked.started, [environment(&sensitive)]);
    assert_eq!(credential_profiles(&asked.requests), [None::<PathBuf>]);
}

pub(super) fn a_profile_that_is_relative_missing_not_a_directory_or_unreadable_is_not_asked() {
    let temporary =
        std::path::absolute(std::env::temp_dir()).expect("the temporary directory is absolute");
    let nearest = temporary
        .ancestors()
        .find(|ancestor| ancestor.to_str().is_some())
        .expect("an absolute path's root is Unicode");
    let checkout = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let tag = "windows-missing-profile";
    let tree = match crate::rundir::scratch_tree::acquire(nearest, tag) {
        Ok(tree) => tree,
        Err(first) => match crate::rundir::scratch_tree::acquire(&checkout, tag) {
            Ok(tree) => tree,
            Err(second) => panic!(
                "a scratch tree for `{tag}`: under {}: {first:?}; under {}: {second:?}",
                nearest.display(),
                checkout.display()
            ),
        },
    };
    let missing = tree.path().join("no-such-profile");
    let missing_text = missing
        .to_str()
        .expect("a Unicode parent and an ASCII name make a Unicode path");
    let profiles = [
        String::from("src"),
        String::from(missing_text),
        directory(&["Cargo.toml"]),
        directory(&["a\0b"]),
    ];
    let pools: Vec<Pool> = profiles
        .iter()
        .map(|profile| claude_pool("profiled", Some(profile.as_str())))
        .collect();
    let asked = ask_with(&pools, &[], KeyCase::Sensitive, Vec::new(), 1);
    let document = asked.result.expect("the read succeeds");
    let expected = [
        PoolState::NotAsked(Reason::ProfileNotAbsolute),
        PoolState::NotAsked(Reason::ProfileMissing),
        PoolState::NotAsked(Reason::ProfileNotADirectory),
        PoolState::NotAsked(Reason::ProfileUnreadable),
    ];
    assert_eq!(states(&document), expected);
    assert_eq!(accounts(&document), [Some(Account::Profile); 4]);
    assert!(asked.started.is_empty());
    assert!(asked.requests.is_empty());
    assert!(missing.starts_with(tree.path()));
    drop(tree);
}

pub(super) fn a_pool_that_is_not_a_claude_code_codex_or_antigravity_subscription_is_listed_and_not_asked()
 {
    let src = directory(&["src"]);
    let credits = Pool {
        kind: PoolKind::Credits,
        ..claude_pool("credits", Some(src.as_str()))
    };
    let copilot = Pool {
        agent: String::from(crate::agent::copilot::ADAPTER_ID),
        ..claude_pool("copilot-window", Some(src.as_str()))
    };
    let pools = [credits, copilot];
    let asked = ask_with(&pools, &[], KeyCase::Sensitive, Vec::new(), 1);
    let document = asked.result.expect("the read succeeds");
    let expected = [
        pool(
            "credits",
            ADAPTER_ID,
            None,
            PoolState::NotAsked(Reason::NotASubscriptionPool),
        ),
        pool(
            "copilot-window",
            crate::agent::copilot::ADAPTER_ID,
            None,
            PoolState::NotAsked(Reason::NoWindowReaderForAgent),
        ),
    ];
    assert_eq!(document.pools, expected);
    assert!(asked.started.is_empty());
    assert!(asked.requests.is_empty());
}

pub(super) fn under_a_container_runner_no_pool_is_asked_and_no_runner_is_built() {
    let src = directory(&["src"]);
    let credits = Pool {
        kind: PoolKind::Credits,
        ..claude_pool("credits", Some(src.as_str()))
    };
    let codex = Pool {
        agent: String::from("codex"),
        ..claude_pool("codex-window", Some(src.as_str()))
    };
    let pools = [
        claude_pool("profiled", Some(src.as_str())),
        claude_pool("default", None),
        credits,
        codex,
    ];
    let keys = [("ANTHROPIC_API_KEY", "set")];
    let container = RunnerKind::Container;
    let asked = ask_under(container, &pools, &keys, KeyCase::Sensitive, Vec::new(), 1);
    let document = asked.result.expect("the read succeeds");
    let expected = [
        PoolState::NotAsked(Reason::RunnerIsContainer),
        PoolState::NotAsked(Reason::RunnerIsContainer),
        PoolState::NotAsked(Reason::NotASubscriptionPool),
        PoolState::NotAsked(Reason::RunnerIsContainer),
    ];
    assert_eq!(states(&document), expected);
    let expected = [
        Some(Account::Profile),
        Some(Account::Default),
        None,
        Some(Account::Profile),
    ];
    assert_eq!(accounts(&document), expected);
    assert!(asked.started.is_empty());
    assert!(asked.requests.is_empty());
}

pub(super) fn under_a_container_runner_a_profiled_pool_with_no_override_is_not_asked() {
    let src = directory(&["src"]);
    let unreadable = directory(&["a\0b"]);
    let pools = [
        claude_pool("profiled", Some(src.as_str())),
        claude_pool("relative", Some("src")),
        claude_pool("unreadable", Some(unreadable.as_str())),
    ];
    let container = RunnerKind::Container;
    let asked = ask_under(container, &pools, &[], KeyCase::Sensitive, answered(1), 1);
    let document = asked.result.expect("the read succeeds");
    let not_asked = PoolState::NotAsked(Reason::RunnerIsContainer);
    let expected: Vec<PoolReading> = ["profiled", "relative", "unreadable"]
        .into_iter()
        .map(|name| pool(name, ADAPTER_ID, Some(Account::Profile), not_asked.clone()))
        .collect();
    assert_eq!(document.pools, expected);
    assert!(asked.started.is_empty());
    assert!(asked.requests.is_empty());
}

pub(super) fn the_seventeenth_account_is_not_asked() {
    let mut parts = vec!["src"];
    let mut pools = Vec::new();
    for index in 0..17 {
        let name = format!("pool-{index}");
        let profile = directory(&parts);
        pools.push(claude_pool(&name, Some(profile.as_str())));
        parts.extend(["..", "src"]);
    }
    let first = directory(&["src"]);
    pools.push(claude_pool("again", Some(first.as_str())));
    let asked = ask_with(&pools, &[], KeyCase::Sensitive, answered(16), 1);
    let document = asked.result.expect("the read succeeds");
    assert_eq!(asked.requests.len(), 16);
    let expected: Vec<u64> = (1..=16).map(|step| ASKED_AT + step).collect();
    let sixteen: Vec<u64> = document.pools[..16].iter().map(received_at).collect();
    assert_eq!(sixteen, expected);
    let seventeenth = &document.pools[16];
    assert_eq!(seventeenth.account, Some(Account::Profile));
    let too_many = PoolState::NotAsked(Reason::TooManyAccounts);
    assert_eq!(seventeenth.state, too_many);
    assert_eq!(document.pools[17].state, document.pools[0].state);
}

pub(super) fn profiles_are_one_account_only_when_their_text_is_equal() {
    let ask_two = |first: &str, second: &str| {
        let pools = [
            claude_pool("first", Some(first)),
            claude_pool("second", Some(second)),
        ];
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, answered(2), 1);
        let document = asked.result.expect("the pools are read");
        let texts: Vec<OsString> = credential_profiles(&asked.requests)
            .into_iter()
            .map(|profile| profile.expect("each request names a directory"))
            .map(PathBuf::into_os_string)
            .collect();
        (texts, received(&document))
    };
    let src = directory(&["src"]);
    let (texts, times) = ask_two(&src, &src);
    assert_eq!(texts, [src.as_str()]);
    assert_eq!(times, [ASKED_AT + 1; 2]);
    let separated = format!("{src}{MAIN_SEPARATOR}");
    let (texts, times) = ask_two(&src, &separated);
    assert_eq!(texts, [src.as_str(), separated.as_str()]);
    assert_eq!(times, [ASKED_AT + 1, ASKED_AT + 2]);
    let around = directory(&["docs", "..", "src"]);
    let (texts, times) = ask_two(&around, &src);
    assert_eq!(texts, [around.as_str(), src.as_str()]);
    assert_eq!(times, [ASKED_AT + 1, ASKED_AT + 2]);
}

pub(super) fn a_pool_with_no_profile_is_not_asked_under_an_inherited_directory_that_is_not_absolute()
 {
    let pools = [claude_pool("default", None)];
    let relative = [("CLAUDE_CONFIG_DIR", "src")];
    let asked = ask_with(&pools, &relative, KeyCase::Sensitive, answered(1), 1);
    let document = asked.result.expect("the read succeeds");
    let not_absolute = PoolState::NotAsked(Reason::ProfileNotAbsolute);
    let expected = pool("default", ADAPTER_ID, Some(Account::Default), not_absolute);
    assert_eq!(document.pools, [expected]);
    assert!(asked.started.is_empty());
    assert!(asked.requests.is_empty());
    let docs = directory(&["docs"]);
    let absolute = [("CLAUDE_CONFIG_DIR", docs.as_str())];
    let asked = ask_with(&pools, &absolute, KeyCase::Sensitive, answered(1), 1);
    let document = asked.result.expect("the pool is read");
    assert_eq!(received(&document), [ASKED_AT + 1]);
    assert_eq!(credential_profiles(&asked.requests), under(&["docs"]));
    let empty = [("CLAUDE_CONFIG_DIR", "")];
    let asked = ask_with(&pools, &empty, KeyCase::Sensitive, answered(1), 1);
    let document = asked.result.expect("the read succeeds");
    let not_absolute = PoolState::NotAsked(Reason::ProfileNotAbsolute);
    let expected = pool("default", ADAPTER_ID, Some(Account::Default), not_absolute);
    assert_eq!(document.pools, [expected]);
    assert!(asked.started.is_empty());
    assert!(asked.requests.is_empty());
}
