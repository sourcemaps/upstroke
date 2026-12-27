use super::*;

#[test]
fn registry_resolves_every_shipped_adapter() {
    assert!(by_id("claude-code").is_some());
    assert!(by_id("copilot").is_some());
    assert!(by_id("codex").is_some());
    assert!(by_id("antigravity").is_some());
    assert!(by_id("aider").is_none(), "aider arrives in v0.2");
}

fn a_successful_answer_from(id: &str) -> String {
    match id {
        "claude-code" => {
            r#"{"session_id":"s-1","total_cost_usd":0.5,"result":"done","subtype":"success"}"#
                .to_owned()
        }
        "copilot" => "done".to_owned(),
        "codex" => [
            r#"{"type":"thread.started","thread_id":"th-1"}"#,
            r#"{"type":"item.completed","item":{"type":"agent_message","text":"done"}}"#,
            r#"{"type":"turn.completed","usage":{"input_tokens":11,"output_tokens":7}}"#,
        ]
        .join("\n"),
        "antigravity" => [
            r#"{"event":"init","conversation_id":"c-1"}"#,
            r#"{"event":"result","result":{"status":"SUCCESS","response":"done"}}"#,
        ]
        .join("\n"),
        other => panic!("an adapter shipped without an answer shape here: {other}"),
    }
}

#[test]
fn every_adapter_maps_every_supervision_result_the_same_way() {
    use crate::ir::OutcomeStatus;

    type SupervisionCell = (
        &'static str,
        Option<i32>,
        bool,
        bool,
        OutcomeStatus,
        &'static str,
    );
    const GRID: &[SupervisionCell] = &[
        (
            "clean success",
            Some(0),
            false,
            false,
            OutcomeStatus::Completed,
            "done",
        ),
        (
            "output-limited although it exited 0",
            Some(0),
            false,
            true,
            OutcomeStatus::AgentError,
            "output limit",
        ),
        (
            "output-limited and terminated",
            None,
            false,
            true,
            OutcomeStatus::AgentError,
            "output limit",
        ),
        (
            "timed out although it exited 0",
            Some(0),
            true,
            false,
            OutcomeStatus::Timeout,
            "wall-clock timeout",
        ),
        (
            "timed out and terminated",
            None,
            true,
            false,
            OutcomeStatus::Timeout,
            "wall-clock timeout",
        ),
        (
            "an ordinary non-zero exit",
            Some(1),
            false,
            false,
            OutcomeStatus::AgentError,
            "",
        ),
    ];

    let mut statuses: Vec<OutcomeStatus> = Vec::new();
    let mut cells = 0_usize;
    for adapter in ADAPTERS {
        let stdout = a_successful_answer_from(adapter.id());
        for (name, code, timed_out, output_limited, expected, must_carry) in GRID {
            let out = ProcessOutput {
                code: *code,
                stdout: stdout.clone(),
                stderr: String::new(),
                duration: Duration::from_millis(9),
                timed_out: *timed_out,
                output_limited: *output_limited,
            };
            let cell = format!("{}/{name}", adapter.id());
            let outcome = adapter
                .parse(&out)
                .unwrap_or_else(|error| panic!("{cell}: parse: {error}"));
            assert_eq!(outcome.status, *expected, "{cell}: wrong status");
            if !must_carry.is_empty() {
                let detail = outcome.detail.clone().unwrap_or_default();
                assert!(
                    detail.contains(must_carry),
                    "{cell}: the detail must say why (`{must_carry}`): {detail:?}"
                );
            }
            assert_eq!(outcome.duration, out.duration, "{cell}: duration");
            if !statuses.contains(expected) {
                statuses.push(*expected);
            }
            cells += 1;
        }
    }

    assert_eq!(GRID.len(), 6, "six supervision shapes");
    assert_eq!(cells, 24, "every shipped adapter crossed with every shape");
    assert_eq!(
        statuses.len(),
        3,
        "Completed, AgentError and Timeout are three distinct answers: {statuses:?}"
    );
    assert_ne!(OutcomeStatus::Timeout, OutcomeStatus::AgentError);
}

