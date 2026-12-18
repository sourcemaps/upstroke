#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]
#[cfg(unix)]
use super::source_scan::{
    Naming, UNARMED_LAUNCHERS, block_end, clippy_refuses_the_primitives_in, enclosing_fn,
    identifier_occurrences, namings, primitive_namings,
};
#[cfg(unix)]
use std::collections::BTreeSet;
#[cfg(unix)]
use std::path::{Path, PathBuf};

#[cfg(unix)]
pub(super) fn every_container_start_in_production_is_reached_only_through_a_covered_launch() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    let mut stack = vec![src.clone()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("src is readable") {
            let path = entry.expect("a directory entry").path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                files.push(path);
            }
        }
    }
    files.sort();
    let test_modules = crate::effects::census_domain::whole_file_test_modules(&src, &files, 13);
    assert!(
        test_modules.contains(
            &src.join("runner")
                .join("container")
                .join("exec")
                .join("tests.rs")
        ),
        "src/runner/container/exec/tests.rs is declared `#[cfg(test)] mod tests;` and the scan \
         has to know it"
    );
    let relative = |path: &Path| {
        path.strip_prefix(env!("CARGO_MANIFEST_DIR"))
            .unwrap_or(path)
            .components()
            .map(|component| component.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/")
    };

    let mut scanned = 0_usize;
    let mut scanned_bytes = 0_usize;
    let mut found: Vec<(String, &str, Naming, Option<String>)> = Vec::new();
    let mut naming_start_container: BTreeSet<String> = BTreeSet::new();
    let mut primitives: Vec<(String, String, Option<String>)> = Vec::new();
    let mut operations: Vec<(String, String, Option<String>)> = Vec::new();
    let mut guarded = 0_usize;
    let mut unguarded: BTreeSet<String> = BTreeSet::new();
    let mut covered_launch = None;
    let mut funnels = None;
    let mut runtime_trait = None;
    let mut test_mints: Vec<(String, Option<String>)> = Vec::new();
    for path in &files {
        if test_modules.contains(path) {
            continue;
        }
        let source = std::fs::read_to_string(path).expect("a source file");
        let production = crate::effects::production_code(&source);
        let dense = production
            .as_bytes()
            .iter()
            .filter(|byte| !byte.is_ascii_whitespace())
            .count();
        assert!(dense > 0, "{}'s region is empty", path.display());
        scanned += 1;
        scanned_bytes += dense;
        let file = relative(path);
        for name in UNARMED_LAUNCHERS {
            for (kind, at) in namings(&production, name) {
                if *name == "start_container" {
                    naming_start_container.insert(file.clone());
                }
                found.push((file.clone(), name, kind, enclosing_fn(&production, at)));
            }
        }
        if clippy_refuses_the_primitives_in(&src, path) {
            guarded += 1;
        } else {
            unguarded.insert(file.clone());
            for primitive in ["create", "start"] {
                for (spelled, at) in primitive_namings(&production, primitive) {
                    primitives.push((file.clone(), spelled, enclosing_fn(&production, at)));
                }
            }
        }
        for operation in ["RuntimeOp::Create", "RuntimeOp::Start"] {
            for (at, _) in production.match_indices(operation) {
                operations.push((
                    file.clone(),
                    operation.to_owned(),
                    enclosing_fn(&production, at),
                ));
            }
        }
        for at in identifier_occurrences(&production, "without_a_reaper") {
            test_mints.push((file.clone(), enclosing_fn(&production, at)));
        }
        match file.as_str() {
            "src/runner/container/exec.rs" => covered_launch = Some(production),
            "src/runner/container/ops.rs" => funnels = Some(production),
            "src/runner/container/runtime.rs" => runtime_trait = Some(production),
            _ => {}
        }
    }
    assert!(scanned > 40, "the walk found only {scanned} source files");
    assert!(
        scanned_bytes > 750_000,
        "the {scanned} regions hold {scanned_bytes} non-whitespace bytes between them"
    );

    found.sort();
    let mut expected = vec![
        (
            "src/runner/container.rs".to_owned(),
            "create_container",
            Naming::Reexport,
            None,
        ),
        (
            "src/runner/container.rs".to_owned(),
            "start_container",
            Naming::Reexport,
            None,
        ),
        (
            "src/runner/container/exec.rs".to_owned(),
            "create_container",
            Naming::Import,
            None,
        ),
        (
            "src/runner/container/exec.rs".to_owned(),
            "start_container",
            Naming::Import,
            None,
        ),
        (
            "src/runner/container/exec.rs".to_owned(),
            "create_container",
            Naming::Call,
            Some("launch".to_owned()),
        ),
        (
            "src/runner/container/exec.rs".to_owned(),
            "start_container",
            Naming::Call,
            Some("launch".to_owned()),
        ),
        (
            "src/runner/container/exec.rs".to_owned(),
            "launch",
            Naming::Field,
            None,
        ),
        (
            "src/runner/container/exec.rs".to_owned(),
            "launch",
            Naming::Field,
            Some("plan".to_owned()),
        ),
    ];
    expected.sort();
    assert_eq!(
        found, expected,
        "a production region names an unarmed launcher — the free `launch`, `create_container` or \
         `start_container` — outside the two funnels that may: by a call, an import, an alias, a \
         function value, a re-export, a field or anywhere inside a macro's argument. Every \
         container must be started through `ContainerRunner::launch`, which only `contain` calls \
         with the cover its reaper armed; the free `launch` is test-only, `mod uncovered`"
    );
    assert_eq!(
        naming_start_container,
        ["src/runner/container.rs", "src/runner/container/exec.rs"]
            .into_iter()
            .map(str::to_owned)
            .collect::<BTreeSet<_>>()
    );

    primitives.sort();
    let mut expected_primitives: Vec<(String, String, Option<String>)> = [
        (
            "src/agent/codex.rs",
            "MissingOutputSchema::create(",
            "validate_effort_config_key",
        ),
        (
            "src/agent/proc.rs",
            "Drain::start(",
            "run_with_timeout_and_limit",
        ),
        (
            "src/agent/proc.rs",
            "Drain::start(",
            "run_with_timeout_and_limit",
        ),
        (
            "src/agent/proc.rs",
            "Feeder::start(",
            "run_with_timeout_and_limit",
        ),
        (
            "src/agent/proc.rs",
            "Job::create(",
            "spawn_suspended_in_job_with",
        ),
        ("src/agent/proc.rs", "Job::create,", "create_ambient"),
        ("src/agent/proc.rs", "create(", "create_with"),
        (
            "src/engine/resume.rs",
            "paths.create(",
            "resume_harness_inner_on",
        ),
        ("src/agent/proc.rs", "create:", ""),
        ("src/export.rs", "start:", ""),
        ("src/export.rs", "start:", ""),
        ("src/util.rs", "start. in a macro argument", "tail"),
        (
            "src/runner/container/intent_store.rs",
            "File::create(",
            "write_synced",
        ),
        (
            "src/runner/container/ops.rs",
            "runtime.create(",
            "create_container",
        ),
        (
            "src/runner/container/ops.rs",
            "runtime.start(",
            "start_container",
        ),
        (
            "src/runner/container/view.rs",
            "File::create(",
            "write_file",
        ),
        ("src/workspace.rs", ".create(", "create_private_dir"),
        (
            "src/workspace.rs",
            "PendingGateWorkspace::create(",
            "gate_snapshot_for_candidate_in_with_mode",
        ),
        (
            "src/workspace.rs",
            "PrivateHooksDir::create(",
            "git_output_with_input",
        ),
        (
            "src/workspace.rs",
            "PrivateHooksDir::create(",
            "run_git_with_private_hooks",
        ),
        (
            "src/capacity_serve.rs",
            "builder.create(",
            "create_private_serve_dir",
        ),
        ("src/workspace.rs", "builder.create(", "create_private_dir"),
    ]
    .into_iter()
    .map(|(file, spelled, function)| {
        (
            file.to_owned(),
            spelled.to_owned(),
            (!function.is_empty()).then(|| function.to_owned()),
        )
    })
    .collect();
    expected_primitives.sort();
    assert!(
        guarded > 100
            && unguarded.contains("src/runner/container.rs")
            && unguarded.contains("src/runner/container/intent_store.rs")
            && unguarded.contains("src/runner/container/ops.rs")
            && unguarded.contains("src/runner/container/view.rs")
            && !unguarded.contains("src/runner/container/client.rs")
            && !unguarded.contains("src/runner/container/codec.rs")
            && !unguarded.contains("src/runner/container/diagnostics.rs")
            && !unguarded.contains("src/runner/container/hooks.rs")
            && !unguarded.contains("src/runner/container/lifecycle.rs")
            && !unguarded.contains("src/runner/container/exec.rs")
            && !unguarded.contains("src/runner/container/census.rs")
            && !unguarded.contains("src/engine/topology/attempt.rs"),
        "the lint-level walk read {guarded} modules where clippy refuses the runtime's primitives \
         and these where it cannot: {unguarded:?}; the funnel, intent_store, ops, and Git view \
         allow the lint, the pure container children, `exec.rs`, and `census.rs` forbid it, and \
         `engine/topology/attempt.rs` inherits `engine/topology.rs`'s forbid"
    );
    assert_eq!(
        primitives, expected_primitives,
        "a production module where clippy cannot refuse `ContainerRuntime::create` or `::start` — \
         its effective `clippy::disallowed_methods` level is `allow`, stated or inherited — names a \
         `create` or `start` call or path this list does not hold. If it is not a container \
         runtime's, add it here; if it is, it starts a container no cover dominates"
    );
    operations.sort();
    assert_eq!(
        operations,
        vec![
            (
                "src/runner/container.rs".to_owned(),
                "RuntimeOp::Create".to_owned(),
                Some("create".to_owned())
            ),
            (
                "src/runner/container.rs".to_owned(),
                "RuntimeOp::Create".to_owned(),
                Some("create".to_owned())
            ),
            (
                "src/runner/container.rs".to_owned(),
                "RuntimeOp::Create".to_owned(),
                Some("create".to_owned())
            ),
            (
                "src/runner/container.rs".to_owned(),
                "RuntimeOp::Create".to_owned(),
                Some("create".to_owned())
            ),
            (
                "src/runner/container.rs".to_owned(),
                "RuntimeOp::Start".to_owned(),
                Some("start".to_owned())
            ),
        ],
        "the real runtime's `docker create` and `docker start` are reached only from its \
         `ContainerRuntime::create` and `::start`"
    );

    assert!(
        test_mints.is_empty(),
        "a production region names `without_a_reaper`, the test-only mint of a cover's proofs: \
         {test_mints:?}"
    );
    let signature = |code: &str, definition: &str| {
        let definitions: Vec<usize> = code.match_indices(definition).map(|(at, _)| at).collect();
        assert_eq!(definitions.len(), 1, "one `{definition}`");
        let end = definitions[0]
            + code[definitions[0]..]
                .find(['{', ';'])
                .expect("a signature ends");
        code[definitions[0]..end].to_owned()
    };
    let funnels = funnels.expect("container/ops.rs is scanned");
    let runtime_trait = runtime_trait.expect("runtime.rs is scanned");
    for (code, definition, proof) in [
        (&funnels, "fn create_container(", "CoveredCreate<"),
        (&funnels, "fn start_container(", "CoveredStart<"),
        (&runtime_trait, "fn create(", "CoveredCreate<"),
        (&runtime_trait, "fn start(", "CoveredStart<"),
    ] {
        assert!(
            signature(code, definition).contains(proof),
            "`{definition}` no longer takes `{proof}…>`: a start primitive that takes no proof \
             can be called with no cover, whatever spelling reaches it"
        );
    }

    let exec = covered_launch.expect("exec.rs is scanned");
    let launch = signature(&exec, "fn launch(");
    assert!(
        launch.contains("CoveredCreate<") && launch.contains("CoveredStart<"),
        "`ContainerRunner::launch` takes the two proofs the cover minted"
    );
    let launches: Vec<usize> = exec
        .match_indices("self.launch(")
        .map(|(at, _)| at)
        .collect();
    assert_eq!(launches.len(), 1, "one call of the covered launch");
    assert_eq!(
        enclosing_fn(&exec, launches[0]).as_deref(),
        Some("contain"),
        "the covered launch is called from `contain`"
    );
    let covers: Vec<usize> = exec
        .match_indices(".cover(")
        .map(|(at, _)| at)
        .filter(|at| enclosing_fn(&exec, *at).as_deref() == Some("contain"))
        .collect();
    assert!(
        covers.len() == 1 && covers[0] < launches[0],
        "`contain` covers its invocation before it calls the launch"
    );
    for construction in ["Covered {", "CoveredCreate {", "CoveredStart {"] {
        let made: Vec<usize> = exec.match_indices(construction).map(|(at, _)| at).collect();
        assert!(
            made.len() == 1 && enclosing_fn(&exec, made[0]).as_deref() == Some("cover"),
            "`{construction}…}}` is built only by the cover that armed the reaper, and \
             exec.rs builds it {} time(s)",
            made.len()
        );
    }
    let mint = exec.find("mod cover {").expect("the cover's module");
    let mint_end = block_end(&exec, mint + "mod cover ".len()).expect("the module closes");
    assert!(
        identifier_occurrences(&exec[mint..mint_end], "mod").len() == 1,
        "the module that mints the proofs declares no module of its own in production: a child \
         module sees its private fields"
    );
}

