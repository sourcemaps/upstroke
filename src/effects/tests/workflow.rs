//! Extended notes: `docs/internals/effects/tests/workflow.md`

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use yaml_rust2::{Yaml, YamlLoader};

use super::ci_model::{
    ACTION_INPUTS, AGGREGATE_EXTRA_ENV, AGGREGATE_JOB, AGGREGATE_JOB_FIELDS, AGGREGATE_SCRIPT,
    AGGREGATE_SHELL, AGGREGATE_STEP_FIELDS, CACHE_ACTION, CAPABILITY_OBSERVATION,
    CAPABILITY_STEP_FIELDS, CAPABILITY_STEP_TIMEOUT_MINUTES, CAPABILITY_WINDOWS_OBSERVATION,
    CI_TARGETS, CI_WORKFLOW, CLASSIFY_JOB, CLASSIFY_JOB_FIELDS, CLASSIFY_OUTPUT_EXPR,
    CLASSIFY_RUN_STEP_FIELDS, CLASSIFY_RUNNER, CLASSIFY_SCRIPT, CLASSIFY_STEP_ENV,
    CLASSIFY_STEP_ID, CLASSIFY_TIMEOUT_MINUTES, CLIPPY_GATE, CiTarget, DEFAULTS_FIELDS,
    DEFAULTS_RUN_FIELDS, ENCODED_RUSTFLAGS_KEY, FINDINGS_GATES_CONDITION, FINDINGS_GATES_JOB,
    FINDINGS_GATES_JOB_FIELDS, FINDINGS_GATES_RUNNER, FINDINGS_GATES_TIMEOUT_MINUTES,
    GATE_JOB_FIELDS, GATE_SCRIPTS, GOLDEN_IMAGE_TOOLCHAIN, HEAVY_GATE_CONDITION,
    HOST_ACCEPTANCE_CAPTURE, HOST_ACCEPTANCE_WINDOWS_CAPTURE, KNOWN_SHELLS, MSRV_COMMAND,
    MSRV_ENTRY_KEYS, MSRV_JOB, MSRV_JOB_FIELDS, MSRV_MATRIX_FIELDS, MSRV_RUNS_ON,
    MSRV_TOOLCHAIN_TARGETS, OPTIONAL_DEFAULTS_FIELD, PINNED_ACTIONS, REQUIRED_CONTEXT,
    RETIRED_TEST_JOB, RUSTFLAGS_KEY, RUSTFLAGS_VALUE, SHELL_GATES, STABLE_TOOLCHAIN, STEP_FIELDS,
    TEST_COMMAND, TEST_JOB_FIELDS, TEST_JOB_NAME, TEST_JOBS, TEST_SCRIPTS, TEST_SHARD_COMMAND,
    TEST_STEP_FIELDS, TEST_TIMEOUT_MINUTES, TEST_WINDOWS_HOSTED_JOB,
    TEST_WINDOWS_HOSTED_JOB_FIELDS, TEST_WINDOWS_HOSTED_NAME, TEST_WINDOWS_HOSTED_SCRIPTS,
    TEST_WINDOWS_HOSTED_TIMEOUT_MINUTES, TEST_WINDOWS_PLATFORM, TEST_WINDOWS_STEP_ENV,
    TOOLCHAIN_ACTION, TOOLCHAIN_COMPONENTS, TOOLCHAIN_TARGETS, TestJob, WINDOWS_BUILD_WITNESS,
    WINDOWS_SHARD_FILTERS, WINDOWS_SHARD_FLOORS, WINDOWS_SHARD_WITNESS, WORKFLOW_ENV,
    WORKFLOW_FIELDS, WORKFLOW_PERMISSIONS,
};
use super::repo_root;

pub(super) fn ci_workflow_text() -> String {
    fs::read_to_string(repo_root().join(CI_WORKFLOW))
        .expect(CI_WORKFLOW)
        .replace("\r\n", "\n")
}

pub(super) fn parse_workflow(text: &str) -> Result<Yaml, String> {
    let mut documents =
        YamlLoader::load_from_str(text).map_err(|error| format!("[parse] {error}"))?;
    if documents.len() != 1 {
        return Err(format!(
            "[parse] expected exactly one YAML document, found {}",
            documents.len()
        ));
    }
    Ok(documents.remove(0))
}

pub(super) fn field<'a>(node: &'a Yaml, key: &str) -> Option<&'a Yaml> {
    node.as_hash()?
        .iter()
        .find(|(name, _)| name.as_str() == Some(key))
        .map(|(_, value)| value)
}

pub(super) fn field_names(node: &Yaml) -> BTreeSet<String> {
    match node.as_hash() {
        Some(hash) => hash
            .keys()
            .map(|key| match key.as_str() {
                Some(name) => name.to_owned(),
                None => format!("{key:?}"),
            })
            .collect(),
        None => BTreeSet::new(),
    }
}

pub(super) fn scalar<'a>(node: &'a Yaml, key: &str) -> Option<&'a str> {
    field(node, key).and_then(Yaml::as_str)
}

pub(super) fn steps_of(job: &Yaml) -> &[Yaml] {
    field(job, "steps")
        .and_then(Yaml::as_vec)
        .map_or(&[][..], Vec::as_slice)
}

fn scalar_set(node: &Yaml) -> Option<BTreeSet<String>> {
    node.as_vec()?
        .iter()
        .map(|item| item.as_str().map(str::to_owned))
        .collect()
}

fn scalar_map(node: &Yaml) -> Option<BTreeMap<String, String>> {
    node.as_hash()?
        .iter()
        .map(|(key, value)| Some((key.as_str()?.to_owned(), value.as_str()?.to_owned())))
        .collect()
}

fn gate_stem(job: &str) -> String {
    job.to_uppercase().replace('-', "_")
}

fn unexpected(found: &BTreeSet<String>, allowed: &[&str]) -> Vec<String> {
    let allowed: BTreeSet<&str> = allowed.iter().copied().collect();
    found
        .iter()
        .filter(|name| !allowed.contains(name.as_str()))
        .cloned()
        .collect()
}

fn field_complaints(node: &Yaml, required: &[&str], optional: &[&str]) -> Vec<String> {
    let declared = field_names(node);
    let allowed: Vec<&str> = required.iter().chain(optional.iter()).copied().collect();
    let mut out: Vec<String> = unexpected(&declared, &allowed)
        .into_iter()
        .map(|name| format!("declares `{name}`, which this contract does not model"))
        .collect();
    for name in required {
        if !declared.contains(*name) {
            out.push(format!("does not declare `{name}`"));
        }
    }
    out
}

fn defaults_shell<'a>(node: &'a Yaml, where_: &str, out: &mut Vec<String>) -> Option<&'a str> {
    let defaults = field(node, "defaults")?;
    for complaint in field_complaints(defaults, &DEFAULTS_FIELDS, &[]) {
        out.push(format!(
            "[defaults-shape] {where_}'s `defaults:` {complaint}"
        ));
    }
    let run = field(defaults, "run")?;
    for complaint in field_complaints(run, &[], &DEFAULTS_RUN_FIELDS) {
        out.push(format!(
            "[defaults-shape] {where_}'s `defaults.run:` {complaint}"
        ));
    }
    scalar(run, "shell")
}

fn effective_shell(
    doc: &Yaml,
    job: &Yaml,
    step: &Yaml,
    target: &CiTarget,
    out: &mut Vec<String>,
) -> String {
    let job_default = defaults_shell(job, "the job", out);
    let workflow_default = defaults_shell(doc, "the workflow", out);
    scalar(step, "shell")
        .or(job_default)
        .or(workflow_default)
        .unwrap_or(target.default_shell)
        .to_owned()
}

fn shell_complaints(
    doc: &Yaml,
    job: &Yaml,
    step: &Yaml,
    target: &CiTarget,
    named: &str,
    expected: &str,
) -> Vec<String> {
    let mut out = Vec::new();
    if field(step, "shell").is_some() && scalar(step, "shell").is_none() {
        out.push(format!(
            "[step-shell] {named} declares a `shell:` that is not a string, so what it \
             resolves to is not something this contract can read"
        ));
    }
    let resolved = effective_shell(doc, job, step, target, &mut out);
    if !KNOWN_SHELLS.contains(&resolved.as_str()) {
        out.push(format!(
            "[step-shell] {named} resolves to shell `{resolved}`, which is not one GitHub \
             defines. A custom shell is a command template run as `<template> <script file>`, \
             so it can succeed without executing the script at all."
        ));
    } else if resolved != expected {
        out.push(format!(
            "[step-shell] {named} resolves to shell `{resolved}` on `{}`, not `{expected}`. \
             The resolution is step, then job `defaults.run.shell`, then workflow \
             `defaults.run.shell`, then the platform default.",
            target.runner
        ));
    }
    out
}

fn stem_collisions(jobs: &BTreeSet<String>) -> BTreeMap<String, Vec<String>> {
    let mut by_stem: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for job in jobs {
        by_stem.entry(gate_stem(job)).or_default().push(job.clone());
    }
    by_stem.retain(|_, named| named.len() > 1);
    by_stem
}

fn runner_target(runner: &str) -> Option<&'static CiTarget> {
    CI_TARGETS.iter().find(|target| target.runner == runner)
}

pub(super) fn cross_target(command: &str) -> Option<&str> {
    let mut words = command.split_whitespace();
    words.by_ref().find(|word| *word == "--target")?;
    words.next()
}

fn heavy_gate_dependency_complaints(
    job: &Yaml,
    named: &str,
    needs_code: &str,
    condition_code: &str,
) -> Vec<String> {
    let mut out = Vec::new();
    let expected_needs: BTreeSet<String> = [CLASSIFY_JOB.to_owned()].into_iter().collect();
    let needs = field(job, "needs").and_then(scalar_set);
    if needs.as_ref() != Some(&expected_needs) {
        out.push(format!(
            "[{needs_code}] `{named}` declares `needs: {needs:?}`, not exactly \
             {expected_needs:?}, so its fast-path condition cannot read `{CLASSIFY_JOB}`'s \
             output reliably"
        ));
    }
    if scalar(job, "if") != Some(HEAVY_GATE_CONDITION) {
        out.push(format!(
            "[{condition_code}] `{named}` runs under `if: {:?}`, not exactly \
             `{HEAVY_GATE_CONDITION}`. Any other condition can skip this gate on `merge_group`, \
             `push`, or a non-findings pull request, or disable it outright (`if: false`).",
            field(job, "if")
        ));
    }
    out
}