#[test]
fn an_agent_probe_request_is_slotted_names_its_agent_and_carries_the_probe_identity() {
    use std::path::Path;

    let request = probe_request(
        "claude-code",
        CommandSpec::new("claude").arg("--version"),
        0,
        Duration::from_secs(60),
    )
    .expect("a shipped adapter id survives an invocation identity");

    assert_eq!(
        request.role,
        ExecutionRole::Probe(ProbeTarget::Agent(AgentId::new("claude-code")))
    );
    assert!(
        request.role.is_slotted(),
        "INV-18: an agent probe is slotted"
    );
    assert_eq!(request.agent, Some(AgentId::new("claude-code")));
    assert_eq!(request.invocation.render(), "p.agent-claude-code.o0");
    assert_eq!(
        request.invocation.probe_target(),
        Some(&ProbeTarget::Agent(AgentId::new("claude-code")))
    );
    assert_eq!(request.command.program, "claude");
    assert_eq!(request.workspace, probe_workspace());
    assert!(
        request.workspace.is_absolute() || request.workspace == Path::new("."),
        "the runner is given an absolute directory unless the cwd is gone"
    );

    assert_ne!(request.invocation.render(), "p.shell.o0");
    assert!(
        !ExecutionRole::Probe(ProbeTarget::Shell).is_slotted(),
        "and the shell probe, which this is not, is the non-slotted one"
    );

    let ids: std::collections::BTreeSet<String> = ADAPTERS
        .iter()
        .map(|adapter| {
            probe_request(
                adapter.id(),
                CommandSpec::new("x"),
                0,
                Duration::from_secs(1),
            )
            .expect("shipped adapter id")
            .invocation
            .render()
        })
        .collect();
    assert_eq!(ids.len(), ADAPTERS.len());
    assert_eq!(ids.len(), 4, "claude-code, copilot, codex, antigravity");

    let ordinals: std::collections::BTreeSet<String> = (0..4)
        .map(|ordinal| {
            probe_request(
                "codex",
                CommandSpec::new("codex"),
                ordinal,
                Duration::from_secs(1),
            )
            .expect("shipped adapter id")
            .invocation
            .render()
        })
        .collect();
    assert_eq!(ordinals.len(), 4);
}

#[test]
fn a_probe_request_refuses_an_agent_id_that_would_not_survive_a_container_name() {
    for id in ["claude.code", "clau de", "", "codex/../etc"] {
        assert!(
            probe_request(id, CommandSpec::new("x"), 0, Duration::from_secs(1)).is_err(),
            "`{id}` must not become an invocation identity"
        );
    }
    for id in ["claude-code", "copilot", "codex", "antigravity", "aider_2"] {
        assert!(
            probe_request(id, CommandSpec::new("x"), 0, Duration::from_secs(1)).is_ok(),
            "`{id}` is a legal agent id"
        );
    }
}

#[test]
fn effort_help_is_scoped_to_the_effort_option_and_requires_every_level() {
    let claude = "  --effort <level>  Effort level (low, medium, high, xhigh, max)\n\
                  --model <model>   Model to use\n";
    assert_eq!(missing_effort_levels(claude), []);

    let copilot = "  --effort, --reasoning-effort <level>  Reasoning effort \
                   (choices: \"none\", \"minimal\", \"low\", \"medium\", \"high\", \
                   \"xhigh\", \"max\")\n  --model <model>  Model\n";
    assert_eq!(missing_effort_levels(copilot), []);

    let narrower = "  --effort <level>  Effort level (low, medium, high)\n\
                     --other <value>  xhigh and max appear outside the option\n";
    assert_eq!(
        missing_effort_levels(narrower),
        [Effort::XHigh, Effort::Max],
        "another option cannot supply missing effort choices"
    );
}

#[test]
fn short_flags_are_not_inferred_from_longer_names() {
    assert!(advertises_flag("-p, --print", "-p"));
    assert!(!advertises_flag("--permission-mode", "-p"));
    assert!(!advertises_flag("--settings --share --stdio", "-s"));
    assert!(advertises_flag("-c, --config <key=value>", "--config"));
    assert!(!advertises_flag("--configuration <path>", "--config"));
}

fn codex_listing(models: Option<Vec<ListedModel>>) -> Caps {
    Caps {
        version: "0.147.0".to_owned(),
        json_output: true,
        session_resume: true,
        cost_reporting: false,
        read_only_mode: true,
        acp: false,
        model_list: true,
        models,
    }
}

fn listed(name: &str, efforts: &[Effort], retirement_at: Option<&str>) -> ListedModel {
    ListedModel {
        name: name.to_owned(),
        efforts: efforts.to_vec(),
        retirement_at: retirement_at.map(str::to_owned),
    }
}

/// `2026-12-01T00:00:00Z`.
const NOW: u64 = 1_796_083_200;

#[test]
fn a_binding_is_checked_by_its_exact_model_name() {
    let caps = codex_listing(Some(vec![
        listed("gpt-5.4", &Effort::ALL, None),
        listed("gpt-6.2-sol", &Effort::ALL, None),
    ]));
    let check = |model: &str| check_binding("codex", Some(&caps), model, Effort::High, NOW);

    for model in ["gpt-5.4", "gpt-6.2-sol"] {
        assert_eq!(check(model), Ok(()), "{model}");
    }
    for model in [
        "gpt-6.2",
        "gpt-6.2-sol-preview",
        "gpt-5.4-mini",
        "GPT-5.4",
        "",
    ] {
        assert_eq!(
            check(model),
            Err(format!("codex 0.147.0 does not list model `{model}`"))
        );
    }
}