#[cfg(unix)]
const REAPER_TESTS: &[(&str, &[&str])] = &[
    (
        "src/agent/proc.rs",
        &[
            "container_reaper_whose_cancellation_fails_child",
            "container_reaper_stopped_before_its_cancellation_child",
            "a_stopped_container_reaper_ends_its_caller_rather_than_releasing_it",
            "container_reaper_lease_child",
            "container_reaper_stopped_after_its_acknowledgement_child",
        ],
    ),
    (
        "src/agent/proc/tests/container_reaper.rs",
        &[
            "run_isolated",
            "a_container_reaper_is_armed_only_at_the_terminate_site",
            "a_container_reapers_failed_cancellation_ends_its_caller_through_the_signal_monitor",
            "an_armed_container_reaper_holds_no_cleanup_lease",
            "a_container_reaper_stopped_after_acknowledging_its_cancel_does_not_wedge_its_caller",
        ],
    ),
    (
        "src/engine/topology/coordinator/tests/reaper.rs",
        &[
            "reaper_finished",
            "reclaimed_by_its_reaper",
            "a_resume_killed_inside_its_pre_flight_probe",
            "a_resuming_incarnations_pre_flight_probe_container_is_killed_by_its_reaper_when_the_coordinator_dies_inside_it",
            "the_reapers_scope_is_the_runners_identity_and_selects_its_first_probe",
            "stranded_child",
            "a_runner_whose_containers_are_unresolved_keeps_its_reaper_armed_past_its_last_handle_until_the_process_exits",
            "a_contained_run_with_its_reaper_relayed",
            "released_by_their_own_runner_and_never_reaped",
            "a_coordinator_that_ends_disarms_its_reaper_and_kills_nothing_at_width_three",
            "a_runner_whose_containers_all_ended_disarms_its_reaper_and_the_relay_is_never_called",
            "every_container_an_incarnation_starts_is_covered_by_an_armed_reaper_with_its_scope",
        ],
    ),
    (
        "src/engine/topology/create/tests/reaper.rs",
        &[
            "fresh_p4_probe_child",
            "a_fresh_runs_p4_probe_container_is_killed_by_its_reaper_before_run_started",
            "every_container_a_fresh_runs_creation_starts_is_covered_by_an_armed_reaper_with_its_scope",
        ],
    ),
    (
        "src/runner/container/exec/tests.rs",
        &[
            "a_scope_that_does_not_select_its_containers_labels_is_refused_with_no_reaper_armed",
            "a_container_whose_labels_differ_from_the_armed_scope_is_refused_before_its_intent",
            "a_runner_whose_container_is_unresolved_keeps_its_reaper_armed_past_its_drop",
            "a_runner_whose_containers_all_ended_disarms_its_reaper_at_its_drop",
            "a_panic_inside_contain_leaves_the_reaper_armed",
        ],
    ),
];