fn ci_gate_complaints(doc: &Yaml) -> Vec<String> {
    let mut out = Vec::new();
    for complaint in field_complaints(doc, &WORKFLOW_FIELDS, &OPTIONAL_DEFAULTS_FIELD) {
        out.push(format!(
            "[unexpected-workflow-field] the workflow {complaint}"
        ));
    }
    let Some(jobs) = field(doc, "jobs") else {
        out.push("[jobs] the workflow declares no `jobs:` mapping".to_owned());
        return out;
    };
    let job_names = field_names(jobs);
    if job_names.is_empty() {
        out.push("[jobs] `jobs:` is not a mapping with named jobs".to_owned());
        return out;
    }

    let mut gate_jobs: BTreeMap<&str, &str> = BTreeMap::new();
    for target in &CI_TARGETS {
        let gates: Vec<&String> = job_names
            .iter()
            .filter(|name| {
                let Some(job) = field(jobs, name) else {
                    return false;
                };
                scalar(job, "runs-on") == Some(target.check_runner)
                    && steps_of(job)
                        .iter()
                        .any(|step| scalar(step, "run") == Some(target.clippy_gate))
            })
            .collect();
        if gates.len() != 1 {
            out.push(format!(
                "[no-gate-job] expected exactly one job whose `runs-on:` is `{}` and one of \
                 whose steps has `run:` equal to `{}`, found {gates:?}. Without it every body \
                 the `{}` tuple compiles is outside the denylist's reach on every job CI runs.",
                target.check_runner, target.clippy_gate, target.triple
            ));
            continue;
        }
        let gate = gates[0];
        if let Some(shared) = gate_jobs.insert(gate.as_str(), target.triple) {
            out.push(format!(
                "[no-gate-job] `{gate}` is the Clippy gate of both `{shared}` and `{}`. Each \
                 target's gate is a job of its own, so that one target's failure, timeout or \
                 cancellation cannot stand for another's.",
                target.triple
            ));
        }
        let Some(job) = field(jobs, gate) else {
            continue;
        };
        let Some(host) = runner_target(target.check_runner) else {
            out.push(format!(
                "[step-shell] `{gate}` runs on `{}`, which is not a runner this contract \
                 models, so the shell its steps resolve to is undecidable here",
                target.check_runner
            ));
            continue;
        };
        if let Some(triple) = cross_target(target.clippy_gate) {
            let pinned: Vec<Option<&str>> = steps_of(job)
                .iter()
                .filter(|step| installs_a_toolchain(step))
                .map(|step| field(step, "with").and_then(|with| scalar(with, "targets")))
                .collect();
            if pinned != [Some(triple)] {
                out.push(format!(
                    "[gate-toolchain-target] `{gate}` runs `{}` and its toolchain steps install \
                     the targets {pinned:?}, not exactly `{triple}`. The pin keeps the tuple \
                     the gate names in one place with the command that names it; without it \
                     the job fails for want of that tuple's standard library.",
                    target.clippy_gate
                ));
            }
        }

        for complaint in field_complaints(job, &GATE_JOB_FIELDS, &OPTIONAL_DEFAULTS_FIELD) {
            out.push(format!(
                "[unexpected-job-field] `{gate}` {complaint}. A field this contract does not \
                 model can absolve its failure (`continue-on-error:`) while every other check \
                 here still passes."
            ));
        }
        out.extend(heavy_gate_dependency_complaints(
            job,
            gate,
            "gate-needs",
            "gate-condition",
        ));
        for (index, step) in steps_of(job).iter().enumerate() {
            let names = field_names(step);
            let strange = unexpected(&names, &STEP_FIELDS);
            if !strange.is_empty() {
                out.push(format!(
                    "[unexpected-step-field] `{gate}` step {index} declares {strange:?}, which \
                     this contract does not know about; `if:` and `continue-on-error:` are \
                     absent from the allowed set deliberately."
                ));
            }
            if scalar(step, "run").is_some() {
                out.extend(shell_complaints(
                    doc,
                    job,
                    step,
                    host,
                    &format!("`{gate}` step {index}"),
                    host.default_shell,
                ));
            }
        }
        out.extend(step_pin_complaints(
            job,
            gate,
            "gate-run-script",
            &GATE_SCRIPTS,
        ));
        out.extend(checkout_complaints(job, gate, "gate-checkout"));
        out.extend(toolchain_complaints(
            job,
            gate,
            "gate-toolchain",
            Some(STABLE_TOOLCHAIN),
        ));
    }

    out.extend(aggregate_complaints(doc, jobs, &job_names));
    out
}

fn aggregate_complaints(doc: &Yaml, jobs: &Yaml, job_names: &BTreeSet<String>) -> Vec<String> {
    let mut out = Vec::new();
    let Some(aggregate) = field(jobs, AGGREGATE_JOB) else {
        return vec![format!(
            "[aggregate-missing] no `{AGGREGATE_JOB}` job, so nothing publishes the \
             `{REQUIRED_CONTEXT}` context branch protection requires"
        )];
    };

    for complaint in field_complaints(aggregate, &AGGREGATE_JOB_FIELDS, &OPTIONAL_DEFAULTS_FIELD) {
        out.push(format!(
            "[unexpected-job-field] `{AGGREGATE_JOB}` {complaint}"
        ));
    }
    if scalar(aggregate, "name") != Some(REQUIRED_CONTEXT) {
        out.push(format!(
            "[aggregate-context-name] `{AGGREGATE_JOB}` publishes `{:?}`, not \
             `{REQUIRED_CONTEXT}`. Branch protection names one context; a job that \
             publishes another leaves the required one missing forever.",
            scalar(aggregate, "name")
        ));
    }
    if scalar(aggregate, "if") != Some("always()") {
        out.push(format!(
            "[aggregate-condition] `{AGGREGATE_JOB}` runs under `{:?}`, not `always()`. \
             Without `always()` a failed or cancelled dependency *skips* the aggregate, \
             and a skipped required check never settles rather than settling red.",
            scalar(aggregate, "if")
        ));
    }

    let mut expected_needs: BTreeSet<String> = job_names.clone();
    expected_needs.remove(AGGREGATE_JOB);

    let collisions = stem_collisions(&expected_needs);
    if !collisions.is_empty() {
        out.push(format!(
            "[aggregate-stem-collision] these job ids share a gate variable stem: \
             {collisions:?}. `{AGGREGATE_JOB}` reads one `<STEM>_RESULT` per gate, so one of \
             each colliding pair is unreadable -- and because the expected env mapping and \
             the expected loop list are built from the same stems, both would compare equal \
             to a workflow that checks only one of them. Nothing below is derived while this \
             holds."
        ));
        return out;
    }

    let needs = field(aggregate, "needs").and_then(scalar_set);
    if needs.as_ref() != Some(&expected_needs) {
        out.push(format!(
            "[aggregate-needs] `{AGGREGATE_JOB}` needs {needs:?}, not exactly \
             {expected_needs:?} -- the set of every other job in this workflow. A gate the \
             aggregate does not depend on can fail while branch protection settles green."
        ));
    }
    let wired = needs.unwrap_or(expected_needs);

    let mut expected_env: BTreeMap<String, String> = wired
        .iter()
        .map(|job| {
            (
                format!("{}_RESULT", gate_stem(job)),
                format!("${{{{ needs.{job}.result }}}}"),
            )
        })
        .collect();
    for (key, value) in AGGREGATE_EXTRA_ENV {
        expected_env.insert(key.to_owned(), value.to_owned());
    }

    let steps = steps_of(aggregate);
    if steps.len() != 1 {
        out.push(format!(
            "[aggregate-steps] `{AGGREGATE_JOB}` has {} steps, not exactly one",
            steps.len()
        ));
        return out;
    }
    let step = &steps[0];
    let strange = unexpected(&field_names(step), &AGGREGATE_STEP_FIELDS);
    if !strange.is_empty() {
        out.push(format!(
            "[unexpected-step-field] `{AGGREGATE_JOB}`'s step declares {strange:?}"
        ));
    }

    let on_ubuntu = CI_TARGETS
        .iter()
        .find(|target| Some(target.runner) == scalar(aggregate, "runs-on"));
    match on_ubuntu {
        Some(target) => out.extend(shell_complaints(
            doc,
            aggregate,
            step,
            target,
            &format!("`{AGGREGATE_JOB}`'s step"),
            AGGREGATE_SHELL,
        )),
        None => out.push(format!(
            "[step-shell] `{AGGREGATE_JOB}` runs on {:?}, which is not a runner this contract \
             models, so the shell its script resolves to is undecidable here",
            scalar(aggregate, "runs-on")
        )),
    }

    let env = field(step, "env").and_then(scalar_map);
    if env.as_ref() != Some(&expected_env) {
        out.push(format!(
            "[aggregate-env] `{AGGREGATE_JOB}`'s step binds {env:#?}, not exactly \
             {expected_env:#?}. Each name must read the result of the job it names; a \
             binding that reads a sibling passes an existence check and reports green \
             over this platform's failure."
        ));
    }

    let script = scalar(step, "run");
    if script != Some(AGGREGATE_SCRIPT) {
        out.push(format!(
            "[aggregate-script] `{AGGREGATE_JOB}`'s script is not the pinned one. \
             Found:\n{script:?}\nPinned:\n{AGGREGATE_SCRIPT:?}"
        ));
    }

    let expected_stems: BTreeSet<String> = wired
        .iter()
        .filter(|job| job.as_str() != CLASSIFY_JOB && job.as_str() != FINDINGS_GATES_JOB)
        .map(|job| gate_stem(job))
        .collect();
    let headers: Vec<&str> = script
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("for "))
        .collect();
    if headers.len() != 2 {
        out.push(format!(
            "[aggregate-loop] `{AGGREGATE_JOB}`'s script has {} `for` headers, not exactly \
             two (one for `findings_only` PRs and one for full runs): {headers:?}",
            headers.len()
        ));
    } else {
        for header in &headers {
            if let Some(listed) = header
                .strip_prefix("for gate in ")
                .and_then(|rest| rest.strip_suffix("; do"))
            {
                let named: BTreeSet<String> =
                    listed.split_whitespace().map(str::to_owned).collect();
                if named != expected_stems {
                    out.push(format!(
                        "[aggregate-loop] the required-gate loop names {named:?}, not exactly \
                         {expected_stems:?} -- the stems of every heavy gate in `needs:`. A gate \
                         in `needs` that the loop never reads can fail without failing the \
                         aggregate."
                    ));
                }
            } else {
                out.push(format!(
                    "[aggregate-loop] the loop header is not `for gate in <gates>; do`: {:?}",
                    header
                ));
            }
        }
    }

    out
}