#[test]
fn a_binding_is_checked_at_its_own_effort() {
    for (missing, level) in [
        (Effort::Low, "low"),
        (Effort::Medium, "medium"),
        (Effort::High, "high"),
        (Effort::XHigh, "xhigh"),
        (Effort::Max, "max"),
    ] {
        let others: Vec<Effort> = Effort::ALL
            .into_iter()
            .filter(|effort| *effort != missing)
            .collect();
        let whole = listed("gpt-5.4", &Effort::ALL, None);
        let narrower = listed("gpt-5.4", &others, None);
        for models in [
            vec![narrower.clone()],
            vec![whole.clone(), narrower.clone()],
            vec![narrower, whole],
        ] {
            let caps = codex_listing(Some(models));
            let check = |effort| check_binding("codex", Some(&caps), "gpt-5.4", effort, NOW);
            assert_eq!(
                check(missing),
                Err(format!(
                    "codex 0.147.0 lists model `gpt-5.4` without the effort level `{level}`"
                ))
            );
            for effort in &others {
                assert_eq!(check(*effort), Ok(()), "{effort} without {level}");
            }
        }
    }
}

#[test]
fn a_model_counts_as_retired_from_its_time_on() {
    let check = |models: Vec<ListedModel>, now_unix: u64| {
        let caps = codex_listing(Some(models));
        check_binding("codex", Some(&caps), "gpt-5.4", Effort::High, now_unix)
    };
    let retired = |printed: &str| Err::<(), _>(format!("model `gpt-5.4` was retired on {printed}"));

    for printed in [
        "2026-12-01T00:00:00Z",
        "2026-12-01T02:00:00+02:00",
        "2026-11-30T19:00:00-05:00",
    ] {
        let model = || listed("gpt-5.4", &Effort::ALL, Some(printed));
        let current = || listed("gpt-5.4", &Effort::ALL, None);
        let without_the_effort = || listed("gpt-5.4", &[], Some(printed));
        assert_eq!(check(vec![model()], NOW - 1), Ok(()), "{printed}");
        assert_eq!(check(vec![model()], NOW), retired(printed));
        assert_eq!(check(vec![model()], NOW + 1), retired(printed));

        assert_eq!(check(vec![current(), model()], NOW - 1), Ok(()));
        assert_eq!(check(vec![current(), model()], NOW), retired(printed));
        assert_eq!(check(vec![model(), current()], NOW), retired(printed));
        assert_eq!(
            check(vec![without_the_effort()], NOW),
            retired(printed),
            "the retirement is named before the missing effort"
        );
    }

    for no_evidence in [
        None,
        Some(""),
        Some("soon"),
        Some("2026-12-01"),
        Some("2026-13-01T00:00:00Z"),
    ] {
        assert_eq!(
            check(vec![listed("gpt-5.4", &Effort::ALL, no_evidence)], u64::MAX),
            Ok(()),
            "{no_evidence:?}"
        );
    }
}

#[test]
fn missing_evidence_refuses_a_codex_binding_and_no_other_agents() {
    let with_a_list = codex_listing(Some(vec![listed("gpt-5.4", &Effort::ALL, None)]));
    let written = serde_json::to_string(&with_a_list).expect("caps serialize");
    assert!(!written.contains("gpt-5.4"), "{written}");
    let read_back: Caps = serde_json::from_str(&written).expect("caps without a list read back");
    assert_eq!(read_back, codex_listing(None));

    let check =
        |agent: &str, caps: Option<&Caps>| check_binding(agent, caps, "gpt-5.4", Effort::Low, NOW);
    assert_eq!(check("codex", Some(&with_a_list)), Ok(()));
    for caps in [None, Some(&read_back)] {
        assert_eq!(
            check("codex", caps),
            Err("the Codex CLI reported no model list".to_owned()),
            "{caps:?}"
        );
    }

    let lists_nothing = codex_listing(Some(Vec::new()));
    assert_eq!(
        check("codex", Some(&lists_nothing)),
        Err("codex 0.147.0 does not list model `gpt-5.4`".to_owned()),
        "an empty list is a list"
    );
    for agent in ["claude-code", "copilot", "antigravity"] {
        for caps in [None, Some(&read_back), Some(&lists_nothing)] {
            assert_eq!(check(agent, caps), Ok(()), "{agent}: {caps:?}");
        }
    }
}

#[cfg(test)]
mod rate_limits;
