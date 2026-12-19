#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};

use yaml_rust2::Yaml;

use super::super::ci_model::{
    BUILD_JOBS, BUILD_TESTS_UNIX_JOB_FIELDS, BuildJob, CAPABILITY_STEP_FIELDS,
    CAPABILITY_STEP_TIMEOUT_MINUTES, CI_TARGETS, CLIPPY_GATE, GATE_JOB_FIELDS, GIT_IDENTITY_SCRIPT,
    OPTIONAL_DEFAULTS_FIELD, RECORD_RUST_VERSION_SCRIPT, RECORD_RUST_VERSION_STEP_FIELDS,
    RECORD_RUST_VERSION_STEP_ID, RUST_VERSION_OUTPUT_EXPR, STEP_FIELDS, TEST_STEP_FIELDS,
    TEST_WINDOWS_PLATFORM, UPLOAD_ARTIFACT_ACTION, WINDOWS_BUILD_WITNESS,
};
use super::step_checks::{
    checkout_complaints, heavy_gate_dependency_complaints, installs_a_toolchain, shell_complaints,
    step_env_complaints, step_pin_complaints_with_actions, toolchain_complaints,
};
use super::{
    field, field_complaints, field_names, runner_target, scalar, scalar_map, steps_of, unexpected,
};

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

pub(in crate::effects::tests) fn ci_build_tests_job_complaints(doc: &Yaml) -> Vec<String> {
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

pub(in crate::effects::tests) fn ci_windows_build_witness_complaints(doc: &Yaml) -> Vec<String> {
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
