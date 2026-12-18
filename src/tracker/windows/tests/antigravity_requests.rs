#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use serde_json::json;

use super::harness::{
    ANTIGRAVITY, ANTIGRAVITY_FIVE_HOUR_REMAINING, ANTIGRAVITY_WEEKLY_REMAINING, CODEX, accounts,
    answered, antigravity_answer, antigravity_pool, ask_under, ask_with, claude_pool,
    codex_answered, codex_pool, credential_profiles, directory, environment, members, output, pool,
    printed, received, received_at,
};
use super::*;
use crate::agent::claude::ADAPTER_ID;
use crate::runner::{AgentId, RunnerError};

fn antigravity_answered(count: usize) -> Vec<Result<ProcessOutput, RunnerError>> {
    let text = antigravity_answer(
        ANTIGRAVITY_FIVE_HOUR_REMAINING,
        ANTIGRAVITY_WEEKLY_REMAINING,
    );
    (0..count).map(|_| Ok(output(Some(0), &text))).collect()
}

pub(super) fn the_antigravity_request_runs_agy_usage_json_with_empty_input_and_stripped_environment()
 {
    let snapshot = [
        ("HOME", "/sentinel/home"),
        ("PATH", "/sentinel/bin"),
        ("GEMINI_API_BASE", "https://gemini.sentinel.example"),
        ("GOOGLE_CLOUD_PROJECT", "sentinel-project"),
        ("CLAUDE_TRACE", "1"),
        ("ANTHROPIC_BASE_URL", "https://anthropic.sentinel.example"),
        ("CODEX_HOME", "/sentinel/codex"),
        ("OPENAI_BASE_URL", "https://openai.sentinel.example"),
    ];
    let pools = [antigravity_pool("antigravity", None)];
    let asked = ask_with(
        &pools,
        &snapshot,
        KeyCase::Sensitive,
        antigravity_answered(1),
        1,
    );
    let document = asked.result.expect("the Antigravity pool is read");
    assert_eq!(received(&document), [ASKED_AT + 1]);
    assert_eq!(asked.started, [environment(&snapshot[..2])]);
    assert_eq!(asked.requests.len(), 1);
    let request = &asked.requests[0];
    let cli = crate::agent::bin::Invocation::named(crate::agent::antigravity::CLI);
    let spec = cli.spec(&[]).expect("the Antigravity program resolves");
    assert_eq!(spec.program, "agy");
    let command = &request.command;
    assert_eq!(command.program, spec.program);
    assert_eq!(antigravity::ARGUMENTS, ["usage", "--json"]);
    assert_eq!(command.args, ["usage", "--json"]);
    assert!(command.env.is_empty());
    assert!(command.stdin.is_empty());
    assert_eq!(command.stdin, b"");
    assert!(command.settings_file.is_none());
    assert_eq!(request.timeout, Duration::from_secs(20));
    assert_eq!(asked.markers, [None]);
    assert!(request.credential_profile.is_none());
    assert_eq!(request.agent, Some(AgentId::new(ANTIGRAVITY)));
    let target = crate::runner::ProbeTarget::Agent(AgentId::new(ANTIGRAVITY));
    let invocation = crate::runner::InvocationId::probe(target, 0).expect("a probe identity");
    assert_eq!(request.invocation, invocation);

    let lower = [
        ("HOME", "/sentinel/home"),
        ("PATH", "/sentinel/bin"),
        ("gemini_api_base", "https://gemini.sentinel.example"),
        ("google_cloud_project", "sentinel-project"),
    ];
    let asked = ask_with(
        &pools,
        &lower,
        KeyCase::Insensitive,
        antigravity_answered(1),
        1,
    );
    let document = asked.result.expect("the Antigravity pool is read");
    assert_eq!(received(&document), [ASKED_AT + 1]);
    assert_eq!(asked.started, [environment(&lower[..2])]);

    let asked = ask_with(
        &pools,
        &lower,
        KeyCase::Sensitive,
        antigravity_answered(1),
        1,
    );
    let document = asked.result.expect("the Antigravity pool is read");
    assert_eq!(received(&document), [ASKED_AT + 1]);
    assert_eq!(asked.started, [environment(&lower)]);
}

