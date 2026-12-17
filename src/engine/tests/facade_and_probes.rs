#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn the_legacy_engine_routes_every_process_through_the_runner() {
    let (_tree, repo) = temp_engine_repo("routed");
    seed(
        &repo,
        "## One\n<!-- upstroke: id=t1 kind=implement depends= -->\n\n\
             ## Two\n<!-- upstroke: id=t2 kind=implement depends= -->\n",
        Some(
            "[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n\n\
                 [[gates]]\nname = \"first\"\ncmd = \"echo gate-one\"\n\n\
                 [[gates]]\nname = \"second\"\ncmd = \"echo gate-two\"\n",
        ),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = source(vec![Effect::EditFile], vec![ReviewBehavior::Pass]);
    let runner = RecordingRunner::new();
    let report = run_harness_on(
        &opts,
        &Harness {
            adapters: &source,
            answers: None,
            sleeper: None,
        },
        &runner,
    )
    .expect("run");

    assert!(committed(&report, "t1"), "report: {report:?}");
    assert!(committed(&report, "t2"), "report: {report:?}");
    let seen = runner.seen();

    let expected_ids = vec![
        "k0.g0.a1.worker.o0",
        "k0.g0.a1.gate0.o0",
        "k0.g0.a1.gate1.o0",
        "k0.g0.a1.review_pass0.o0",
        "k1.g0.a1.worker.o0",
        "k1.g0.a1.gate0.o0",
        "k1.g0.a1.gate1.o0",
        "k1.g0.a1.review_pass0.o0",
    ];
    let ids: Vec<&str> = seen.iter().map(|p| p.invocation.as_str()).collect();
    assert_eq!(ids, expected_ids, "recorded: {seen:#?}");
    assert_eq!(
        seen.len(),
        2 * (1 + 2 + 1),
        "two tasks x (worker + two gates + one review)"
    );
    assert_eq!(
        ids.iter().collect::<std::collections::BTreeSet<_>>().len(),
        ids.len(),
        "two processes of one run share an identity"
    );
    assert!(
        ids.iter().all(|id| id.contains(".g0.")),
        "the legacy engine assigns legacy-scoped values: generation 0"
    );

    use crate::runner::ExecutionRole;
    let by_role = |role: &ExecutionRole| seen.iter().filter(|p| &p.role == role).count();
    assert_eq!(by_role(&ExecutionRole::Implement), 2);
    assert_eq!(by_role(&ExecutionRole::Gate), 4);
    assert_eq!(by_role(&ExecutionRole::Review), 2);
    for process in &seen {
        match process.role {
            ExecutionRole::Implement | ExecutionRole::Review => {
                assert!(process.slotted, "{process:?}");
                assert_eq!(process.agent.as_deref(), Some("claude-code"), "{process:?}");
            }
            ExecutionRole::Gate => {
                assert!(!process.slotted, "{process:?}");
                assert_eq!(process.agent, None, "{process:?}");
            }
            ExecutionRole::Probe(_) => panic!("the legacy engine probes nothing: {process:?}"),
        }
    }

    let worker_stdin = &seen
        .iter()
        .find(|p| p.role == ExecutionRole::Implement)
        .expect("a worker")
        .stdin;
    assert!(
        worker_stdin.contains("## One") || worker_stdin.contains("One"),
        "the worker prompt is delivered on stdin: {worker_stdin:?}"
    );
    assert!(
        worker_stdin.contains("Acceptance") || worker_stdin.len() > 200,
        "and it is the materialized prompt, not a token: {} bytes",
        worker_stdin.len()
    );
    let review_stdin = &seen
        .iter()
        .find(|p| p.role == ExecutionRole::Review)
        .expect("a review")
        .stdin;
    assert!(
        review_stdin.contains("READ-ONLY"),
        "the review prompt is delivered on stdin: {review_stdin:?}"
    );
    assert_ne!(
        worker_stdin, review_stdin,
        "a worker and a judge are not sent the same prompt"
    );
    for gate in seen.iter().filter(|p| p.role == ExecutionRole::Gate) {
        assert!(gate.stdin.is_empty(), "a gate reads no stdin: {gate:?}");
    }

    let shell_probes = |seen: &[RoutedProcess]| {
        seen.iter()
            .filter(|p| p.role == ExecutionRole::Probe(crate::runner::ProbeTarget::Shell))
            .count()
    };
    assert_eq!(
        shell_probes(&seen),
        0,
        "the legacy engine ran a shell probe"
    );
    crate::runner::host::run_shell_probe(
        &runner,
        crate::gates::ShellKind::native(),
        repo.clone(),
        crate::runner::InvocationId::probe(crate::runner::ProbeTarget::Shell, 0)
            .expect("the shell probe identity"),
    )
    .expect("the recorded shell runs `exit 0`");
    assert_eq!(
        shell_probes(&runner.seen()),
        1,
        "the recorder cannot see a shell probe, so the zero above proved nothing"
    );

    assert!(
        seen.iter().all(|p| program_stem(&p.program) != "git"),
        "a git process went through the Runner: {seen:#?}"
    );
    assert!(
        !git_in(&repo, &["log", "--oneline", &report.branch]).is_empty(),
        "the run's branch has commits, so authoritative Git did run"
    );

    let worker = seen
        .iter()
        .find(|p| p.role == ExecutionRole::Implement)
        .expect("a worker");
    assert!(
        crate::util::same_path(&worker.workspace, &repo),
        "the worker runs in the repo root: {} is not {}",
        worker.workspace.display(),
        repo.display()
    );
    for process in seen.iter().filter(|p| p.role != ExecutionRole::Implement) {
        assert!(
            !crate::util::same_path(&process.workspace, &repo),
            "a gate or reviewer judged the live worktree: {process:?}"
        );
        assert!(process.workspace.is_absolute(), "{process:?}");
    }
}

#[test]
fn a_retried_attempt_with_two_passes_and_a_reask_assigns_every_identity_from_production() {
    let (_tree, repo) = temp_engine_repo("identities");
    seed(
        &repo,
        FRONTIER_AUTH_PLAN,
        Some(
            "[routing]\n\
             implement = { chain = [\"frontier\"], attempts_per = 2 }\n\n\
             [[routing.overrides]]\n\
             paths = [\"src/auth/**\"]\n\
             second_opinion = \"different-vendor\"\n\n\
             [[gates]]\nname = \"first\"\ncmd = \"echo gate-one\"\n\n\
             [[gates]]\nname = \"second\"\ncmd = \"echo gate-two\"\n",
        ),
    );
    let source = cross_vendor(
        vec![Effect::NoEdit, Effect::EditFile],
        vec![ReviewBehavior::Unparseable, ReviewBehavior::Pass],
        vec![ReviewBehavior::Pass],
    );
    let runner = RecordingRunner::new();
    let report = run_harness_on(
        &cross_vendor_opts(&repo),
        &Harness {
            adapters: &source,
            answers: None,
            sleeper: None,
        },
        &runner,
    )
    .expect("run");
    assert!(committed(&report, "t1"), "report: {report:?}");

    let seen = runner.seen();
    let ids: Vec<&str> = seen.iter().map(|p| p.invocation.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "k0.g0.a1.worker.o0",
            "k0.g0.a2.worker.o0",
            "k0.g0.a2.gate0.o0",
            "k0.g0.a2.gate1.o0",
            "k0.g0.a2.review_pass0.o0",
            "k0.g0.a2.review_reask0.o0",
            "k0.g0.a2.review_pass1.o0",
        ],
        "recorded: {seen:#?}"
    );

    use std::collections::BTreeSet;
    let attempts: BTreeSet<&str> = ids
        .iter()
        .map(|id| id.split('.').nth(2).expect("the attempt field"))
        .collect();
    assert_eq!(
        attempts,
        BTreeSet::from(["a1", "a2"]),
        "two attempt numbers"
    );
    let roles: BTreeSet<&str> = ids
        .iter()
        .map(|id| id.split('.').nth(3).expect("the role field"))
        .collect();
    assert_eq!(
        roles,
        BTreeSet::from([
            "worker",
            "gate0",
            "gate1",
            "review_pass0",
            "review_reask0",
            "review_pass1",
        ]),
        "six distinct role members across the run"
    );
    assert_eq!(
        ids.iter().collect::<BTreeSet<_>>().len(),
        ids.len(),
        "two processes of one run share an identity"
    );

    assert_eq!(
        source.adapter.reviews_run(),
        2,
        "the primary reviewer's verdict and its one re-ask"
    );
    assert_eq!(
        source.copilot().reviews_run(),
        1,
        "the second family answered once, and was not re-asked"
    );
}

#[test]
fn a_worker_that_cannot_be_spawned_returns_an_error_and_settles_nothing() {
    let (_tree, repo) = temp_engine_repo("workerspawn");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 2 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = source(vec![Effect::SpawnError], vec![ReviewBehavior::Pass]);
    let error = run_with(&opts, &source).expect_err(
        "a worker that cannot be spawned is an infrastructure error, not a run that finished",
    );
    let message = error.to_string();
    assert!(
        message.contains("failed to spawn"),
        "the runner's own diagnostic reaches the caller: {message}"
    );
    assert!(
        message.contains("missing-worker-executable"),
        "and it names the program: {message}"
    );

    let run_id = rundir::latest_run(&repo).expect("the run created its directory");
    let log = fs::read_to_string(paths_of(&repo, &run_id).events()).expect("events.jsonl");
    let kinds: Vec<String> = log
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            serde_json::from_str::<serde_json::Value>(line)
                .expect("an event")
                .get("event")
                .and_then(|kind| kind.as_str())
                .unwrap_or_default()
                .to_owned()
        })
        .collect();
    assert_eq!(
        kinds
            .iter()
            .filter(|kind| *kind == "attempt_started")
            .count(),
        1,
        "exactly one attempt was dispatched: {kinds:?}"
    );
    for settled in [
        "attempt_finished",
        "task_failed",
        "task_completed",
        "run_finished",
    ] {
        assert_eq!(
            kinds.iter().filter(|kind| *kind == settled).count(),
            0,
            "a spawn failure synthesized `{settled}`: {kinds:?}"
        );
    }
    assert_eq!(source.adapter.runs().len(), 1, "the ladder bought no retry");
}

