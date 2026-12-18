#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};

use yaml_rust2::Yaml;

use super::super::ci_model::{
    ACTION_INPUTS, CLASSIFY_JOB, CiTarget, DEFAULTS_FIELDS, DEFAULTS_RUN_FIELDS,
    HEAVY_GATE_CONDITION, KNOWN_SHELLS, PINNED_ACTIONS, TOOLCHAIN_ACTION, TOOLCHAIN_COMPONENTS,
    TOOLCHAIN_TARGETS,
};
use super::{
    field, field_complaints, field_names, scalar, scalar_map, scalar_set, steps_of, unexpected,
};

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

pub(super) fn shell_complaints(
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

pub(super) fn heavy_gate_dependency_complaints_with_extra(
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

pub(super) fn heavy_gate_dependency_complaints(
    job: &Yaml,
    named: &str,
    needs_code: &str,
    condition_code: &str,
) -> Vec<String> {
    heavy_gate_dependency_complaints_with_extra(job, named, &[], needs_code, condition_code)
}

pub(super) fn installs_a_toolchain(step: &Yaml) -> bool {
    scalar(step, "uses").is_some_and(|uses| uses.starts_with(TOOLCHAIN_ACTION))
}

pub(super) fn checkout_complaints(job: &Yaml, named: &str, code: &str) -> Vec<String> {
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

pub(super) fn step_env_complaints(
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

pub(super) fn step_pin_complaints(
    job: &Yaml,
    named: &str,
    code: &str,
    scripts: &[&str],
) -> Vec<String> {
    step_pin_complaints_with_actions(job, named, code, scripts, &[])
}

pub(super) fn step_pin_complaints_with_actions(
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

pub(super) fn toolchain_complaints(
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