pub(super) fn two_default_antigravity_pools_share_one_agy_call_and_reading() {
    let pools = [
        antigravity_pool("first", None),
        antigravity_pool("second", None),
    ];
    let asked = ask_with(&pools, &[], KeyCase::Sensitive, antigravity_answered(2), 1);
    let document = asked.result.expect("both Antigravity pools are read");
    assert_eq!(asked.requests.len(), 1);
    assert_eq!(credential_profiles(&asked.requests), [None::<PathBuf>]);
    assert_eq!(received(&document), [ASKED_AT + 1; 2]);
    assert_eq!(document.pools[0].state, document.pools[1].state);
    let expected_read = state_of(
        ANTIGRAVITY,
        &output(
            Some(0),
            &antigravity_answer(
                ANTIGRAVITY_FIVE_HOUR_REMAINING,
                ANTIGRAVITY_WEEKLY_REMAINING,
            ),
        ),
        ASKED_AT + 1,
    );
    assert_eq!(document.pools[0].state, expected_read);
    assert_eq!(
        accounts(&document),
        [Some(Account::Default), Some(Account::Default)]
    );
    assert_eq!(printed(&document, "account"), json!(["default", "default"]));
}

pub(super) fn claude_codex_and_antigravity_default_accounts_are_three_separate_accounts() {
    let pools = [
        antigravity_pool("agy", None),
        codex_pool("codex", None),
        claude_pool("claude", None),
    ];
    let mut outcomes = answered(1);
    outcomes.extend(antigravity_answered(1));
    outcomes.extend(codex_answered(1));
    let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
    let document = asked.result.expect("all three default pools are read");
    assert_eq!(asked.requests.len(), 3);
    let agents: Vec<Option<AgentId>> = asked
        .requests
        .iter()
        .map(|request| request.agent.clone())
        .collect();
    let expected_agents = [ADAPTER_ID, ANTIGRAVITY, CODEX].map(|agent| Some(AgentId::new(agent)));
    assert_eq!(agents, expected_agents);
    let identity = |agent: &str, ordinal: u32| {
        let target = crate::runner::ProbeTarget::Agent(AgentId::new(agent));
        crate::runner::InvocationId::probe(target, ordinal).expect("a probe identity")
    };
    let identities: Vec<crate::runner::InvocationId> = asked
        .requests
        .iter()
        .map(|request| request.invocation.clone())
        .collect();
    assert_eq!(
        identities,
        [
            identity(ADAPTER_ID, 0),
            identity(ANTIGRAVITY, 0),
            identity(CODEX, 0),
        ]
    );
    assert_eq!(
        credential_profiles(&asked.requests),
        [None::<PathBuf>, None, None]
    );
    assert_eq!(asked.markers, [None, None, Some(codex::MARKER.to_vec())]);
    assert_eq!(accounts(&document), [Some(Account::Default); 3]);
    assert_eq!(
        received(&document),
        [ASKED_AT + 2, ASKED_AT + 3, ASKED_AT + 1]
    );

    let text = document.render_json().expect("the document prints");
    assert!(text.contains("\"used_percent\": 22.6,"), "{text}");
    assert!(text.contains("\"used_percent\": 61.26,"), "{text}");
    let value = parse(&text);
    assert_eq!(members(&value, "pool"), json!(["agy", "codex", "claude"]));
    let entry = &value["pools"][0];
    assert_eq!(entry["pool"], "agy");
    assert_eq!(entry["agent"], ANTIGRAVITY);
    assert_eq!(entry["account"], "default");
    assert_eq!(entry["state"], "read");
    assert_eq!(entry.get("reason"), Some(&json!(null)));
    assert_eq!(entry["received_at"], rfc3339_utc(ASKED_AT + 2));
    assert_eq!(entry.get("as_of"), Some(&json!(null)));
    assert_eq!(entry.get("age_seconds"), Some(&json!(null)));
    assert_eq!(entry["model_windows"], "read");
    let expected_windows = json!([
        {
            "window": "five_hour",
                "model": null,
            "state": "read",
            "used_percent": 22.6,
            "resets_at": rfc3339_utc(ASKED_AT + 3_600),
        },
        {
            "window": "week",
            "model": null,
            "state": "read",
            "used_percent": 61.26,
            "resets_at": rfc3339_utc(ASKED_AT + 604_800),
        },
        {
            "window": "five_hour",
                "model": "third_party",
            "state": "read",
            "used_percent": 0,
            "resets_at": null,
        },
        {
            "window": "week",
            "model": "third_party",
            "state": "read",
            "used_percent": 0,
            "resets_at": null,
        }
    ]);
    assert_eq!(entry["windows"], expected_windows);
    assert_eq!(entry["windows"][0]["used_percent"].as_u64(), None);
    assert_eq!(entry["windows"][0]["used_percent"].as_f64(), Some(22.6));
    assert_eq!(entry["windows"][1]["used_percent"].as_u64(), None);
    assert_eq!(entry["windows"][1]["used_percent"].as_f64(), Some(61.26));
    assert_eq!(entry["windows"][2]["used_percent"].as_u64(), Some(0));
    assert_eq!(entry["windows"][3]["used_percent"].as_u64(), Some(0));
}