fn blanked_bytes(source: &str, code: &str) -> usize {
    assert_eq!(
        code.len(),
        source.len(),
        "a production region of {} bytes against {} of source did not blank in place, so \
         every line number derived from an offset into it names a different line",
        code.len(),
        source.len()
    );
    source
        .as_bytes()
        .iter()
        .zip(code.as_bytes())
        .filter(|(from, to)| from != to)
        .count()
}

fn assert_blanked_region(file: &str, source: &str, code: &str, retained_floor: usize) {
    let blanked = blanked_bytes(source, code);
    assert!(
        blanked > 0,
        "nothing was blanked out of {file}'s {} bytes. Either the file carries no comment, \
         literal, or `#[cfg(test)]` item, or the blanker has stopped removing them — and the \
         second reads like a clean file to every needle below",
        source.len()
    );
    let non_comment = crate::effects::blank_comments_and_strings(source);
    let code_non_ws = non_comment
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .count();
    let retained_non_ws = code
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .count();
    assert!(
        retained_non_ws * retained_floor > code_non_ws,
        "{retained_non_ws} of {file}'s {code_non_ws} non-comment, non-whitespace bytes survived \
         blanking, at or below 1/{retained_floor} of it — a census over a fraction of a file \
         reports zero for the part it never read"
    );
}

#[test]
fn the_engine_facade_blanked_region_guard_checks_blanked_and_retained_bytes() {
    let panic_message = |result: Result<(), Box<dyn std::any::Any + Send>>| -> String {
        let payload = result.expect_err("expected assert_blanked_region to panic");
        if let Some(msg) = payload.downcast_ref::<&str>() {
            (*msg).to_owned()
        } else if let Some(msg) = payload.downcast_ref::<String>() {
            msg.clone()
        } else {
            String::new()
        }
    };

    const HEAVILY_DOCUMENTED: &str = "\
//! Long module documentation header that exceeds twice the code body.\n\
//! Additional prose describing architecture, invariants, and re-exports.\n\
//! Even more documentation lines to verify comments never lower the ratio.\n\
pub use coordinator::{run, run_harness, run_with};\n\
pub use resume::{resume, resume_harness, resume_with};\n\
#[cfg(test)]\n\
mod tests;\n";
    let documented = crate::effects::production_code(HEAVILY_DOCUMENTED);
    let doc_total_non_ws = HEAVILY_DOCUMENTED
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .count();
    let doc_retained_non_ws = documented
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .count();
    assert!(
        doc_retained_non_ws * 2 <= doc_total_non_ws,
        "positive control must exceed the old raw-source 1/2 comment threshold"
    );
    assert_blanked_region("documented.rs", HEAVILY_DOCUMENTED, &documented, 2);

    const NOTHING_REMOVABLE: &str = "pub use coordinator::run;\n";
    let nothing = crate::effects::production_code(NOTHING_REMOVABLE);
    assert_eq!(blanked_bytes(NOTHING_REMOVABLE, &nothing), 0);
    assert!(
        nothing.len() * 2 > NOTHING_REMOVABLE.len(),
        "the old length ratio passes even when production_code blanks nothing"
    );
    let msg = panic_message(std::panic::catch_unwind(|| {
        assert_blanked_region("nothing.rs", NOTHING_REMOVABLE, &nothing, 2);
    }));
    assert!(
        msg.contains("nothing was blanked"),
        "zero-blanked control must trip the blanked > 0 check, got: {msg}"
    );

    const MOSTLY_REMOVABLE: &str =
        "pub mod a;\n#[cfg(test)]\nmod tests { fn long_padding_name_to_exceed_half() {} }\n";
    let mostly = crate::effects::production_code(MOSTLY_REMOVABLE);
    let msg = panic_message(std::panic::catch_unwind(|| {
        assert_blanked_region("mostly.rs", MOSTLY_REMOVABLE, &mostly, 2);
    }));
    assert!(
        msg.contains("survived blanking"),
        "over-blanked control must trip the proportional floor check, got: {msg}"
    );

    const WITH_CFG_TEST: &str = "pub mod a;\n#[cfg(test)]\nmod tests;\n";
    let mut longer = crate::effects::production_code(WITH_CFG_TEST);
    longer.push(' ');
    let msg = panic_message(std::panic::catch_unwind(|| {
        assert_blanked_region("longer.rs", WITH_CFG_TEST, &longer, 2);
    }));
    assert!(
        msg.contains("did not blank in place"),
        "mismatched-length control must trip the length check, got: {msg}"
    );
}

#[test]
fn the_engine_facade_exposes_exactly_the_items_the_packet_enumerates() {
    use std::collections::BTreeSet;

    let raw = include_str!("../mod.rs");
    let blanked = crate::effects::production_code(raw);
    let source: &str = &blanked;
    assert_blanked_region("src/engine/mod.rs", raw, source, 2);

    assert_eq!(
        top_level_public_fns(source),
        BTreeSet::new(),
        "the engine facade declares a public function of its own again; its six entry points \
         are defined in the conductor modules they drive and re-exported here"
    );
    let entry_points: BTreeSet<String> = public_facade_entry_points().into_iter().collect();
    assert_eq!(
        entry_points,
        [
            "run",
            "run_with",
            "run_harness",
            "resume",
            "resume_with",
            "resume_harness",
        ]
        .map(str::to_owned)
        .into_iter()
        .collect::<BTreeSet<String>>(),
        "the engine facade's public functions moved away from the packet's list"
    );

    for widening in [
        "pub(crate) fn",
        "pub(crate) use",
        "pub struct",
        "pub enum",
        "pub const",
        "pub mod ",
    ] {
        assert!(
            !source.contains(widening),
            "`{widening}` appeared in the engine facade, which the visibility rule forbids"
        );
    }

    let reexported: BTreeSet<&str> = facade_reexports(source)
        .into_iter()
        .filter(|(from, _)| !CONDUCTOR_MODULES.contains(from))
        .flat_map(|(_, names)| names)
        .collect();
    assert_eq!(
        reexported,
        BTreeSet::from([
            "RunOptions",
            "ResumeOptions",
            "Harness",
            "DEFAULT_ATTEMPT_TIMEOUT",
            "DEFAULT_MAX_DEFERS",
            "RunReport",
            "TaskReport",
            "TaskRunStatus",
            "RunOutcome",
            "PoolDrainRow",
            "topo_order",
            "AdapterSource",
            "BuiltinAdapters",
            "AttemptRecord",
            "FailureRecord",
            "AttemptFailure",
            "FailureKind",
            "FailureOrigin",
        ]),
        "the engine facade's re-exports moved away from the packet's list"
    );
    assert_eq!(reexported.len(), 18, "five groups, eighteen names");
    assert_eq!(
        facade_reexports(source).len(),
        7,
        "the packet's five groups and one per conductor module"
    );

    let conductors = [
        (
            "coordinator",
            include_str!("../coordinator.rs"),
            "run_harness_on",
        ),
        ("resume", include_str!("../resume.rs"), "resume_harness_on"),
    ];
    assert_eq!(
        conductors.map(|(module, _, _)| module),
        CONDUCTOR_MODULES,
        "a conductor module is re-exported here and not read below"
    );
    for (module, text, seam) in conductors {
        let production = crate::effects::production_code(text);
        let declared = top_level_public_fns(&production);
        let reexported_from_it: BTreeSet<&str> = facade_reexports(source)
            .into_iter()
            .filter(|(from, _)| *from == module)
            .flat_map(|(_, names)| names)
            .collect();
        assert_eq!(
            declared, reexported_from_it,
            "`engine::{module}` declares a `pub fn` the facade does not re-export, or the facade \
             re-exports a name that is not one"
        );
        assert!(
            production.contains(&format!("pub(super) fn {seam}(")),
            "`pub(super) fn {seam}(` is gone from `engine::{module}`"
        );
        for public in [format!("pub fn {seam}"), format!("pub(crate) fn {seam}")] {
            assert!(
                !production.contains(&public),
                "an explicit-Runner entry point is public again: `{public}` in `engine::{module}`"
            );
        }
    }
}

const CONDUCTOR_MODULES: [&str; 2] = ["coordinator", "resume"];

fn top_level_public_fns(production: &str) -> std::collections::BTreeSet<&str> {
    production
        .lines()
        .filter_map(|line| line.strip_prefix("pub fn "))
        .filter_map(|rest| rest.split(['(', '<', ' ']).next())
        .collect()
}

fn facade_reexports(production: &str) -> Vec<(&str, Vec<&str>)> {
    let mut groups = Vec::new();
    let mut rest = production;
    while let Some(start) = rest.find("pub use ") {
        rest = &rest[start + "pub use ".len()..];
        let end = rest.find(';').expect("a `pub use` ends in a semicolon");
        let statement = &rest[..end];
        rest = &rest[end..];
        match (statement.find('{'), statement.find('}')) {
            (Some(open), Some(close)) => {
                let from = statement[..open].trim().trim_end_matches("::");
                let names = statement[open + 1..close]
                    .split(',')
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .collect();
                groups.push((from, names));
            }
            _ => {
                let (from, name) = statement.trim().rsplit_once("::").expect("a path");
                groups.push((from, vec![name.trim()]));
            }
        }
    }
    groups
}

