#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;

use clap::CommandFactory;

use super::super::*;
use super::{ABSENT_PLAN, DISPATCH};

#[test]
fn every_dispatch_arm_is_classified_by_the_packets_rule() {
    let declared: BTreeSet<String> = Cli::command()
        .get_subcommands()
        .map(|sub| sub.get_name().to_owned())
        .collect();
    let tabled: BTreeSet<String> = DISPATCH
        .iter()
        .map(|(name, _, _)| (*name).to_owned())
        .collect();
    assert_eq!(
        declared, tabled,
        "the dispatch and this table name different commands"
    );
    assert_eq!(declared.len(), 11, "eleven subcommands");
    assert_eq!(DISPATCH.len(), 11, "eleven rows, one per subcommand");

    for (name, argv, expected) in DISPATCH {
        let cli = Cli::try_parse_from(*argv)
            .unwrap_or_else(|error| panic!("`{name}` does not parse from {argv:?}: {error}"));
        assert_eq!(
            command_class(&cli.command),
            *expected,
            "`{name}` is classified against the packet's rule"
        );
    }

    let writes: Vec<&str> = DISPATCH
        .iter()
        .filter(|(_, _, class)| *class == CommandClass::Write)
        .map(|(name, _, _)| *name)
        .collect();
    assert_eq!(
        writes,
        vec!["run", "resume"],
        "the census names the write commands: `every topology write command (run, resume)`"
    );
    assert_eq!(
        DISPATCH
            .iter()
            .filter(|(_, _, class)| *class == CommandClass::ReadOnly)
            .count(),
        9
    );
}

#[test]
fn every_dispatch_row_parses_as_the_command_it_names() {
    for (name, argv, _) in DISPATCH {
        let matches = Cli::command()
            .try_get_matches_from(*argv)
            .unwrap_or_else(|error| panic!("`{name}` does not parse from {argv:?}: {error}"));
        assert_eq!(
            matches.subcommand_name(),
            Some(*name),
            "the row for `{name}` parses as another command: {argv:?}"
        );
    }
}

#[test]
fn the_dry_run_preview_is_classified_with_its_arm() {
    let dry = Cli::try_parse_from(["upstroke", "run", "plan.md", "--dry-run"]).expect("parse");
    assert_eq!(command_class(&dry.command), CommandClass::Write);
    let wet = Cli::try_parse_from(["upstroke", "run", "plan.md"]).expect("parse");
    assert_eq!(command_class(&wet.command), CommandClass::Write);
}

#[test]
fn the_commands_that_spawn_outside_a_run_are_named_and_counted() {
    let outside: Vec<&str> = DISPATCH
        .iter()
        .filter(|(name, _, _)| matches!(*name, "connect" | "capacity"))
        .map(|(name, _, _)| *name)
        .collect();
    assert_eq!(outside, vec!["connect", "capacity"]);
    assert_eq!(outside.len(), 2, "two commands, and this is the count");
    for name in &outside {
        let row = DISPATCH
            .iter()
            .find(|(n, _, _)| n == name)
            .expect("a named command is in the table");
        assert_eq!(row.2, CommandClass::ReadOnly);
    }
}

#[test]
fn a_write_command_refuses_before_any_effect_when_containment_fails() {
    let argv = ["upstroke", "run", ABSENT_PLAN, "--dry-run"];

    let refused = dispatch(Cli::try_parse_from(argv).expect("parse").command, || {
        Err(UpstrokeError::Refused {
            message: "the ambient Job Object could not be established (simulated failure)"
                .to_owned(),
        })
    })
    .expect_err("a write command whose ambient job cannot be established must refuse");
    let refused = format!("{refused:#}");
    assert!(
        refused.contains("ambient Job Object"),
        "the refusal must diagnose the ambient job: {refused}"
    );
    assert!(
        !refused.contains(ABSENT_PLAN),
        "the command reached its arm before containment: {refused}"
    );

    let reached = dispatch(Cli::try_parse_from(argv).expect("parse").command, || Ok(()))
        .expect_err("the arm then fails on its own, on the plan");
    let reached = format!("{reached:#}");
    assert!(
        reached.contains(ABSENT_PLAN),
        "with containment established the arm must run: {reached}"
    );
    assert!(
        !reached.contains("ambient Job Object"),
        "a successful join must not be reported as a refusal: {reached}"
    );
}

