#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use serde_json::json;

use super::harness::{
    CODEX, answer, answered, ask_under, ask_with, claude_pool, codex_answer, codex_answered,
    codex_pool, credential_profiles, directory, environment, output, pool, printed, profiled,
    received, received_at, states, under,
};
use super::*;
use crate::agent::claude::ADAPTER_ID;
use crate::runner::{AgentId, RunnerError};

pub(super) fn an_unresolved_codex_start_names_codex() {
    let name = "codex-window";
    let pools = [codex_pool(name, None)];
    let target = crate::runner::ProbeTarget::Agent(AgentId::new(CODEX));
    let invocation = crate::runner::InvocationId::probe(target, 0);
    let invocation = invocation.expect("a probe identity");
    let source = UpstrokeError::Refused {
        message: String::from("the runner could not tell whether the CLI ended"),
    };
    let undecided = RunnerError::new(&invocation, ProcessFate::Unresolved, source);
    let outcomes = vec![Err(undecided)];
    let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
    assert_eq!(asked.requests.len(), 1);
    let refused = asked.result.expect_err("the read is refused");
    assert!(matches!(refused, UpstrokeError::Refused { .. }));
    let shown = serde_json::Value::String(String::from(name)).to_string();
    assert_eq!(shown, r#""codex-window""#);
    let expected = format!(
        "the window reader started Codex for pool {shown} and could not establish \
         that every process of that start has ended; one may still be running. No \
         document was printed"
    );
    let message = refused.to_string();
    assert_eq!(message, expected);
    assert!(!message.contains("Claude Code"), "{message}");
}

pub(super) fn a_codex_pool_is_asked_once_under_the_inherited_codex_home_or_none() {
    let pools = [codex_pool("first", None), codex_pool("second", None)];
    let docs = directory(&["docs"]);
    let home = [("CODEX_HOME", docs.as_str())];
    let asked = ask_with(&pools, &home, KeyCase::Sensitive, codex_answered(2), 1);
    let document = asked.result.expect("both pools are read");
    assert_eq!(credential_profiles(&asked.requests), under(&["docs"]));
    assert_eq!(received(&document), [ASKED_AT + 1; 2]);
    assert_eq!(document.pools[0].state, document.pools[1].state);
    let asked = ask_with(&pools, &[], KeyCase::Sensitive, codex_answered(2), 1);
    let document = asked.result.expect("both pools are read");
    assert_eq!(credential_profiles(&asked.requests), [None::<PathBuf>]);
    assert_eq!(received(&document), [ASKED_AT + 1; 2]);
    let expected = json!(["default", "default"]);
    assert_eq!(printed(&document, "account"), expected);
}

pub(super) fn claudes_and_codexs_default_accounts_are_two_accounts() {
    let pools = [claude_pool("claude", None), codex_pool("codex", None)];
    let mut outcomes = answered(1);
    outcomes.extend(codex_answered(1));
    let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
    let document = asked.result.expect("both pools are read");
    assert_eq!(received(&document), [ASKED_AT + 1, ASKED_AT + 2]);
    let agents: Vec<Option<AgentId>> = asked
        .requests
        .iter()
        .map(|request| request.agent.clone())
        .collect();
    let expected = [ADAPTER_ID, CODEX].map(|agent| Some(AgentId::new(agent)));
    assert_eq!(agents, expected);
    let expected = [None::<PathBuf>, None];
    assert_eq!(credential_profiles(&asked.requests), expected);
}

pub(super) fn a_codex_pool_that_names_a_profile_is_not_asked() {
    let src = directory(&["src"]);
    let pools = [codex_pool("profiled", Some(src.as_str()))];
    let refused = PoolState::NotAsked(Reason::ProfileNotSupportedForAgent);
    let expected = [pool("profiled", CODEX, Some(Account::Profile), refused)];
    let none: &[(&str, &str)] = &[];
    let key: &[(&str, &str)] = &[("CODEX_API_KEY", "set")];
    for keys in [none, key] {
        let asked = ask_with(&pools, keys, KeyCase::Sensitive, codex_answered(1), 1);
        let document = asked.result.expect("the read succeeds");
        assert_eq!(document.pools, expected, "{keys:?}");
        assert!(asked.started.is_empty(), "{keys:?}");
        assert!(asked.requests.is_empty(), "{keys:?}");
    }
}

pub(super) fn a_codex_pool_is_not_asked_under_a_container_runner_or_a_relative_codex_home() {
    let lone = [codex_pool("codex", None)];
    let container = RunnerKind::Container;
    let outcomes = codex_answered(1);
    let asked = ask_under(container, &lone, &[], KeyCase::Sensitive, outcomes, 1);
    let document = asked.result.expect("the read succeeds");
    let expected = json!(["runner-is-container"]);
    assert_eq!(printed(&document, "reason"), expected);
    assert!(asked.started.is_empty());
    assert!(asked.requests.is_empty());
    let pools = [claude_pool("claude", None), codex_pool("codex", None)];
    for home in ["relative-home", ""] {
        let mut outcomes = answered(1);
        outcomes.extend(codex_answered(1));
        let variables = [("CODEX_HOME", home)];
        let asked = ask_with(&pools, &variables, KeyCase::Sensitive, outcomes, 1);
        let document = asked.result.expect("the read succeeds");
        let expected = json!([null, "profile-not-absolute"]);
        assert_eq!(printed(&document, "reason"), expected, "{home:?}");
        assert_eq!(received_at(&document.pools[0]), ASKED_AT + 1, "{home:?}");
        assert_eq!(asked.requests.len(), 1, "{home:?}");
    }
}

pub(super) fn each_agents_override_names_stop_its_own_pools_only() {
    let pools = [claude_pool("claude", None), codex_pool("codex", None)];
    let key = [("ANTHROPIC_API_KEY", "set")];
    let asked = ask_with(&pools, &key, KeyCase::Sensitive, codex_answered(1), 1);
    let document = asked.result.expect("the read succeeds");
    let expected = json!(["override-variable-set", null]);
    assert_eq!(printed(&document, "reason"), expected);
    assert_eq!(received_at(&document.pools[1]), ASKED_AT + 1);
    assert_eq!(asked.requests.len(), 1);
    let key = [("CODEX_ACCESS_TOKEN", "set")];
    let asked = ask_with(&pools, &key, KeyCase::Sensitive, answered(1), 1);
    let document = asked.result.expect("the read succeeds");
    let expected = json!([null, "override-variable-set"]);
    assert_eq!(printed(&document, "reason"), expected);
    assert_eq!(received_at(&document.pools[0]), ASKED_AT + 1);
    assert_eq!(asked.requests.len(), 1);
}

pub(super) fn each_codex_stop_name_stops_codex_pools_alone_empty_and_in_lower_case() {
    let pools = [codex_pool("codex", None)];
    let overridden = [PoolState::NotAsked(Reason::OverrideVariableSet)];
    for name in ["CODEX_API_KEY", "OPENAI_API_KEY", "CODEX_ACCESS_TOKEN"] {
        let lower = name.to_ascii_lowercase();
        for (key, value, case) in [
            (name, "set", KeyCase::Sensitive),
            (name, "", KeyCase::Sensitive),
            (lower.as_str(), "set", KeyCase::Insensitive),
        ] {
            let variables = [(key, value)];
            let asked = ask_with(&pools, &variables, case, codex_answered(1), 1);
            let document = asked.result.expect("the read succeeds");
            let label = format!("{key}={value:?} under {case:?}");
            assert_eq!(states(&document), overridden, "{label}");
            assert!(asked.started.is_empty(), "{label}");
            assert!(asked.requests.is_empty(), "{label}");
        }
        let key = [(lower.as_str(), "set")];
        let asked = ask_with(&pools, &key, KeyCase::Sensitive, codex_answered(1), 1);
        let document = asked.result.expect("the pool is read");
        assert_eq!(received(&document), [ASKED_AT + 1], "{lower}");
        assert_eq!(asked.requests.len(), 1, "{lower}");
    }
}

pub(super) fn the_runner_is_built_once_on_the_snapshot_less_the_six_prefixes() {
    let docs = directory(&["docs"]);
    let snapshot = [
        ("PATH", "/sentinel/bin"),
        ("CODEX_HOME", docs.as_str()),
        ("CODEX_SANDBOX", "seatbelt"),
        ("OPENAI_BASE_URL", "https://sentinel.example"),
        ("CLAUDE_TRACE", "1"),
        ("ANTHROPIC_BASE_URL", "https://sentinel.example"),
        ("GEMINI_TRACE", "1"),
        ("GOOGLE_CLOUD_PROJECT", "sentinel"),
    ];
    let pools = [claude_pool("claude", None), codex_pool("codex", None)];
    let mut outcomes = answered(1);
    outcomes.extend(codex_answered(1));
    let asked = ask_with(&pools, &snapshot, KeyCase::Sensitive, outcomes, 1);
    let document = asked.result.expect("both pools are read");
    assert_eq!(received(&document), [ASKED_AT + 1, ASKED_AT + 2]);
    assert_eq!(asked.started, [environment(&snapshot[..1])]);
    let expected = [None, Some(PathBuf::from(docs.as_str()))];
    assert_eq!(credential_profiles(&asked.requests), expected);
}

pub(super) fn the_codex_request_is_the_adapters_program_three_fixed_lines_and_a_held_input() {
    let docs = directory(&["docs"]);
    let home = [("CODEX_HOME", docs.as_str())];
    let pools = [codex_pool("codex", None)];
    let asked = ask_with(&pools, &home, KeyCase::Sensitive, codex_answered(1), 1);
    let document = asked.result.expect("the pool is read");
    assert_eq!(received(&document), [ASKED_AT + 1]);
    assert_eq!(asked.requests.len(), 1);
    let request = &asked.requests[0];
    let cli = crate::agent::bin::Invocation::named(crate::agent::codex::CLI);
    let spec = cli.spec(&[]).expect("the program resolves");
    let command = &request.command;
    assert_eq!(command.program, spec.program);
    assert_eq!(command.args, ["app-server"]);
    assert!(command.env.is_empty());
    assert!(command.settings_file.is_none());
    assert_eq!(request.timeout, Duration::from_secs(20));
    assert_eq!(credential_profiles(&asked.requests), under(&["docs"]));
    let target = crate::runner::ProbeTarget::Agent(AgentId::new(CODEX));
    let invocation = crate::runner::InvocationId::probe(target, 0);
    assert_eq!(request.invocation, invocation.expect("a probe identity"));
    let hello = concat!(
        r#"{"id":"upstroke-windows-hello","method":"initialize","params":"#,
        r#"{"clientInfo":{"name":"upstroke","title":null,"version":""#,
        env!("CARGO_PKG_VERSION"),
        r#""},"capabilities":null}}"#,
    );
    let initialized = r#"{"method":"initialized"}"#;
    let rate_limits = concat!(
        r#"{"id":"upstroke-windows-read","method":"account/rateLimits/read","#,
        r#""params":{"excludeResetCreditDetails":true}}"#,
    );
    let whole = format!("{hello}\n{initialized}\n{rate_limits}\n");
    assert_eq!(command.stdin, whole.as_bytes());
    let text = std::str::from_utf8(&command.stdin);
    let text = text.expect("the input is UTF-8");
    let body = text.strip_suffix('\n');
    let body = body.expect("the input ends with a line feed");
    let sent: Vec<&str> = body.split('\n').collect();
    assert_eq!(sent, [hello, initialized, rate_limits]);
    for line in sent {
        let value: serde_json::Value = serde_json::from_str(line).expect("the line is JSON");
        assert!(value.is_object(), "{value}");
    }
    let marker: &[u8] = br#""id":"upstroke-windows-read""#;
    assert_eq!(marker.len(), 28);
    assert_eq!(asked.markers, [Some(marker.to_vec())]);
}

pub(super) fn a_claude_code_request_holds_no_input() {
    let pools = [claude_pool("claude", None), codex_pool("codex", None)];
    let mut outcomes = answered(1);
    outcomes.extend(codex_answered(1));
    let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
    let document = asked.result.expect("both pools are read");
    assert_eq!(received(&document), [ASKED_AT + 1, ASKED_AT + 2]);
    let agents: Vec<Option<AgentId>> = asked
        .requests
        .iter()
        .map(|request| request.agent.clone())
        .collect();
    let expected = [ADAPTER_ID, CODEX].map(|agent| Some(AgentId::new(agent)));
    assert_eq!(agents, expected);
    assert_eq!(asked.markers, [None, Some(codex::MARKER.to_vec())]);
}

pub(super) fn claude_accounts_are_asked_before_codexs_and_each_agent_numbers_its_own() {
    let mut pools = vec![codex_pool("codex", None)];
    pools.extend(profiled(&["src", "docs"]));
    let mut outcomes = answered(2);
    outcomes.extend(codex_answered(1));
    let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
    let agents: Vec<Option<AgentId>> = asked
        .requests
        .iter()
        .map(|request| request.agent.clone())
        .collect();
    let claude = Some(AgentId::new(ADAPTER_ID));
    let codex = Some(AgentId::new(CODEX));
    assert_eq!(agents, [claude.clone(), claude, codex]);
    let identity = |agent: &str, ordinal: u32| {
        let target = crate::runner::ProbeTarget::Agent(AgentId::new(agent));
        let invocation = crate::runner::InvocationId::probe(target, ordinal);
        invocation.expect("a probe identity")
    };
    let identities: Vec<crate::runner::InvocationId> = asked
        .requests
        .iter()
        .map(|request| request.invocation.clone())
        .collect();
    let expected = [
        identity(ADAPTER_ID, 0),
        identity(ADAPTER_ID, 1),
        identity(CODEX, 0),
    ];
    assert_eq!(identities, expected);
    let document = asked.result.expect("the three pools are read");
    let expected = json!(["codex", "pool-0", "pool-1"]);
    assert_eq!(printed(&document, "pool"), expected);
    let expected = [ASKED_AT + 3, ASKED_AT + 1, ASKED_AT + 2];
    assert_eq!(received(&document), expected);
    let codex_read = output(Some(0), &codex_answer(40));
    let claude_read = output(Some(0), &answer(ASKED_AT));
    let expected = [
        state_of(CODEX, &codex_read, ASKED_AT + 3),
        state_of(ADAPTER_ID, &claude_read, ASKED_AT + 1),
        state_of(ADAPTER_ID, &claude_read, ASKED_AT + 2),
    ];
    assert_eq!(states(&document), expected);
}

pub(super) fn sixteen_claude_accounts_are_asked_with_a_codex_pool_first_or_last() {
    let too_many = PoolState::NotAsked(Reason::TooManyAccounts);
    let times: Vec<u64> = (1..=16).map(|step| ASKED_AT + step).collect();
    for codex_first in [true, false] {
        let mut parts = vec!["src"];
        let mut pools = Vec::new();
        for index in 0..17 {
            let name = format!("pool-{index}");
            let profile = directory(&parts);
            pools.push(claude_pool(&name, Some(profile.as_str())));
            parts.extend(["..", "src"]);
        }
        let codex = codex_pool("codex", None);
        let (codex_at, claude_at) = if codex_first {
            pools.insert(0, codex);
            (0, 1)
        } else {
            pools.push(codex);
            (17, 0)
        };
        let mut outcomes = answered(16);
        outcomes.extend(codex_answered(1));
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
        let label = format!("the Codex pool first: {codex_first}");
        assert_eq!(asked.requests.len(), 17, "{label}");
        let agents: Vec<Option<AgentId>> = asked
            .requests
            .iter()
            .map(|request| request.agent.clone())
            .collect();
        let mut expected = vec![Some(AgentId::new(ADAPTER_ID)); 16];
        expected.push(Some(AgentId::new(CODEX)));
        assert_eq!(agents, expected, "{label}");
        let document = asked.result.expect("the read succeeds");
        let claude = &document.pools[claude_at..claude_at + 17];
        let sixteen: Vec<u64> = claude[..16].iter().map(received_at).collect();
        assert_eq!(sixteen, times, "{label}");
        assert_eq!(claude[16].account, Some(Account::Profile), "{label}");
        assert_eq!(claude[16].state, too_many, "{label}");
        let codex = &document.pools[codex_at];
        assert_eq!(codex.agent, CODEX, "{label}");
        assert_eq!(received_at(codex), ASKED_AT + 17, "{label}");
    }
}