pub(super) fn ci_test_job_complaints(doc: &Yaml) -> Vec<String> {
    let Some(jobs) = field(doc, "jobs") else {
        return vec!["[jobs] the workflow declares no `jobs:` mapping".to_owned()];
    };
    let mut out = test_jobs_table_complaints();
    if field(jobs, RETIRED_TEST_JOB).is_some() {
        out.push(format!(
            "[test-job-split] the workflow still declares a `{RETIRED_TEST_JOB}` job. The suite \
             runs on each platform that hosts it in a job of its own, {:?}, and the split is \
             the contract: a `{RETIRED_TEST_JOB}` job beside them runs legs no row of \
             `TEST_JOBS` holds to anything, and one in their place runs every platform's legs \
             under one `runs-on:` this contract no longer reads.",
            TEST_JOBS.iter().map(|row| row.id).collect::<Vec<&str>>()
        ));
    }

    for row in &TEST_JOBS {
        let id = row.id;
        let Some(job) = field(jobs, id) else {
            out.push(format!(
                "[test-job-missing] no `{id}` job, so nothing runs these fixtures on `{}`",
                row.runner
            ));
            continue;
        };

        for complaint in field_complaints(job, &TEST_JOB_FIELDS, &OPTIONAL_DEFAULTS_FIELD) {
            out.push(format!("[unexpected-job-field] `{id}` {complaint}"));
        }
        out.extend(heavy_gate_dependency_complaints(
            job,
            id,
            "test-job-needs",
            "test-job-condition",
        ));
        let host = runner_target(row.runner);
        if host.is_none() {
            out.push(format!(
                "[step-shell] `{id}` runs on `{}`, which is not a runner this contract models, \
                 so the shell its steps resolve to is undecidable here",
                row.runner
            ));
        }
        for (index, step) in steps_of(job).iter().enumerate() {
            let named = format!("`{id}` step {index}");
            let runs_the_suite = scalar(step, "run") == Some(TEST_SHARD_COMMAND);
            let runs_the_capture = scalar(step, "run") == Some(HOST_ACCEPTANCE_CAPTURE);
            let runs_the_observation = scalar(step, "run") == Some(CAPABILITY_OBSERVATION);
            let allowed: &[&str] = if runs_the_suite || runs_the_capture {
                &TEST_STEP_FIELDS
            } else if runs_the_observation {
                &CAPABILITY_STEP_FIELDS
            } else {
                &STEP_FIELDS
            };
            let strange = unexpected(&field_names(step), allowed);
            if !strange.is_empty() {
                out.push(format!(
                    "[unexpected-step-field] {named} declares {strange:?}"
                ));
            }
            if runs_the_suite {
                out.extend(step_env_complaints(
                    step,
                    &named,
                    "test-step-env",
                    &row.step_env,
                ));
            }
            if runs_the_capture {
                out.extend(step_env_complaints(
                    step,
                    &named,
                    "test-capture-step-env",
                    &row.step_env,
                ));
            }
            if runs_the_observation {
                out.extend(step_env_complaints(
                    step,
                    &named,
                    "test-capability-step-env",
                    &row.step_env,
                ));
                out.extend(observation_step_complaints(
                    step,
                    &named,
                    "test-capability-step",
                ));
            }
            if scalar(step, "run").is_some() {
                out.extend(
                    host.map(|target| {
                        shell_complaints(
                            doc,
                            job,
                            step,
                            target,
                            &format!("{named} on `{}`", target.runner),
                            target.default_shell,
                        )
                    })
                    .unwrap_or_default(),
                );
            }
        }

        let running = steps_of(job)
            .iter()
            .filter(|step| scalar(step, "run") == Some(TEST_SHARD_COMMAND))
            .count();
        if running != 1 {
            out.push(format!(
                "[test-job-command] `{id}` has {running} steps whose `run:` is exactly \
                 `{TEST_SHARD_COMMAND}`, not one. These fixtures are only evidence of anything \
                 in a job that executes them, and the line hands libtest the leg's \
                 `matrix.tests`: without it every leg of a divided suite runs the suite whole, \
                 under the {TEST_TIMEOUT_MINUTES} minutes set for a shard of it."
            ));
        }
        out.extend(capture_complaints(
            job,
            id,
            "test-capture-command",
            TEST_SHARD_COMMAND,
            HOST_ACCEPTANCE_CAPTURE,
        ));
        out.extend(observation_complaints(
            job,
            id,
            "test-capability-command",
            HOST_ACCEPTANCE_CAPTURE,
            CAPABILITY_OBSERVATION,
        ));
        out.extend(checkout_complaints(job, id, "test-job-checkout"));
        out.extend(step_pin_complaints(
            job,
            id,
            "test-job-run-script",
            &TEST_SCRIPTS,
        ));
        out.extend(toolchain_complaints(
            job,
            id,
            "test-job-toolchain",
            Some(STABLE_TOOLCHAIN),
        ));

        out.extend(test_leg_matrix_complaints(job, row));
        if scalar(job, "runs-on") != Some(row.runner) {
            out.push(format!(
                "[test-job-matrix] `{id}` runs on {:?}, not `{}`. The job runs the shards of \
                 `{}`'s suite: on another runner it runs that platform's shards elsewhere, and \
                 its legs are green over a platform none of them ran on. An expression or a \
                 label set is a runner this contract cannot read.",
                field(job, "runs-on"),
                row.runner,
                row.runner
            ));
        }
        if scalar(job, "name") != Some(TEST_JOB_NAME) {
            out.push(format!(
                "[test-job-name] `{id}` is named {:?}, not `{TEST_JOB_NAME}`. The name is how a \
                 run's list tells the legs apart: under a name that does not read `matrix.leg` \
                 the job's shards publish one name, so a red leg does not say which shard's \
                 tests failed.",
                scalar(job, "name")
            ));
        }
        let minutes = field(job, "timeout-minutes").and_then(Yaml::as_i64);
        if minutes != Some(TEST_TIMEOUT_MINUTES) {
            out.push(format!(
                "[test-job-timeout] `{id}` is bounded at {minutes:?} minutes, not exactly \
                 {TEST_TIMEOUT_MINUTES} as an integer. Every leg of both jobs has the one \
                 limit, about three times the slowest shard expected: an expression gives a leg \
                 a limit this contract cannot read, and a wider one lets a leg that never ends \
                 hold the required check and the merge-queue entry behind it for as long as it \
                 allows."
            ));
        }

        let toolchains: Vec<&Yaml> = steps_of(job)
            .iter()
            .filter(|step| {
                scalar(step, "uses").is_some_and(|uses| uses.starts_with("dtolnay/rust-toolchain@"))
            })
            .collect();
        if toolchains.len() != 1 {
            out.push(format!(
                "[test-job-toolchain] `{id}` has {} `dtolnay/rust-toolchain` steps, not one",
                toolchains.len()
            ));
            continue;
        }
        let with = field(toolchains[0], "with");
        let components: BTreeSet<&str> = with
            .and_then(|with| scalar(with, "components"))
            .map(|list| list.split(',').map(str::trim).collect())
            .unwrap_or_default();
        if !components.contains("clippy") {
            out.push(format!(
                "[test-job-toolchain] `{id}` installs components {components:?}, which do not \
                 include `clippy`, so `every_declared_effect_denial_refuses_for_the_reason\
                 _it_declares` cannot run there: `dtolnay/rust-toolchain` installs the minimal \
                 profile and `clippy-driver` is not in it."
            ));
        }
        if with.and_then(|with| scalar(with, "toolchain")) != Some("stable") {
            out.push(format!(
                "[test-job-toolchain] `{id}` selects toolchain {:?}, not `stable`",
                with.and_then(|with| scalar(with, "toolchain"))
            ));
        }
    }
    out
}

fn hosts_tests(target: &CiTarget) -> bool {
    target.runner != TEST_WINDOWS_PLATFORM
}

fn test_jobs_table_complaints() -> Vec<String> {
    let hosting: Vec<&str> = CI_TARGETS
        .iter()
        .filter(|target| hosts_tests(target))
        .map(|target| target.runner)
        .collect();
    let tabled: Vec<&str> = TEST_JOBS.iter().map(|row| row.runner).collect();
    if tabled == hosting {
        return Vec::new();
    }
    vec![format!(
        "[test-job-matrix] `TEST_JOBS` gives test jobs to the runners {tabled:?}, not, in order \
         and one job each, to {hosting:?} -- the `CI_TARGETS` runners that host tests. Each job \
         is held to its own row, so a platform the table leaves out leaves the workflow with \
         every check below still passing."
    )]
}

#[derive(Debug, PartialEq, Eq)]
struct TestLeg {
    leg: String,
    tests: String,
}

fn test_legs(row: &TestJob) -> Vec<TestLeg> {
    let selections = shard_selections(row.filters);
    let shards = selections.len();
    selections
        .into_iter()
        .enumerate()
        .map(|(index, tests)| TestLeg {
            leg: if shards == 1 {
                row.runner.to_owned()
            } else {
                format!("{}, {} of {shards}", row.runner, index + 1)
            },
            tests,
        })
        .collect()
}

fn test_leg(entry: &Yaml) -> Option<TestLeg> {
    if !field_complaints(entry, &["leg", "tests"], &[]).is_empty() {
        return None;
    }
    Some(TestLeg {
        leg: scalar(entry, "leg")?.to_owned(),
        tests: scalar(entry, "tests")?.to_owned(),
    })
}

fn test_leg_matrix_complaints(job: &Yaml, row: &TestJob) -> Vec<String> {
    let id = row.id;
    let mut out = Vec::new();
    let Some(strategy) = field(job, "strategy") else {
        out.push(format!(
            "[test-job-matrix] `{id}` declares no `strategy:`, so it is one leg with no shard \
             to run: the suite's selection reads a `matrix` that is not there"
        ));
        return out;
    };
    for complaint in field_complaints(strategy, &["fail-fast", "matrix"], &[]) {
        out.push(format!(
            "[test-job-matrix] `{id}`'s `strategy:` {complaint}. The legs are read from \
             `fail-fast` and `matrix` and from nothing else there."
        ));
    }
    if field(strategy, "fail-fast").and_then(Yaml::as_bool) != Some(false) {
        out.push(format!(
            "[test-job-matrix] `{id}`'s `fail-fast:` is not `false`, so one leg's failure \
             cancels the others before they report: a run shows one shard's failing tests and \
             hides the rest"
        ));
    }
    let matrix = field(strategy, "matrix");
    if let Some(matrix) = matrix {
        for complaint in field_complaints(matrix, &["include"], &[]) {
            out.push(format!(
                "[test-job-matrix] `{id}`'s `matrix:` {complaint}. The legs are the `include:` \
                 list and nothing else. Beside an axis GitHub adds an `include:` entry to the \
                 axis's combinations where it can instead of making a leg of it, a later entry \
                 overwriting the keys an earlier one added, and `exclude:` removes combinations \
                 of an axis; either way the legs are no longer the ones the list names."
            ));
        }
    }
    let expected: Vec<Option<TestLeg>> = test_legs(row).into_iter().map(Some).collect();
    let found: Option<Vec<Option<TestLeg>>> = matrix
        .and_then(|matrix| field(matrix, "include"))
        .and_then(Yaml::as_vec)
        .map(|entries| entries.iter().map(test_leg).collect());
    if found.as_ref() != Some(&expected) {
        out.push(format!(
            "[test-job-matrix] `{id}`'s `matrix.include:` reads as {found:#?}, not, in order, \
             exactly {expected:#?}. That is one mapping for each leg its row of `TEST_JOBS` \
             derives, with exactly the keys `leg` and `tests`: the runner alone where its suite \
             runs whole, otherwise the runner, a comma and the shard's place; and the libtest \
             arguments `shard_selections` derives from the row's filters, the empty string for \
             a suite that runs whole. An entry that reads as `None` is not such a mapping. A \
             dropped leg leaves its tests unrun on `{}` while the others are green -- the whole \
             suite, or one shard of it -- a narrowed one does the same for the tests it lost, a \
             widened one runs another shard's tests a second time, and a leg labelled for \
             another platform runs on this job's runner under that platform's name: Windows \
             has a suite job of its own, `{TEST_WINDOWS_HOSTED_JOB}`.",
            row.runner
        ));
    }
    out
}

fn installs_a_toolchain(step: &Yaml) -> bool {
    scalar(step, "uses").is_some_and(|uses| uses.starts_with(TOOLCHAIN_ACTION))
}

