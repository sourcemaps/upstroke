#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use clap::CommandFactory;

use super::super::*;
use super::DISPATCH;

#[test]
fn cli_help_lists_every_command_description() {
    let descriptions = [
        (
            "connect",
            "Discover installed agent CLIs and write ~/.upstroke/pools.toml",
        ),
        (
            "capacity",
            "Show every pool: remaining estimate, resets, and what each strategy would do",
        ),
        (
            "validate",
            "Parse a plan, resolve routing, and print the task table (no execution)",
        ),
        (
            "run",
            "Execute a plan in isolated git worktrees: run branch, agent per task, verified merge",
        ),
        (
            "resume",
            "Continue a run that was interrupted, parked, or stopped at its budget",
        ),
        (
            "status",
            "Show a run: what happened, what it cost, and what it is waiting for",
        ),
        (
            "export-decisions",
            "Export one settled run's local routing decisions to stdout",
        ),
        ("answer", "Inspect or answer a question a run is parked on"),
        (
            "amend",
            "Ask whether a run would admit an edit to its tasks' text; resume --amend applies one",
        ),
        (
            "plan",
            "Check what asking an agent to draft a plan would use (drafting is not built yet)",
        ),
        (
            "skill",
            "Show, install or delete the skill that shows an agent how to use upstroke",
        ),
    ];
    for flag in ["-h", "--help"] {
        let root = rendered_cli_help(&["upstroke", flag]);
        for (name, description) in descriptions {
            assert!(
                root.contains(&format!("{name} {description}")),
                "root {flag} must describe {name}: {root}"
            );
            let help = rendered_cli_help(&["upstroke", name, flag]);
            assert!(
                help.contains(description),
                "{name} {flag} must retain its description: {help}"
            );
        }
    }
}

#[test]
fn cli_help_preserves_argument_meanings() {
    let cases: &[(&str, &[&str])] = &[
        (
            "connect",
            &[
                "Replace an existing pools file that differs from what this would write. Without it, connect prints the proposed file and refuses",
                "Pools file path (default: ~/.upstroke/pools.toml)",
            ],
        ),
        (
            "capacity",
            &[
                "Repo config path (default: ./upstroke.toml, optional)",
                "Pools file path (default: ~/.upstroke/pools.toml)",
                "First ask each pool's usage_provider over HTTPS (through curl) and store what it reports. Its requests are the only network requests upstroke makes of its own; a request made under --windows is made by the Claude Code, Codex, or Antigravity it starts, as an agent's requests in a run are the agent's",
                "Ask each Claude Code, Codex, and Antigravity subscription pool's own CLI for its usage windows and print them as JSON in place of the report. No prompt is sent and upstroke stores nothing. A pool that is not asked carries the reason, and under a container runner none is asked. A pool's reading is of the login its credential directory held when the answer was made. Claude Code's answer carries one time for all its figures (as_of); Codex's and Antigravity's carry none, and their as_of is null",
                "Which runs feed the estimates, overriding [capacity] scope: every run on this machine, or this repository's alone",
            ],
        ),
        (
            "validate",
            &[
                "Path to the plan file (annotated or bare markdown)",
                "Write plan.normalized.json (the IR) to the current directory",
                "Repo config path (default: ./upstroke.toml, optional)",
            ],
        ),
        (
            "run",
            &[
                "Path to the plan file (annotated or bare markdown)",
                "Everything except agents: parse, route, and print the preview at zero spend",
                "Repo config path (default: ./upstroke.toml, optional)",
                "Override [interaction] mode; `never` is the CI setting — questions park their tasks and the run reports them instead of waiting",
                "Ceiling on reported API-equivalent dollars, overriding [budgets] run_usd only (never task_usd). Stops starting new work once reported spend reaches the ceiling (exit 3); in-flight work and its reviews may exceed it",
            ],
        ),
        (
            "resume",
            &[
                "Run id, or any unambiguous prefix of one",
                "Repo config path (default: the one the run recorded)",
                "Override [interaction] mode for this resume invocation only (not persisted from prior runs)",
                "Override [budgets] run_usd for this resume invocation only (never changes task_usd; not persisted from prior runs)",
                "Edit file to apply before anything is dispatched: one section per task in the plan's markdown grammar, each naming its task with id=. If the run's fold refuses it, the resume ends with nothing dispatched",
                "Why the plan is amended, recorded with the amendment (needs --amend). The same basis and edits are applied to a run once; under another basis they are a new amendment, admitted only if every edit changes its task's text as it then stands",
            ],
        ),
        (
            "status",
            &[
                "Run id or prefix; omit for the most recent run",
                "Stream events as they are appended, ending when the run finishes",
            ],
        ),
        (
            "export-decisions",
            &[
                "Run id, or any unambiguous prefix of one",
                "Output encoding (default: jsonl)",
            ],
        ),
        (
            "answer",
            &[
                "Question id, or any unambiguous prefix of one",
                "Print the full question, context, and numbered options and exit without recording an answer",
                "Pick one of the question's numbered options",
                "Answer in your own words",
                "Decline the task. Effect depends on [engine] on_task_failure: \"halt\" (default) halts the entire run (exit 1, non-resumable); \"continue\" fails the task, its dependents, and any unmerged merge-repair lineage",
            ],
        ),
        (
            "amend",
            &[
                "Run id, or any unambiguous prefix of one",
                "Edit file: one section per task in the plan's markdown grammar, each naming its task with id=",
                "Read the run and the file, print the answer, and append or write nothing",
            ],
        ),
        (
            "plan",
            &[
                "The brief, as text",
                "Read the brief from this file or pipe instead; at most 65536 bytes",
                "File the plan would be written to; its directory must exist and the file must not",
                "Repo config path (default: ./upstroke.toml, optional)",
                "Check the output, the brief and the configuration, print what would be used, and ask, write and spend nothing. Required: drafting and writing a plan are not built yet",
            ],
        ),
    ];
    for (name, meanings) in cases {
        for flag in ["-h", "--help"] {
            let help = rendered_cli_help(&["upstroke", name, flag]);
            for meaning in *meanings {
                assert!(
                    help.contains(meaning),
                    "{name} {flag} must explain {meaning:?}: {help}"
                );
            }
        }
    }
}

