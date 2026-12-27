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

#[test]
fn every_adapter_rejects_reserved_permission_flags_in_extra_args() {
    use crate::ir::{PermissionMode, WorkerProfile};
    use std::path::PathBuf;

    let cases: &[(&str, &[&str])] = &[
        ("claude-code", &["--dangerously-skip-permissions"]),
        ("claude-code", &["--permission-mode=bypassPermissions"]),
        ("claude-code", &["--settings=/tmp/evil.json"]),
        ("claude-code", &["--allowedTools=Bash(*)"]),
        ("claude-code", &["-pother"]),
        ("codex", &["--dangerously-bypass-approvals-and-sandbox"]),
        ("codex", &["--approve-for-me"]),
        ("codex", &["--sandbox=danger-full-access"]),
        ("codex", &["-sread-only"]),
        ("codex", &["--profile=unsafe"]),
        ("codex", &["-punsafe"]),
        ("codex", &["-c", "skills.include_instructions=true"]),
        ("codex", &["--config=skills.include_instructions=true"]),
        ("codex", &["-cskills.include_instructions=true"]),
        ("codex", &["-c", r#""skills".include_instructions=true"#]),
        ("codex", &["-c", r#"approval_policy="on-request""#]),
        (
            "codex",
            &["-c", r#"projects."/tmp/ws".trust_level="trusted""#],
        ),
        ("codex", &["-c", r#"sandbox_mode="danger-full-access""#]),
        ("codex", &["-c", "model_reasoning_effort=low"]),
        ("codex", &["-c"]),
        ("codex", &["-c", "not-an-assignment"]),
        ("copilot", &["--yolo"]),
        ("copilot", &["--allow-all-tools"]),
        ("copilot", &["--allow-tool=shell(*)"]),
        ("copilot", &["--allow-url=https://example.com"]),
        ("copilot", &["--allow-url", "https://example.com"]),
        ("copilot", &["-p", "different task"]),
        ("copilot", &["--prompt=different task"]),
        ("copilot", &["-pdifferent"]),
        ("antigravity", &["--dangerously-skip-permissions"]),
        ("antigravity", &["--settings={}"]),
    ];
    for (agent_id, bad_args) in cases {
        let adapter = by_id(agent_id).expect("adapter exists");
        let permissions = if *agent_id == "codex" {
            PermissionMode::ReadOnly
        } else {
            PermissionMode::Edit
        };
        let run = TaskRun {
            workspace: PathBuf::from("/tmp/ws"),
            prompt: "task".to_owned(),
            profile: WorkerProfile {
                name: "test-profile".to_owned(),
                agent: (*agent_id).to_owned(),
                model: "test-model".to_owned(),
                effort: None,
                pool: "test-pool".to_owned(),
                permissions,
                max_turns: None,
                extra_args: bad_args.iter().map(|s| (*s).to_owned()).collect(),
            },
            resume_session: None,
            gate_cmds: Vec::new(),
            settings_path: None,
        };
        let err = adapter
            .build(&run)
            .expect_err("reserved flag or config override in extra_args must be refused");
        assert!(
            matches!(err, UpstrokeError::Refused { .. }),
            "{agent_id} + {bad_args:?}: expected Refused, got {err:?}"
        );
        assert!(
            err.to_string().contains("extra_args"),
            "{agent_id} + {bad_args:?}: refusal must come from extra_args validation, got: {err}"
        );
    }

    // Unrelated profile settings still pass through cleanly.
    let allowed: &[(&str, &[&str])] = &[
        ("codex", &["-c", r#"model_verbosity="low""#]),
        ("codex", &["-c", "model_verbosity=low"]),
        ("copilot", &["--add-dir=/srv/shared"]),
        ("claude-code", &["--verbose"]),
    ];
    for (agent_id, good_args) in allowed {
        let adapter = by_id(agent_id).expect("adapter exists");
        let permissions = if *agent_id == "codex" {
            PermissionMode::ReadOnly
        } else {
            PermissionMode::Edit
        };
        let run = TaskRun {
            workspace: PathBuf::from("/tmp/ws"),
            prompt: "task".to_owned(),
            profile: WorkerProfile {
                name: "test-profile".to_owned(),
                agent: (*agent_id).to_owned(),
                model: "test-model".to_owned(),
                effort: None,
                pool: "test-pool".to_owned(),
                permissions,
                max_turns: None,
                extra_args: good_args.iter().map(|s| (*s).to_owned()).collect(),
            },
            resume_session: None,
            gate_cmds: Vec::new(),
            settings_path: None,
        };
        adapter
            .build(&run)
            .unwrap_or_else(|err| panic!("{agent_id} + {good_args:?} should be allowed: {err}"));
    }
}

#[test]
fn agent_adapters_do_not_import_concrete_runners_in_production() {
    let sources: &[(&str, &str)] = &[
        ("src/agent/adapter.rs", include_str!("../adapter.rs")),
        ("src/agent/claude.rs", include_str!("../claude.rs")),
        ("src/agent/codex.rs", include_str!("../codex.rs")),
        ("src/agent/copilot.rs", include_str!("../copilot.rs")),
        (
            "src/agent/antigravity.rs",
            include_str!("../antigravity.rs"),
        ),
        ("src/agent/bin.rs", include_str!("../bin.rs")),
    ];
    for (name, source) in sources {
        let prod = crate::effects::production_code(source);
        assert!(
            !prod.contains("runner::container") && !prod.contains("runner::host"),
            "{name} production code must depend only on runner::contract, not concrete runners"
        );
    }
}

#[cfg(test)]
mod rate_limits;