fn public_facade_entry_points() -> Vec<String> {
    let production = crate::effects::production_code(include_str!("../mod.rs"));
    let mut names: Vec<String> = facade_reexports(&production)
        .into_iter()
        .filter(|(from, _)| CONDUCTOR_MODULES.contains(from))
        .flat_map(|(_, names)| names)
        .map(str::to_owned)
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

#[test]
fn every_public_write_coordinator_entry_point_establishes_containment() {
    let (_tree, repo) = temp_engine_repo("containment-facade");
    let mut run_opts = options(&repo);
    run_opts.plan_path = repo.join("absent-plan.md");
    let (_legacy_tree, legacy_repo, legacy_run) = parked_run("containment-facade-resume");
    fs_remove_file(legacy_repo.join("plan.md")).expect("the recorded run's plan, removed");
    let resume_opts = resume_options(&legacy_repo, &legacy_run);
    let adapters = BuiltinAdapters;

    type Call<'a> = Box<dyn Fn() -> Result<RunReport, UpstrokeError> + 'a>;
    let entry_points: Vec<(&str, Call<'_>)> = vec![
        ("run", Box::new(|| run(&run_opts))),
        ("run_with", Box::new(|| run_with(&run_opts, &adapters))),
        (
            "run_harness",
            Box::new(|| run_harness(&run_opts, &Harness::new(&adapters))),
        ),
        ("resume", Box::new(|| resume(&resume_opts))),
        (
            "resume_with",
            Box::new(|| resume_with(&resume_opts, &adapters)),
        ),
        (
            "resume_harness",
            Box::new(|| resume_harness(&resume_opts, &Harness::new(&adapters))),
        ),
    ];

    let mut driven: Vec<&str> = entry_points.iter().map(|(name, _)| *name).collect();
    driven.sort_unstable();
    assert_eq!(
        driven,
        public_facade_entry_points(),
        "a public engine entry point is not driven here; every one of them makes its caller a \
         write coordinator"
    );
    assert_eq!(driven.len(), 6, "six entry points, and this is the count");

    for (name, call) in &entry_points {
        let before = crate::runner::host::containment_establishments();
        let outcome = call();
        assert!(
            outcome.is_err(),
            "{name}: the fixture relies on this refusing on its own input"
        );
        assert_eq!(
            crate::runner::host::containment_establishments(),
            before + 1,
            "`engine::{name}` entered the write coordinator without establishing containment \
             (INV-18); a kill after CreateProcessW and before private-job assignment would leave \
             a suspended stub alive"
        );

        #[cfg(windows)]
        assert!(
            crate::agent::proc::ambient_job_established(),
            "`engine::{name}` returned without this process joining its ambient Job Object"
        );
    }

    let mut unknown = ResumeOptions::new("01ABSENTRUN".to_owned(), repo.clone());
    unknown.pools_path = Some(no_pools());
    unknown.private_root = Some(private_root_for(&repo));
    let says = rundir::resolve_run_id(&repo, "01ABSENTRUN")
        .expect_err("no run has that id")
        .to_string();
    let refused_by_the_router: Vec<(&str, Call<'_>)> = vec![
        ("resume", Box::new(|| resume(&unknown))),
        ("resume_with", Box::new(|| resume_with(&unknown, &adapters))),
        (
            "resume_harness",
            Box::new(|| resume_harness(&unknown, &Harness::new(&adapters))),
        ),
    ];
    for (name, call) in &refused_by_the_router {
        let before = crate::runner::host::containment_establishments();
        let refused = call().expect_err("an id the router refuses");
        assert_eq!(
            crate::runner::host::containment_establishments(),
            before,
            "`engine::{name}`: an id the router refuses is refused read-only, before any \
             containment, so the caller never becomes a write coordinator"
        );
        assert_eq!(
            refused.to_string(),
            says,
            "`engine::{name}`: the resolver's own refusal"
        );
    }
}

#[test]
fn no_read_only_public_entry_point_establishes_containment() {
    let (_tree, repo) = temp_engine_repo("containment-readonly");
    let scratch = private_root_for(&repo);
    fs_create_dir_all(&scratch).expect("scratch");
    let absent = repo.join("absent-plan.md");

    type Call<'a> = Box<dyn Fn() + 'a>;
    let read_only: Vec<(&str, Call<'_>)> = vec![
        (
            "validate::run",
            Box::new(|| {
                let _ = crate::validate::run(&crate::validate::ValidateOptions {
                    plan_path: absent.clone(),
                    config_path: None,
                    config_root: repo.clone(),
                    pools_path: Some(no_pools()),
                    engine_limits: config::EngineLimits::Fresh,
                });
            }),
        ),
        (
            "status::load",
            Box::new(|| {
                let _ = crate::status::load(&repo, None);
            }),
        ),
        (
            "export::load",
            Box::new(|| {
                let _ = crate::export::load(&repo, "01ABSENTRUN");
            }),
        ),
        (
            "answer::answer",
            Box::new(|| {
                let _ = submit_answer(&repo, "q1", crate::answer::Reply::Decline);
            }),
        ),
        (
            "capacity::report",
            Box::new(|| {
                let _ = capacity::report(
                    &capacity::CapacityOptions {
                        config_path: Some(absent.clone()),
                        pools_path: Some(no_pools()),
                        repo_root: repo.clone(),
                        ..capacity::CapacityOptions::default()
                    },
                    &BuiltinAdapters,
                );
            }),
        ),
        (
            "connect::run_with",
            Box::new(|| {
                let _ = connect_run_with(
                    &crate::connect::ConnectOptions {
                        pools_path: Some(scratch.join("pools.toml")),
                        force: true,
                    },
                    &BuiltinAdapters,
                    std::iter::empty(),
                );
            }),
        ),
    ];
    assert_eq!(
        read_only.len(),
        6,
        "one library entry point per read-only subcommand — the same six \
         `src/main.rs` counts on the dispatch side"
    );

    for (name, call) in &read_only {
        let before = crate::runner::host::containment_establishments();
        call();
        assert_eq!(
            crate::runner::host::containment_establishments(),
            before,
            "`{name}` is not a write coordinator and established containment anyway"
        );
    }
}

#[test]
fn a_facade_run_refuses_before_any_effect_when_containment_fails() {
    let (_tree, repo) = temp_engine_repo("containment-order");
    let mut opts = options(&repo);
    opts.plan_path = repo.join("absent-plan.md");
    let source = source(vec![Effect::EditFile], vec![ReviewBehavior::Pass]);
    let harness = Harness::new(&source);
    let runner = RecordingRunner::new();

    let refused = run_contained(&opts, &harness, &runner, || {
        Err(UpstrokeError::Refused {
            message: "the ambient Job Object could not be established (simulated failure)"
                .to_owned(),
        })
    })
    .expect_err("a run whose ambient job cannot be established must refuse");
    let refused = refused.to_string();
    assert!(
        refused.contains("ambient Job Object"),
        "the refusal must diagnose the ambient job: {refused}"
    );
    assert!(
        !refused.contains("absent-plan"),
        "the coordinator ran before containment: {refused}"
    );
    assert!(
        runner.seen().is_empty(),
        "a run refused at startup spawned a process: {:?}",
        runner.seen()
    );

    let reached = run_contained(&opts, &harness, &runner, || {
        crate::runner::host::contain_write_command(&mut crate::agent::proc::NoHooks)
    })
    .expect_err("the coordinator then fails on its own, on the plan");
    let reached = reached.to_string();
    assert!(
        reached.contains("absent-plan"),
        "with containment established the coordinator must run: {reached}"
    );
    assert!(
        !reached.contains("ambient Job Object"),
        "a successful establishment must not be reported as a refusal: {reached}"
    );
}

#[test]
fn a_facade_resume_refuses_before_any_effect_when_containment_fails() {
    let (_tree, repo) = temp_engine_repo("containment-order-resume");
    let mut opts = ResumeOptions::new("01ABSENTRUN".to_owned(), repo.clone());
    opts.pools_path = Some(no_pools());
    opts.private_root = Some(private_root_for(&repo));
    let source = source(vec![Effect::EditFile], vec![ReviewBehavior::Pass]);
    let harness = Harness::new(&source);
    let runner = RecordingRunner::new();

    let refused = resume_contained(&opts, &harness, &runner, || {
        Err(UpstrokeError::Refused {
            message: "the ambient Job Object could not be established (simulated failure)"
                .to_owned(),
        })
    })
    .expect_err("a resume whose ambient job cannot be established must refuse");

    let looked_in = repo.display().to_string();
    let refused = refused.to_string();
    assert!(
        refused.contains("ambient Job Object"),
        "the refusal must diagnose the ambient job: {refused}"
    );
    assert!(
        !refused.contains(&looked_in),
        "the coordinator ran before containment: {refused}"
    );
    assert!(
        runner.seen().is_empty(),
        "a resume refused at startup spawned a process: {:?}",
        runner.seen()
    );

    let reached = resume_contained(&opts, &harness, &runner, || {
        crate::runner::host::contain_write_command(&mut crate::agent::proc::NoHooks)
    })
    .expect_err("the coordinator then fails on its own, on the run it cannot find");
    let reached = reached.to_string();
    assert!(
        reached.contains(&looked_in),
        "with containment established the coordinator must run: {reached}"
    );
    assert!(
        !reached.contains("ambient Job Object"),
        "a successful establishment must not be reported as a refusal: {reached}"
    );
}

const ROLE_PROBE: &str = "UPSTROKE_V1_ROLE_PROBE";

/// The repository a role creates inside its own working directory. Its name is
/// short because Windows' `MAX_PATH` is 260 characters and a gate's working
/// directory is the product's snapshot, nested in the private root at
/// `runs/<ULID>/gate-worktrees/worktrees/upstroke-gates-<pid>-<ULID>`: the
/// longest path Git writes in it, `.git/refs/replace/<40 hex>.lock`, is checked
/// against [`WINDOWS_MAX_PATH`] as the `path-budget` record, so a name that grows
/// fails there, with the length, before Git's "Filename too long".
const INSIDE_FIXTURE: &str = "fx";

/// Windows' `MAX_PATH`, 260 characters with the terminating null.
const WINDOWS_MAX_PATH: usize = 260;

fn role_probe_gates() -> String {
    format!(
        "[[gates]]\nname = \"role-probe\"\n\
         cmd = '\"{}\" --exact engine::tests::facade_and_probes::v1_role_probe_gate --ignored --nocapture'\n",
        std::env::current_exe().expect("this test binary").display()
    )
}

fn probe_git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = TestCommand::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .map_err(|error| error.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

fn probe_fixture(parent: &Path, name: &str) -> Result<String, String> {
    let fixture = parent.join(name);
    let read = (|| {
        fs_create_dir_all(&fixture).map_err(|error| error.to_string())?;
        let git = |args: &[&str]| probe_git(&fixture, args).map(|out| out.trim().to_owned());
        git(&["init", "-q"])?;
        fs_write(fixture.join("f.txt"), "recorded\n").map_err(|error| error.to_string())?;
        git(&["add", "f.txt"])?;
        // `maintenance.autoDetach=false` works around
        // PR326-MACOS-A-DAEMONIZING-DESCENDANT-HANGS-UP-THE-ROLE, owner ruling
        // 2026-09-28: a commit whose auto-maintenance detaches forks, exits and
        // calls setsid, and on macOS the role that ran it then dies of SIGHUP.
        // The witnesses avoid that trigger; the defect is filed, not absent.
        git(&[
            "-c",
            "user.name=probe",
            "-c",
            "user.email=probe@upstroke.local",
            "-c",
            "maintenance.autoDetach=false",
            "commit",
            "-q",
            "-m",
            "recorded",
        ])?;
        let recorded = git(&["rev-parse", "HEAD:f.txt"])?;
        fs_write(fixture.join("replacing.txt"), "replacing\n")
            .map_err(|error| error.to_string())?;
        let replacing = git(&["hash-object", "-w", "replacing.txt"])?;
        git(&["replace", &recorded, &replacing])?;
        git(&["cat-file", "-p", &recorded])
    })();
    let _ = fs_remove_dir_all(&fixture);
    read
}

fn v1_role_probe(role: &str) {
    let Some(dir) = std::env::var_os(ROLE_PROBE) else {
        return;
    };
    let dir = PathBuf::from(dir);
    let spec = fs::read_to_string(dir.join("spec")).expect("the spec the witness wrote");
    let here = std::env::current_dir().expect("this role's working directory");
    let mut record: Vec<String> = Vec::new();
    let mut note = |check: &str, ok: bool, detail: String| {
        let verdict = if ok { "ok" } else { "FAIL" };
        record.push(format!("{role} {check} {verdict} {detail}"));
    };
    note(
        "variable",
        std::env::var_os("GIT_NO_REPLACE_OBJECTS").is_none(),
        "GIT_NO_REPLACE_OBJECTS is not in this role's environment".to_owned(),
    );
    if role == "gate" && spec.lines().any(|line| line == "worktree true") {
        let set = probe_git_past_another_registrations_write(
            &here,
            &["config", "--worktree", "core.useReplaceRefs", "true"],
        );
        note("worktree-true", set.is_ok(), format!("{set:?}"));
    }
    let trimmed = |read: Result<String, String>| read.map(|out| out.trim().to_owned());
    for line in spec.lines() {
        let (kind, rest) = line.split_once(' ').unwrap_or((line, ""));
        let (first, second) = rest.split_once(' ').unwrap_or((rest, ""));
        match kind {
            "include" => {
                let origin = probe_git(
                    &here,
                    &[
                        "config",
                        "-z",
                        "--show-origin",
                        "--get",
                        "core.useReplaceRefs",
                    ],
                );
                let expected = format!("file:{}\0false\0", rest.replace('\\', "/"));
                let read = origin.clone().map(|origin| origin.replace('\\', "/"));
                note("include", read == Ok(expected), format!("{origin:?}"));
            }
            "blob" => {
                let read = trimmed(probe_git(&here, &["cat-file", "-p", first]));
                note("blob", read.as_deref() == Ok(second), format!("{read:?}"));
            }
            "tree" => {
                let read = trimmed(probe_git(
                    &here,
                    &["rev-parse", &format!("{first}:inner.txt")],
                ));
                note("tree", read.as_deref() == Ok(second), format!("{read:?}"));
            }
            "commit" => {
                let read = trimmed(probe_git(&here, &["log", "-1", "--format=%s", first]));
                note("commit", read.as_deref() == Ok(second), format!("{read:?}"));
            }
            "candidate" if role == "worker" => {
                fs_write(here.join("candidate.txt"), format!("{first}\n"))
                    .expect("the worker's candidate");
                let replacing = dir.join(format!("replacing-{}", std::process::id()));
                fs_write(&replacing, format!("{second}\n")).expect("the replacing content");
                let recorded = trimmed(probe_git(&here, &["hash-object", "-w", "candidate.txt"]));
                let replacement = trimmed(probe_git(
                    &here,
                    &["hash-object", "-w", &replacing.to_string_lossy()],
                ));
                let installed = match (&recorded, &replacement) {
                    (Ok(recorded), Ok(replacement)) => {
                        probe_git(&here, &["replace", "-f", recorded, replacement])
                    }
                    _ => Err(format!("{recorded:?} {replacement:?}")),
                };
                note(
                    "candidate-replaced",
                    installed.is_ok(),
                    format!("{installed:?}"),
                );
                let read = match &recorded {
                    Ok(recorded) => trimmed(probe_git(&here, &["cat-file", "-p", recorded])),
                    Err(error) => Err(error.clone()),
                };
                note(
                    "candidate",
                    read.as_deref() == Ok(first),
                    format!("{read:?}"),
                );
            }
            "candidate" => {
                let read = trimmed(probe_git(&here, &["show", "HEAD:candidate.txt"]));
                note(
                    "candidate",
                    read.as_deref() == Ok(first),
                    format!("{read:?}"),
                );
                let recorded = trimmed(probe_git(&here, &["hash-object", "candidate.txt"]));
                let listed = trimmed(probe_git(&here, &["replace", "-l"]));
                note(
                    "candidate-replacement-installed",
                    matches!((&recorded, &listed), (Ok(id), Ok(list)) if list.lines().any(|line| line == id)),
                    format!("{recorded:?} in {listed:?}"),
                );
                let diff = probe_git(&here, &["diff", "--quiet", "--exit-code", "HEAD"]);
                note("diff", diff.is_ok(), format!("{diff:?}"));
                let status = trimmed(probe_git(&here, &["status", "--porcelain"]));
                note("status", status.as_deref() == Ok(""), format!("{status:?}"));
            }
            "worktree" => {}
            _ => note(
                "spec",
                false,
                format!("a spec line this probe cannot read: {line:?}"),
            ),
        }
    }
    let outside = format!("fixture-{role}-{}", std::process::id());
    for (place, parent, name) in [
        ("inside", here.clone(), INSIDE_FIXTURE),
        ("outside", dir.join("fixtures"), outside.as_str()),
    ] {
        if place == "inside" {
            let deepest = parent
                .join(name)
                .join(".git")
                .join("refs")
                .join("replace")
                .join(format!("{}.lock", "0".repeat(40)));
            let length = deepest.to_string_lossy().chars().count();
            note(
                "path-budget",
                !cfg!(windows) || length < WINDOWS_MAX_PATH,
                format!("{length} {}", deepest.display()),
            );
        }
        let read = probe_fixture(&parent, name);
        note(
            &format!("fixture-{place}"),
            read.as_deref() == Ok("replacing"),
            format!("{read:?}"),
        );
    }
    let failed = record.iter().any(|line| line.contains(" FAIL "));
    let log = dir.join("log");
    fs_create_dir_all(&log).expect("the record's directory");
    fs_write(
        log.join(format!(
            "{role}-{}-{}",
            std::process::id(),
            crate::ulid::ulid()
        )),
        record.join("\n") + "\n",
    )
    .expect("the record");
    if role == "gate" && failed {
        std::process::exit(1);
    }
}

#[test]
#[ignore = "a v0.1 worker the role witnesses start"]
fn v1_role_probe_worker() {
    v1_role_probe("worker");
}

#[test]
#[ignore = "a v0.1 gate the role witnesses start"]
fn v1_role_probe_gate() {
    v1_role_probe("gate");
}

#[test]
#[ignore = "a v0.1 reviewer the role witnesses start"]
fn v1_role_probe_reviewer() {
    if std::env::var_os(ROLE_PROBE).is_none() {
        return;
    }
    v1_role_probe("reviewer");
    write_all_to(
        &mut std::io::stdout(),
        format!("{REVIEW_MARKER}\n").as_bytes(),
    )
    .expect("the review marker");
}

fn take_role_records(probe: &Path) -> Vec<String> {
    let log = probe.join("log");
    let mut lines = Vec::new();
    let mut entries: Vec<PathBuf> = fs::read_dir(&log)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .collect()
        })
        .unwrap_or_default();
    entries.sort();
    for entry in entries {
        let text = fs::read_to_string(&entry).expect("a role's record");
        lines.extend(text.lines().map(str::to_owned));
        fs_remove_file(&entry).expect("the record, taken");
    }
    lines
}

