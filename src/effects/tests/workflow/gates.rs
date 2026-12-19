#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};

use yaml_rust2::Yaml;

use super::super::ci_model::{
    AGGREGATE_EXTRA_ENV, AGGREGATE_JOB, AGGREGATE_JOB_FIELDS, AGGREGATE_SCRIPT, AGGREGATE_SHELL,
    AGGREGATE_STEP_FIELDS, CI_TARGETS, CLASSIFY_JOB, CLASSIFY_JOB_FIELDS, CLASSIFY_OUTPUT_EXPR,
    CLASSIFY_RUN_STEP_FIELDS, CLASSIFY_RUNNER, CLASSIFY_SCRIPT, CLASSIFY_STEP_ENV,
    CLASSIFY_STEP_ID, CLASSIFY_TIMEOUT_MINUTES, FINDINGS_GATES_CONDITION, FINDINGS_GATES_JOB,
    FINDINGS_GATES_JOB_FIELDS, FINDINGS_GATES_RUNNER, FINDINGS_GATES_TIMEOUT_MINUTES,
    GATE_JOB_FIELDS, GATE_SCRIPTS, OPTIONAL_DEFAULTS_FIELD, PINNED_ACTIONS, REQUIRED_CONTEXT,
    SHELL_GATES, STABLE_TOOLCHAIN, STEP_FIELDS, WORKFLOW_FIELDS,
};
use super::step_checks::{
    checkout_complaints, heavy_gate_dependency_complaints, installs_a_toolchain, shell_complaints,
    step_pin_complaints, toolchain_complaints,
};
use super::{
    field, field_complaints, field_names, runner_target, scalar, scalar_map, scalar_set, steps_of,
    unexpected,
};

fn gate_stem(job: &str) -> String {
    job.to_uppercase().replace('-', "_")
}

fn stem_collisions(jobs: &BTreeSet<String>) -> BTreeMap<String, Vec<String>> {
    let mut by_stem: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for job in jobs {
        by_stem.entry(gate_stem(job)).or_default().push(job.clone());
    }
    by_stem.retain(|_, named| named.len() > 1);
    by_stem
}

pub(in crate::effects::tests) fn cross_target(command: &str) -> Option<&str> {
    let mut words = command.split_whitespace();
    words.by_ref().find(|word| *word == "--target")?;
    words.next()
}

pub(super) fn ci_gate_complaints(doc: &Yaml) -> Vec<String> {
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

pub(super) fn ci_classify_job_complaints(doc: &Yaml) -> Vec<String> {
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

pub(super) fn ci_findings_gates_job_complaints(doc: &Yaml) -> Vec<String> {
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