pub(super) fn ci_test_windows_hosted_job_complaints(doc: &Yaml) -> Vec<String> {
    let mut out = Vec::new();
    let Some(jobs) = field(doc, "jobs") else {
        return vec!["[jobs] the workflow declares no `jobs:` mapping".to_owned()];
    };
    let Some(job) = field(jobs, TEST_WINDOWS_HOSTED_JOB) else {
        return vec![format!(
            "[test-windows-hosted-missing] no `{TEST_WINDOWS_HOSTED_JOB}` job, so no job then \
             runs the Windows suite"
        )];
    };
    let Some(platform) = CI_TARGETS
        .iter()
        .find(|target| target.runner == TEST_WINDOWS_PLATFORM)
    else {
        return vec![format!(
            "[test-windows-hosted-platform] `{TEST_WINDOWS_PLATFORM}` is not a runner this \
             contract models, so the shell its steps resolve to is undecidable here"
        )];
    };

    for complaint in field_complaints(
        job,
        &TEST_WINDOWS_HOSTED_JOB_FIELDS,
        &OPTIONAL_DEFAULTS_FIELD,
    ) {
        out.push(format!(
            "[unexpected-job-field] `{TEST_WINDOWS_HOSTED_JOB}` {complaint}"
        ));
    }
    out.extend(heavy_gate_dependency_complaints(
        job,
        TEST_WINDOWS_HOSTED_JOB,
        "test-windows-hosted-needs",
        "test-windows-hosted-condition",
    ));
    if scalar(job, "name") != Some(TEST_WINDOWS_HOSTED_NAME) {
        out.push(format!(
            "[test-windows-hosted-name] `{TEST_WINDOWS_HOSTED_JOB}` is named {:?}, not \
             `{TEST_WINDOWS_HOSTED_NAME}`",
            scalar(job, "name")
        ));
    }
    if scalar(job, "runs-on") != Some(TEST_WINDOWS_PLATFORM) {
        out.push(format!(
            "[test-windows-hosted-runner] `{TEST_WINDOWS_HOSTED_JOB}` runs on {:?}, not \
             `{TEST_WINDOWS_PLATFORM}`. The suite runs on GitHub's runner on every event: a \
             label set names a self-hosted machine, and an expression a runner this contract \
             cannot read.",
            field(job, "runs-on")
        ));
    }
    let minutes = field(job, "timeout-minutes").and_then(Yaml::as_i64);
    if minutes != Some(TEST_WINDOWS_HOSTED_TIMEOUT_MINUTES) {
        out.push(format!(
            "[test-windows-hosted-timeout] `{TEST_WINDOWS_HOSTED_JOB}` is bounded at {minutes:?} \
             minutes, not exactly {TEST_WINDOWS_HOSTED_TIMEOUT_MINUTES}"
        ));
    }
    out.extend(windows_shard_matrix_complaints(job));

    for (index, step) in steps_of(job).iter().enumerate() {
        let named = format!("`{TEST_WINDOWS_HOSTED_JOB}` step {index}");
        let runs_the_suite = scalar(step, "run") == Some(WINDOWS_SHARD_WITNESS);
        let runs_the_capture = scalar(step, "run") == Some(HOST_ACCEPTANCE_WINDOWS_CAPTURE);
        let runs_the_observation = scalar(step, "run") == Some(CAPABILITY_WINDOWS_OBSERVATION);
        let allowed: &[&str] = if runs_the_suite || runs_the_capture {
            &TEST_STEP_FIELDS
        } else if runs_the_observation {
            &CAPABILITY_STEP_FIELDS
        } else {
            &STEP_FIELDS
        };
        let strange = unexpected(&field_names(step), allowed);
        if !strange.is_empty() {
            out.push(format!(
                "[unexpected-step-field] {named} declares {strange:?}. No step of this job may \
                 carry an `if:`: on the step that runs the suite it is a job that reports \
                 success having run nothing for the events it excludes, and on any other step \
                 it is a script or an action one event executes and the pull-request build \
                 never shows."
            ));
        }
        if runs_the_suite {
            out.extend(step_env_complaints(
                step,
                &named,
                "test-windows-hosted-step-env",
                &TEST_WINDOWS_STEP_ENV,
            ));
        }
        if runs_the_capture {
            out.extend(step_env_complaints(
                step,
                &named,
                "test-windows-hosted-capture-step-env",
                &TEST_WINDOWS_STEP_ENV,
            ));
        }
        if runs_the_observation {
            out.extend(step_env_complaints(
                step,
                &named,
                "test-windows-hosted-capability-step-env",
                &TEST_WINDOWS_STEP_ENV,
            ));
            out.extend(observation_step_complaints(
                step,
                &named,
                "test-windows-hosted-capability-step",
            ));
        }
        if scalar(step, "run").is_some() {
            out.extend(shell_complaints(
                doc,
                job,
                step,
                platform,
                &named,
                platform.default_shell,
            ));
        }
    }

    let running = steps_of(job)
        .iter()
        .filter(|step| scalar(step, "run") == Some(WINDOWS_SHARD_WITNESS))
        .count();
    if running != 1 {
        out.push(format!(
            "[test-windows-hosted-command] `{TEST_WINDOWS_HOSTED_JOB}` has {running} steps whose \
             `run:` is exactly the pinned shard suite-and-witness script, not one. The lines \
             before the build refuse any compiler but the image's `{GOLDEN_IMAGE_TOOLCHAIN}`, \
             which on this runner is the one the install selected only if its `rustup default` \
             took. The build is `{TEST_COMMAND} --no-run`, exited on when it fails, and \
             `RUSTC_BOOTSTRAP` is set only after it and no `cargo` follows: without `--no-run` \
             Cargo runs the whole suite itself, with no times, and with the variable set for \
             it the build is not the one the other legs make. Every test harness the build \
             reported is then run in turn, an empty list refused, each handed the leg's \
             `matrix.tests` and then `-Z unstable-options --report-time`, without which every \
             leg runs the whole suite or reports no test's time. The loop keeps each harness's \
             code as soon as `WaitForExit()` returns, before it copies the harness's two \
             outputs, each copy in a `try` of its own whose `catch` prints the failure and \
             throws only where the harness passed, so a copy that fails cannot end the step \
             before the code is kept and the errors are printed; it stops at the first harness \
             that fails and keeps its code for the step's exit. The lines after it are \
             the count of passing tests against the leg's `matrix.floor`, without which a shard \
             that compiled and executed nothing is green here as a whole suite that executed \
             nothing would be."
        ));
    }
    out.extend(capture_complaints(
        job,
        TEST_WINDOWS_HOSTED_JOB,
        "test-windows-hosted-capture-command",
        WINDOWS_SHARD_WITNESS,
        HOST_ACCEPTANCE_WINDOWS_CAPTURE,
    ));
    out.extend(observation_complaints(
        job,
        TEST_WINDOWS_HOSTED_JOB,
        "test-windows-hosted-capability-command",
        HOST_ACCEPTANCE_WINDOWS_CAPTURE,
        CAPABILITY_WINDOWS_OBSERVATION,
    ));
    out.extend(checkout_complaints(
        job,
        TEST_WINDOWS_HOSTED_JOB,
        "test-windows-hosted-checkout",
    ));
    out.extend(step_pin_complaints(
        job,
        TEST_WINDOWS_HOSTED_JOB,
        "test-windows-hosted-run-script",
        &TEST_WINDOWS_HOSTED_SCRIPTS,
    ));
    out.extend(toolchain_complaints(
        job,
        TEST_WINDOWS_HOSTED_JOB,
        "test-windows-hosted-toolchain",
        None,
    ));
    for (index, step) in steps_of(job).iter().enumerate() {
        if !installs_a_toolchain(step) {
            continue;
        }
        let selected = field(step, "with").and_then(|with| scalar(with, "toolchain"));
        if selected != Some(GOLDEN_IMAGE_TOOLCHAIN) {
            out.push(format!(
                "[test-windows-hosted-toolchain] `{TEST_WINDOWS_HOSTED_JOB}` step {index} \
                 installs toolchain {selected:?}, not `{GOLDEN_IMAGE_TOOLCHAIN}`, the compiler \
                 the guest's image carried when the guest was retired. The pin is kept so that \
                 the suite's compiler moves by an edit -- the install, the two lines of the \
                 suite step that refuse any other compiler and this contract's constant, \
                 together -- and not with GitHub's stable: under `stable` a test whose outcome \
                 depends on the compiler -- a version-gated test, a std behaviour change, a new \
                 lint in test code under `-D warnings` -- moves with GitHub's image, and \
                 `lint (windows)` already compiles, code-generates and links the tree on \
                 current stable on every event. With the suite step intact its compiler \
                 questions throw on every run, so this is the drift between the two places \
                 the workflow writes the version, refused before it is pushed."
            ));
        }
    }
    for (index, step) in steps_of(job).iter().enumerate() {
        if scalar(step, "uses").is_some_and(|uses| uses.starts_with(CACHE_ACTION)) {
            out.push(format!(
                "[test-windows-hosted-cache] `{TEST_WINDOWS_HOSTED_JOB}` step {index} restores and \
                 saves a cargo cache. The job carries none. Until 2026-11-20 the reason was that \
                 `master` saved a twin cache only on a push the picker sent here, so nearly \
                 every run would upload a cache nothing later read. Every push to `master` now \
                 runs these legs, so `master` would save one that pull requests and queue \
                 entries could restore. Whether that pays inside a leg's \
                 {TEST_WINDOWS_HOSTED_TIMEOUT_MINUTES} minutes is not measured, and adding a \
                 cache step is a change of its own, made together with this refusal."
            ));
        }
    }

    let components: BTreeSet<&str> = steps_of(job)
        .iter()
        .filter(|step| installs_a_toolchain(step))
        .filter_map(|step| field(step, "with").and_then(|with| scalar(with, "components")))
        .flat_map(|list| list.split(',').map(str::trim))
        .collect();
    if !components.contains("clippy") {
        out.push(format!(
            "[test-windows-hosted-toolchain] `{TEST_WINDOWS_HOSTED_JOB}` installs components \
             {components:?}, which do not include `clippy`. The suite's effect-denial fixtures \
             run `clippy-driver`, and `dtolnay/rust-toolchain` installs the minimal profile."
        ));
    }
    out
}

#[derive(Debug, PartialEq, Eq)]
struct ShardLeg {
    shard: String,
    tests: String,
    floor: i64,
}

pub(super) fn windows_shard_labels() -> Vec<String> {
    let shards = WINDOWS_SHARD_FILTERS.len() + 1;
    (1..=shards)
        .map(|shard| format!("{shard} of {shards}"))
        .collect()
}

fn windows_shard_legs() -> Vec<ShardLeg> {
    windows_shard_labels()
        .into_iter()
        .zip(shard_selections(&WINDOWS_SHARD_FILTERS))
        .zip(WINDOWS_SHARD_FLOORS)
        .map(|((shard, tests), floor)| ShardLeg {
            shard,
            tests,
            floor: i64::from(floor),
        })
        .collect()
}

fn shard_leg(entry: &Yaml) -> Option<ShardLeg> {
    if !field_complaints(entry, &["floor", "shard", "tests"], &[]).is_empty() {
        return None;
    }
    Some(ShardLeg {
        shard: scalar(entry, "shard")?.to_owned(),
        tests: scalar(entry, "tests")?.to_owned(),
        floor: field(entry, "floor")?.as_i64()?,
    })
}