fn assert_every_role_read_the_recorded_graph(records: &[String], when: &str) {
    for role in ["worker", "gate", "reviewer"] {
        assert!(
            records
                .iter()
                .any(|line| line.starts_with(&format!("{role} "))),
            "{when}: no {role} ran a probe: {records:#?}"
        );
    }
    let failed: Vec<&String> = records
        .iter()
        .filter(|line| !line.contains(" ok "))
        .collect();
    assert!(failed.is_empty(), "{when}: {failed:#?}");
}

fn take_role_and_operator_records(probe: &Path) -> (Vec<String>, Vec<String>) {
    take_role_records(probe)
        .into_iter()
        .partition(|line| !line.starts_with("operator "))
}

fn challenge_every_scope(truthful: &Path, probe: &Path) -> Vec<(&'static str, std::ffi::OsString)> {
    vec![
        ("GIT_CONFIG_SYSTEM", truthful.as_os_str().to_owned()),
        ("GIT_CONFIG_NOSYSTEM", "0".into()),
        ("GIT_CONFIG_GLOBAL", truthful.as_os_str().to_owned()),
        ("GIT_CONFIG_COUNT", "1".into()),
        ("GIT_CONFIG_KEY_0", "core.useReplaceRefs".into()),
        ("GIT_CONFIG_VALUE_0", "true".into()),
        (
            "GIT_CONFIG_PARAMETERS",
            "'core.useReplaceRefs'='true'".into(),
        ),
        (ROLE_PROBE, probe.as_os_str().to_owned()),
    ]
}

