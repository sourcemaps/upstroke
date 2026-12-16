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
    AGGREGATE_SHELL, AGGREGATE_STEP_FIELDS, BUILD_JOBS, BUILD_TESTS_UNIX_JOB_FIELDS,
    BUILD_TESTS_WINDOWS_JOB, BuildJob, CACHE_ACTION, CAPABILITY_STEP_FIELDS,
    CAPABILITY_STEP_TIMEOUT_MINUTES, CI_TARGETS, CI_WORKFLOW, CLASSIFY_JOB, CLASSIFY_JOB_FIELDS,
    CLASSIFY_OUTPUT_EXPR, CLASSIFY_RUN_STEP_FIELDS, CLASSIFY_RUNNER, CLASSIFY_SCRIPT,
    CLASSIFY_STEP_ENV, CLASSIFY_STEP_ID, CLASSIFY_TIMEOUT_MINUTES, CLIPPY_GATE, CiTarget,
    DEFAULTS_FIELDS, DEFAULTS_RUN_FIELDS, DOWNLOAD_ARTIFACT_ACTION, ENCODED_RUSTFLAGS_KEY,
    FINDINGS_GATES_CONDITION, FINDINGS_GATES_JOB, FINDINGS_GATES_JOB_FIELDS, FINDINGS_GATES_RUNNER,
    FINDINGS_GATES_TIMEOUT_MINUTES, GATE_JOB_FIELDS, GATE_SCRIPTS, GIT_IDENTITY_SCRIPT,
    GOLDEN_IMAGE_TOOLCHAIN, HEAVY_GATE_CONDITION, INSTALL_NEXTEST_WINDOWS, KNOWN_SHELLS,
    MSRV_COMMAND, MSRV_ENTRY_KEYS, MSRV_JOB, MSRV_JOB_FIELDS, MSRV_MATRIX_FIELDS, MSRV_RUNS_ON,
    MSRV_TOOLCHAIN_TARGETS, OPTIONAL_DEFAULTS_FIELD, PINNED_ACTIONS, RECORD_RUST_VERSION_SCRIPT,
    RECORD_RUST_VERSION_STEP_FIELDS, RECORD_RUST_VERSION_STEP_ID, REQUIRED_CONTEXT,
    RETIRED_TEST_JOB, RUST_VERSION_OUTPUT_EXPR, RUSTFLAGS_KEY, RUSTFLAGS_VALUE, SHELL_GATES,
    STABLE_TOOLCHAIN, STEP_FIELDS, TEST_JOB_FIELDS, TEST_JOB_NAME, TEST_JOBS, TEST_STEP_FIELDS,
    TEST_TIMEOUT_MINUTES, TEST_WINDOWS_HOSTED_JOB, TEST_WINDOWS_HOSTED_JOB_FIELDS,
    TEST_WINDOWS_HOSTED_NAME, TEST_WINDOWS_HOSTED_SCRIPTS, TEST_WINDOWS_HOSTED_TIMEOUT_MINUTES,
    TEST_WINDOWS_PLATFORM, TEST_WINDOWS_STEP_ENV, TOOLCHAIN_ACTION, TOOLCHAIN_COMPONENTS,
    TOOLCHAIN_TARGETS, TestJob, UPLOAD_ARTIFACT_ACTION, WINDOWS_BUILD_WITNESS, WINDOWS_SHARD_COUNT,
    WINDOWS_SHARD_FLOOR, WINDOWS_SHARD_WITNESS, WORKFLOW_ENV, WORKFLOW_FIELDS,
    WORKFLOW_PERMISSIONS,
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