#[test]
fn every_write_command_establishes_containment_and_no_read_only_one_does() {
    let mut argvs: Vec<(Vec<&str>, CommandClass)> = DISPATCH
        .iter()
        .map(|(_, argv, class)| (argv.to_vec(), *class))
        .collect();
    argvs.push((
        vec!["upstroke", "run", "plan.md", "--dry-run"],
        CommandClass::Write,
    ));
    argvs.push((vec!["upstroke", "capacity", "serve"], CommandClass::Write));
    argvs.push((
        vec![
            "upstroke",
            "capacity",
            "ask",
            "--work",
            "w-1",
            "--class",
            "implement",
            "--candidate",
            "claude-code:claude-sonnet-5",
        ],
        CommandClass::ReadOnly,
    ));
    argvs.push((
        vec![
            "upstroke",
            "capacity",
            "close",
            "--grant",
            "g-0001",
            "--outcome",
            "held",
        ],
        CommandClass::ReadOnly,
    ));
    assert_eq!(
        argvs.len(),
        15,
        "eleven subcommands, the dry-run preview, and `capacity serve`/`ask`/`close`"
    );

    let mut joined = 0_usize;
    let mut skipped = 0_usize;
    for (argv, class) in &argvs {
        let command = Cli::try_parse_from(argv).expect("parse").command;
        let mut calls = 0_usize;
        let contained = containment::establish(&command, || {
            calls += 1;
            Ok(())
        });
        assert!(
            contained.is_ok(),
            "a successful join must not refuse {argv:?}"
        );
        match class {
            CommandClass::Write => {
                assert_eq!(calls, 1, "{argv:?} did not join the ambient job");
                joined += 1;
            }
            CommandClass::ReadOnly => {
                assert_eq!(calls, 0, "{argv:?} joined the ambient job");
                skipped += 1;
            }
        }

        let command = Cli::try_parse_from(argv).expect("parse").command;
        let outcome = containment::establish(&command, || {
            Err(UpstrokeError::Refused {
                message: "the ambient Job Object could not be established (simulated)".to_owned(),
            })
        });
        assert_eq!(
            outcome.is_err(),
            *class == CommandClass::Write,
            "{argv:?}: a failed join must stop exactly the write commands"
        );
    }
    assert_eq!(
        joined, 4,
        "`run`, `resume`, the dry-run preview, and `capacity serve`"
    );
    assert_eq!(
        skipped, 11,
        "the nine read-only subcommands plus `capacity ask` and `capacity close`"
    );
}

#[test]
fn every_skill_form_is_read_only() {
    let class = |argv: &[&str]| {
        let cli = Cli::try_parse_from(argv)
            .unwrap_or_else(|error| panic!("{argv:?} does not parse: {error}"));
        command_class(&cli.command)
    };
    assert_eq!(
        class(&["upstroke", "skill", "status"]),
        CommandClass::ReadOnly
    );
    assert_eq!(
        class(&["upstroke", "skill", "install", "--agent", "codex"]),
        CommandClass::ReadOnly
    );
    assert_eq!(
        class(&["upstroke", "skill", "uninstall", "--agent", "codex"]),
        CommandClass::ReadOnly
    );
}

#[test]
fn the_cli_write_path_runs_the_real_containment_step() {
    use upstroke::runner::host::containment_establishments;

    let before = containment_establishments();
    let write = Cli::try_parse_from(["upstroke", "run", ABSENT_PLAN, "--dry-run"])
        .expect("parse")
        .command;
    let reached = run_wired(write, &mut upstroke::agent::proc::NoHooks)
        .expect_err("the arm then fails on its own, on the plan");
    assert_eq!(
        containment_establishments(),
        before + 1,
        "the CLI's write path did not establish containment through the real step"
    );
    let reached = format!("{reached:#}");
    assert!(
        reached.contains(ABSENT_PLAN),
        "with containment established the arm must run: {reached}"
    );

    let mark = containment_establishments();
    let read_only = Cli::try_parse_from(["upstroke", "validate", ABSENT_PLAN])
        .expect("parse")
        .command;
    let _ = run_wired(read_only, &mut upstroke::agent::proc::NoHooks);
    assert_eq!(
        containment_establishments(),
        mark,
        "a read-only command established the coordinator's containment"
    );
}

#[cfg(windows)]
#[test]
fn a_cli_write_command_refuses_when_the_real_containment_step_refuses() {
    use upstroke::agent::proc::SpawnHooks;
    use upstroke::topology::effects::{Injection, SubEffectPoint};

    struct RefuseAmbientJoin;
    impl SpawnHooks for RefuseAmbientJoin {
        fn point(&mut self, point: SubEffectPoint) -> Injection {
            if point == SubEffectPoint::AmbientJobJoined {
                Injection::Error
            } else {
                Injection::Proceed
            }
        }
    }

    let write = Cli::try_parse_from(["upstroke", "run", ABSENT_PLAN, "--dry-run"])
        .expect("parse")
        .command;
    let refused = run_wired(write, &mut RefuseAmbientJoin)
        .expect_err("a CLI write command whose ambient join refuses must refuse");
    let refused = format!("{refused:#}");
    for fragment in ["ambient", "INV-18", "No process was spawned"] {
        assert!(
            refused.contains(fragment),
            "the CLI's refusal must say `{fragment}`: {refused}"
        );
    }
    assert!(
        !refused.contains(ABSENT_PLAN),
        "the CLI reached its arm although containment refused: {refused}"
    );
}

#[test]
fn a_read_only_command_does_not_join_the_ambient_job() {
    for argv in [
        vec!["upstroke", "validate", ABSENT_PLAN],
        vec!["upstroke", "capacity", "--config", ABSENT_PLAN],
        vec![
            "upstroke",
            "plan",
            "draft",
            "--out",
            ABSENT_PLAN,
            "--dry-run",
        ],
    ] {
        let command = Cli::try_parse_from(&argv).expect("parse").command;
        assert_eq!(command_class(&command), CommandClass::ReadOnly);
        let outcome = dispatch(command, || {
            panic!("a read-only command joined the ambient job: {argv:?}")
        });
        assert!(
            outcome.is_err(),
            "the fixture relies on this arm failing on its own input"
        );
    }
}