fn windows_shard_matrix_complaints(job: &Yaml) -> Vec<String> {
    let mut out = Vec::new();
    let Some(strategy) = field(job, "strategy") else {
        return vec![format!(
            "[test-windows-hosted-matrix] `{TEST_WINDOWS_HOSTED_JOB}` declares no `strategy:`, \
             so it is one leg with no shard to run: its script's `matrix` expressions are \
             empty, and no table divides the suite"
        )];
    };
    for complaint in field_complaints(strategy, &["fail-fast", "matrix"], &[]) {
        out.push(format!(
            "[test-windows-hosted-matrix] `{TEST_WINDOWS_HOSTED_JOB}`'s `strategy:` {complaint}. \
             The shards are read from `fail-fast` and `matrix` and from nothing else there."
        ));
    }
    if field(strategy, "fail-fast").and_then(Yaml::as_bool) != Some(false) {
        out.push(format!(
            "[test-windows-hosted-matrix] `{TEST_WINDOWS_HOSTED_JOB}`'s `fail-fast:` is not \
             `false`, so one leg's failure cancels the others before they report: a run shows \
             one shard's failing tests and hides every other shard's."
        ));
    }
    let matrix = field(strategy, "matrix");
    if let Some(matrix) = matrix {
        for complaint in field_complaints(matrix, &["include"], &[]) {
            out.push(format!(
                "[test-windows-hosted-matrix] `{TEST_WINDOWS_HOSTED_JOB}`'s `matrix:` \
                 {complaint}. The legs are the `include:` list and nothing else. Beside an axis \
                 GitHub adds each `include:` entry to the axis's combinations instead of making \
                 a leg of it, a later entry overwriting the keys an earlier one added, so the \
                 legs are no longer the shards the list names."
            ));
        }
    }
    let expected: Vec<Option<ShardLeg>> = windows_shard_legs().into_iter().map(Some).collect();
    let found: Option<Vec<Option<ShardLeg>>> = matrix
        .and_then(|matrix| field(matrix, "include"))
        .and_then(Yaml::as_vec)
        .map(|entries| entries.iter().map(shard_leg).collect());
    if found.as_ref() != Some(&expected) {
        out.push(format!(
            "[test-windows-hosted-matrix] `{TEST_WINDOWS_HOSTED_JOB}`'s `matrix.include:` reads \
             as {found:#?}, not, in order, exactly {expected:#?}. That is one mapping for each \
             shard, with exactly the keys `shard`, `tests` and `floor`: the shard's place as a \
             string, the libtest arguments `shard_selections` derives for it from \
             `WINDOWS_SHARD_FILTERS`, and its floor in `WINDOWS_SHARD_FLOORS` as an integer; an \
             entry that reads as `None` is not such a mapping. A dropped or narrowed shard runs \
             its tests nowhere while the other legs are green, a widened one runs another \
             shard's tests a second time, and a floor below the table's is one a shard that \
             executed almost none of its tests clears."
        ));
    }
    out
}

/// Exactly one step of `job` runs the pinned host acceptance `capture`, and it is
/// the step immediately after the one step that runs the pinned `suite`.
fn capture_complaints(
    job: &Yaml,
    named: &str,
    code: &str,
    suite: &str,
    capture: &str,
) -> Vec<String> {
    let at = |script: &str| -> Vec<usize> {
        steps_of(job)
            .iter()
            .enumerate()
            .filter(|(_, step)| scalar(step, "run") == Some(script))
            .map(|(index, _)| index)
            .collect()
    };
    let suites = at(suite);
    let captures = at(capture);
    match (suites.as_slice(), captures.as_slice()) {
        ([suite_at], [capture_at]) if *capture_at == suite_at + 1 => Vec::new(),
        _ => vec![format!(
            "[{code}] `{named}` runs the pinned host acceptance capture at steps {captures:?} \
             and its pinned suite at steps {suites:?}, not one capture immediately after one \
             suite. The capture is the native HOST acceptance record: deleted, filtered to \
             another or no test, echoed, or with its exit, its zero-test refusal or its frame \
             check edited out, it is no step this contract pins, and a job that reports success \
             leaves no record or a record nothing refused. Immediately after the suite, because \
             a step between them -- a cache restore, a checkout -- changes the harness or the \
             tree the capture runs after the suite ran."
        )],
    }
}

/// Exactly one step of `job` runs the pinned container capability `observation`, and it is
/// the step immediately after the one step that runs the pinned host acceptance `capture`.
fn observation_complaints(
    job: &Yaml,
    named: &str,
    code: &str,
    capture: &str,
    observation: &str,
) -> Vec<String> {
    let at = |script: &str| -> Vec<usize> {
        steps_of(job)
            .iter()
            .enumerate()
            .filter(|(_, step)| scalar(step, "run") == Some(script))
            .map(|(index, _)| index)
            .collect()
    };
    let captures = at(capture);
    let observations = at(observation);
    match (captures.as_slice(), observations.as_slice()) {
        ([capture_at], [observation_at]) if *observation_at == capture_at + 1 => Vec::new(),
        _ => vec![format!(
            "[{code}] `{named}` runs the pinned container capability observation at steps \
             {observations:?} and its pinned host acceptance capture at steps {captures:?}, not \
             one observation immediately after one capture. The observation is the platform's \
             container capability record: deleted, filtered to another or no test, echoed, or \
             with its exit, its zero-test refusal or its frame check edited out, it is no step \
             this contract pins, and a job that reports success leaves no record or a record \
             nothing refused. Immediately after the capture, because a step between them -- a \
             cache restore, a checkout -- changes the harness or the tree the observation runs \
             after the suite and the capture ran, and above the capture it would run before \
             the record that step makes."
        )],
    }
}

/// The observation step's own fields: exactly `env`, `name`, `run` and `timeout-minutes`,
/// the bound exactly [`CAPABILITY_STEP_TIMEOUT_MINUTES`].
fn observation_step_complaints(step: &Yaml, named: &str, code: &str) -> Vec<String> {
    let mut out: Vec<String> = field_complaints(step, &CAPABILITY_STEP_FIELDS, &[])
        .into_iter()
        .map(|complaint| format!("[{code}] {named} {complaint}"))
        .collect();
    let minutes = field(step, "timeout-minutes").and_then(Yaml::as_i64);
    if minutes != Some(CAPABILITY_STEP_TIMEOUT_MINUTES) {
        out.push(format!(
            "[{code}] {named} bounds the container capability observation at {minutes:?} \
             minutes, not exactly {CAPABILITY_STEP_TIMEOUT_MINUTES}. The bound covers the \
             questions' requested 135 s with Cargo's start; without it a stalled question is \
             held by the job's own timeout, and a wider one spends the leg's headroom."
        ));
    }
    out
}

fn checkout_complaints(job: &Yaml, named: &str, code: &str) -> Vec<String> {
    let mut out = Vec::new();
    let checkouts: Vec<usize> = steps_of(job)
        .iter()
        .enumerate()
        .filter(|(_, step)| {
            scalar(step, "uses").is_some_and(|uses| uses.starts_with("actions/checkout@"))
        })
        .map(|(index, _)| index)
        .collect();
    if checkouts != [0] {
        out.push(format!(
            "[{code}] `{named}` checks out at steps {checkouts:?}, not exactly once at step 0. \
             Every step of a job runs against the tree the checkout put there: a step above \
             the checkout runs against an empty workspace or one another action prepared, \
             and a second checkout later can replace the candidate with another tree while \
             the first, input-free one still matches."
        ));
    }
    for (index, step) in steps_of(job).iter().enumerate() {
        let checks_out =
            scalar(step, "uses").is_some_and(|uses| uses.starts_with("actions/checkout@"));
        if !checks_out {
            continue;
        }
        let Some(inputs) = field(step, "with") else {
            continue;
        };
        out.push(format!(
            "[{code}] `{named}` step {index} checks out with inputs {:?}. With no inputs the \
             action checks out the head under test; any input can point this leg at another \
             tree while every other leg reads the candidate.",
            field_names(inputs)
        ));
    }
    out
}

fn step_env_complaints(
    step: &Yaml,
    named: &str,
    code: &str,
    pinned: &[(&str, &str)],
) -> Vec<String> {
    let expected: BTreeMap<String, String> = pinned
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect();
    let env = field(step, "env").and_then(scalar_map);
    if env.as_ref() == Some(&expected) {
        return Vec::new();
    }
    vec![format!(
        "[{code}] {named} binds {env:#?}, not exactly {expected:#?}. The step that runs the \
         suite carries one declaration -- that the temporary directory the suite runs under \
         folds case, which \
         `the_temporary_object_scan_resolves_case_aliases_as_the_filesystem_does` requires \
         its native branch under and observes without -- and the map is pinned whole: a \
         dropped binding makes the leg observe the casefold branch instead of requiring it, so \
         a temporary directory that stopped folding case would pass unreported; a value \
         other than `1` on a folding leg does the same, and any other key is a step-level \
         environment that can retarget the compile."
    )]
}

fn step_pin_complaints(job: &Yaml, named: &str, code: &str, scripts: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for (index, step) in steps_of(job).iter().enumerate() {
        let unpinned_script = scalar(step, "run").filter(|script| !scripts.contains(script));
        if let Some(script) = unpinned_script {
            out.push(format!(
                "[{code}] `{named}` step {index} runs a script this contract does not pin: \
                 {script:?}. An unpinned step can move the checkout before the pinned command \
                 runs, so the pinned command runs against another tree."
            ));
        }
        let Some(uses) = scalar(step, "uses") else {
            continue;
        };
        if !PINNED_ACTIONS.contains(&uses) {
            out.push(format!(
                "[unpinned-action] `{named}` step {index} uses {uses:?}, which is not one of the \
                 pinned actions {PINNED_ACTIONS:?}; an unreviewed action, or a reviewed one at a \
                 floating tag, can check out any tree it likes."
            ));
            continue;
        }
        let Some((_, allowed)) = ACTION_INPUTS
            .iter()
            .find(|(prefix, _)| uses.starts_with(prefix))
        else {
            out.push(format!(
                "[unpinned-action-input] `{named}` step {index} uses {uses:?}, whose inputs this \
                 contract does not model at all"
            ));
            continue;
        };
        let Some(inputs) = field(step, "with") else {
            continue;
        };
        let strange = unexpected(&field_names(inputs), allowed);
        if !strange.is_empty() {
            out.push(format!(
                "[unpinned-action-input] `{named}` step {index} gives {uses:?} the inputs \
                 {strange:?}, which are not among {allowed:?}. An input can tell an allowlisted \
                 action at a pinned commit to run commands of the candidate's choosing -- \
                 `rust-cache`'s `cmd-format` wraps every command the step runs."
            ));
        }
        if uses.starts_with(TOOLCHAIN_ACTION) {
            if let Some(components) = scalar(inputs, "components") {
                if !TOOLCHAIN_COMPONENTS.contains(&components) {
                    out.push(format!(
                        "[unpinned-action-input] `{named}` step {index} asks for components \
                         {components:?}, which is not one of {TOOLCHAIN_COMPONENTS:?}. This \
                         action interpolates the value into a shell command, so an unpinned one \
                         runs whatever it contains."
                    ));
                }
            }
            if let Some(targets) = scalar(inputs, "targets") {
                if !TOOLCHAIN_TARGETS.contains(&targets) {
                    out.push(format!(
                        "[unpinned-action-input] `{named}` step {index} asks for targets \
                         {targets:?}, which is not one of {TOOLCHAIN_TARGETS:?}. This action \
                         interpolates the value into a shell command, as it does components, \
                         so an unpinned one runs whatever it contains."
                    ));
                }
            }
        }
    }
    out
}

