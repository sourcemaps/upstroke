#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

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

pub(super) fn run_the_engine_facade_blanked_region_guard_checks_blanked_and_retained_bytes() {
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

pub(super) fn run_the_engine_facade_exposes_exactly_the_items_the_packet_enumerates() {
    use std::collections::BTreeSet;

    let raw = include_str!("../../mod.rs");
    let blanked = crate::effects::production_code(raw);
    let source: &str = &blanked;
    assert_blanked_region("src/engine/mod.rs", raw, source, 2);

    assert_eq!(
        top_level_public_fns(source),
        BTreeSet::new(),
        "the engine facade declares a public function of its own again; its four entry points \
         are defined in the conductor modules they drive and re-exported here"
    );
    let entry_points: BTreeSet<String> = public_facade_entry_points().into_iter().collect();
    assert_eq!(
        entry_points,
        ["run", "run_with", "run_harness", "resume"]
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
            include_str!("../../coordinator.rs"),
            "run_harness_on",
        ),
        (
            "resume",
            include_str!("../../resume.rs"),
            "resume_harness_on",
        ),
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
    top_level_fns(production, "pub fn ")
}

fn top_level_fns<'a>(
    production: &'a str,
    declaration: &str,
) -> std::collections::BTreeSet<&'a str> {
    production
        .lines()
        .filter_map(|line| line.strip_prefix(declaration))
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
    let production = crate::effects::production_code(include_str!("../../mod.rs"));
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

/// The resumes that only this crate can call, in the order of their names. They
/// go on in the folder the log records when they are given no private root, so
/// the facade does not export them.
fn crate_only_resume_entry_points() -> Vec<String> {
    let production = crate::effects::production_code(include_str!("../../resume.rs"));
    top_level_fns(&production, "pub(crate) fn ")
        .into_iter()
        .map(str::to_owned)
        .collect()
}

pub(super) fn run_every_public_write_coordinator_entry_point_establishes_containment() {
    let (_tree, repo) = temp_engine_repo("containment-facade");
    let mut run_opts = options(&repo);
    run_opts.plan_path = repo.join("absent-plan.md");
    let (_legacy_tree, legacy_repo, legacy_run) = parked_run("containment-facade-resume");
    fs_remove_file(legacy_repo.join("plan.md")).expect("the recorded run's plan, removed");
    let resume_opts = resume_options(&legacy_repo, &legacy_run);
    let adapters = BuiltinAdapters;

    type Call<'a> = Box<dyn Fn() -> Result<RunReport, UpstrokeError> + 'a>;
    let public: Vec<(&str, Call<'_>)> = vec![
        ("run", Box::new(|| run(&run_opts))),
        ("run_with", Box::new(|| run_with(&run_opts, &adapters))),
        (
            "run_harness",
            Box::new(|| run_harness(&run_opts, &Harness::new(&adapters))),
        ),
        ("resume", Box::new(|| resume(&resume_opts))),
    ];
    let crate_only: Vec<(&str, Call<'_>)> = vec![
        (
            "resume_with",
            Box::new(|| resume_with(&resume_opts, &adapters)),
        ),
        (
            "resume_harness",
            Box::new(|| resume_harness(&resume_opts, &Harness::new(&adapters))),
        ),
    ];

    let names = |calls: &[(&str, Call<'_>)]| -> Vec<String> {
        let mut names: Vec<String> = calls.iter().map(|(name, _)| (*name).to_owned()).collect();
        names.sort_unstable();
        names
    };
    assert_eq!(
        names(&public),
        public_facade_entry_points(),
        "a public engine entry point is not driven here; every one of them makes its caller a \
         write coordinator"
    );
    assert_eq!(
        names(&crate_only),
        crate_only_resume_entry_points(),
        "a `pub(crate)` function of `engine::resume` is not driven here; every one of them makes \
         its caller a write coordinator"
    );
    assert_eq!(
        (public.len(), crate_only.len()),
        (4, 2),
        "four public entry points and two that only this crate can call"
    );

    for (name, call) in public.iter().chain(&crate_only) {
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

pub(super) fn run_no_read_only_public_entry_point_establishes_containment() {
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
        (
            "planner::prepare::prepare",
            Box::new(|| {
                let config = scratch.join("planner.toml");
                let pinned = concat!(
                    "[[pins]]\ntier = \"frontier\"\nagent = \"antigravity\"\n",
                    "model = \"gemini-4-neon\"\neffort = \"low\"\n",
                );
                fs_write(&config, pinned).expect("the planner's config");
                let options = crate::planner::prepare::Options {
                    output: scratch.join("plan.md"),
                    brief: crate::planner::prepare::Brief::Text("Plan the work.".to_owned()),
                    config: Some(config),
                    pools: Some(no_pools()),
                };
                let refused = crate::planner::prepare::prepare(&options).err();
                assert_eq!(
                    refused, None,
                    "the entry is counted on a prepared request, not on a refusal"
                );
            }),
        ),
        (
            "skill::status",
            Box::new(|| {
                let home = crate::skill::Home::check(Some(scratch.clone()));
                assert!(
                    home.is_ok(),
                    "the entry is counted on a look at a home, not on a refusal: {home:?}"
                );
                let _ = home.map(|home| crate::skill::status(&home));
            }),
        ),
    ];
    assert_eq!(
        read_only.len(),
        8,
        "eight library entry points, where the binary's dispatch table has nine read-only \
         subcommands and `amend` has no entry here"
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

pub(super) fn run_a_facade_run_refuses_before_any_effect_when_containment_fails() {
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

pub(super) fn run_a_facade_resume_refuses_before_any_effect_when_containment_fails() {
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
