#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;

use yaml_rust2::Yaml;

use super::super::ci_model::{
    BUILD_TESTS_WINDOWS_JOB, CACHE_ACTION, CI_TARGETS, CiTarget, DOWNLOAD_ARTIFACT_ACTION,
    DOWNLOAD_FIRST_TRY_FIELDS, DOWNLOAD_FIRST_TRY_ID, DOWNLOAD_SECOND_TRY_CONDITION,
    DOWNLOAD_SECOND_TRY_FIELDS, DOWNLOAD_TRY_TIMEOUT_MINUTES, GIT_IDENTITY_SCRIPT,
    GOLDEN_IMAGE_TOOLCHAIN, INSTALL_NEXTEST_WINDOWS, OPTIONAL_DEFAULTS_FIELD, RETIRED_TEST_JOB,
    STEP_FIELDS, TEST_JOB_FIELDS, TEST_JOB_NAME, TEST_JOBS, TEST_STEP_FIELDS, TEST_TIMEOUT_MINUTES,
    TEST_WINDOWS_HOSTED_JOB, TEST_WINDOWS_HOSTED_JOB_FIELDS, TEST_WINDOWS_HOSTED_NAME,
    TEST_WINDOWS_HOSTED_SCRIPTS, TEST_WINDOWS_HOSTED_TIMEOUT_MINUTES, TEST_WINDOWS_PLATFORM,
    TEST_WINDOWS_STEP_ENV, TestJob, WINDOWS_SHARD_COUNT, WINDOWS_SHARD_FLOOR,
    WINDOWS_SHARD_WITNESS,
};
use super::step_checks::{
    checkout_complaints, heavy_gate_dependency_complaints_with_extra, installs_a_toolchain,
    shell_complaints, step_env_complaints, step_pin_complaints_with_actions, toolchain_complaints,
};
use super::{field, field_complaints, field_names, runner_target, scalar, steps_of, unexpected};

/// The fields a step of a test job may declare. Only the two tries of the
/// archive download, directly before the suite, may carry a limit, and only the
/// first may go on after an error and only the second may be conditional.
fn allowed_step_fields(
    steps: &[Yaml],
    index: usize,
    suite_script: &str,
) -> &'static [&'static str] {
    let runs = |at: usize| steps.get(at).and_then(|step| scalar(step, "run")) == Some(suite_script);
    let downloads = |at: usize| {
        steps.get(at).and_then(|step| scalar(step, "uses")) == Some(DOWNLOAD_ARTIFACT_ACTION)
    };
    if runs(index) {
        &TEST_STEP_FIELDS
    } else if downloads(index) && downloads(index + 1) && runs(index + 2) {
        &DOWNLOAD_FIRST_TRY_FIELDS
    } else if downloads(index) && runs(index + 1) {
        &DOWNLOAD_SECOND_TRY_FIELDS
    } else {
        &STEP_FIELDS
    }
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
    let (first_at, second_at) = match (downloads.as_slice(), suites.as_slice()) {
        ([first_at, second_at], [suite_at])
            if *second_at == first_at + 1 && *suite_at == second_at + 1 =>
        {
            (*first_at, *second_at)
        }
        _ => {
            return vec![format!(
                "[{code}] `{named}` downloads at steps {downloads:?} and runs the suite at steps \
                 {suites:?}, not two tries of the pinned `{DOWNLOAD_ARTIFACT_ACTION}` immediately \
                 before the suite"
            )];
        }
    };

    let mut out = Vec::new();
    for (at, fields) in [
        (first_at, DOWNLOAD_FIRST_TRY_FIELDS.as_slice()),
        (second_at, DOWNLOAD_SECOND_TRY_FIELDS.as_slice()),
    ] {
        let step = &steps[at];
        for complaint in field_complaints(step, fields, &[]) {
            out.push(format!("[{code}] `{named}` step {at} {complaint}"));
        }
        let with = field(step, "with");
        let bound = |key: &str| with.and_then(|with| scalar(with, key));
        if bound("name") != Some(artifact_name) || bound("path") != Some("${{ runner.temp }}") {
            out.push(format!(
                "[{code}] `{named}` step {at} download `with:` must bind `name: {artifact_name}` \
                 and `path: ${{{{ runner.temp }}}}`, got {with:?}"
            ));
        }
        let minutes = field(step, "timeout-minutes").and_then(Yaml::as_i64);
        if minutes != Some(DOWNLOAD_TRY_TIMEOUT_MINUTES) {
            out.push(format!(
                "[{code}] `{named}` step {at} is bounded at {minutes:?} minutes, not exactly \
                 {DOWNLOAD_TRY_TIMEOUT_MINUTES}"
            ));
        }
    }
    let first = &steps[first_at];
    if scalar(first, "id") != Some(DOWNLOAD_FIRST_TRY_ID)
        || field(first, "continue-on-error").and_then(Yaml::as_bool) != Some(true)
    {
        out.push(format!(
            "[{code}] `{named}` step {first_at} is not the first try: it needs `id: \
             {DOWNLOAD_FIRST_TRY_ID}` and `continue-on-error: true`, so that the second try can \
             read how it ended"
        ));
    }
    let condition = scalar(&steps[second_at], "if");
    if condition != Some(DOWNLOAD_SECOND_TRY_CONDITION) {
        out.push(format!(
            "[{code}] `{named}` step {second_at} runs if {condition:?}, not \
             `{DOWNLOAD_SECOND_TRY_CONDITION}`: the suite could then start without the archive"
        ));
    }
    out
}

pub(in crate::effects::tests) fn ci_test_job_complaints(doc: &Yaml) -> Vec<String> {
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
            let allowed = allowed_step_fields(steps_of(job), index, row.run_shard);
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

pub(in crate::effects::tests) fn partition_specs(shards: usize) -> Vec<String> {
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

pub(in crate::effects::tests) fn ci_test_windows_hosted_job_complaints(doc: &Yaml) -> Vec<String> {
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
        let allowed = allowed_step_fields(steps_of(job), index, WINDOWS_SHARD_WITNESS);
        let strange = unexpected(&field_names(step), allowed);
        if !strange.is_empty() {
            out.push(format!(
                "[unexpected-step-field] {named} declares {strange:?}. Only the first try of the \
                 archive download may carry `continue-on-error:`, and only the second an `if:`."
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