fn toolchain_complaints(
    job: &Yaml,
    named: &str,
    code: &str,
    expected: Option<&str>,
) -> Vec<String> {
    let mut out = Vec::new();
    let steps = steps_of(job);
    let installs: Vec<usize> = steps
        .iter()
        .enumerate()
        .filter(|(_, step)| {
            scalar(step, "uses").is_some_and(|uses| uses.starts_with(TOOLCHAIN_ACTION))
        })
        .map(|(index, _)| index)
        .collect();
    let [install] = installs.as_slice() else {
        out.push(format!(
            "[{code}] `{named}` has {} steps using `{TOOLCHAIN_ACTION}`, not one, so which \
             compiler its commands run is decided by something other than this workflow",
            installs.len()
        ));
        return out;
    };
    if *install != 1 {
        out.push(format!(
            "[{code}] `{named}` installs its toolchain at step {install}, not step 1. The \
             checkout is step 0 and the compiler is chosen next: any step above the install \
             runs whatever the runner image preinstalled."
        ));
    }
    if let Some(want) = expected {
        let selected = field(&steps[*install], "with").and_then(|with| scalar(with, "toolchain"));
        if selected != Some(want) {
            out.push(format!(
                "[{code}] `{named}` step {install} installs toolchain {selected:?}, not \
                 `{want}`. The action is pinned by commit; its input is what decides which \
                 compiler runs, and a downgrade here leaves current stable compiled by no leg."
            ));
        }
    }
    out
}

fn workflow_env_complaints(doc: &Yaml) -> Vec<String> {
    let expected: BTreeMap<String, String> = WORKFLOW_ENV
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect();
    let found = field(doc, "env").and_then(scalar_map);
    if found.as_ref() == Some(&expected) {
        return Vec::new();
    }
    vec![format!(
        "[workflow-env] the workflow's `env:` is {found:#?}, not exactly {expected:#?}. The \
         whole mapping is pinned: a name this contract does not model can decide whether the \
         compiled thing runs at all -- a Cargo target runner builds every harness and executes \
         none, on one target, with every command, shell and label still matching."
    )]
}

fn workflow_permissions_complaints(doc: &Yaml) -> Vec<String> {
    let expected: BTreeMap<String, String> = WORKFLOW_PERMISSIONS
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect();
    let found = field(doc, "permissions").and_then(scalar_map);
    if found.as_ref() == Some(&expected) {
        return Vec::new();
    }
    vec![format!(
        "[workflow-permissions] the workflow's `permissions:` is {found:#?}, not exactly \
         {expected:#?}. `write-all`, or a scalar this contract cannot read as the pinned \
         mapping, hands every step a token a candidate's build scripts and tests can push \
         with -- and the runner's destruction after the job recalls nothing."
    )]
}

fn job_permissions_complaints(doc: &Yaml) -> Vec<String> {
    let mut out = Vec::new();
    let Some(jobs) = field(doc, "jobs") else {
        return out;
    };
    for name in field_names(jobs) {
        if field(jobs, &name).is_some_and(|job| field(job, "permissions").is_some()) {
            out.push(format!(
                "[job-permissions] `{name}` declares its own `permissions:`. No job of this \
                 workflow declares one: a block on a job replaces the workflow's for that job, \
                 and hands whatever it names to a job that runs the candidate's build scripts \
                 and tests."
            ));
        }
    }
    out
}

pub(super) fn ci_windows_build_witness_complaints(doc: &Yaml) -> Vec<String> {
    let mut out = Vec::new();
    let Some(jobs) = field(doc, "jobs") else {
        return vec!["[jobs] the workflow declares no `jobs:` mapping".to_owned()];
    };
    let Some(platform) = CI_TARGETS
        .iter()
        .find(|target| target.runner == TEST_WINDOWS_PLATFORM)
    else {
        return vec![format!(
            "[windows-build-witness] `{TEST_WINDOWS_PLATFORM}` is not a runner this \
             contract models, so the shell its steps resolve to is undecidable here"
        )];
    };
    let carriers: Vec<String> = field_names(jobs)
        .into_iter()
        .filter(|name| {
            field(jobs, name).is_some_and(|job| {
                scalar(job, "runs-on") == Some(TEST_WINDOWS_PLATFORM)
                    && steps_of(job)
                        .iter()
                        .any(|step| scalar(step, "run") == Some(WINDOWS_BUILD_WITNESS))
            })
        })
        .collect();
    let [carrier] = carriers.as_slice() else {
        out.push(format!(
            "[windows-build-witness] expected exactly one job whose `runs-on:` is \
             `{TEST_WINDOWS_PLATFORM}` and one of whose steps has `run:` equal to \
             `{WINDOWS_BUILD_WITNESS}`, found {carriers:?}. Without it no hosted leg \
             code-generates or links the Windows tree on current stable: `cargo check` and \
             Clippy stop before codegen, and the Windows suite's shards build with the pinned \
             `{GOLDEN_IMAGE_TOOLCHAIN}`."
        ));
        return out;
    };
    let Some(job) = field(jobs, carrier) else {
        return out;
    };
    let witnesses = steps_of(job)
        .iter()
        .filter(|step| scalar(step, "run") == Some(WINDOWS_BUILD_WITNESS))
        .count();
    if witnesses != 1 {
        out.push(format!(
            "[windows-build-witness] `{carrier}` has {witnesses} steps whose `run:` is \
             exactly `{WINDOWS_BUILD_WITNESS}`, not one"
        ));
    }
    if !steps_of(job)
        .iter()
        .any(|step| scalar(step, "run") == Some(CLIPPY_GATE))
    {
        out.push(format!(
            "[windows-build-witness] `{carrier}` carries the witness but not the Windows Clippy \
             gate `{CLIPPY_GATE}`; the witness rides the gate job so the gate contract's pins \
             on fields, shells, scripts and the checkout cover it"
        ));
    }
    for (index, step) in steps_of(job).iter().enumerate() {
        if scalar(step, "run") == Some(WINDOWS_BUILD_WITNESS) {
            out.extend(shell_complaints(
                doc,
                job,
                step,
                platform,
                &format!("`{carrier}` step {index}"),
                platform.default_shell,
            ));
        }
    }
    out
}

pub(super) fn declared_rust_version() -> String {
    let text = fs::read_to_string(repo_root().join("Cargo.toml")).expect("Cargo.toml");
    let manifest: toml::Value = toml::from_str(&text).expect("Cargo.toml parses");
    manifest
        .get("package")
        .and_then(|package| package.get("rust-version"))
        .and_then(toml::Value::as_str)
        .expect("Cargo.toml declares a `[package] rust-version` to pin the msrv leg against")
        .to_owned()
}

pub(super) fn declared_msrv_toolchain() -> String {
    three_component(&declared_rust_version())
}

pub(super) fn three_component(version: &str) -> String {
    if version.split('.').count() == 2 {
        format!("{version}.0")
    } else {
        version.to_owned()
    }
}

fn msrv_entry(entry: &Yaml) -> Option<(String, String)> {
    if !field_complaints(entry, &MSRV_ENTRY_KEYS, &[]).is_empty() {
        return None;
    }
    Some((
        scalar(entry, "os")?.to_owned(),
        scalar(entry, "target")?.to_owned(),
    ))
}

pub(super) fn ci_msrv_job_complaints(doc: &Yaml) -> Vec<String> {
    let mut out = Vec::new();
    let Some(jobs) = field(doc, "jobs") else {
        return vec!["[jobs] the workflow declares no `jobs:` mapping".to_owned()];
    };
    let Some(job) = field(jobs, MSRV_JOB) else {
        return vec![format!(
            "[msrv-job-missing] no `{MSRV_JOB}` job, so nothing compiles this crate on the \
             floor `Cargo.toml`'s `rust-version` publishes"
        )];
    };

    for complaint in field_complaints(job, &MSRV_JOB_FIELDS, &OPTIONAL_DEFAULTS_FIELD) {
        out.push(format!(
            "[msrv-job-field] `{MSRV_JOB}` {complaint}. `continue-on-error:` reports success \
             over a failed check -- which the aggregate then reads as success."
        ));
    }
    out.extend(heavy_gate_dependency_complaints(
        job,
        MSRV_JOB,
        "msrv-job-needs",
        "msrv-job-condition",
    ));
    for (index, step) in steps_of(job).iter().enumerate() {
        let strange = unexpected(&field_names(step), &STEP_FIELDS);
        if !strange.is_empty() {
            out.push(format!(
                "[msrv-job-step-field] `{MSRV_JOB}` step {index} declares {strange:?}, which \
                 this contract does not model"
            ));
        }
        if scalar(step, "run").is_some() {
            let msrv_runners: BTreeSet<&str> =
                CI_TARGETS.iter().map(|target| target.msrv_runner).collect();
            for runner in msrv_runners {
                let Some(host) = runner_target(runner) else {
                    out.push(format!(
                        "[step-shell] `{MSRV_JOB}` step {index} runs on `{runner}`, which is not \
                         a runner this contract models, so the shell it resolves to is \
                         undecidable here"
                    ));
                    continue;
                };
                out.extend(shell_complaints(
                    doc,
                    job,
                    step,
                    host,
                    &format!("`{MSRV_JOB}` step {index} on `{runner}`"),
                    host.default_shell,
                ));
            }
        }
    }

    let running = steps_of(job)
        .iter()
        .filter(|step| scalar(step, "run") == Some(MSRV_COMMAND))
        .count();
    if running != 1 {
        out.push(format!(
            "[msrv-job-command] the `{MSRV_JOB}` job has {running} steps whose `run:` is \
             exactly `{MSRV_COMMAND}`, not one. Dropping `--locked` lets Cargo resolve past \
             the exact pins this manifest carries for the floor; dropping `--target` checks \
             the runner's own tuple, so the entry for a target checked from another runner's \
             host compiles that host's regions and none of its own; and an `echo` satisfies \
             every substring reading of the same line."
        ));
    }
    out.extend(step_pin_complaints(
        job,
        MSRV_JOB,
        "msrv-run-script",
        &[MSRV_COMMAND],
    ));
    out.extend(checkout_complaints(job, MSRV_JOB, "msrv-checkout"));
    out.extend(toolchain_complaints(job, MSRV_JOB, "msrv-toolchain", None));

    let expected_entries: BTreeSet<(String, String)> = CI_TARGETS
        .iter()
        .map(|target| (target.msrv_runner.to_owned(), target.triple.to_owned()))
        .collect();
    match field(job, "strategy") {
        None => out.push(format!(
            "[msrv-job-matrix] the `{MSRV_JOB}` job declares no `strategy:`, so it checks the \
             floor for one target"
        )),
        Some(strategy) => {
            for complaint in field_complaints(strategy, &["fail-fast", "matrix"], &[]) {
                out.push(format!(
                    "[msrv-job-matrix] the `{MSRV_JOB}` job's `strategy:` {complaint}. The \
                     entries are read from `fail-fast` and `matrix` and from nothing else there."
                ));
            }
            if field(strategy, "fail-fast").and_then(Yaml::as_bool) != Some(false) {
                out.push(format!(
                    "[msrv-job-matrix] the `{MSRV_JOB}` job's `fail-fast:` is not `false`, so \
                     one target's floor failure cancels the other two before they report"
                ));
            }
            if let Some(matrix) = field(strategy, "matrix") {
                for complaint in field_complaints(matrix, &MSRV_MATRIX_FIELDS, &[]) {
                    out.push(format!(
                        "[msrv-job-matrix] the `{MSRV_JOB}` job's `matrix:` {complaint}. An axis \
                         or `exclude:` next to `include:` changes which combinations run: beside \
                         an axis GitHub folds an `include:` entry into the axis's combinations \
                         where it can, and `exclude:` removes combinations, so the entries that \
                         run are no longer the ones the list names."
                    ));
                }
            }
        }
    }
    let listed: Option<Vec<Option<(String, String)>>> = field(job, "strategy")
        .and_then(|strategy| field(strategy, "matrix"))
        .and_then(|matrix| field(matrix, "include"))
        .and_then(Yaml::as_vec)
        .map(|entries| entries.iter().map(msrv_entry).collect());
    let found: BTreeSet<(String, String)> = listed.iter().flatten().flatten().cloned().collect();
    let exact = listed
        .as_ref()
        .is_some_and(|entries| entries.len() == found.len() && entries.iter().all(Option::is_some));
    if !exact || found != expected_entries {
        out.push(format!(
            "[msrv-job-matrix] the `{MSRV_JOB}` job's `matrix.include:` reads as {listed:?}, \
             the `(os, target)` pairs {found:?}, not exactly {expected_entries:?}, each once: \
             one entry for each target in `CI_TARGETS`, with exactly the keys {MSRV_ENTRY_KEYS:?}, \
             the runner that checks the target and its triple. An entry that reads as `None` \
             is not such a mapping. A dropped or retargeted entry leaves a target's floor \
             unchecked while the other entries are green, and an entry twice checks one target \
             twice in its place."
        ));
    }
    if scalar(job, "runs-on") != Some(MSRV_RUNS_ON) {
        out.push(format!(
            "[msrv-job-matrix] the `{MSRV_JOB}` job's `runs-on:` is {:?}, so the matrix above \
             decides nothing",
            scalar(job, "runs-on")
        ));
    }

    let toolchains: Vec<&Yaml> = steps_of(job)
        .iter()
        .filter(|step| {
            scalar(step, "uses").is_some_and(|uses| uses.starts_with("dtolnay/rust-toolchain@"))
        })
        .collect();
    if toolchains.len() != 1 {
        out.push(format!(
            "[msrv-job-toolchain] the `{MSRV_JOB}` job has {} `dtolnay/rust-toolchain` steps, \
             not one, so which toolchain checks the floor is not decidable here",
            toolchains.len()
        ));
        return out;
    }
    let selected = field(toolchains[0], "with").and_then(|with| scalar(with, "toolchain"));
    let expected = declared_msrv_toolchain();
    if selected != Some(expected.as_str()) {
        out.push(format!(
            "[msrv-job-toolchain] the `{MSRV_JOB}` job installs toolchain {selected:?}, not \
             `{expected}` -- the three-component form of `Cargo.toml`'s `rust-version`, which \
             is `{}`. A leg named for the floor that installs something else is green about a \
             version it never compiled.",
            declared_rust_version()
        ));
    }
    let targets = field(toolchains[0], "with").and_then(|with| scalar(with, "targets"));
    if targets != Some(MSRV_TOOLCHAIN_TARGETS) {
        out.push(format!(
            "[msrv-job-toolchain] the `{MSRV_JOB}` job's toolchain step installs the targets \
             {targets:?}, not exactly `{MSRV_TOOLCHAIN_TARGETS}`: the entry's own triple, \
             which its check names with `--target`. An entry whose target is not the runner's \
             own has no standard library for it without this input."
        ));
    }

    let install_at = steps_of(job).iter().position(|step| {
        scalar(step, "uses").is_some_and(|uses| uses.starts_with("dtolnay/rust-toolchain@"))
            && field(step, "with").and_then(|with| scalar(with, "toolchain"))
                == Some(expected.as_str())
    });
    let check_at = steps_of(job)
        .iter()
        .position(|step| scalar(step, "run") == Some(MSRV_COMMAND));
    if let Some((install_at, check_at)) = install_at
        .zip(check_at)
        .filter(|(install, check)| install > check)
    {
        out.push(format!(
            "[msrv-job-order] the `{MSRV_JOB}` job runs `{MSRV_COMMAND}` at step {check_at} \
             and installs toolchain `{expected}` at step {install_at}. The install selects the \
             toolchain for the steps that follow it, so a check above it compiles on whatever \
             the runner image shipped and the leg reports green about a version this crate \
             publishes no floor for."
        ));
    }
    out
}