#[cfg(unix)]
fn negated_hold_reads_outside_a_bounded_wait(body: &str) -> Vec<String> {
    let mut unbounded = Vec::new();
    for read in ["observe_cleanup_hold", "is_running"] {
        for at in identifier_occurrences(body, read) {
            if !body[at + read.len()..].trim_start().starts_with('(') {
                continue;
            }
            let path = body[..at].trim_end_matches(|character: char| {
                character.is_alphanumeric() || character == '_' || character == ':'
            });
            if !path.trim_end().ends_with('!') {
                continue;
            }
            let bounded = ["loop", "while"].iter().any(|keyword| {
                identifier_occurrences(&body[..at], keyword)
                    .into_iter()
                    .filter_map(|start| {
                        let open = start + body[start..].find('{')?;
                        let end = block_end(body, open)?;
                        (open < at && at < end).then_some(&body[start..end])
                    })
                    .any(|block| block.contains("deadline") || block.contains("elapsed()"))
            });
            if !bounded {
                let line = body[..at].lines().count();
                unbounded.push(format!("`!{read}(` at line {line} of the body"));
            }
        }
    }
    unbounded
}

#[cfg(unix)]
pub(super) fn no_reaper_test_reads_a_hold_as_released_once() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut scanned = 0_usize;
    let mut negated_reads = 0_usize;
    let mut violations = Vec::new();
    for (file, functions) in REAPER_TESTS {
        let source = crate::effects::blank_comments(
            &std::fs::read_to_string(root.join(file)).expect("a source"),
        );
        for function in *functions {
            let definitions: Vec<usize> = source
                .match_indices(&format!("fn {function}("))
                .map(|(at, _)| at)
                .collect();
            assert_eq!(
                definitions.len(),
                1,
                "`{function}` is defined once in {file}, so this census reads it"
            );
            let open = definitions[0] + source[definitions[0]..].find('{').expect("a body");
            let end = block_end(&source, open).expect("a closed body");
            let body = &source[definitions[0]..=end];
            scanned += 1;
            negated_reads += ["observe_cleanup_hold", "is_running"]
                .iter()
                .map(|read| identifier_occurrences(body, read).len())
                .sum::<usize>();
            for unbounded in negated_hold_reads_outside_a_bounded_wait(body) {
                violations.push(format!("{file}: `{function}`: {unbounded}"));
            }
        }
    }
    assert!(scanned >= 25, "the census read {scanned} functions");
    assert!(
        negated_reads >= 1,
        "the census found no hold read at all, so it is reading nothing"
    );
    assert!(
        violations.is_empty(),
        "a reaper test reads a cleanup hold as released with one read: a sibling thread's fork \
         holds an inherited lease descriptor for a moment \
         (`PR281-CLEANUP-LEASE-HOLD-OUTLIVED-AND-ITS-UNREADABLE-TWIN`), so every `not held` read \
         polls within a bound: {violations:#?}"
    );
    assert_eq!(
        negated_hold_reads_outside_a_bounded_wait(
            "fn once() { assert!(!crate::rundir::observe_cleanup_hold(&public, &mut NoHooks)); }"
        )
        .len(),
        1,
        "the reader names a one-shot read"
    );
    assert!(
        negated_hold_reads_outside_a_bounded_wait(
            "fn polled() { loop { if !observe_cleanup_hold(&public, &mut NoHooks) { return; } \
             if Instant::now() >= deadline { return; } } }"
        )
        .is_empty(),
        "and accepts a read polled within a deadline"
    );
}