const OVERLAY_SAYS_TRUE: [(&str, &str); 4] = [
    ("GIT_CONFIG_COUNT", "1"),
    ("GIT_CONFIG_KEY_0", "core.useReplaceRefs"),
    ("GIT_CONFIG_VALUE_0", "true"),
    ("GIT_CONFIG_PARAMETERS", "'core.useReplaceRefs'='true'"),
];

fn install_a_replaced_graph(repo: &Path, probe: &Path) -> (String, String) {
    fs_create_dir_all(repo.join("dir")).expect("the replaced tree's directory");
    fs_write(repo.join("blob.txt"), "recorded-blob\n").expect("the replaced blob");
    fs_write(repo.join("dir").join("inner.txt"), "recorded-tree\n").expect("the replaced tree");
    git_in(repo, &["add", "-A"]);
    git_in(repo, &["commit", "-q", "-m", "recorded-commit"]);
    let id = |spec: &str| git_in(repo, &["rev-parse", spec]).trim().to_owned();
    let (commit, blob, tree, inner) = (
        id("HEAD"),
        id("HEAD:blob.txt"),
        id("HEAD:dir"),
        id("HEAD:dir/inner.txt"),
    );
    let written = |name: &str, content: &str| {
        let file = probe.join(name);
        fs_write(&file, content).expect("a replacing object's content");
        git_in(repo, &["hash-object", "-w", &file.to_string_lossy()])
            .trim()
            .to_owned()
    };
    let replacing_blob = written("replacing-blob", "replacing-blob\n");
    let replacing_inner = written("replacing-inner", "replacing-tree\n");
    let index = probe.join("replacing-index");
    let with_index = |args: &[&str]| {
        let out = TestCommand::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .env("GIT_INDEX_FILE", &index)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    with_index(&[
        "update-index",
        "--add",
        "--cacheinfo",
        &format!("100644,{replacing_inner},inner.txt"),
    ]);
    let replacing_tree = with_index(&["write-tree"]);
    let replacing_commit = git_in(
        repo,
        &[
            "commit-tree",
            &id("HEAD^{tree}"),
            "-p",
            "HEAD^",
            "-m",
            "replacing-commit",
        ],
    )
    .trim()
    .to_owned();
    git_in(repo, &["replace", &blob, &replacing_blob]);
    git_in(repo, &["replace", &tree, &replacing_tree]);
    git_in(repo, &["replace", &commit, &replacing_commit]);
    crate::workspace_manager::fixture::pin_replacement_refs_in(repo);
    git_in(repo, &["config", "extensions.worktreeConfig", "true"]);
    git_in(
        repo,
        &["config", "--worktree", "core.useReplaceRefs", "true"],
    );
    (
        blob.clone(),
        format!(
            "blob {blob} recorded-blob\ntree {tree} {inner}\ncommit {commit} recorded-commit\n\
             candidate recorded-candidate replacing-candidate\nworktree true\n"
        ),
    )
}

fn assert_every_scope_says_true(repo: &Path) {
    let scopes = git_in(
        repo,
        &["config", "--show-scope", "--get-all", "core.useReplaceRefs"],
    );
    for scope in ["system", "global", "local", "worktree"] {
        assert!(
            scopes.lines().any(|line| line == format!("{scope}\ttrue")),
            "the challenge must reach Git at `{scope}` scope: {scopes:?}"
        );
    }
    assert_eq!(
        scopes
            .lines()
            .filter(|line| *line == "command\ttrue")
            .count(),
        2,
        "and at command scope twice, `GIT_CONFIG_COUNT` and `GIT_CONFIG_PARAMETERS`: {scopes:?}"
    );
    assert!(
        !scopes.contains("false"),
        "nothing the operator has says `false`: {scopes:?}"
    );
}

fn configuration_of(repo: &Path, also: &[&Path]) -> Vec<(PathBuf, Vec<u8>)> {
    let common = PathBuf::from(
        git_in(
            repo,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )
        .trim(),
    );
    let mut files: Vec<PathBuf> = also.iter().map(|file| file.to_path_buf()).collect();
    let mut named: Vec<PathBuf> = fs::read_dir(&common)
        .expect("the common directory")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("config"))
        })
        .collect();
    named.sort();
    files.extend(named);
    files
        .into_iter()
        .map(|file| {
            let bytes = fs::read(&file).expect("a configuration file");
            (file, bytes)
        })
        .collect()
}

#[test]
fn the_v1_conductor_keeps_every_role_on_the_recorded_graph_of_its_own_repository() {
    let tree = temp_engine_scratch("v1-role-graph");
    let truthful = tree.path().join("true.gitconfig");
    fs_write(&truthful, "[core]\n\tuseReplaceRefs = true\n").expect("a `true` for two scopes");
    let status = crate::workspace_manager::fixture::run_challenged_replacement_witness_child(
        "engine::tests::facade_and_probes::v1_role_graph_helper",
        &challenge_every_scope(&truthful, tree.path()),
    );
    assert!(
        status.success(),
        "the child runs and resumes a v0.1 run whose worker, gates and reviewers each read \
         a repository with blob, tree and commit replacements, under `core.useReplaceRefs = \
         true` at every scope, and ended {status:?}"
    );
}

#[test]
#[ignore = "subprocess helper"]
fn v1_role_graph_helper() {
    if std::env::var_os(crate::workspace_manager::fixture::REPLACEMENT_WITNESS).is_none() {
        return;
    }
    let probe = PathBuf::from(std::env::var_os(ROLE_PROBE).expect("the probe's directory"));
    let truthful = PathBuf::from(std::env::var_os("GIT_CONFIG_GLOBAL").expect("the challenge"));
    fs_create_dir_all(probe.join("fixtures")).expect("the fixtures' parent");
    fs_create_dir_all(probe.join("log")).expect("the records' directory");

    let (_tree, repo) = temp_engine_repo("v1g");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some(&format!(
            "[interaction]\nmode = \"never\"\n\n\
             [routing]\nimplement = {{ chain = [\"small\"], attempts_per = 1 }}\n\n{}",
            role_probe_gates()
        )),
    );
    let (blob, spec) = install_a_replaced_graph(&repo, &probe);
    let include = private_root_for(&repo)
        .join("git")
        .join("recorded-objects.gitconfig");
    fs_write(
        probe.join("spec"),
        format!("include {}\n{spec}", include.display()),
    )
    .expect("the probe's spec");
    assert_every_scope_says_true(&repo);
    assert_eq!(
        git_in(&repo, &["cat-file", "-p", &blob]).trim(),
        "replacing-blob",
        "the operator's own Git honours the replacements, or nothing below is measured"
    );
    let configuration = configuration_of(&repo, &[&truthful]);

    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let probing =
        RoleProbe::new(&OVERLAY_SAYS_TRUE).reading_as_the_operator(&probe.join("log"), &blob);
    let first = run_with(
        &opts,
        &source(vec![Effect::EditFile], vec![ReviewBehavior::Fail]).probing_with(probing.clone()),
    )
    .expect("the first run");
    assert_eq!(first.outcome(), RunOutcome::Parked, "{first:?}");
    let (records, operator) = take_role_and_operator_records(&probe);
    assert_every_role_read_the_recorded_graph(&records, "the first run");
    assert!(
        !operator.is_empty()
            && operator
                .iter()
                .all(|line| line == "operator blob replacing-blob"),
        "while the run's roles read the recorded graph, the operator's own Git kept reading \
         the replacements: {operator:?}"
    );
    assert_eq!(
        configuration_of(&repo, &[&truthful]),
        configuration,
        "the run changed no Git configuration"
    );
    assert_eq!(
        fs::read(&include).expect("the include"),
        crate::runner::host::RECORDED_OBJECTS_INCLUDE
    );

    fs_remove_file(&include).expect("the include, gone before the resume");
    let question = first
        .questions
        .first()
        .expect("a question was raised")
        .question
        .id
        .to_string();
    submit_answer(
        &repo,
        &question[..8],
        crate::answer::Reply::Text("the widget lives in src/widget.rs".to_owned()),
    )
    .expect("answer");
    let resumed = resume_with(
        &resume_options(&repo, &first.run_id),
        &source(vec![Effect::EditFile], vec![ReviewBehavior::Pass]).probing_with(probing),
    )
    .expect("the resume");
    assert_eq!(resumed.outcome(), RunOutcome::Complete, "{resumed:?}");
    assert!(committed(&resumed, "t1"), "{resumed:?}");
    let (records, operator) = take_role_and_operator_records(&probe);
    assert_every_role_read_the_recorded_graph(&records, "the resume");
    assert!(
        !operator.is_empty()
            && operator
                .iter()
                .all(|line| line == "operator blob replacing-blob"),
        "{operator:?}"
    );
    assert_eq!(
        fs::read(&include).expect("the include the resume wrote again"),
        crate::runner::host::RECORDED_OBJECTS_INCLUDE
    );
    assert_eq!(
        configuration_of(&repo, &[&truthful]),
        configuration,
        "the resume changed no Git configuration"
    );
    assert_eq!(
        git_in(&repo, &["cat-file", "-p", &blob]).trim(),
        "replacing-blob",
        "and afterwards the operator's Git still honours the replacements"
    );
    assert_eq!(
        git_in(
            &repo,
            &[
                "--no-replace-objects",
                "-c",
                "core.useReplaceRefs=false",
                "show",
                "HEAD:candidate.txt"
            ]
        )
        .trim(),
        "recorded-candidate",
        "the task committed the bytes its worker wrote, not the replacement it installed"
    );
}