pub(super) fn rustflags_complaints(doc: &Yaml) -> Vec<String> {
    let mut out = Vec::new();
    match field(doc, "env") {
        None => out.push(format!(
            "[rustflags] the workflow declares no `env:`, so nothing sets `{RUSTFLAGS_KEY}` at \
             workflow scope and no leg promotes a rustc warning to an error"
        )),
        Some(env) => {
            match field(env, RUSTFLAGS_KEY).map(Yaml::as_str) {
                None => out.push(format!(
                    "[rustflags] the workflow's `env:` does not bind `{RUSTFLAGS_KEY}`. \
                     `CODING_STANDARDS.md` §11 rests every leg's rustc-lint and \
                     `#[expect]`-retirement evidence on this one binding."
                )),
                Some(None) => out.push(format!(
                    "[rustflags] the workflow binds `{RUSTFLAGS_KEY}` to something YAML does \
                     not read as a string, so what the legs compile under is not something \
                     this contract can read -- and an unreadable value is not `{RUSTFLAGS_VALUE}`"
                )),
                Some(Some(found)) if found != RUSTFLAGS_VALUE => out.push(format!(
                    "[rustflags] the workflow binds `{RUSTFLAGS_KEY}` to `{found}`, not exactly \
                     `{RUSTFLAGS_VALUE}`. An equality rather than a `contains`: \
                     `-D warnings -A clippy::disallowed_methods` contains the pinned text and \
                     switches off the denylist this file exists to enforce."
                )),
                Some(Some(_)) => {}
            }
            for key in field_names(env) {
                let Some(guarded) = guarded_env_key(&key) else {
                    continue;
                };
                if key == RUSTFLAGS_KEY {
                    continue;
                }
                let why = if guarded == ENCODED_RUSTFLAGS_KEY {
                    format!(
                        "Cargo reads `{ENCODED_RUSTFLAGS_KEY}` in preference to \
                         `{RUSTFLAGS_KEY}` and ignores `{RUSTFLAGS_KEY}` entirely when it is \
                         set, so the pinned line is read past rather than obeyed"
                    )
                } else {
                    format!(
                        "`{key}` and `{RUSTFLAGS_KEY}` are one variable on `windows-latest`, \
                         where the process environment is case-insensitive, so which value \
                         the Windows legs compile under is not decided by this document"
                    )
                };
                out.push(format!(
                    "[rustflags] the workflow's `env:` binds `{key}` beside the pinned \
                     `{RUSTFLAGS_KEY}: {RUSTFLAGS_VALUE}`. {why}."
                ));
            }
        }
    }

    let Some(jobs) = field(doc, "jobs") else {
        return out;
    };
    for name in field_names(jobs) {
        let Some(job) = field(jobs, &name) else {
            continue;
        };
        out.extend(rustflags_override_complaints(job, &format!("job `{name}`")));
        for (index, step) in steps_of(job).iter().enumerate() {
            let named = format!("`{name}` step {index}");
            out.extend(rustflags_override_complaints(step, &named));
            if let Some(script) = scalar(step, "run") {
                out.extend(rustflags_script_complaints(script, &named));
            }
        }
    }
    out
}

fn guarded_env_key(key: &str) -> Option<&'static str> {
    [RUSTFLAGS_KEY, ENCODED_RUSTFLAGS_KEY]
        .into_iter()
        .find(|guarded| key.eq_ignore_ascii_case(guarded))
}

fn env_name_tokens(script: &str) -> BTreeSet<String> {
    script
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|token| !token.is_empty())
        .map(str::to_owned)
        .collect()
}

fn writes_the_job_env_file(script: &str) -> bool {
    let lowered = script.to_ascii_lowercase();
    lowered.contains("github_env") || lowered.contains("github.env")
}

fn rustflags_script_complaints(script: &str, named: &str) -> Vec<String> {
    let named_keys: BTreeSet<&'static str> = env_name_tokens(script)
        .iter()
        .filter_map(|token| guarded_env_key(token))
        .collect();
    let persists = writes_the_job_env_file(script);
    named_keys
        .into_iter()
        .map(|key| {
            if persists {
                format!(
                    "[rustflags-persisted] {named} names `{key}` in a script that writes the \
                     job-scoped environment file. A line written there binds the variable for \
                     every later step of this job, so the workflow-scope \
                     `{RUSTFLAGS_KEY}: {RUSTFLAGS_VALUE}` is narrowed without any `env:` \
                     mapping in this document saying so, and every field-set equality here \
                     still passes."
                )
            } else {
                format!(
                    "[rustflags-in-script] {named} names `{key}` in its script. The warning \
                     policy is set once, at workflow scope; a script that names it is either \
                     scoping different flags to its own command or persisting them, and this \
                     workflow has no leg that does either."
                )
            }
        })
        .collect()
}

fn rustflags_override_complaints(node: &Yaml, named: &str) -> Vec<String> {
    let Some(env) = field(node, "env") else {
        return Vec::new();
    };
    field_names(env)
        .into_iter()
        .filter_map(|key| guarded_env_key(&key).map(|guarded| (key, guarded)))
        .map(|(key, guarded)| {
            let case = if key == guarded {
                String::new()
            } else {
                format!(
                    " `{key}` and `{guarded}` are one variable on `windows-latest`, where the \
                     process environment is case-insensitive, so this binding is inert on the \
                     Unix legs and authoritative on the Windows one."
                )
            };
            format!(
                "[rustflags-override] {named} binds `{key}` in its own `env:`, which shadows \
                 the workflow-scope `{RUSTFLAGS_KEY}: {RUSTFLAGS_VALUE}` for everything that \
                 node covers.{case} `CODING_STANDARDS.md` §11 records that narrowing the \
                 workflow-scope setting takes the `#[expect]` self-retirement guarantee with \
                 it, silently."
            )
        })
        .collect()
}