pub(super) fn an_antigravity_pool_that_names_a_profile_is_not_asked() {
    let src = directory(&["src"]);
    let pools = [antigravity_pool("profiled", Some(src.as_str()))];
    let refused = PoolState::NotAsked(Reason::ProfileNotSupportedForAgent);
    let expected = [pool(
        "profiled",
        ANTIGRAVITY,
        Some(Account::Profile),
        refused,
    )];
    let none: &[(&str, &str)] = &[];
    let gemini_key: &[(&str, &str)] = &[("GEMINI_API_KEY", "set")];
    let google_key: &[(&str, &str)] = &[("GOOGLE_API_KEY", "set")];
    for keys in [none, gemini_key, google_key] {
        let asked = ask_with(&pools, keys, KeyCase::Sensitive, antigravity_answered(1), 1);
        let document = asked.result.expect("the read succeeds");
        assert_eq!(document.pools, expected, "{keys:?}");
        assert!(asked.started.is_empty(), "{keys:?}");
        assert!(asked.requests.is_empty(), "{keys:?}");
    }
}

pub(super) fn each_antigravity_stop_name_stops_antigravity_pools_empty_and_in_lower_case() {
    let pools = [antigravity_pool("antigravity", None)];
    let overridden = [pool(
        "antigravity",
        ANTIGRAVITY,
        Some(Account::Default),
        PoolState::NotAsked(Reason::OverrideVariableSet),
    )];
    for name in ["GEMINI_API_KEY", "GOOGLE_API_KEY"] {
        let lower = name.to_ascii_lowercase();
        for (key, value, case) in [
            (name, "set", KeyCase::Sensitive),
            (name, "", KeyCase::Sensitive),
            (lower.as_str(), "set", KeyCase::Insensitive),
            (lower.as_str(), "", KeyCase::Insensitive),
        ] {
            let variables = [(key, value)];
            let asked = ask_with(&pools, &variables, case, antigravity_answered(1), 1);
            let document = asked.result.expect("the read succeeds");
            let label = format!("{key}={value:?} under {case:?}");
            assert_eq!(document.pools, overridden, "{label}");
            assert!(asked.started.is_empty(), "{label}");
            assert!(asked.requests.is_empty(), "{label}");
        }
        let key = [(lower.as_str(), "set")];
        let asked = ask_with(&pools, &key, KeyCase::Sensitive, antigravity_answered(1), 1);
        let document = asked.result.expect("the Antigravity pool is read");
        assert_eq!(received(&document), [ASKED_AT + 1], "{lower}");
        assert_eq!(asked.started.len(), 1, "{lower}");
        assert_eq!(asked.requests.len(), 1, "{lower}");
    }
}