fn write_probe_spec(probe: &Path, entry: &Path, spec: &str) {
    for directory in ["fixtures", "log"] {
        fs_create_dir_all(probe.join(directory)).expect("the probe's directories");
    }
    fs_write(
        probe.join("spec"),
        format!("include {}\n{spec}", include_for(entry).display()),
    )
    .expect("the probe's spec");
}

#[test]
fn a_gate_that_replaces_objects_in_its_own_fixture_passes_under_the_v1_runner() {
    let tree = temp_engine_scratch("v1-own-fixture");
    let status = crate::workspace_manager::fixture::run_challenged_replacement_witness_child(
        "engine::tests::facade_and_probes::v1_own_fixture_helper",
        &[(ROLE_PROBE, tree.path().as_os_str().to_owned())],
    );
    assert!(
        status.success(),
        "the child runs a v0.1 task in a repository with nothing under `refs/replace/`, \
         whose worker, gate and reviewer each create a repository of their own, install a \
         replacement in it and read it back, and ended {status:?}"
    );
}

#[test]
#[ignore = "subprocess helper"]
fn v1_own_fixture_helper() {
    if std::env::var_os(crate::workspace_manager::fixture::REPLACEMENT_WITNESS).is_none() {
        return;
    }
    crate::workspace_manager::fixture::assert_replacement_controls_pinned("v1-own-fixture");
    let probe = PathBuf::from(std::env::var_os(ROLE_PROBE).expect("the probe's directory"));
    let (_tree, repo) = temp_engine_repo("v1o");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 depends= -->\n",
        Some(&format!(
            "[interaction]\nmode = \"never\"\n\n{}",
            role_probe_gates()
        )),
    );
    assert!(
        git_in(&repo, &["replace", "-l"]).trim().is_empty(),
        "the managed repository holds no replacement"
    );
    write_probe_spec(&probe, &repo, "");
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let report = run_with(
        &opts,
        &fake(Effect::EditFile).probing_with(RoleProbe::new(&[])),
    )
    .expect("the run");
    let (records, _) = take_role_and_operator_records(&probe);
    assert_eq!(
        report.outcome(),
        RunOutcome::Complete,
        "{report:?}\n{records:#?}"
    );
    assert_every_role_read_the_recorded_graph(&records, "the run");
}

#[test]
fn a_refused_an_interrupted_and_a_resumed_v1_run_leave_git_configuration_as_they_found_it() {
    let tree = temp_engine_scratch("v1-configuration");
    let truthful = tree.path().join("true.gitconfig");
    fs_write(&truthful, "[core]\n\tuseReplaceRefs = true\n").expect("a `true` for two scopes");
    let status = crate::workspace_manager::fixture::run_challenged_replacement_witness_child(
        "engine::tests::facade_and_probes::v1_configuration_helper",
        &challenge_every_scope(&truthful, tree.path()),
    );
    assert!(
        status.success(),
        "the child refuses a run over a dirty checkout, kills one inside its attempt and \
         resumes it, comparing every Git configuration file after each, and ended {status:?}"
    );
}

#[test]
#[ignore = "subprocess helper"]
fn v1_configuration_helper() {
    if std::env::var_os(crate::workspace_manager::fixture::REPLACEMENT_WITNESS).is_none() {
        return;
    }
    let probe = PathBuf::from(std::env::var_os(ROLE_PROBE).expect("the probe's directory"));
    let truthful = PathBuf::from(std::env::var_os("GIT_CONFIG_GLOBAL").expect("the challenge"));
    let (_tree, repo) = temp_engine_repo("v1c");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some(&format!(
            "[interaction]\nmode = \"never\"\n\n\
             [routing]\nimplement = {{ chain = [\"small\"], attempts_per = 1 }}\n\n{}",
            role_probe_gates()
        )),
    );
    let (blob, spec) = install_a_replaced_graph(&repo, &probe);
    write_probe_spec(&probe, &repo, &spec);
    assert_every_scope_says_true(&repo);
    let configuration = configuration_of(&repo, &[&truthful]);
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));

    fs_write(repo.join("stray.txt"), "stray\n").expect("a stray file");
    let refused = run_with(
        &opts,
        &fake(Effect::EditFile).probing_with(RoleProbe::new(&OVERLAY_SAYS_TRUE)),
    )
    .expect_err("a checkout with a stray file is refused")
    .to_string();
    assert!(refused.contains("not clean"), "{refused}");
    assert_eq!(
        configuration_of(&repo, &[&truthful]),
        configuration,
        "a refused run changed no Git configuration"
    );
    fs_remove_file(repo.join("stray.txt")).expect("the stray file, gone");

    let died = TestCommand::new(std::env::current_exe().expect("this test binary"))
        .args([
            "--exact",
            "engine::tests::facade_and_probes::v1_interrupted_run_helper",
            "--ignored",
            "--nocapture",
        ])
        .env("UPSTROKE_V1_INTERRUPTED_REPO", &repo)
        .output()
        .expect("spawn the run that dies");
    assert_eq!(
        died.status.code(),
        Some(CRASH_EXIT_CODE),
        "the run must die inside its attempt: {}",
        String::from_utf8_lossy(&died.stderr)
    );
    assert_eq!(
        configuration_of(&repo, &[&truthful]),
        configuration,
        "an interrupted run changed no Git configuration"
    );
    let run_id = rundir::latest_run(&repo).expect("the interrupted run");

    let include = include_for(&repo);
    fs_remove_file(&include).expect("the include both runs wrote, gone before the resume");
    let resumed = resume_with(
        &resume_options(&repo, &run_id),
        &fake(Effect::EditFile).probing_with(
            RoleProbe::new(&OVERLAY_SAYS_TRUE).reading_as_the_operator(&probe.join("log"), &blob),
        ),
    )
    .expect("the resume");
    let (records, operator) = take_role_and_operator_records(&probe);
    assert_eq!(
        resumed.outcome(),
        RunOutcome::Complete,
        "{resumed:?}\n{records:#?}"
    );
    assert_every_role_read_the_recorded_graph(&records, "the resume of an interrupted run");
    assert!(
        !operator.is_empty()
            && operator
                .iter()
                .all(|line| line == "operator blob replacing-blob"),
        "{operator:?}"
    );
    assert_eq!(
        fs::read(&include).expect("the include the resume wrote again"),
        crate::runner::host::RECORDED_OBJECTS_INCLUDE
    );
    assert_eq!(
        configuration_of(&repo, &[&truthful]),
        configuration,
        "the resume changed no Git configuration"
    );
}

#[test]
#[ignore = "spawned by the configuration witness"]
fn v1_interrupted_run_helper() {
    let Some(repo) = std::env::var_os("UPSTROKE_V1_INTERRUPTED_REPO") else {
        return;
    };
    let repo = PathBuf::from(repo);
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let _ = run_with(
        &opts,
        &fake(Effect::Exit).probing_with(RoleProbe::new(&OVERLAY_SAYS_TRUE)),
    );
    std::process::exit(0);
}

#[test]
fn sibling_v1_runs_in_one_repository_share_one_include_and_keep_their_roles_recorded() {
    let tree = temp_engine_scratch("v1-siblings");
    let status = crate::workspace_manager::fixture::run_challenged_replacement_witness_child(
        "engine::tests::facade_and_probes::v1_siblings_helper",
        &[(ROLE_PROBE, tree.path().as_os_str().to_owned())],
    );
    assert!(
        status.success(),
        "the child starts two v0.1 runs at once, in two linked worktrees of one repository \
         with replacements, over one private root with no include in it yet, and ended \
         {status:?}"
    );
}

#[test]
#[ignore = "subprocess helper"]
fn v1_siblings_helper() {
    if std::env::var_os(crate::workspace_manager::fixture::REPLACEMENT_WITNESS).is_none() {
        return;
    }
    crate::workspace_manager::fixture::assert_replacement_controls_pinned("v1-siblings");
    let probe = PathBuf::from(std::env::var_os(ROLE_PROBE).expect("the probe's directory"));
    let (_tree, repo) = temp_engine_repo("v1s");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 depends= -->\n",
        Some(&format!(
            "[interaction]\nmode = \"never\"\n\n{}",
            role_probe_gates()
        )),
    );
    let (blob, spec) = install_a_replaced_graph(&repo, &probe);
    let home = private_root_for(&repo);
    assert!(!home.exists(), "no run has written an include yet");
    let mut checkouts = Vec::new();
    for sibling in ["a", "b"] {
        let checkout = repo.with_file_name(format!("sibling-{sibling}"));
        git_in(
            &repo,
            &[
                "--no-replace-objects",
                "-c",
                "core.useReplaceRefs=false",
                "worktree",
                "add",
                "-q",
                "-b",
                &format!("sibling-{sibling}"),
                &checkout.to_string_lossy(),
            ],
        );
        git_in(
            &checkout,
            &["config", "--worktree", "core.useReplaceRefs", "true"],
        );
        assert_eq!(
            private_root_for(&checkout),
            home,
            "both siblings' runs keep their private half, and the include, under one root"
        );
        let records = probe.join(format!("sibling-{sibling}"));
        write_probe_spec(
            &records,
            &checkout,
            &spec.replace("-candidate", &format!("-candidate-{sibling}")),
        );
        checkouts.push((sibling, checkout, records));
    }
    let configuration = configuration_of(&repo, &[]);
    let children: Vec<_> = checkouts
        .into_iter()
        .map(|(sibling, checkout, records)| {
            let child = TestCommand::new(std::env::current_exe().expect("this test binary"))
                .args([
                    "--exact",
                    "engine::tests::facade_and_probes::v1_sibling_run_helper",
                    "--ignored",
                    "--nocapture",
                ])
                .env("UPSTROKE_V1_SIBLING_CHECKOUT", &checkout)
                .env(ROLE_PROBE, &records)
                .spawn()
                .expect("spawn a sibling run");
            (sibling, records, child)
        })
        .collect();
    let ended: Vec<_> = children
        .into_iter()
        .map(|(sibling, records, mut child)| {
            (sibling, records, child.wait().expect("a sibling run"))
        })
        .collect();
    for (sibling, records, status) in ended {
        assert!(status.success(), "sibling {sibling} ended {status:?}");
        let (records, _) = take_role_and_operator_records(&records);
        assert_every_role_read_the_recorded_graph(&records, &format!("sibling {sibling}"));
    }
    assert_eq!(
        fs::read(home.join("git").join("recorded-objects.gitconfig")).expect("the shared include"),
        crate::runner::host::RECORDED_OBJECTS_INCLUDE
    );
    assert_eq!(
        configuration_of(&repo, &[]),
        configuration,
        "two runs at once changed no Git configuration"
    );
    assert_eq!(
        git_in(&repo, &["cat-file", "-p", &blob]).trim(),
        "replacing-blob",
        "and the operator's Git still honours the replacements"
    );
}

