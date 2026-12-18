#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};

use yaml_rust2::Yaml;

use super::super::ci_model::{
    ENCODED_RUSTFLAGS_KEY, RUSTFLAGS_KEY, RUSTFLAGS_VALUE, WORKFLOW_ENV, WORKFLOW_PERMISSIONS,
};
use super::{field, field_names, scalar, scalar_map, steps_of};

pub(super) fn workflow_env_complaints(doc: &Yaml) -> Vec<String> {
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

pub(super) fn workflow_permissions_complaints(doc: &Yaml) -> Vec<String> {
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

pub(super) fn job_permissions_complaints(doc: &Yaml) -> Vec<String> {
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

pub(in crate::effects::tests) fn rustflags_complaints(doc: &Yaml) -> Vec<String> {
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
