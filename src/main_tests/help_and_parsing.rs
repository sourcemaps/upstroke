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
            "Execute a plan sequentially: run branch, agent per task, commit per task",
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
        ("answer", "Answer a question a run is parked on (§12)"),
        (
            "amend",
            "Ask whether a run would admit an edit to its tasks' text; resume --amend applies one",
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
                "Replace an existing pools file that differs from what this would write. Without it, connect prints the difference and refuses",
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
                "Ceiling on api-equivalent dollars, overriding [budgets] run_usd. The run stops (exit 3) before the attempt that would cross it",
            ],
        ),
        (
            "resume",
            &[
                "Run id, or any unambiguous prefix of one",
                "Repo config path (default: the one the run recorded)",
                "Raise the ceiling and continue. Budgets are re-derived at resume rather than inherited from the stopped run",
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
                "Pick one of the question's numbered options",
                "Answer in your own words",
                "Give up on the task; its dependents will be blocked",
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
    assert_eq!(others.len(), 8, "every subcommand but capacity");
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