fn heavy_gate_dependency_complaints_with_extra(
    job: &Yaml,
    named: &str,
    extra_needs: &[&str],
    needs_code: &str,
    condition_code: &str,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut expected_needs: BTreeSet<String> = [CLASSIFY_JOB.to_owned()].into_iter().collect();
    for extra in extra_needs {
        expected_needs.insert((*extra).to_owned());
    }
    let needs = field(job, "needs").and_then(scalar_set);
    if needs.as_ref() != Some(&expected_needs) {
        out.push(format!(
            "[{needs_code}] `{named}` declares `needs: {needs:?}`, not exactly \
             {expected_needs:?}, so its dependency graph does not match the contract"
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

fn heavy_gate_dependency_complaints(
    job: &Yaml,
    named: &str,
    needs_code: &str,
    condition_code: &str,
) -> Vec<String> {
    heavy_gate_dependency_complaints_with_extra(job, named, &[], needs_code, condition_code)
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

fn build_jobs_table_complaints() -> Vec<String> {
    let expected: Vec<&str> = CI_TARGETS.iter().map(|target| target.runner).collect();
    let tabled: Vec<&str> = BUILD_JOBS.iter().map(|row| row.runner).collect();
    if tabled == expected {
        return Vec::new();
    }
    vec![format!(
        "[build-tests-table] `BUILD_JOBS` covers runners {tabled:?}, not {expected:?} in order"
    )]
}

fn upload_artifact_complaints(job: &Yaml, row: &BuildJob) -> Vec<String> {
    let id = row.id;
    let steps = steps_of(job);
    let uploads: Vec<usize> = steps
        .iter()
        .enumerate()
        .filter(|(_, step)| scalar(step, "uses") == Some(UPLOAD_ARTIFACT_ACTION))
        .map(|(index, _)| index)
        .collect();
    let observations: Vec<usize> = steps
        .iter()
        .enumerate()
        .filter(|(_, step)| scalar(step, "run") == Some(row.observation))
        .map(|(index, _)| index)
        .collect();
    let mut out = Vec::new();
    match (observations.as_slice(), uploads.as_slice()) {
        ([obs_at], [up_at]) if *up_at == obs_at + 1 => {
            let step = &steps[*up_at];
            let Some(with) = field(step, "with") else {
                out.push(format!(
                    "[build-tests-upload] `{id}` step {up_at} uploads without `with:` inputs"
                ));
                return out;
            };
            let ok = scalar(with, "name") == Some(row.artifact_name)
                && scalar(with, "path") == Some(row.artifact_path)
                && field(with, "retention-days").and_then(Yaml::as_i64) == Some(1)
                && field(with, "compression-level").and_then(Yaml::as_i64) == Some(0);
            if !ok {
                out.push(format!(
                    "[build-tests-upload] `{id}` step {up_at} upload `with:` must bind \
                     `name: {}`, `path: {}`, `retention-days: 1`, and `compression-level: 0`, \
                     got {with:?}",
                    row.artifact_name, row.artifact_path
                ));
            }
        }
        _ => out.push(format!(
            "[build-tests-upload] `{id}` uploads at steps {uploads:?} and observes at steps \
             {observations:?}, not one pinned `{UPLOAD_ARTIFACT_ACTION}` immediately after the \
             observation"
        )),
    }
    out
}

fn download_artifact_complaints(
    job: &Yaml,
    named: &str,
    code: &str,
    artifact_name: &str,
    suite_script: &str,
) -> Vec<String> {
    let steps = steps_of(job);
    let downloads: Vec<usize> = steps
        .iter()
        .enumerate()
        .filter(|(_, step)| scalar(step, "uses") == Some(DOWNLOAD_ARTIFACT_ACTION))
        .map(|(index, _)| index)
        .collect();
    let suites: Vec<usize> = steps
        .iter()
        .enumerate()
        .filter(|(_, step)| scalar(step, "run") == Some(suite_script))
        .map(|(index, _)| index)
        .collect();
    let mut out = Vec::new();
    match (downloads.as_slice(), suites.as_slice()) {
        ([dl_at], [suite_at]) if *suite_at == dl_at + 1 => {
            let step = &steps[*dl_at];
            let Some(with) = field(step, "with") else {
                out.push(format!(
                    "[{code}] `{named}` step {dl_at} downloads without `with:` inputs"
                ));
                return out;
            };
            let ok = scalar(with, "name") == Some(artifact_name)
                && scalar(with, "path") == Some("${{ runner.temp }}");
            if !ok {
                out.push(format!(
                    "[{code}] `{named}` step {dl_at} download `with:` must bind `name: \
                     {artifact_name}` and `path: ${{{{ runner.temp }}}}`, got {with:?}"
                ));
            }
        }
        _ => out.push(format!(
            "[{code}] `{named}` downloads at steps {downloads:?} and runs the suite at steps \
             {suites:?}, not one pinned `{DOWNLOAD_ARTIFACT_ACTION}` immediately before the suite"
        )),
    }
    out
}

pub(super) fn ci_build_tests_job_complaints(doc: &Yaml) -> Vec<String> {
    let Some(jobs) = field(doc, "jobs") else {
        return vec!["[jobs] the workflow declares no `jobs:` mapping".to_owned()];
    };
    let mut out = build_jobs_table_complaints();

    for row in &BUILD_JOBS {
        let id = row.id;
        let Some(job) = field(jobs, id) else {
            out.push(format!(
                "[build-tests-missing] no `{id}` job to build the `{}` test archive",
                row.runner
            ));
            continue;
        };
        let allowed_job_fields: &[&str] = if row.outputs_rust_version {
            &BUILD_TESTS_UNIX_JOB_FIELDS
        } else {
            &GATE_JOB_FIELDS
        };
        for complaint in field_complaints(job, allowed_job_fields, &OPTIONAL_DEFAULTS_FIELD) {
            out.push(format!("[unexpected-job-field] `{id}` {complaint}"));
        }
        if row.outputs_rust_version {
            let expected_outputs = BTreeMap::from([(
                "rust_version".to_owned(),
                RUST_VERSION_OUTPUT_EXPR.to_owned(),
            )]);
            let found_outputs = field(job, "outputs").and_then(scalar_map);
            if found_outputs.as_ref() != Some(&expected_outputs) {
                out.push(format!(
                    "[build-tests-outputs] `{id}` declares outputs {found_outputs:?}, not \
                     {expected_outputs:?}"
                ));
            }
            let version_steps: Vec<usize> = steps_of(job)
                .iter()
                .enumerate()
                .filter(|(_, step)| {
                    scalar(step, "id") == Some(RECORD_RUST_VERSION_STEP_ID)
                        && scalar(step, "run") == Some(RECORD_RUST_VERSION_SCRIPT)
                })
                .map(|(index, _)| index)
                .collect();
            if version_steps != [2] {
                out.push(format!(
                    "[build-tests-outputs] `{id}` records its Rust toolchain version at step \
                     index(es) {version_steps:?}, not step 2 immediately after `Install Rust`"
                ));
            }
        }
        out.extend(heavy_gate_dependency_complaints(
            job,
            id,
            "build-tests-needs",
            "build-tests-condition",
        ));
        if scalar(job, "name") != Some(row.name) {
            out.push(format!(
                "[build-tests-name] `{id}` is named {:?}, not `{}`",
                scalar(job, "name"),
                row.name
            ));
        }
        if scalar(job, "runs-on") != Some(row.runner) {
            out.push(format!(
                "[build-tests-runner] `{id}` runs on {:?}, not `{}`",
                field(job, "runs-on"),
                row.runner
            ));
        }
        let minutes = field(job, "timeout-minutes").and_then(Yaml::as_i64);
        if minutes != Some(row.timeout_minutes) {
            out.push(format!(
                "[build-tests-timeout] `{id}` is bounded at {minutes:?} minutes, not {}",
                row.timeout_minutes
            ));
        }

        let host = runner_target(row.runner);
        if host.is_none() {
            out.push(format!(
                "[step-shell] `{id}` runs on `{}`, which is not a runner this contract models",
                row.runner
            ));
        }

        let mut allowed_scripts = vec![
            GIT_IDENTITY_SCRIPT,
            row.install_nextest,
            row.build_archive,
            row.capture,
            row.observation,
        ];
        if row.outputs_rust_version {
            allowed_scripts.push(RECORD_RUST_VERSION_SCRIPT);
        }
        for (index, step) in steps_of(job).iter().enumerate() {
            let named = format!("`{id}` step {index}");
            let runs_capture = scalar(step, "run") == Some(row.capture);
            let runs_observation = scalar(step, "run") == Some(row.observation);
            let runs_version =
                row.outputs_rust_version && scalar(step, "run") == Some(RECORD_RUST_VERSION_SCRIPT);
            let allowed: &[&str] = if runs_capture {
                &TEST_STEP_FIELDS
            } else if runs_observation {
                &CAPABILITY_STEP_FIELDS
            } else if runs_version {
                &RECORD_RUST_VERSION_STEP_FIELDS
            } else {
                &STEP_FIELDS
            };
            let strange = unexpected(&field_names(step), allowed);
            if !strange.is_empty() {
                out.push(format!(
                    "[unexpected-step-field] {named} declares {strange:?}"
                ));
            }
            if runs_capture {
                out.extend(step_env_complaints(
                    step,
                    &named,
                    "build-tests-capture-step-env",
                    &row.step_env,
                ));
            }
            if runs_observation {
                out.extend(step_env_complaints(
                    step,
                    &named,
                    "build-tests-capability-step-env",
                    &row.step_env,
                ));
                out.extend(observation_step_complaints(
                    step,
                    &named,
                    "build-tests-capability-step",
                ));
            }
            if scalar(step, "run").is_some() {
                if let Some(target) = host {
                    out.extend(shell_complaints(
                        doc,
                        job,
                        step,
                        target,
                        &format!("{named} on `{}`", target.runner),
                        target.default_shell,
                    ));
                }
            }
        }

        let nextests: Vec<usize> = steps_of(job)
            .iter()
            .enumerate()
            .filter(|(_, step)| scalar(step, "run") == Some(row.install_nextest))
            .map(|(index, _)| index)
            .collect();
        let archives: Vec<usize> = steps_of(job)
            .iter()
            .enumerate()
            .filter(|(_, step)| scalar(step, "run") == Some(row.build_archive))
            .map(|(index, _)| index)
            .collect();
        if nextests.len() != 1 {
            out.push(format!(
                "[build-tests-nextest] `{id}` has {} pinned SHA-256 cargo-nextest install \
                 step(s), not 1",
                nextests.len()
            ));
        }
        if archives.len() != 1 {
            out.push(format!(
                "[build-tests-command] `{id}` has {} pinned archive build step(s), not 1",
                archives.len()
            ));
        } else if let ([nx_at], [ar_at]) = (nextests.as_slice(), archives.as_slice()) {
            if *ar_at != nx_at + 1 {
                out.push(format!(
                    "[build-tests-command] `{id}` installs cargo-nextest at step {nx_at} and \
                     builds archive at step {ar_at}, not immediately after"
                ));
            }
        }

        out.extend(capture_complaints(
            job,
            id,
            "build-tests-capture-command",
            row.build_archive,
            row.capture,
        ));
        out.extend(observation_complaints(
            job,
            id,
            "build-tests-capability-command",
            row.capture,
            row.observation,
        ));
        out.extend(upload_artifact_complaints(job, row));
        out.extend(checkout_complaints(job, id, "build-tests-checkout"));
        out.extend(step_pin_complaints_with_actions(
            job,
            id,
            "build-tests-run-script",
            &allowed_scripts,
            &[UPLOAD_ARTIFACT_ACTION],
        ));
        out.extend(toolchain_complaints(
            job,
            id,
            "build-tests-toolchain",
            Some(row.toolchain),
        ));

        let components: BTreeSet<&str> = steps_of(job)
            .iter()
            .filter(|step| installs_a_toolchain(step))
            .filter_map(|step| field(step, "with").and_then(|with| scalar(with, "components")))
            .flat_map(|list| list.split(',').map(str::trim))
            .collect();
        if !components.contains("clippy") {
            out.push(format!(
                "[build-tests-toolchain] `{id}` installs components {components:?}, which do not \
                 include `clippy`"
            ));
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
             runs on each platform that hosts it in a job of its own, {:?}",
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
        out.extend(heavy_gate_dependency_complaints_with_extra(
            job,
            id,
            &[row.build_job],
            "test-job-needs",
            "test-job-condition",
        ));
        let host = runner_target(row.runner);
        if host.is_none() {
            out.push(format!(
                "[step-shell] `{id}` runs on `{}`, which is not a runner this contract models",
                row.runner
            ));
        }
        let allowed_scripts = [GIT_IDENTITY_SCRIPT, row.install_nextest, row.run_shard];
        for (index, step) in steps_of(job).iter().enumerate() {
            let named = format!("`{id}` step {index}");
            let runs_the_suite = scalar(step, "run") == Some(row.run_shard);
            let allowed: &[&str] = if runs_the_suite {
                &TEST_STEP_FIELDS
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
            if scalar(step, "run").is_some() {
                if let Some(target) = host {
                    out.extend(shell_complaints(
                        doc,
                        job,
                        step,
                        target,
                        &format!("{named} on `{}`", target.runner),
                        target.default_shell,
                    ));
                }
            }
            if scalar(step, "uses").is_some_and(|uses| uses.starts_with(CACHE_ACTION)) {
                out.push(format!(
                    "[test-job-cache] `{id}` step {index} restores or saves a cargo cache on a \
                     prebuilt-archive test shard that does not compile"
                ));
            }
        }

        let nextests = steps_of(job)
            .iter()
            .filter(|step| scalar(step, "run") == Some(row.install_nextest))
            .count();
        if nextests != 1 {
            out.push(format!(
                "[test-job-nextest] `{id}` has {nextests} pinned SHA-256 cargo-nextest install \
                 step(s), not 1"
            ));
        }
        let running = steps_of(job)
            .iter()
            .filter(|step| scalar(step, "run") == Some(row.run_shard))
            .count();
        if running != 1 {
            out.push(format!(
                "[test-job-command] `{id}` has {running} steps whose `run:` is exactly `{}`, \
                 not one",
                row.run_shard
            ));
        }
        out.extend(download_artifact_complaints(
            job,
            id,
            "test-job-download",
            row.artifact_name,
            row.run_shard,
        ));
        out.extend(checkout_complaints(job, id, "test-job-checkout"));
        out.extend(step_pin_complaints_with_actions(
            job,
            id,
            "test-job-run-script",
            &allowed_scripts,
            &[DOWNLOAD_ARTIFACT_ACTION],
        ));
        out.extend(toolchain_complaints(
            job,
            id,
            "test-job-toolchain",
            Some(row.toolchain),
        ));

        out.extend(test_leg_matrix_complaints(job, row));
        if scalar(job, "runs-on") != Some(row.runner) {
            out.push(format!(
                "[test-job-matrix] `{id}` runs on {:?}, not `{}`",
                field(job, "runs-on"),
                row.runner
            ));
        }
        if scalar(job, "name") != Some(TEST_JOB_NAME) {
            out.push(format!(
                "[test-job-name] `{id}` is named {:?}, not `{TEST_JOB_NAME}`",
                scalar(job, "name")
            ));
        }
        let minutes = field(job, "timeout-minutes").and_then(Yaml::as_i64);
        if minutes != Some(TEST_TIMEOUT_MINUTES) {
            out.push(format!(
                "[test-job-timeout] `{id}` is bounded at {minutes:?} minutes, not exactly \
                 {TEST_TIMEOUT_MINUTES} as an integer"
            ));
        }

        let toolchains: Vec<&Yaml> = steps_of(job)
            .iter()
            .filter(|step| installs_a_toolchain(step))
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
        if with.and_then(|with| scalar(with, "toolchain")) != Some(row.toolchain) {
            out.push(format!(
                "[test-job-toolchain] `{id}` selects toolchain {:?}, not `{}`",
                with.and_then(|with| scalar(with, "toolchain")),
                row.toolchain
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
        "[test-job-matrix] `TEST_JOBS` gives test jobs to the runners {tabled:?}, not {hosting:?}"
    )]
}

#[derive(Debug, PartialEq, Eq)]
struct TestLeg {
    leg: String,
    partition: String,
}

pub(super) fn partition_specs(shards: usize) -> Vec<String> {
    (1..=shards)
        .map(|shard| format!("{shard}/{shards}"))
        .collect()
}

fn test_legs(row: &TestJob) -> Vec<TestLeg> {
    let shards = row.shards;
    partition_specs(shards)
        .into_iter()
        .enumerate()
        .map(|(index, partition)| TestLeg {
            leg: format!("{}, {} of {shards}", row.runner, index + 1),
            partition,
        })
        .collect()
}

fn test_leg(entry: &Yaml) -> Option<TestLeg> {
    if !field_complaints(entry, &["leg", "partition"], &[]).is_empty() {
        return None;
    }
    Some(TestLeg {
        leg: scalar(entry, "leg")?.to_owned(),
        partition: scalar(entry, "partition")?.to_owned(),
    })
}

fn test_leg_matrix_complaints(job: &Yaml, row: &TestJob) -> Vec<String> {
    let id = row.id;
    let mut out = Vec::new();
    let Some(strategy) = field(job, "strategy") else {
        out.push(format!(
            "[test-job-matrix] `{id}` declares no `strategy:`, so it has no shard partitions"
        ));
        return out;
    };
    for complaint in field_complaints(strategy, &["fail-fast", "matrix"], &[]) {
        out.push(format!(
            "[test-job-matrix] `{id}`'s `strategy:` {complaint}"
        ));
    }
    if field(strategy, "fail-fast").and_then(Yaml::as_bool) != Some(false) {
        out.push(format!(
            "[test-job-matrix] `{id}`'s `fail-fast:` is not `false`"
        ));
    }
    let matrix = field(strategy, "matrix");
    if let Some(matrix) = matrix {
        for complaint in field_complaints(matrix, &["include"], &[]) {
            out.push(format!("[test-job-matrix] `{id}`'s `matrix:` {complaint}"));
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
             exactly {expected:#?}"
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
             contract models"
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
    out.extend(heavy_gate_dependency_complaints_with_extra(
        job,
        TEST_WINDOWS_HOSTED_JOB,
        &[BUILD_TESTS_WINDOWS_JOB],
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
             `{TEST_WINDOWS_PLATFORM}`",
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
        let allowed: &[&str] = if runs_the_suite {
            &TEST_STEP_FIELDS
        } else {
            &STEP_FIELDS
        };
        let strange = unexpected(&field_names(step), allowed);
        if !strange.is_empty() {
            out.push(format!(
                "[unexpected-step-field] {named} declares {strange:?}. No step of this job may \
                 carry an `if:` or `continue-on-error:`."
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
        if scalar(step, "uses").is_some_and(|uses| uses.starts_with(CACHE_ACTION)) {
            out.push(format!(
                "[test-windows-hosted-cache] `{TEST_WINDOWS_HOSTED_JOB}` step {index} restores \
                 or saves a cargo cache on a prebuilt-archive shard that does not compile"
            ));
        }
    }

    let nextests = steps_of(job)
        .iter()
        .filter(|step| scalar(step, "run") == Some(INSTALL_NEXTEST_WINDOWS))
        .count();
    if nextests != 1 {
        out.push(format!(
            "[test-windows-hosted-nextest] `{TEST_WINDOWS_HOSTED_JOB}` has {nextests} pinned \
             SHA-256 cargo-nextest install step(s), not 1"
        ));
    }
    let running = steps_of(job)
        .iter()
        .filter(|step| scalar(step, "run") == Some(WINDOWS_SHARD_WITNESS))
        .count();
    if running != 1 {
        out.push(format!(
            "[test-windows-hosted-command] `{TEST_WINDOWS_HOSTED_JOB}` has {running} steps whose \
             `run:` is exactly the pinned shard suite-and-witness script, not one"
        ));
    }
    out.extend(download_artifact_complaints(
        job,
        TEST_WINDOWS_HOSTED_JOB,
        "test-windows-hosted-download",
        "upstroke-tests-windows",
        WINDOWS_SHARD_WITNESS,
    ));
    out.extend(checkout_complaints(
        job,
        TEST_WINDOWS_HOSTED_JOB,
        "test-windows-hosted-checkout",
    ));
    out.extend(step_pin_complaints_with_actions(
        job,
        TEST_WINDOWS_HOSTED_JOB,
        "test-windows-hosted-run-script",
        &TEST_WINDOWS_HOSTED_SCRIPTS,
        &[DOWNLOAD_ARTIFACT_ACTION],
    ));
    out.extend(toolchain_complaints(
        job,
        TEST_WINDOWS_HOSTED_JOB,
        "test-windows-hosted-toolchain",
        Some(GOLDEN_IMAGE_TOOLCHAIN),
    ));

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
    partition: String,
    floor: i64,
}

fn windows_shard_legs() -> Vec<ShardLeg> {
    (1..=WINDOWS_SHARD_COUNT)
        .map(|shard| ShardLeg {
            shard: format!("{shard} of {WINDOWS_SHARD_COUNT}"),
            partition: format!("{shard}/{WINDOWS_SHARD_COUNT}"),
            floor: i64::from(WINDOWS_SHARD_FLOOR),
        })
        .collect()
}

fn shard_leg(entry: &Yaml) -> Option<ShardLeg> {
    if !field_complaints(entry, &["floor", "partition", "shard"], &[]).is_empty() {
        return None;
    }
    Some(ShardLeg {
        shard: scalar(entry, "shard")?.to_owned(),
        partition: scalar(entry, "partition")?.to_owned(),
        floor: field(entry, "floor")?.as_i64()?,
    })
}

fn windows_shard_matrix_complaints(job: &Yaml) -> Vec<String> {
    let mut out = Vec::new();
    let Some(strategy) = field(job, "strategy") else {
        return vec![format!(
            "[test-windows-hosted-matrix] `{TEST_WINDOWS_HOSTED_JOB}` declares no `strategy:`"
        )];
    };
    for complaint in field_complaints(strategy, &["fail-fast", "matrix"], &[]) {
        out.push(format!(
            "[test-windows-hosted-matrix] `{TEST_WINDOWS_HOSTED_JOB}`'s `strategy:` {complaint}"
        ));
    }
    if field(strategy, "fail-fast").and_then(Yaml::as_bool) != Some(false) {
        out.push(format!(
            "[test-windows-hosted-matrix] `{TEST_WINDOWS_HOSTED_JOB}`'s `fail-fast:` is not \
             `false`"
        ));
    }
    let matrix = field(strategy, "matrix");
    if let Some(matrix) = matrix {
        for complaint in field_complaints(matrix, &["include"], &[]) {
            out.push(format!(
                "[test-windows-hosted-matrix] `{TEST_WINDOWS_HOSTED_JOB}`'s `matrix:` {complaint}"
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
             as {found:#?}, not, in order, exactly {expected:#?}"
        ));
    }
    out
}

/// Exactly one step of `job` runs the pinned host acceptance `capture`, and it is
/// the step immediately after the one step that runs the pinned `anchor`.
fn capture_complaints(
    job: &Yaml,
    named: &str,
    code: &str,
    anchor: &str,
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
    let anchors = at(anchor);
    let captures = at(capture);
    match (anchors.as_slice(), captures.as_slice()) {
        ([anchor_at], [capture_at]) if *capture_at == anchor_at + 1 => Vec::new(),
        _ => vec![format!(
            "[{code}] `{named}` runs the pinned host acceptance capture at steps {captures:?} \
             and its pinned build step at steps {anchors:?}, not one capture immediately after \
             one build step."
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
             one observation immediately after one capture."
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
             minutes, not exactly {CAPABILITY_STEP_TIMEOUT_MINUTES}."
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
            "[{code}] `{named}` checks out at steps {checkouts:?}, not exactly once at step 0."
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
            "[{code}] `{named}` step {index} checks out with inputs {:?}.",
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
        "[{code}] {named} binds {env:#?}, not exactly {expected:#?}."
    )]
}

fn step_pin_complaints(job: &Yaml, named: &str, code: &str, scripts: &[&str]) -> Vec<String> {
    step_pin_complaints_with_actions(job, named, code, scripts, &[])
}

fn step_pin_complaints_with_actions(
    job: &Yaml,
    named: &str,
    code: &str,
    scripts: &[&str],
    extra_actions: &[&str],
) -> Vec<String> {
    let mut out = Vec::new();
    for (index, step) in steps_of(job).iter().enumerate() {
        let unpinned_script = scalar(step, "run").filter(|script| !scripts.contains(script));
        if let Some(script) = unpinned_script {
            out.push(format!(
                "[{code}] `{named}` step {index} runs a script this contract does not pin: \
                 {script:?}."
            ));
        }
        let Some(uses) = scalar(step, "uses") else {
            continue;
        };
        if !PINNED_ACTIONS.contains(&uses) && !extra_actions.contains(&uses) {
            out.push(format!(
                "[unpinned-action] `{named}` step {index} uses {uses:?}, which is not one of the \
                 pinned actions admitted for this job ({PINNED_ACTIONS:?}, extra {extra_actions:?})."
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
                 {strange:?}, which are not among {allowed:?}."
            ));
        }
        if uses.starts_with(TOOLCHAIN_ACTION) {
            if let Some(components) = scalar(inputs, "components") {
                if !TOOLCHAIN_COMPONENTS.contains(&components) {
                    out.push(format!(
                        "[unpinned-action-input] `{named}` step {index} asks for components \
                         {components:?}, which is not one of {TOOLCHAIN_COMPONENTS:?}."
                    ));
                }
            }
            if let Some(targets) = scalar(inputs, "targets") {
                if !TOOLCHAIN_TARGETS.contains(&targets) {
                    out.push(format!(
                        "[unpinned-action-input] `{named}` step {index} asks for targets \
                         {targets:?}, which is not one of {TOOLCHAIN_TARGETS:?}."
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
            "[{code}] `{named}` has {} steps using `{TOOLCHAIN_ACTION}`, not one",
            installs.len()
        ));
        return out;
    };
    if *install != 1 {
        out.push(format!(
            "[{code}] `{named}` installs its toolchain at step {install}, not step 1."
        ));
    }
    if let Some(want) = expected {
        let selected = field(&steps[*install], "with").and_then(|with| scalar(with, "toolchain"));
        if selected != Some(want) {
            out.push(format!(
                "[{code}] `{named}` step {install} installs toolchain {selected:?}, not `{want}`."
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
        "[workflow-env] the workflow's `env:` is {found:#?}, not exactly {expected:#?}."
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
         {expected:#?}."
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
                "[job-permissions] `{name}` declares its own `permissions:`."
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
            "[windows-build-witness] `{TEST_WINDOWS_PLATFORM}` is not a runner this contract \
             models"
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
             `{WINDOWS_BUILD_WITNESS}`, found {carriers:?}."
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
             gate `{CLIPPY_GATE}`"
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
        out.push(format!("[msrv-job-field] `{MSRV_JOB}` {complaint}."));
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
                "[msrv-job-step-field] `{MSRV_JOB}` step {index} declares {strange:?}"
            ));
        }
        if scalar(step, "run").is_some() {
            let msrv_runners: BTreeSet<&str> =
                CI_TARGETS.iter().map(|target| target.msrv_runner).collect();
            for runner in msrv_runners {
                let Some(host) = runner_target(runner) else {
                    out.push(format!(
                        "[step-shell] `{MSRV_JOB}` step {index} runs on `{runner}`, which is not \
                         a runner this contract models"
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
             exactly `{MSRV_COMMAND}`, not one."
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
            "[msrv-job-matrix] the `{MSRV_JOB}` job declares no `strategy:`"
        )),
        Some(strategy) => {
            for complaint in field_complaints(strategy, &["fail-fast", "matrix"], &[]) {
                out.push(format!(
                    "[msrv-job-matrix] the `{MSRV_JOB}` job's `strategy:` {complaint}"
                ));
            }
            if field(strategy, "fail-fast").and_then(Yaml::as_bool) != Some(false) {
                out.push(format!(
                    "[msrv-job-matrix] the `{MSRV_JOB}` job's `fail-fast:` is not `false`"
                ));
            }
            if let Some(matrix) = field(strategy, "matrix") {
                for complaint in field_complaints(matrix, &MSRV_MATRIX_FIELDS, &[]) {
                    out.push(format!(
                        "[msrv-job-matrix] the `{MSRV_JOB}` job's `matrix:` {complaint}"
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
             not exactly {expected_entries:?}"
        ));
    }
    if scalar(job, "runs-on") != Some(MSRV_RUNS_ON) {
        out.push(format!(
            "[msrv-job-matrix] the `{MSRV_JOB}` job's `runs-on:` is {:?}",
            scalar(job, "runs-on")
        ));
    }

    let toolchains: Vec<&Yaml> = steps_of(job)
        .iter()
        .filter(|step| installs_a_toolchain(step))
        .collect();
    if toolchains.len() != 1 {
        out.push(format!(
            "[msrv-job-toolchain] the `{MSRV_JOB}` job has {} `dtolnay/rust-toolchain` steps",
            toolchains.len()
        ));
        return out;
    }
    let selected = field(toolchains[0], "with").and_then(|with| scalar(with, "toolchain"));
    let expected = declared_msrv_toolchain();
    if selected != Some(expected.as_str()) {
        out.push(format!(
            "[msrv-job-toolchain] the `{MSRV_JOB}` job installs toolchain {selected:?}, not \
             `{expected}`"
        ));
    }
    let targets = field(toolchains[0], "with").and_then(|with| scalar(with, "targets"));
    if targets != Some(MSRV_TOOLCHAIN_TARGETS) {
        out.push(format!(
            "[msrv-job-toolchain] the `{MSRV_JOB}` job's toolchain step installs targets \
             {targets:?}, not `{MSRV_TOOLCHAIN_TARGETS}`"
        ));
    }

    let install_at = steps_of(job).iter().position(|step| {
        installs_a_toolchain(step)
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
             and installs toolchain `{expected}` at step {install_at}."
        ));
    }
    out
}

pub(super) fn rustflags_complaints(doc: &Yaml) -> Vec<String> {
    let mut out = Vec::new();
    match field(doc, "env") {
        None => out.push(format!(
            "[rustflags] the workflow declares no `env:`, so nothing sets `{RUSTFLAGS_KEY}`"
        )),
        Some(env) => {
            match field(env, RUSTFLAGS_KEY).map(Yaml::as_str) {
                None => out.push(format!(
                    "[rustflags] the workflow's `env:` does not bind `{RUSTFLAGS_KEY}`"
                )),
                Some(None) => out.push(format!(
                    "[rustflags] the workflow binds `{RUSTFLAGS_KEY}` to a non-string"
                )),
                Some(Some(found)) if found != RUSTFLAGS_VALUE => out.push(format!(
                    "[rustflags] the workflow binds `{RUSTFLAGS_KEY}` to `{found}`, not \
                     `{RUSTFLAGS_VALUE}`"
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
                        "Cargo reads `{ENCODED_RUSTFLAGS_KEY}` in preference to `{RUSTFLAGS_KEY}`"
                    )
                } else {
                    format!("`{key}` and `{RUSTFLAGS_KEY}` collide on `windows-latest`")
                };
                out.push(format!(
                    "[rustflags] the workflow's `env:` binds `{key}` beside `{RUSTFLAGS_KEY}`: \
                     {why}."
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
                     job-scoped environment file."
                )
            } else {
                format!("[rustflags-in-script] {named} names `{key}` in its script.")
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
            format!(
                "[rustflags-override] {named} binds `{key}` (matching `{guarded}`) in its own \
                 `env:`."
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
            "[classify-outputs] `{CLASSIFY_JOB}` declares outputs {outputs:?}, not \
             {expected_outputs:?}"
        ));
    }
    let steps = steps_of(job);
    if steps.len() != 2 {
        out.push(format!(
            "[classify-steps] `{CLASSIFY_JOB}` has {} steps, not 2",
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
            "[classify-step-env] `{CLASSIFY_JOB}` step 1 binds {actual_env:#?}, not \
             {expected_env:#?}"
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
            "[findings-gates-missing] no `{FINDINGS_GATES_JOB}` job"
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
    out.extend(ci_build_tests_job_complaints(doc));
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