pub(super) fn antigravity_override_names_and_other_agents_override_names_are_isolated() {
    let pools = [
        claude_pool("claude", None),
        codex_pool("codex", None),
        antigravity_pool("antigravity", None),
    ];
    let request_agents = |requests: &[RunnerRequest]| -> Vec<Option<AgentId>> {
        requests
            .iter()
            .map(|request| request.agent.clone())
            .collect()
    };

    for name in ["GEMINI_API_KEY", "GOOGLE_API_KEY"] {
        let mut outcomes = answered(1);
        outcomes.extend(codex_answered(1));
        let asked = ask_with(&pools, &[(name, "set")], KeyCase::Sensitive, outcomes, 1);
        let document = asked.result.expect("the read succeeds");
        assert_eq!(
            printed(&document, "reason"),
            json!([null, null, "override-variable-set"]),
            "{name}"
        );
        assert_eq!(received_at(&document.pools[0]), ASKED_AT + 1, "{name}");
        assert_eq!(received_at(&document.pools[1]), ASKED_AT + 2, "{name}");
        assert_eq!(
            document.pools[2].state,
            PoolState::NotAsked(Reason::OverrideVariableSet),
            "{name}"
        );
        assert_eq!(
            request_agents(&asked.requests),
            [Some(AgentId::new(ADAPTER_ID)), Some(AgentId::new(CODEX))],
            "{name}"
        );
    }

    let mut outcomes = codex_answered(1);
    outcomes.extend(antigravity_answered(1));
    let asked = ask_with(
        &pools,
        &[("ANTHROPIC_API_KEY", "set")],
        KeyCase::Sensitive,
        outcomes,
        1,
    );
    let document = asked.result.expect("the read succeeds");
    assert_eq!(
        printed(&document, "reason"),
        json!(["override-variable-set", null, null])
    );
    assert_eq!(
        document.pools[0].state,
        PoolState::NotAsked(Reason::OverrideVariableSet)
    );
    assert_eq!(received_at(&document.pools[1]), ASKED_AT + 1);
    assert_eq!(received_at(&document.pools[2]), ASKED_AT + 2);
    assert_eq!(
        request_agents(&asked.requests),
        [Some(AgentId::new(CODEX)), Some(AgentId::new(ANTIGRAVITY))]
    );

    let mut outcomes = answered(1);
    outcomes.extend(antigravity_answered(1));
    let asked = ask_with(
        &pools,
        &[("OPENAI_API_KEY", "set")],
        KeyCase::Sensitive,
        outcomes,
        1,
    );
    let document = asked.result.expect("the read succeeds");
    assert_eq!(
        printed(&document, "reason"),
        json!([null, "override-variable-set", null])
    );
    assert_eq!(received_at(&document.pools[0]), ASKED_AT + 1);
    assert_eq!(
        document.pools[1].state,
        PoolState::NotAsked(Reason::OverrideVariableSet)
    );
    assert_eq!(received_at(&document.pools[2]), ASKED_AT + 2);
    assert_eq!(
        request_agents(&asked.requests),
        [
            Some(AgentId::new(ADAPTER_ID)),
            Some(AgentId::new(ANTIGRAVITY))
        ]
    );
}

pub(super) fn under_a_container_runner_antigravity_pools_are_not_asked() {
    let src = directory(&["src"]);
    let pools = [
        antigravity_pool("default", None),
        antigravity_pool("profiled", Some(src.as_str())),
    ];
    let not_asked = PoolState::NotAsked(Reason::RunnerIsContainer);
    let expected = [
        pool(
            "default",
            ANTIGRAVITY,
            Some(Account::Default),
            not_asked.clone(),
        ),
        pool("profiled", ANTIGRAVITY, Some(Account::Profile), not_asked),
    ];
    let none: &[(&str, &str)] = &[];
    let gemini_key: &[(&str, &str)] = &[("GEMINI_API_KEY", "set")];
    let google_key: &[(&str, &str)] = &[("GOOGLE_API_KEY", "set")];
    for keys in [none, gemini_key, google_key] {
        let asked = ask_under(
            RunnerKind::Container,
            &pools,
            keys,
            KeyCase::Sensitive,
            antigravity_answered(2),
            1,
        );
        let document = asked.result.expect("the read succeeds");
        assert_eq!(document.pools, expected, "{keys:?}");
        assert!(asked.started.is_empty(), "{keys:?}");
        assert!(asked.requests.is_empty(), "{keys:?}");
    }
}