#[test]
#[ignore = "spawned by the siblings witness"]
fn v1_sibling_run_helper() {
    let Some(checkout) = std::env::var_os("UPSTROKE_V1_SIBLING_CHECKOUT") else {
        return;
    };
    let checkout = PathBuf::from(checkout);
    let mut opts = options(&checkout);
    opts.config_path = Some(checkout.join("upstroke.toml"));
    let report = run_with(
        &opts,
        &fake(Effect::EditFile).probing_with(RoleProbe::new(&[])),
    )
    .expect("a sibling run");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:?}");
}

fn probe_git_past_another_registrations_write(dir: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = TestCommand::new("git");
    command.arg("-C").arg(dir).args(args);
    probe_answer(past_another_registrations_write(
        dir,
        std::time::Instant::now() + Duration::from_secs(10),
        &mut || command.output(),
    ))
}

fn past_another_registrations_write(
    dir: &Path,
    deadline: std::time::Instant,
    run: &mut dyn FnMut() -> std::io::Result<std::process::Output>,
) -> std::io::Result<std::process::Output> {
    let mut pause = Duration::from_millis(1);
    loop {
        let output = run()?;
        let torn = anothers_empty_commondir_in(&output, dir);
        let now = std::time::Instant::now();
        if !torn || now >= deadline {
            return Ok(output);
        }
        std::thread::sleep(pause.min(deadline.saturating_duration_since(now)));
        pause = pause.saturating_mul(2).min(Duration::from_millis(50));
    }
}

fn anothers_empty_commondir_in(output: &std::process::Output, dir: &Path) -> bool {
    if output.status.code() != Some(128) {
        return false;
    }
    let Some(line) = output.stderr.strip_suffix(b"\n") else {
        return false;
    };
    let Some(registration) = line
        .strip_prefix(b"fatal: failed to read ")
        .and_then(|rest| rest.strip_suffix(b"/commondir: Success"))
    else {
        return false;
    };
    let own = dir
        .file_name()
        .map(std::ffi::OsStr::as_encoded_bytes)
        .unwrap_or_default();
    let mut components = registration.rsplit(|byte| *byte == b'/');
    let id = components.next().unwrap_or_default();
    !line.contains(&b'\n')
        && components.next() == Some(b"worktrees".as_slice())
        && !id.is_empty()
        && !id.starts_with(own)
}

