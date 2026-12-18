#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;
use std::fs;

use yaml_rust2::Yaml;

use super::super::ci_model::{
    CI_TARGETS, MSRV_COMMAND, MSRV_ENTRY_KEYS, MSRV_JOB, MSRV_JOB_FIELDS, MSRV_MATRIX_FIELDS,
    MSRV_RUNS_ON, MSRV_TOOLCHAIN_TARGETS, OPTIONAL_DEFAULTS_FIELD, STEP_FIELDS,
};
use super::super::repo_root;
use super::step_checks::{
    checkout_complaints, heavy_gate_dependency_complaints, installs_a_toolchain, shell_complaints,
    step_pin_complaints, toolchain_complaints,
};
use super::{field, field_complaints, field_names, runner_target, scalar, steps_of, unexpected};

pub(in crate::effects::tests) fn declared_rust_version() -> String {
    let text = fs::read_to_string(repo_root().join("Cargo.toml")).expect("Cargo.toml");
    let manifest: toml::Value = toml::from_str(&text).expect("Cargo.toml parses");
    manifest
        .get("package")
        .and_then(|package| package.get("rust-version"))
        .and_then(toml::Value::as_str)
        .expect("Cargo.toml declares a `[package] rust-version` to pin the msrv leg against")
        .to_owned()
}

pub(in crate::effects::tests) fn declared_msrv_toolchain() -> String {
    three_component(&declared_rust_version())
}

pub(in crate::effects::tests) fn three_component(version: &str) -> String {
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

pub(in crate::effects::tests) fn ci_msrv_job_complaints(doc: &Yaml) -> Vec<String> {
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