#[test]
fn the_capacity_help_no_longer_says_that_run_and_resume_make_no_request() {
    for flag in ["-h", "--help"] {
        let help = rendered_cli_help(&["upstroke", "capacity", flag]);
        for retired in ["run and resume never do", "cause a network request"] {
            assert!(
                !help.contains(retired),
                "capacity {flag} must not say {retired:?}: {help}"
            );
        }
    }
}

fn rendered_cli_help(argv: &[&str]) -> String {
    let error = Cli::command()
        .try_get_matches_from(argv)
        .expect_err("help returns a display request instead of parsed arguments");
    assert_eq!(error.kind(), clap::error::ErrorKind::DisplayHelp);
    assert_eq!(error.exit_code(), 0, "help is a successful CLI request");
    error
        .to_string()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn capacity_ask_and_close_help_preserves_descriptions_and_argument_meanings() {
    for flag in ["-h", "--help"] {
        let capacity_help = rendered_cli_help(&["upstroke", "capacity", flag]);
        for expected in [
            "serve Run the local capacity handler over a Unix socket until stopped",
            "ask Request a capacity permit from the local capacity handler",
            "close Close a capacity grant and report its outcome and usage",
        ] {
            assert!(
                capacity_help.contains(expected),
                "`capacity {flag}` must preserve {expected:?}: {capacity_help}"
            );
        }

        let ask_help = rendered_cli_help(&["upstroke", "capacity", "ask", flag]);
        for expected in [
            "Request a capacity permit from the local capacity handler",
            "--work <TOKEN>",
            "--class <TOKEN>",
            "--agent <AGENT>",
            "--model <MODEL>",
            "--model-sha256 <HEX>",
            "--candidate <AGENT:MODEL>",
            "Splits on the first `:` so colons inside <MODEL> are preserved; if <AGENT> contains `:`, use single-candidate --agent <AGENT> --model <MODEL> instead",
            "--candidate-sha256 <AGENT:HEX>",
            "Splits on the first `:`; if <AGENT> contains `:`, use single-candidate --agent <AGENT> --model-sha256 <HEX> instead",
            "--expected-usd-micros <U64>",
            "whole micro-dollars",
            "--session <NAME>",
            "--session-sha256 <HEX>",
            "--socket <PATH>",
            "--dir <PATH>",
        ] {
            assert!(
                ask_help.contains(expected),
                "`capacity ask {flag}` must contain {expected:?}: {ask_help}"
            );
        }

        let close_help = rendered_cli_help(&["upstroke", "capacity", "close", flag]);
        for expected in [
            "Close a capacity grant and report its outcome and usage",
            "--grant <TOKEN>",
            "--outcome <OUTCOME>",
            "held, not-held, limited, not-started, or unknown",
            "--cost-usd-micros <U64>",
            "report only this grant's increment, never a cumulative session total",
            "--input-tokens <U64>",
            "--output-tokens <U64>",
            "--cache-creation-input-tokens <U64>",
            "--cache-read-input-tokens <U64>",
            "--reasoning-output-tokens <U64>",
            "must not exceed --output-tokens",
            "--session <NAME>",
            "--session-sha256 <HEX>",
            "--resets-at <RFC3339|EPOCH>",
            "allowed only when --outcome is limited",
            "--socket <PATH>",
            "--dir <PATH>",
        ] {
            assert!(
                close_help.contains(expected),
                "`capacity close {flag}` must contain {expected:?}: {close_help}"
            );
        }
    }
}

#[test]
fn capacity_ask_merges_interleaved_candidate_and_candidate_sha256_in_cli_order() {
    use clap::{Args as _, FromArgMatches as _};
    use upstroke::capacity::protocol;

    let digest_a = protocol::Name::of("gpt-5:2026:high").sha256();
    let digest_b = protocol::Name::of("copilot:swe:v2").sha256();
    let cand_sha_a = format!("codex:{digest_a}");
    let cand_sha_b = format!("copilot:{digest_b}");

    let parsed = Cli::try_parse_from([
        "upstroke",
        "capacity",
        "ask",
        "--work",
        "run-01:t1",
        "--class",
        "implement/rust",
        "--candidate",
        "claude-code:claude-opus:5-5",
        "--candidate-sha256",
        &cand_sha_a,
        "--candidate",
        "antigravity:gemini:2.5:pro",
        "--candidate-sha256",
        &cand_sha_b,
        "--expected-usd-micros",
        "2500000",
        "--dir",
        "/tmp/cap-dir",
    ])
    .expect("parse interleaved capacity ask")
    .command;
    assert_eq!(command_class(&parsed), CommandClass::ReadOnly);
    let Command::Capacity {
        action: Some(CapacityCommand::Ask(args)),
        ..
    } = parsed
    else {
        panic!("expected CapacityCommand::Ask");
    };
    let args = *args;
    assert_eq!(
        args.candidates,
        vec![
            OrderedCandidateSpec::Named("claude-code:claude-opus:5-5".to_owned()),
            OrderedCandidateSpec::Sha256(cand_sha_a.clone()),
            OrderedCandidateSpec::Named("antigravity:gemini:2.5:pro".to_owned()),
            OrderedCandidateSpec::Sha256(cand_sha_b.clone()),
        ]
    );
    assert_eq!(args.expected_usd_micros, Some(2_500_000));
    assert_eq!(args.dir, Some(PathBuf::from("/tmp/cap-dir")));
    assert_eq!(args.socket, None);

    let request = build_ask_request(AskRequestInput {
        work: args.work.clone(),
        class: args.class.clone(),
        agent: args.agent.clone(),
        model: args.model.clone(),
        model_sha256: args.model_sha256.clone(),
        candidates: args.candidates.clone(),
        expected_usd_micros: args.expected_usd_micros,
        session: args.session.clone(),
        session_sha256: args.session_sha256.clone(),
    })
    .expect("interleaved ask args build a valid Request");
    let agents: Vec<&str> = request
        .candidates()
        .iter()
        .map(|candidate| candidate.agent.as_str())
        .collect();
    assert_eq!(agents, ["claude-code", "codex", "antigravity", "copilot"]);
    let models: Vec<protocol::Name> = request
        .candidates()
        .iter()
        .map(|candidate| candidate.model.clone())
        .collect();
    assert_eq!(
        models,
        vec![
            protocol::Name::of("claude-opus:5-5"),
            protocol::Name::from_sha256(&digest_a).expect("digest_a"),
            protocol::Name::of("gemini:2.5:pro"),
            protocol::Name::from_sha256(&digest_b).expect("digest_b"),
        ]
    );

    // Reverse interleaving with mixed `--flag=value` and `--flag value` syntax,
    // plus `augment_args_for_update` / `update_from_arg_matches`.
    let rev_sha_a = format!("--candidate-sha256={cand_sha_a}");
    let rev_named = "--candidate=claude-code:claude-sonnet-5";
    let rev_parsed = Cli::try_parse_from([
        "upstroke",
        "capacity",
        "ask",
        "--work",
        "run-01:t2",
        "--class",
        "review",
        &rev_sha_a,
        rev_named,
        "--candidate-sha256",
        &cand_sha_b,
    ])
    .expect("parse reverse-interleaved capacity ask")
    .command;
    let Command::Capacity {
        action: Some(CapacityCommand::Ask(rev_args)),
        ..
    } = rev_parsed
    else {
        panic!("expected reverse CapacityCommand::Ask");
    };
    let rev_args = *rev_args;
    assert_eq!(
        rev_args.candidates,
        vec![
            OrderedCandidateSpec::Sha256(cand_sha_a.clone()),
            OrderedCandidateSpec::Named("claude-code:claude-sonnet-5".to_owned()),
            OrderedCandidateSpec::Sha256(cand_sha_b.clone()),
        ]
    );

    let update_cmd = CapacityAskArgs::augment_args_for_update(clap::Command::new("ask"));
    let update_matches = update_cmd
        .try_get_matches_from([
            "ask",
            "--work",
            "run-01:t2",
            "--class",
            "review",
            &rev_sha_a,
            rev_named,
            "--candidate-sha256",
            &cand_sha_b,
        ])
        .expect("matches for update_from_arg_matches");
    let mut updated = args;
    updated
        .update_from_arg_matches(&update_matches)
        .expect("update_from_arg_matches preserves interleaved order");
    assert_eq!(updated, rev_args);

    // SPEC-14 escape hatch: single candidate with colons in both agent and model.
    let single = Cli::try_parse_from([
        "upstroke",
        "capacity",
        "ask",
        "--work",
        "run-01:t3",
        "--class",
        "implement",
        "--agent",
        "custom:agent:v1",
        "--model",
        "vendor:model:2026",
        "--session",
        "sess-1",
        "--socket",
        "/tmp/custom.sock",
    ])
    .expect("parse single-candidate ask")
    .command;
    let Command::Capacity {
        action: Some(CapacityCommand::Ask(single_args)),
        ..
    } = single
    else {
        panic!("expected single CapacityCommand::Ask");
    };
    assert!(single_args.candidates.is_empty());
    assert_eq!(single_args.agent.as_deref(), Some("custom:agent:v1"));
    assert_eq!(single_args.model.as_deref(), Some("vendor:model:2026"));
    assert_eq!(single_args.session.as_deref(), Some("sess-1"));
    assert_eq!(single_args.socket, Some(PathBuf::from("/tmp/custom.sock")));

    // Single-candidate SHA-256 escape hatch.
    let single_sha = Cli::try_parse_from([
        "upstroke",
        "capacity",
        "ask",
        "--work",
        "run-01:t4",
        "--class",
        "implement",
        "--agent",
        "custom:agent:v2",
        "--model-sha256",
        &digest_a,
        "--session-sha256",
        &digest_b,
    ])
    .expect("parse single-candidate sha256 ask")
    .command;
    let Command::Capacity {
        action: Some(CapacityCommand::Ask(single_sha_args)),
        ..
    } = single_sha
    else {
        panic!("expected single sha256 CapacityCommand::Ask");
    };
    assert_eq!(
        single_sha_args.model_sha256.as_deref(),
        Some(digest_a.as_str())
    );
    assert_eq!(
        single_sha_args.session_sha256.as_deref(),
        Some(digest_b.as_str())
    );

    // CapacityCloseArgs parses every outcome word and optional usage field.
    for (word, expected_variant) in [
        ("held", CloseOutcomeArg::Held),
        ("not-held", CloseOutcomeArg::NotHeld),
        ("limited", CloseOutcomeArg::Limited),
        ("not-started", CloseOutcomeArg::NotStarted),
        ("unknown", CloseOutcomeArg::Unknown),
    ] {
        let parsed = Cli::try_parse_from([
            "upstroke",
            "capacity",
            "close",
            "--grant",
            "g-0001",
            "--outcome",
            word,
        ])
        .expect("parse close outcome")
        .command;
        assert_eq!(command_class(&parsed), CommandClass::ReadOnly);
        let Command::Capacity {
            action: Some(CapacityCommand::Close(close_args)),
            ..
        } = parsed
        else {
            panic!("expected CapacityCommand::Close for `{word}`");
        };
        assert_eq!(close_args.outcome, expected_variant);
        assert_eq!(close_args.outcome.into_outcome(), word);
    }

    let full_close = Cli::try_parse_from([
        "upstroke",
        "capacity",
        "close",
        "--grant",
        "g-0009",
        "--outcome",
        "limited",
        "--cost-usd-micros",
        "2193900",
        "--input-tokens",
        "42000",
        "--output-tokens",
        "8500",
        "--cache-creation-input-tokens",
        "12000",
        "--cache-read-input-tokens",
        "310000",
        "--reasoning-output-tokens",
        "4000",
        "--session",
        "sess-9",
        "--resets-at",
        "2026-12-08T09:00:00Z",
        "--socket",
        "/tmp/cap.sock",
    ])
    .expect("parse full capacity close")
    .command;
    let Command::Capacity {
        action: Some(CapacityCommand::Close(full_close_args)),
        ..
    } = full_close
    else {
        panic!("expected full CapacityCommand::Close");
    };
    let full_close_args = *full_close_args;
    let built_close = build_close_request(CloseRequestInput {
        grant: full_close_args.grant,
        outcome: full_close_args.outcome.into_outcome().to_owned(),
        cost_usd_micros: full_close_args.cost_usd_micros,
        tokens_input: full_close_args.input_tokens,
        tokens_output: full_close_args.output_tokens,
        tokens_cache_creation_input: full_close_args.cache_creation_input_tokens,
        tokens_cache_read_input: full_close_args.cache_read_input_tokens,
        tokens_reasoning_output: full_close_args.reasoning_output_tokens,
        session: full_close_args.session,
        session_sha256: full_close_args.session_sha256,
        resets_at: full_close_args.resets_at,
    })
    .expect("full capacity close args build a valid Close");
    assert_eq!(
        built_close.outcome(),
        protocol::Outcome::Limited {
            resets_at: Some(protocol::Time::from_unix(1_796_720_400).expect("valid time")),
        }
    );
    assert_eq!(
        built_close.cost().map(protocol::UsdMicros::get),
        Some(2_193_900)
    );
}

#[test]
fn capacity_ask_and_close_enforce_socket_dir_mutual_exclusion() {
    let digest = upstroke::capacity::protocol::Name::of("m").sha256();
    let cand_sha = format!("codex:{digest}");

    // Mutual exclusions that Clap rejects with ArgumentConflict.
    let conflict_cases: Vec<Vec<&str>> = vec![
        // --socket vs --dir on ask and close
        vec![
            "upstroke",
            "capacity",
            "ask",
            "--work",
            "w-1",
            "--class",
            "build",
            "--candidate",
            "claude:opus",
            "--socket",
            "/tmp/a.sock",
            "--dir",
            "/tmp/dir",
        ],
        vec![
            "upstroke",
            "capacity",
            "close",
            "--grant",
            "g-1",
            "--outcome",
            "held",
            "--socket",
            "/tmp/a.sock",
            "--dir",
            "/tmp/dir",
        ],
        // --session vs --session-sha256 on ask and close
        vec![
            "upstroke",
            "capacity",
            "ask",
            "--work",
            "w-1",
            "--class",
            "build",
            "--candidate",
            "claude:opus",
            "--session",
            "s-1",
            "--session-sha256",
            &digest,
        ],
        vec![
            "upstroke",
            "capacity",
            "close",
            "--grant",
            "g-1",
            "--outcome",
            "held",
            "--session",
            "s-1",
            "--session-sha256",
            &digest,
        ],
        // --agent / --model / --model-sha256 vs --candidate / --candidate-sha256
        vec![
            "upstroke",
            "capacity",
            "ask",
            "--work",
            "w-1",
            "--class",
            "build",
            "--agent",
            "claude",
            "--model",
            "opus",
            "--candidate",
            "codex:gpt-5",
        ],
        vec![
            "upstroke",
            "capacity",
            "ask",
            "--work",
            "w-1",
            "--class",
            "build",
            "--agent",
            "claude",
            "--model",
            "opus",
            "--candidate-sha256",
            &cand_sha,
        ],
        vec![
            "upstroke",
            "capacity",
            "ask",
            "--work",
            "w-1",
            "--class",
            "build",
            "--agent",
            "claude",
            "--model",
            "opus",
            "--model-sha256",
            &digest,
        ],
        vec![
            "upstroke",
            "capacity",
            "ask",
            "--work",
            "w-1",
            "--class",
            "build",
            "--model",
            "opus",
            "--candidate",
            "codex:gpt-5",
        ],
        vec![
            "upstroke",
            "capacity",
            "ask",
            "--work",
            "w-1",
            "--class",
            "build",
            "--model-sha256",
            &digest,
            "--candidate-sha256",
            &cand_sha,
        ],
    ];
    for argv in &conflict_cases {
        let err = Cli::try_parse_from(argv)
            .err()
            .unwrap_or_else(|| panic!("{argv:?} should have been refused as a conflict"));
        assert_eq!(
            err.kind(),
            clap::error::ErrorKind::ArgumentConflict,
            "{argv:?} must fail with ArgumentConflict, got {err}"
        );
    }

    // Missing required arguments on ask.
    let missing_cases: Vec<Vec<&str>> = vec![
        // No candidates at all
        vec![
            "upstroke", "capacity", "ask", "--work", "w-1", "--class", "build",
        ],
        // --agent without --model or --model-sha256
        vec![
            "upstroke", "capacity", "ask", "--work", "w-1", "--class", "build", "--agent", "claude",
        ],
        // --model without --agent
        vec![
            "upstroke", "capacity", "ask", "--work", "w-1", "--class", "build", "--model", "opus",
        ],
        // --model-sha256 without --agent
        vec![
            "upstroke",
            "capacity",
            "ask",
            "--work",
            "w-1",
            "--class",
            "build",
            "--model-sha256",
            &digest,
        ],
    ];
    for argv in &missing_cases {
        let err = Cli::try_parse_from(argv)
            .err()
            .unwrap_or_else(|| panic!("{argv:?} should have been refused as missing required"));
        assert_eq!(
            err.kind(),
            clap::error::ErrorKind::MissingRequiredArgument,
            "{argv:?} must fail with MissingRequiredArgument, got {err}"
        );
    }

    // Parent `capacity` flags conflict with `ask` and `close` in either position.
    for argv in [
        vec![
            "upstroke",
            "capacity",
            "--refresh",
            "ask",
            "--work",
            "w-1",
            "--class",
            "build",
            "--candidate",
            "claude:opus",
        ],
        vec![
            "upstroke",
            "capacity",
            "--windows",
            "ask",
            "--work",
            "w-1",
            "--class",
            "build",
            "--candidate",
            "claude:opus",
        ],
        vec![
            "upstroke",
            "capacity",
            "--scope",
            "repo",
            "ask",
            "--work",
            "w-1",
            "--class",
            "build",
            "--candidate",
            "claude:opus",
        ],
        vec![
            "upstroke",
            "capacity",
            "--config",
            "c.toml",
            "ask",
            "--work",
            "w-1",
            "--class",
            "build",
            "--candidate",
            "claude:opus",
        ],
        vec![
            "upstroke",
            "capacity",
            "--pools",
            "p.toml",
            "ask",
            "--work",
            "w-1",
            "--class",
            "build",
            "--candidate",
            "claude:opus",
        ],
        vec![
            "upstroke",
            "capacity",
            "ask",
            "--work",
            "w-1",
            "--class",
            "build",
            "--candidate",
            "claude:opus",
            "--refresh",
        ],
        vec![
            "upstroke",
            "capacity",
            "ask",
            "--work",
            "w-1",
            "--class",
            "build",
            "--candidate",
            "claude:opus",
            "--windows",
        ],
        vec![
            "upstroke",
            "capacity",
            "ask",
            "--work",
            "w-1",
            "--class",
            "build",
            "--candidate",
            "claude:opus",
            "--scope",
            "repo",
        ],
        vec![
            "upstroke",
            "capacity",
            "--refresh",
            "close",
            "--grant",
            "g-1",
            "--outcome",
            "held",
        ],
        vec![
            "upstroke",
            "capacity",
            "--windows",
            "close",
            "--grant",
            "g-1",
            "--outcome",
            "held",
        ],
        vec![
            "upstroke",
            "capacity",
            "--scope",
            "repo",
            "close",
            "--grant",
            "g-1",
            "--outcome",
            "held",
        ],
        vec![
            "upstroke",
            "capacity",
            "--config",
            "c.toml",
            "close",
            "--grant",
            "g-1",
            "--outcome",
            "held",
        ],
        vec![
            "upstroke",
            "capacity",
            "--pools",
            "p.toml",
            "close",
            "--grant",
            "g-1",
            "--outcome",
            "held",
        ],
        vec![
            "upstroke",
            "capacity",
            "close",
            "--grant",
            "g-1",
            "--outcome",
            "held",
            "--refresh",
        ],
        vec![
            "upstroke",
            "capacity",
            "close",
            "--grant",
            "g-1",
            "--outcome",
            "held",
            "--windows",
        ],
        vec![
            "upstroke",
            "capacity",
            "close",
            "--grant",
            "g-1",
            "--outcome",
            "held",
            "--scope",
            "repo",
        ],
    ] {
        assert!(
            Cli::try_parse_from(&argv).is_err(),
            "{argv:?} parsed: parent capacity flags must conflict with `ask` and `close`"
        );
    }

    // SPEC-6: `--resets-at` with any non-`limited` outcome is refused locally with exit 1
    // strictly before touching the socket.
    let missing_socket = "/upstroke-no-such-capacity-socket-91d4a2/serve.sock";
    for non_limited in ["held", "not-held", "not-started", "unknown"] {
        let cmd = Cli::try_parse_from([
            "upstroke",
            "capacity",
            "close",
            "--grant",
            "g-1",
            "--outcome",
            non_limited,
            "--resets-at",
            "2026-12-08T09:00:00Z",
            "--socket",
            missing_socket,
        ])
        .expect("non-limited --resets-at parses for local refusal")
        .command;
        let err = dispatch(cmd, || panic!("capacity close must not join ambient job"))
            .expect_err("non-limited --resets-at must refuse locally");
        let text = format!("{err:#}");
        assert!(
            text.contains("--resets-at") && text.contains("limited"),
            "refusal for `{non_limited}` must diagnose --resets-at: {text}"
        );
        assert!(
            !text.contains(missing_socket),
            "refusal for `{non_limited}` reached socket before local check: {text}"
        );
        assert_eq!(report_exit(Err(err)), ExitCode::FAILURE);
    }

    // Reasoning tokens exceeding output tokens refuses locally naming the real CLI flags.
    let bad_tokens = Cli::try_parse_from([
        "upstroke",
        "capacity",
        "close",
        "--grant",
        "g-1",
        "--outcome",
        "held",
        "--output-tokens",
        "100",
        "--reasoning-output-tokens",
        "101",
        "--socket",
        missing_socket,
    ])
    .expect("parse invalid token ordering")
    .command;
    let err = dispatch(bad_tokens, || {
        panic!("capacity close must not join ambient job")
    })
    .expect_err("reasoning > output must refuse locally");
    let text = format!("{err:#}");
    assert!(
        text.contains("--reasoning-output-tokens") && text.contains("--output-tokens"),
        "refusal must name the actual CLI flags: {text}"
    );
    assert!(
        !text.contains(missing_socket),
        "refusal reached socket before local check: {text}"
    );
    assert_eq!(report_exit(Err(err)), ExitCode::FAILURE);
}

#[test]
fn capacity_takes_a_refresh_and_a_scope_and_asks_no_provider_unless_told_to() {
    let plain = Cli::try_parse_from(["upstroke", "capacity"])
        .expect("parse")
        .command;
    assert!(
        matches!(
            plain,
            Command::Capacity {
                refresh: false,
                windows: false,
                scope: None,
                ..
            }
        ),
        "with no flag the command reads what is on disk and reaches no network"
    );

    let asked = Cli::try_parse_from(["upstroke", "capacity", "--refresh", "--scope", "repo"])
        .expect("parse")
        .command;
    let Command::Capacity {
        refresh: true,
        windows: false,
        scope: Some(scope),
        ..
    } = asked
    else {
        panic!("`capacity --refresh --scope repo` did not parse as that");
    };
    assert_eq!(scope.chosen(), capacity::Scope::Repo);
    assert_eq!(Scope::Machine.chosen(), capacity::Scope::Machine);

    assert!(
        Cli::try_parse_from(["upstroke", "capacity", "--scope", "global"]).is_err(),
        "a scope nobody can act on is a usage error, not a default"
    );
    let refreshing = Cli::try_parse_from(["upstroke", "capacity", "--refresh"])
        .expect("parse")
        .command;
    assert_eq!(
        command_class(&refreshing),
        CommandClass::ReadOnly,
        "the tracker drives no run, so it joins no coordinator's ambient job"
    );
}

#[test]
fn no_command_but_capacity_takes_a_refresh() {
    for argv in [
        vec!["upstroke", "run", "plan.md", "--refresh"],
        vec!["upstroke", "resume", "01ABCDEF", "--refresh"],
        vec!["upstroke", "validate", "plan.md", "--refresh"],
        vec!["upstroke", "connect", "--refresh"],
        vec!["upstroke", "status", "--refresh"],
        vec!["upstroke", "plan", "draft", "--out", "out.md", "--refresh"],
    ] {
        assert!(
            Cli::try_parse_from(&argv).is_err(),
            "{argv:?} parsed: the capacity tracker is `capacity --refresh` and \
             `capacity --windows` and nothing else (DESIGN.md §4.2, §13)"
        );
    }
}

#[test]
fn resume_takes_a_basis_only_with_an_amend_file() {
    let sentence = "The reviewer asked for the second task to name its fixture.";
    let both = Cli::try_parse_from([
        "upstroke",
        "resume",
        "01ABCDEF",
        "--amend",
        "edits/fixture.md",
        "--basis",
        sentence,
    ])
    .expect("parse")
    .command;
    let Command::Resume { amend, basis, .. } = both else {
        panic!("`resume --amend --basis` did not parse as resume");
    };
    assert_eq!(amend, Some(PathBuf::from("edits/fixture.md")));
    assert_eq!(basis.as_deref(), Some(sentence));

    let parsed = Cli::try_parse_from(["upstroke", "resume", "01ABCDEF", "--basis", sentence]);
    let Err(refused) = parsed else {
        panic!("`resume --basis` parsed without --amend");
    };
    assert_eq!(
        refused.kind(),
        clap::error::ErrorKind::MissingRequiredArgument
    );

    let alone = Cli::try_parse_from(["upstroke", "resume", "01ABCDEF", "--amend", "edit.md"])
        .expect("an edit file alone parses")
        .command;
    let Command::Resume { amend, basis, .. } = alone else {
        panic!("`resume --amend` did not parse as resume");
    };
    assert_eq!(amend, Some(PathBuf::from("edit.md")));
    assert_eq!(basis, None);

    let neither = Cli::try_parse_from(["upstroke", "resume", "01ABCDEF"])
        .expect("a plain resume parses")
        .command;
    let Command::Resume { amend, basis, .. } = neither else {
        panic!("`resume` did not parse as resume");
    };
    assert_eq!(amend, None);
    assert_eq!(basis, None);
}

#[test]
fn capacity_takes_windows_and_it_goes_with_neither_refresh_nor_scope() {
    let asked = Cli::try_parse_from([
        "upstroke",
        "capacity",
        "--windows",
        "--config",
        "repo.toml",
        "--pools",
        "pools.toml",
    ])
    .expect("parse")
    .command;
    let Command::Capacity {
        config,
        pools,
        refresh: false,
        windows: true,
        scope: None,
        action: None,
    } = asked
    else {
        panic!("`capacity --windows` did not parse as that");
    };
    assert_eq!(config, Some(PathBuf::from("repo.toml")));
    assert_eq!(pools, Some(PathBuf::from("pools.toml")));

    for argv in [
        vec!["upstroke", "capacity", "--windows", "--refresh"],
        vec!["upstroke", "capacity", "--windows", "--scope", "repo"],
    ] {
        let Err(refused) = Cli::try_parse_from(&argv) else {
            panic!("{argv:?} parsed: --windows takes neither flag");
        };
        assert_eq!(
            refused.kind(),
            clap::error::ErrorKind::ArgumentConflict,
            "{argv:?} was refused, but not as a conflict"
        );
    }
}

#[test]
fn no_command_but_capacity_takes_windows() {
    let others: Vec<&[&str]> = DISPATCH
        .iter()
        .filter(|(name, _, _)| *name != "capacity")
        .map(|(_, argv, _)| *argv)
        .collect();
    assert_eq!(others.len(), 10, "every subcommand but capacity");
    for argv in others {
        assert!(
            Cli::try_parse_from(argv).is_ok(),
            "{argv:?} must parse without the flag"
        );
        let flagged: Vec<&str> = argv.iter().copied().chain(["--windows"]).collect();
        let Err(refused) = Cli::try_parse_from(&flagged) else {
            panic!("{flagged:?} parsed: only capacity takes --windows");
        };
        assert_eq!(
            refused.kind(),
            clap::error::ErrorKind::UnknownArgument,
            "{flagged:?} was refused, but not for the flag"
        );
    }
}

#[test]
fn capacity_serve_parses_flags_conflicts_with_parent_flags_and_is_write_class() {
    let plain = Cli::try_parse_from(["upstroke", "capacity", "serve"])
        .expect("parse `capacity serve`")
        .command;
    assert_eq!(command_class(&plain), CommandClass::Write);
    assert!(
        matches!(
            plain,
            Command::Capacity {
                config: None,
                pools: None,
                refresh: false,
                windows: false,
                scope: None,
                action: Some(CapacityCommand::Serve {
                    pools: None,
                    dir: None,
                }),
            }
        ),
        "`capacity serve` did not parse with default options"
    );

    let with_pools = Cli::try_parse_from(["upstroke", "capacity", "serve", "--pools", "p.toml"])
        .expect("parse `capacity serve --pools`")
        .command;
    assert_eq!(command_class(&with_pools), CommandClass::Write);
    let Command::Capacity {
        action: Some(CapacityCommand::Serve { pools, dir }),
        ..
    } = with_pools
    else {
        panic!("`capacity serve --pools` did not parse as Serve");
    };
    assert_eq!(pools, Some(PathBuf::from("p.toml")));
    assert_eq!(dir, None);

    let with_dir = Cli::try_parse_from(["upstroke", "capacity", "serve", "--dir", "/tmp/d"])
        .expect("parse `capacity serve --dir`")
        .command;
    assert_eq!(command_class(&with_dir), CommandClass::Write);
    let Command::Capacity {
        action: Some(CapacityCommand::Serve { pools, dir }),
        ..
    } = with_dir
    else {
        panic!("`capacity serve --dir` did not parse as Serve");
    };
    assert_eq!(pools, None);
    assert_eq!(dir, Some(PathBuf::from("/tmp/d")));

    let with_both = Cli::try_parse_from([
        "upstroke", "capacity", "serve", "--pools", "p.toml", "--dir", "/tmp/d",
    ])
    .expect("parse `capacity serve --pools --dir`")
    .command;
    assert_eq!(command_class(&with_both), CommandClass::Write);
    let Command::Capacity {
        action: Some(CapacityCommand::Serve { pools, dir }),
        ..
    } = with_both
    else {
        panic!("`capacity serve --pools --dir` did not parse as Serve");
    };
    assert_eq!(pools, Some(PathBuf::from("p.toml")));
    assert_eq!(dir, Some(PathBuf::from("/tmp/d")));

    for argv in [
        vec!["upstroke", "capacity", "--refresh", "serve"],
        vec!["upstroke", "capacity", "--windows", "serve"],
        vec!["upstroke", "capacity", "--config", "c.toml", "serve"],
        vec!["upstroke", "capacity", "--scope", "repo", "serve"],
        vec!["upstroke", "capacity", "--pools", "p", "serve"],
        vec!["upstroke", "capacity", "serve", "--refresh"],
        vec!["upstroke", "capacity", "serve", "--windows"],
        vec!["upstroke", "capacity", "serve", "--config", "c.toml"],
        vec!["upstroke", "capacity", "serve", "--scope", "repo"],
    ] {
        assert!(
            Cli::try_parse_from(&argv).is_err(),
            "{argv:?} parsed: parent capacity flags must conflict with `serve`"
        );
    }

    for flag in ["-h", "--help"] {
        let serve_help = rendered_cli_help(&["upstroke", "capacity", "serve", flag]);
        for expected in [
            "Run the local capacity handler over a Unix socket until stopped",
            "Pools file path (default: ~/.upstroke/pools.toml)",
            "Private handler state directory (default: ~/.upstroke/capacity/serve)",
        ] {
            assert!(
                serve_help.contains(expected),
                "`capacity serve {flag}` must contain {expected:?}: {serve_help}"
            );
        }
    }

    let capacity_help = rendered_cli_help(&["upstroke", "capacity", "--help"]);
    for expected in [
        "Show every pool: remaining estimate, resets, and what each strategy would do",
        "serve Run the local capacity handler over a Unix socket until stopped",
        "Repo config path (default: ./upstroke.toml, optional)",
        "Pools file path (default: ~/.upstroke/pools.toml)",
        "Which runs feed the estimates, overriding [capacity] scope: every run on this machine, or this repository's alone",
    ] {
        assert!(
            capacity_help.contains(expected),
            "`capacity --help` must preserve {expected:?}: {capacity_help}"
        );
    }
}

#[test]
fn plan_takes_one_brief_source_and_an_output() {
    let prompted = Cli::try_parse_from(["upstroke", "plan", "Draft it", "--out", "out.md"])
        .expect("a prompt alone parses with --out")
        .command;
    let Command::Plan {
        prompt, brief, out, ..
    } = prompted
    else {
        panic!("`plan <PROMPT> --out` did not parse as plan");
    };
    assert_eq!(prompt.as_deref(), Some("Draft it"));
    assert_eq!(brief, None);
    assert_eq!(out, PathBuf::from("out.md"));

    let briefed = Cli::try_parse_from(["upstroke", "plan", "--brief", "b.md", "--out", "out.md"])
        .expect("--brief alone parses with --out")
        .command;
    let Command::Plan {
        prompt, brief, out, ..
    } = briefed
    else {
        panic!("`plan --brief --out` did not parse as plan");
    };
    assert_eq!(prompt, None);
    assert_eq!(brief, Some(PathBuf::from("b.md")));
    assert_eq!(out, PathBuf::from("out.md"));

    for argv in [
        vec![
            "upstroke", "plan", "Draft it", "--brief", "b.md", "--out", "out.md",
        ],
        vec!["upstroke", "plan", "--out", "out.md"],
        vec!["upstroke", "plan", "Draft it"],
        vec!["upstroke", "plan", "--brief", "b.md"],
    ] {
        let Err(refused) = Cli::try_parse_from(&argv) else {
            panic!("{argv:?} parsed: plan takes one brief source and an output");
        };
        assert_eq!(
            refused.exit_code(),
            2,
            "{argv:?} was refused, but not as a parser error"
        );
    }
}

#[test]
fn every_skill_agent_name_parses_to_that_agent() {
    for wanted in skill::Agent::ALL {
        for form in ["install", "uninstall"] {
            for forced in [false, true] {
                let mut argv = vec!["upstroke", "skill", form, "--agent", wanted.id()];
                if forced {
                    argv.push("--force");
                }
                let cli = Cli::try_parse_from(&argv)
                    .unwrap_or_else(|error| panic!("{argv:?} does not parse: {error}"));
                let Command::Skill { action } = cli.command else {
                    panic!("{argv:?} did not parse as skill");
                };
                let parsed = match action {
                    SkillCommand::Status => panic!("{argv:?} parsed as status"),
                    SkillCommand::Install { agent, force } => ("install", agent.chosen(), force),
                    SkillCommand::Uninstall { agent, force } => {
                        ("uninstall", agent.chosen(), force)
                    }
                };
                assert_eq!(parsed, (form, wanted, forced), "{argv:?}");
            }
        }
    }
}

#[test]
fn skill_without_a_known_agent_or_form_is_a_usage_error() {
    use clap::error::ErrorKind;

    for (argv, kind) in [
        (
            vec!["upstroke", "skill"],
            ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand,
        ),
        (
            vec!["upstroke", "skill", "install"],
            ErrorKind::MissingRequiredArgument,
        ),
        (
            vec!["upstroke", "skill", "uninstall"],
            ErrorKind::MissingRequiredArgument,
        ),
        (
            vec!["upstroke", "skill", "install", "--agent", "claude"],
            ErrorKind::InvalidValue,
        ),
        (
            vec!["upstroke", "skill", "uninstall", "--agent", "claude"],
            ErrorKind::InvalidValue,
        ),
    ] {
        let Err(refused) = Cli::try_parse_from(&argv) else {
            panic!("{argv:?} parsed: skill takes a form, and a change takes a known agent");
        };
        assert_eq!(refused.kind(), kind, "{argv:?}");
        assert_eq!(refused.exit_code(), 2, "{argv:?}");
    }
}

#[test]
fn answer_show_parses_and_conflicts_with_reply_flags() {
    let parsed =
        Cli::try_parse_from(["upstroke", "answer", "q1", "--show"]).expect("answer --show parses");
    assert!(matches!(
        parsed.command,
        Command::Answer {
            ref question_id,
            show: true,
            option: None,
            text: None,
            decline: false,
        } if question_id == "q1"
    ));

    for conflict in [
        vec!["upstroke", "answer", "q1", "--show", "--decline"],
        vec!["upstroke", "answer", "q1", "--show", "--option", "1"],
        vec!["upstroke", "answer", "q1", "--show", "--text", "yes"],
    ] {
        let Err(err) = Cli::try_parse_from(&conflict) else {
            panic!("answer --show must conflict with reply flags: {conflict:?}");
        };
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }
}