fn ci_classify_job_complaints(doc: &Yaml) -> Vec<String> {
    let mut out = Vec::new();
    let Some(jobs) = field(doc, "jobs") else {
        return vec!["[jobs] the workflow declares no `jobs:` mapping".to_owned()];
    };
    let Some(job) = field(jobs, CLASSIFY_JOB) else {
        return vec![format!(
            "[classify-missing] no `{CLASSIFY_JOB}` job to classify pull-request diffs"
        )];
    };
    for complaint in field_complaints(job, &CLASSIFY_JOB_FIELDS, &OPTIONAL_DEFAULTS_FIELD) {
        out.push(format!(
            "[unexpected-job-field] `{CLASSIFY_JOB}` {complaint}"
        ));
    }
    if scalar(job, "runs-on") != Some(CLASSIFY_RUNNER) {
        out.push(format!(
            "[classify-runner] `{CLASSIFY_JOB}` runs on {:?}, not `{CLASSIFY_RUNNER}`",
            field(job, "runs-on")
        ));
    }
    let minutes = field(job, "timeout-minutes").and_then(Yaml::as_i64);
    if minutes != Some(CLASSIFY_TIMEOUT_MINUTES) {
        out.push(format!(
            "[classify-timeout] `{CLASSIFY_JOB}` is bounded at {minutes:?} minutes, not \
             {CLASSIFY_TIMEOUT_MINUTES}"
        ));
    }
    let expected_outputs: BTreeMap<String, String> =
        [("mode".to_owned(), CLASSIFY_OUTPUT_EXPR.to_owned())]
            .into_iter()
            .collect();
    let outputs = field(job, "outputs").and_then(scalar_map);
    if outputs.as_ref() != Some(&expected_outputs) {
        out.push(format!(
            "[classify-outputs] `{CLASSIFY_JOB}` declares outputs {outputs:?}, not exactly \
             {expected_outputs:?}"
        ));
    }
    let steps = steps_of(job);
    if steps.len() != 2 {
        out.push(format!(
            "[classify-steps] `{CLASSIFY_JOB}` has {} steps, not exactly 2 (checkout + classify)",
            steps.len()
        ));
        return out;
    }
    let checkout = &steps[0];
    let checkout_fields = field_names(checkout);
    let expected_checkout_fields: BTreeSet<String> =
        ["uses".to_owned(), "with".to_owned()].into_iter().collect();
    if checkout_fields != expected_checkout_fields {
        out.push(format!(
            "[classify-checkout] `{CLASSIFY_JOB}` step 0 declares {checkout_fields:?}, not \
             {expected_checkout_fields:?}"
        ));
    }
    let uses = scalar(checkout, "uses");
    if uses != Some(PINNED_ACTIONS[0]) {
        out.push(format!(
            "[classify-checkout] `{CLASSIFY_JOB}` step 0 uses {uses:?}, not `{}`",
            PINNED_ACTIONS[0]
        ));
    }
    if let Some(with) = field(checkout, "with") {
        let with_keys = field_names(with);
        let expected_with: BTreeSet<String> =
            ["fetch-depth".to_owned(), "persist-credentials".to_owned()]
                .into_iter()
                .collect();
        if with_keys != expected_with
            || field(with, "fetch-depth").and_then(Yaml::as_i64) != Some(0)
            || field(with, "persist-credentials").and_then(Yaml::as_bool) != Some(false)
        {
            out.push(format!(
                "[classify-checkout] `{CLASSIFY_JOB}` step 0 checkout `with:` must bind only \
                 `fetch-depth: 0` and `persist-credentials: false`, got {with:?}"
            ));
        }
    }
    let run_step = &steps[1];
    for complaint in field_complaints(run_step, &CLASSIFY_RUN_STEP_FIELDS, &[]) {
        out.push(format!(
            "[unexpected-step-field] `{CLASSIFY_JOB}` step 1 {complaint}"
        ));
    }
    if scalar(run_step, "id") != Some(CLASSIFY_STEP_ID) {
        out.push(format!(
            "[classify-step-id] `{CLASSIFY_JOB}` step 1 id is {:?}, not `{CLASSIFY_STEP_ID}`",
            scalar(run_step, "id")
        ));
    }
    if scalar(run_step, "run") != Some(CLASSIFY_SCRIPT) {
        out.push(format!(
            "[classify-script] `{CLASSIFY_JOB}` step 1 runs {:?}, not `{CLASSIFY_SCRIPT}`",
            scalar(run_step, "run")
        ));
    }
    let expected_env: BTreeMap<String, String> = CLASSIFY_STEP_ENV
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect();
    let actual_env = field(run_step, "env").and_then(scalar_map);
    if actual_env.as_ref() != Some(&expected_env) {
        out.push(format!(
            "[classify-step-env] `{CLASSIFY_JOB}` step 1 binds {actual_env:#?}, not exactly \
             {expected_env:#?}. The classifier step's environment is pinned whole so `EVENT_NAME`, \
             `PR_BASE_SHA`, and `PR_HEAD_SHA` come strictly from GitHub's event payload with no \
             extra bindings."
        ));
    }
    if let Some(host) = runner_target(CLASSIFY_RUNNER) {
        out.extend(shell_complaints(
            doc,
            job,
            run_step,
            host,
            "`classify` step 1",
            "bash",
        ));
    }
    out
}

fn ci_findings_gates_job_complaints(doc: &Yaml) -> Vec<String> {
    let mut out = Vec::new();
    let Some(jobs) = field(doc, "jobs") else {
        return vec!["[jobs] the workflow declares no `jobs:` mapping".to_owned()];
    };
    let Some(job) = field(jobs, FINDINGS_GATES_JOB) else {
        return vec![format!(
            "[findings-gates-missing] no `{FINDINGS_GATES_JOB}` job to run shell gates on \
             findings-only pull requests"
        )];
    };
    for complaint in field_complaints(job, &FINDINGS_GATES_JOB_FIELDS, &OPTIONAL_DEFAULTS_FIELD) {
        out.push(format!(
            "[unexpected-job-field] `{FINDINGS_GATES_JOB}` {complaint}"
        ));
    }
    let expected_needs: BTreeSet<String> = [CLASSIFY_JOB.to_owned()].into_iter().collect();
    if field(job, "needs").and_then(scalar_set).as_ref() != Some(&expected_needs) {
        out.push(format!(
            "[findings-gates-needs] `{FINDINGS_GATES_JOB}` must need exactly {expected_needs:?}"
        ));
    }
    if scalar(job, "if") != Some(FINDINGS_GATES_CONDITION) {
        out.push(format!(
            "[findings-gates-condition] `{FINDINGS_GATES_JOB}` runs under {:?}, not \
             `{FINDINGS_GATES_CONDITION}`",
            field(job, "if")
        ));
    }
    if scalar(job, "runs-on") != Some(FINDINGS_GATES_RUNNER) {
        out.push(format!(
            "[findings-gates-runner] `{FINDINGS_GATES_JOB}` runs on {:?}, not \
             `{FINDINGS_GATES_RUNNER}`",
            field(job, "runs-on")
        ));
    }
    if field(job, "timeout-minutes").and_then(Yaml::as_i64) != Some(FINDINGS_GATES_TIMEOUT_MINUTES)
    {
        out.push(format!(
            "[findings-gates-timeout] `{FINDINGS_GATES_JOB}` timeout is {:?}, not \
             {FINDINGS_GATES_TIMEOUT_MINUTES}",
            field(job, "timeout-minutes")
        ));
    }
    out.extend(checkout_complaints(
        job,
        FINDINGS_GATES_JOB,
        "findings-gates-checkout",
    ));
    out.extend(step_pin_complaints(
        job,
        FINDINGS_GATES_JOB,
        "findings-gates-run-script",
        &SHELL_GATES,
    ));
    let host = runner_target(FINDINGS_GATES_RUNNER);
    let mut ran_gates: BTreeSet<String> = BTreeSet::new();
    for (index, step) in steps_of(job).iter().enumerate() {
        let strange = unexpected(&field_names(step), &STEP_FIELDS);
        if !strange.is_empty() {
            out.push(format!(
                "[unexpected-step-field] `{FINDINGS_GATES_JOB}` step {index} declares {strange:?}"
            ));
        }
        if let Some(script) = scalar(step, "run") {
            ran_gates.insert(script.to_owned());
            if let Some(target) = host {
                out.extend(shell_complaints(
                    doc,
                    job,
                    step,
                    target,
                    &format!("`{FINDINGS_GATES_JOB}` step {index}"),
                    target.default_shell,
                ));
            }
        }
    }
    let expected_gates: BTreeSet<String> = SHELL_GATES.iter().map(|s| (*s).to_owned()).collect();
    if ran_gates != expected_gates {
        out.push(format!(
            "[findings-gates-shell-gates] `{FINDINGS_GATES_JOB}` runs {ran_gates:?}, not \
             exactly {expected_gates:?}"
        ));
    }
    out
}

pub(super) fn workflow_complaints(doc: &Yaml) -> Vec<String> {
    let mut out = ci_gate_complaints(doc);
    out.extend(ci_classify_job_complaints(doc));
    out.extend(ci_findings_gates_job_complaints(doc));
    out.extend(ci_test_job_complaints(doc));
    out.extend(ci_test_windows_hosted_job_complaints(doc));
    out.extend(job_permissions_complaints(doc));
    out.extend(ci_windows_build_witness_complaints(doc));
    out.extend(workflow_env_complaints(doc));
    out.extend(workflow_permissions_complaints(doc));
    out.extend(ci_msrv_job_complaints(doc));
    out.extend(rustflags_complaints(doc));
    out
}

pub(super) fn complaint_codes(complaints: &[String]) -> BTreeSet<String> {
    complaints
        .iter()
        .filter_map(|complaint| {
            complaint
                .strip_prefix('[')
                .and_then(|rest| rest.split(']').next())
                .map(str::to_owned)
        })
        .collect()
}

mod escapes;

pub(super) use escapes::WORKFLOW_ESCAPES;

pub(super) fn mutate_workflow(
    text: &str,
    job: Option<&str>,
    anchor: &str,
    replacement: &str,
) -> String {
    match job {
        Some(job) => mutate_job(text, job, anchor, replacement),
        None => {
            let hits = text.matches(anchor).count();
            assert_eq!(
                hits, 1,
                "the workflow contains {hits} copies of the mutation anchor, not one. It \
                 moved and this mutation measures nothing:\n{anchor}"
            );
            text.replacen(anchor, replacement, 1)
        }
    }
}

fn mutate_job(text: &str, job: &str, anchor: &str, replacement: &str) -> String {
    let jobs_at = text
        .find("\njobs:\n")
        .unwrap_or_else(|| panic!("{CI_WORKFLOW} has no `jobs:` mapping"));
    let header = format!("\n  {job}:\n");
    let start = jobs_at
        + text[jobs_at..]
            .find(&header)
            .unwrap_or_else(|| panic!("{CI_WORKFLOW} has no `{job}` job"))
        + 1;
    let rest = &text[start + header.len() - 1..];
    let end = rest
        .lines()
        .scan(0_usize, |offset, line| {
            let at = *offset;
            *offset += line.len() + 1;
            Some((at, line))
        })
        .find(|(at, line)| {
            *at > 0
                && line.len() > 2
                && line.starts_with("  ")
                && !line[2..].starts_with(' ')
                && line.ends_with(':')
                && line[2..line.len() - 1]
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
        })
        .map_or(rest.len(), |(at, _)| at);
    let block = &rest[..end];
    let hits = block.matches(anchor).count();
    assert_eq!(
        hits, 1,
        "the `{job}` block contains {hits} copies of the mutation anchor, not one. The \
         workflow moved and this mutation measures nothing:\n{anchor}"
    );
    format!(
        "{}{}{}",
        &text[..start + header.len() - 1],
        block.replacen(anchor, replacement, 1),
        &rest[end..]
    )
}

pub(super) fn shard_selections(table: &[&[&str]]) -> Vec<String> {
    (0..=table.len())
        .map(|shard| {
            let skips = table
                .iter()
                .take(shard)
                .flat_map(|earlier| earlier.iter())
                .flat_map(|filter| ["--skip", *filter]);
            table
                .get(shard)
                .copied()
                .unwrap_or_default()
                .iter()
                .copied()
                .chain(skips)
                .collect::<Vec<&str>>()
                .join(" ")
        })
        .collect()
}

pub(super) fn libtest_runs(selection: &str, name: &str) -> bool {
    let mut filters: Vec<&str> = Vec::new();
    let mut skips: Vec<&str> = Vec::new();
    let mut words = selection.split_whitespace();
    while let Some(word) = words.next() {
        if word != "--skip" {
            filters.push(word);
            continue;
        }
        let Some(skipped) = words.next() else {
            return false;
        };
        skips.push(skipped);
    }
    (filters.is_empty() || filters.iter().any(|filter| name.contains(*filter)))
        && !skips.iter().any(|skip| name.contains(*skip))
}