#[test]
fn amend_without_dry_run_refuses_before_it_reads() {
    let run_id = "01AMENDNORUNHASTHISID00001";
    let file = "/upstroke-r149-no-such-edit-file-5c2e81/edit.md";
    let command = Cli::try_parse_from(["upstroke", "amend", run_id, file])
        .expect("parse")
        .command;
    let contained = containment::establish(&command, || Ok(())).expect("containment");
    let error = execute(command, contained).expect_err("amend without --dry-run refuses");
    let error = format!("{error:#}");
    assert!(
        error.contains("--dry-run"),
        "the refusal must name the one mode that is built: {error}"
    );
    assert!(
        error.contains("upstroke resume <RUN_ID> --amend <FILE>"),
        "the refusal must point at the command that applies an edit: {error}"
    );
    assert!(
        !error.contains(run_id),
        "the refusal names the run, so the command reached it: {error}"
    );
    assert!(
        !error.contains(file),
        "the refusal names the file, so the command reached it: {error}"
    );
}

#[test]
fn plan_without_dry_run_refuses_before_it_reads() {
    let brief = "/upstroke-plan-no-such-brief-6b1e04/brief.md";
    let out = "/upstroke-plan-no-such-output-dir-6b1e04/plan.md";
    let command = Cli::try_parse_from(["upstroke", "plan", "--brief", brief, "--out", out])
        .expect("parse")
        .command;
    let contained = containment::establish(&command, || Ok(())).expect("containment");
    let error = execute(command, contained).expect_err("plan without --dry-run refuses");
    assert!(
        error.downcast_ref::<prepare::Refusal>().is_none(),
        "prepare refused, so the command read its input: {error:#}"
    );
    let error = format!("{error:#}");
    assert!(
        error.contains("--dry-run"),
        "the refusal must name the one mode that is built: {error}"
    );
    assert!(
        error.ends_with("Nothing was asked or spent."),
        "the refusal must end by saying nothing was asked or spent: {error}"
    );
    assert!(
        !error.contains(brief),
        "the refusal names the brief, so the command reached it: {error}"
    );
    assert!(
        !error.contains(out),
        "the refusal names the output, so the command reached it: {error}"
    );
}

#[test]
fn resume_with_an_unreadable_amend_file_fails_on_that_file() {
    let run_id = "01RESUMENORUNHASTHISID0001";
    let file = "/upstroke-r158-no-such-amend-file-7d4b19/edit.md";
    let command = Cli::try_parse_from(["upstroke", "resume", run_id, "--amend", file])
        .expect("parse")
        .command;
    let contained = containment::establish(&command, || Ok(())).expect("containment");
    let error = execute(command, contained).expect_err("an unreadable edit file fails");
    let error = format!("{error:#}");
    assert!(
        error.contains(file),
        "the error must name the edit file it could not read: {error}"
    );
    assert!(
        !error.contains(run_id),
        "the error names the run, so the run was looked at before the file: {error}"
    );
}

#[test]
fn capacity_serve_refuses_before_serve_when_containment_fails_and_propagates_errors() {
    let missing_pools = "/upstroke-capacity-serve-no-such-pools-8e4c2a/pools.toml";
    let missing_dir = "/upstroke-capacity-serve-no-such-dir-8e4c2a/serve";
    let argv = [
        "upstroke",
        "capacity",
        "serve",
        "--pools",
        missing_pools,
        "--dir",
        missing_dir,
    ];

    let refused = dispatch(Cli::try_parse_from(argv).expect("parse").command, || {
        Err(UpstrokeError::Refused {
            message: "the ambient Job Object could not be established (simulated failure)"
                .to_owned(),
        })
    })
    .expect_err("`capacity serve` must refuse when containment fails");
    let refused_text = format!("{refused:#}");
    assert!(
        refused_text.contains("ambient Job Object"),
        "the refusal must diagnose containment: {refused_text}"
    );
    assert!(
        !refused_text.contains(missing_pools),
        "`capacity serve` reached serve before containment: {refused_text}"
    );

    let error = dispatch(Cli::try_parse_from(argv).expect("parse").command, || Ok(()))
        .expect_err("`capacity serve` must propagate errors from capacity_serve::serve");
    let rendered = error_text(&error);
    assert!(
        rendered.starts_with("error: "),
        "error must render with `error: ` prefix: {rendered}"
    );
    assert!(
        !rendered.contains('\n'),
        "serve refusal/missing-pools error must render as a single line: {rendered}"
    );
    #[cfg(unix)]
    assert!(
        rendered.contains(missing_pools),
        "on Unix, serve must fail on the missing explicit pools path: {rendered}"
    );
    #[cfg(not(unix))]
    assert!(
        rendered.contains("Unix"),
        "on non-Unix, serve must refuse as Unix-only: {rendered}"
    );
}