fn probe_answer(output: std::io::Result<std::process::Output>) -> Result<String, String> {
    let out = output.map_err(|error| error.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

#[test]
fn a_gates_worktree_setting_is_attempted_again_only_past_another_registrations_empty_commondir() {
    let dir = Path::new("/r/store/worktrees/upstroke-gates-1-01AAAAAAAAAAAAAAAAAAAAAAAA");
    let other = "fatal: failed to read /r/.git/worktrees/upstroke-gates-2-01BBBBBBBBBBBBBBBBBBBBBBBB\
                 /commondir: Success\n";
    let own = "fatal: failed to read /r/.git/worktrees/upstroke-gates-1-01AAAAAAAAAAAAAAAAAAAAAAAA\
               /commondir: Success\n";
    let numbered = "fatal: failed to read /r/.git/worktrees/upstroke-gates-1-01AAAAAAAAAAAAAAAAAAAAAAAA1\
                    /commondir: Success\n";
    #[cfg(unix)]
    let exited = |code: i32| {
        <std::process::ExitStatus as std::os::unix::process::ExitStatusExt>::from_raw(code << 8)
    };
    #[cfg(windows)]
    let exited = |code: u32| {
        <std::process::ExitStatus as std::os::windows::process::ExitStatusExt>::from_raw(code)
    };
    #[cfg(unix)]
    let signalled =
        Some(<std::process::ExitStatus as std::os::unix::process::ExitStatusExt>::from_raw(15));
    #[cfg(not(unix))]
    let signalled: Option<std::process::ExitStatus> = None;
    let output = |status, stderr: &str| std::process::Output {
        status,
        stdout: Vec::new(),
        stderr: stderr.as_bytes().to_vec(),
    };
    let far = || std::time::Instant::now() + Duration::from_secs(60);
    let attempt = |deadline: std::time::Instant,
                   script: Vec<std::process::Output>|
     -> (Result<std::process::Output, String>, usize) {
        let mut script = script.into_iter();
        let mut probes = 0;
        let read = past_another_registrations_write(dir, deadline, &mut || {
            probes += 1;
            script
                .next()
                .ok_or_else(|| std::io::Error::other("probed past the script"))
        });
        (read.map_err(|error| error.to_string()), probes)
    };
    let torn = output(exited(128), other);
    let set = output(exited(0), "");

    assert_eq!(
        attempt(far(), vec![torn.clone(), torn.clone(), set.clone()]),
        (Ok(set.clone()), 3),
        "past two tears of another registration"
    );
    let at_once = [
        (
            output(exited(1), other),
            "the same line, with an exit that is not Git's death",
        ),
        (
            output(exited(128), other.trim_end_matches('\n')),
            "the same line, unfinished",
        ),
        (
            output(exited(128), &format!("{other}\n")),
            "the same line and an empty one after it",
        ),
        (
            output(exited(128), &format!("warning: w924\n{other}")),
            "a second line",
        ),
        (
            output(
                exited(128),
                &format!("fatal: failed to read /r/one\n{other}"),
            ),
            "two lines, each Git's death",
        ),
        (output(exited(128), own), "its own registration"),
        (
            output(exited(128), numbered),
            "its own, under the suffix Git gives a taken name",
        ),
        (
            output(
                exited(128),
                "fatal: failed to read /r/.git/worktrees/w/commondir: No such file or directory\n",
            ),
            "a removal's",
        ),
        (
            output(
                exited(128),
                "fatal: failed to read '/r/.git/worktrees/w/locked'\n",
            ),
            "a lock's",
        ),
        (
            output(
                exited(128),
                "fatal: --worktree cannot be used with multiple working trees\n",
            ),
            "another refusal",
        ),
    ]
    .into_iter()
    .chain(signalled.map(|status| {
        (
            output(status, other),
            "the same line from a Git a signal ended",
        )
    }));
    for (answer, why) in at_once {
        assert_eq!(
            attempt(far(), vec![answer.clone(), set.clone()]),
            (Ok(answer), 1),
            "{why}, at once"
        );
    }
    assert_eq!(
        attempt(std::time::Instant::now(), vec![torn.clone(), set.clone()]),
        (Ok(torn), 1),
        "a deadline already past"
    );
    assert_eq!(
        attempt(far(), vec![set.clone()]),
        (Ok(set), 1),
        "a success, at once"
    );
    assert_eq!(
        attempt(far(), Vec::new()),
        (Err("probed past the script".to_owned()), 1),
        "a probe that cannot start, at once"
    );
}

#[test]
fn a_gates_worktree_setting_answers_what_the_probe_answers_when_nothing_tears() {
    let (_tree, repo) = temp_engine_repo("w924-probe-answers");
    let missing = repo.join("w924-no-such-directory");
    for (dir, args) in [
        (repo.as_path(), &["rev-parse", "--is-inside-work-tree"][..]),
        (
            repo.as_path(),
            &["rev-parse", "--verify", "w924-no-such-revision"],
        ),
        (repo.as_path(), &["config", "--w924-no-such-option"]),
        (
            missing.as_path(),
            &["config", "--worktree", "core.useReplaceRefs", "true"],
        ),
    ] {
        assert_eq!(
            probe_git_past_another_registrations_write(dir, args),
            probe_git(dir, args),
            "{args:?} in {}",
            dir.display()
        );
    }
}

#[cfg(unix)]
fn write_the_gate_probe_stand_in(git: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;

    crate::runner::container::write_program_in_its_own_process(git, script);
    fs_set_permissions(git, fs::Permissions::from_mode(0o700)).expect("an executable Git");
}

#[cfg(target_os = "linux")]
#[test]
fn the_gate_role_probe_stand_in_writer_leaves_no_writer_in_another_threads_fork() {
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "engine::tests::facade_and_probes::gate_probe_writer_helper",
        &[],
        Duration::from_secs(180),
    );
    assert!(
        ended.status.is_some_and(|status| status.success()),
        "the isolated inherited-writer witness ended within its bound: {ended}"
    );
    assert!(
        ended.stdout.contains("1 passed"),
        "the helper must run one test: {ended}"
    );
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "subprocess helper; holds forked descriptors away from other tests"]
fn gate_probe_writer_helper() {
    let tree = temp_engine_scratch("gate-probe-writer");
    crate::runner::host::tests::inherited_writer::writes_leave_no_writer_in_another_threads_fork(
        &tree.path().join("gate probe fifo ' $name"),
        |fifo, marker| {
            write_the_gate_probe_stand_in(
                fifo,
                &crate::runner::host::tests::inherited_writer::shim_script(marker),
            );
        },
    );
}

#[cfg(unix)]
const GATE_PROBE_TREE: &str = "UPSTROKE_W924_GATE_PROBE_TREE";

#[cfg(unix)]
#[test]
fn the_gate_role_sets_its_worktree_value_again_only_past_another_registrations_empty_commondir() {
    let tree = temp_engine_scratch("w924-gate-probe");
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "engine::tests::facade_and_probes::the_gate_role_probe_cases_child",
        &[(GATE_PROBE_TREE, tree.path().as_os_str())],
        Duration::from_secs(300),
    );
    assert!(
        ended.status.is_some_and(|status| status.success()) && ended.stdout.contains("1 passed"),
        "an isolated child ran the gate role's cases within its bound: {ended}"
    );
    assert!(
        tree.path().join("ran").exists(),
        "the isolated child reached the end of its cases: {ended}"
    );
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn the_gate_role_probe_cases_child() {
    let Some(tree) = std::env::var_os(GATE_PROBE_TREE).map(PathBuf::from) else {
        return;
    };
    let other = "fatal: failed to read /r/.git/worktrees/upstroke-gates-2/commondir: Success";
    let own = "fatal: failed to read /r/.git/worktrees/upstroke-gates-1/commondir: Success";
    let refused = format!("Err({other:?})");
    for (case, stderr, ending, probes, recorded) in [
        (
            "another-registration",
            format!("{other}\\n"),
            "exit 128",
            2,
            "ok Ok(\"\")".to_owned(),
        ),
        (
            "exit-1",
            format!("{other}\\n"),
            "exit 1",
            1,
            format!("FAIL {refused}"),
        ),
        (
            "signal",
            format!("{other}\\n"),
            "kill -KILL $$",
            1,
            format!("FAIL {refused}"),
        ),
        (
            "unfinished",
            other.to_owned(),
            "exit 128",
            1,
            format!("FAIL {refused}"),
        ),
        (
            "extra-blank-line",
            format!("{other}\\n\\n"),
            "exit 128",
            1,
            format!("FAIL {refused}"),
        ),
        (
            "own-registration",
            format!("{own}\\n"),
            "exit 128",
            1,
            format!("FAIL Err({own:?})"),
        ),
        (
            "unrelated",
            "fatal: w924 unrelated\\n".to_owned(),
            "exit 128",
            1,
            "FAIL Err(\"fatal: w924 unrelated\")".to_owned(),
        ),
    ] {
        let place = tree.join(case);
        let here = place.join("upstroke-gates-1");
        let probe = place.join("probe");
        let bin = place.join("bin");
        for directory in [&here, &probe, &bin] {
            fs_create_dir_all(directory).expect("the case's directories");
        }
        fs_write(probe.join("spec"), "worktree true\n").expect("the gate's spec");
        let calls = place.join("calls");
        let answered = place.join("answered");
        let git = bin.join("git");
        write_the_gate_probe_stand_in(
            &git,
            &format!(
                "#!/bin/sh\n\
                 if [ \"$3 $4 $5 $6\" = 'config --worktree core.useReplaceRefs true' ]; then\n\
                 \x20 echo probed >> \"$UPSTROKE_W924_CALLS\"\n\
                 \x20 if [ ! -e \"$UPSTROKE_W924_ANSWERED\" ]; then\n\
                 \x20   : > \"$UPSTROKE_W924_ANSWERED\"\n\
                 \x20   printf '{stderr}' >&2\n\
                 \x20   {ending}\n\
                 \x20 fi\n\
                 \x20 exit 0\n\
                 fi\n\
                 exit 1\n"
            ),
        );
        TestCommand::new(std::env::current_exe().expect("this test binary"))
            .args([
                "--exact",
                "engine::tests::facade_and_probes::v1_role_probe_gate",
                "--ignored",
                "--nocapture",
            ])
            .current_dir(&here)
            .env(ROLE_PROBE, &probe)
            .env("UPSTROKE_W924_CALLS", &calls)
            .env("UPSTROKE_W924_ANSWERED", &answered)
            .env(
                "PATH",
                std::env::join_paths([bin.as_path(), Path::new("/usr/bin"), Path::new("/bin")])
                    .expect("a synthetic PATH"),
            )
            .output()
            .expect("the gate role");
        let records: Vec<_> = fs::read_dir(probe.join("log"))
            .expect("the gate's records")
            .map(|entry| fs::read_to_string(entry.expect("a record").path()).expect("its text"))
            .collect();
        let setting: Vec<_> = records
            .iter()
            .flat_map(|record| record.lines())
            .filter_map(|line| line.strip_prefix("gate worktree-true "))
            .collect();
        assert_eq!(setting, [recorded.as_str()], "{case}: {records:#?}");
        assert_eq!(
            fs::read_to_string(&calls)
                .expect("the setting's calls")
                .lines()
                .count(),
            probes,
            "{case}"
        );
    }
    fs_write(tree.join("ran"), "").expect("the child's record that its cases ran");
}

#[test]
fn the_v1_include_names_the_managed_repository_however_its_path_is_spelled() {
    let tree = temp_engine_scratch("v1-shapes");
    let status = crate::workspace_manager::fixture::run_challenged_replacement_witness_child(
        "engine::tests::facade_and_probes::v1_shapes_helper",
        &[(ROLE_PROBE, tree.path().as_os_str().to_owned())],
    );
    assert!(
        status.success(),
        "the child runs a v0.1 task in repositories with replacements whose paths carry \
         glob characters, spaces and a quote, that are entered through a symbolic link, \
         keep their Git directory elsewhere or behind a link, are linked worktrees, or are \
         spelled in another case, and ended {status:?}"
    );
}

fn shaped_engine_repo(repo: &Path) {
    git_in(repo, &["config", "user.email", "test@upstroke.local"]);
    git_in(repo, &["config", "user.name", "upstroke tests"]);
    fs_write(repo.join("README.md"), "seed\n").expect("seed");
    seed(
        repo,
        "## Implement the widget\n<!-- upstroke: id=t1 depends= -->\n",
        Some(&format!(
            "[interaction]\nmode = \"never\"\n\n{}",
            role_probe_gates()
        )),
    );
}

#[test]
#[ignore = "subprocess helper"]
fn v1_shapes_helper() {
    if std::env::var_os(crate::workspace_manager::fixture::REPLACEMENT_WITNESS).is_none() {
        return;
    }
    crate::workspace_manager::fixture::assert_replacement_controls_pinned("v1-shapes");
    let probe = PathBuf::from(std::env::var_os(ROLE_PROBE).expect("the probe's directory"));
    let tree = temp_engine_scratch("v1p");
    let root = tree.path();
    let init = |repo: &Path, args: &[&str]| {
        fs_create_dir_all(repo).expect("the repository's directory");
        let mut all = vec!["init", "-q", "-b", "main"];
        all.extend_from_slice(args);
        git_in(repo, &all);
    };
    let mut shapes: Vec<(&str, PathBuf)> = Vec::new();

    let spelled = if cfg!(windows) {
        "a [x] '"
    } else {
        "a [x]*? '"
    };
    let repo = root.join(spelled).join("repo");
    init(&repo, &[]);
    shapes.push(("glob characters, spaces and a quote", repo));

    let store = root.join("s").join("store.git");
    let repo = root.join("s").join("repo");
    init(&repo, &["--separate-git-dir", &store.to_string_lossy()]);
    shapes.push(("a separate Git directory", repo));

    let main = root.join("l").join("main");
    init(&main, &[]);
    shaped_engine_repo(&main);
    let repo = root.join("l").join("repo");
    git_in(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "linked",
            &repo.to_string_lossy(),
        ],
    );
    shapes.push(("entered through a linked worktree", repo));

    #[cfg(unix)]
    {
        let real = root.join("e").join("real");
        init(&real, &[]);
        let link = root.join("e").join("repo");
        fs_symlink(&real, &link).expect("a link to the repository");
        shapes.push(("entered through a symbolic link", link));

        let repo = root.join("g").join("repo");
        init(&repo, &[]);
        let elsewhere = root.join("g").join("elsewhere.git");
        fs_rename(repo.join(".git"), &elsewhere).expect("the Git directory, moved");
        fs_symlink(&elsewhere, repo.join(".git")).expect("a link to it");
        shapes.push(("a Git directory behind a symbolic link", repo));
    }
    if cfg!(any(windows, target_os = "macos")) {
        let repo = root.join("c").join("repo");
        init(&repo, &[]);
        shapes.push(("spelled in another case", root.join("c").join("REPO")));
    }

    for (shape, entry) in shapes {
        if shape != "entered through a linked worktree" {
            shaped_engine_repo(&entry);
        }
        let (blob, spec) = install_a_replaced_graph(&entry, &probe);
        write_probe_spec(&probe, &entry, &spec);
        let mut opts = options(&entry);
        opts.config_path = Some(entry.join("upstroke.toml"));
        let report = run_with(
            &opts,
            &fake(Effect::EditFile).probing_with(RoleProbe::new(&[])),
        )
        .unwrap_or_else(|error| panic!("{shape}: the run: {error}"));
        let (records, _) = take_role_and_operator_records(&probe);
        assert_eq!(
            report.outcome(),
            RunOutcome::Complete,
            "{shape}: {report:?}\n{records:#?}"
        );
        assert_every_role_read_the_recorded_graph(&records, shape);
        assert_eq!(
            git_in(&entry, &["cat-file", "-p", &blob]).trim(),
            "replacing-blob",
            "{shape}: the operator's Git still honours the replacements"
        );
    }
}
