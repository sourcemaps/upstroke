#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeMap;

use crate::agent::ProcessOutput;

use super::DOCKER_PROGRAM;
use super::intent;
use super::runtime::{self, CreateSpec, DiscoveredContainer, Liveness, RuntimeError, RuntimeOp};

pub(super) fn exit_status_of(name: &str, status: &str) -> Result<i32, RuntimeError> {
    status
        .trim()
        .parse::<i32>()
        .map_err(|error| RuntimeError::Failed {
            operation: RuntimeOp::Collect,
            detail: format!(
                "`{DOCKER_PROGRAM} container inspect {name}` reported the exit status `{}`, \
                 which is not a number: {error}",
                status.trim()
            ),
        })
}

pub(super) fn spelled(args: &[&str]) -> String {
    format!("`{DOCKER_PROGRAM} {}`", args.join(" "))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum QuestionStop {
    Fired,
    NeverFired,
}

pub(super) fn unfinished(
    op: RuntimeOp,
    args: &[&str],
    output: &ProcessOutput,
    stop: QuestionStop,
) -> RuntimeError {
    RuntimeError::Failed {
        operation: op,
        detail: format!(
            "{} ended before it answered: the bound it was asked under passed, its invocation \
             was cancelled, or a signal ended it",
            spelled(args)
        ) + &end_and_time(output, stop),
    }
}

fn end_and_time(output: &ProcessOutput, stop: QuestionStop) -> String {
    let end = if output.timed_out {
        "its bound"
    } else if stop == QuestionStop::Fired {
        "its invocation's cancellation"
    } else if output.output_limited {
        "the output limit or a signal"
    } else {
        "a signal"
    };
    let millis = output.duration.as_millis();
    format!("; the end it met was {end}, after {millis} ms")
}

pub(super) fn exit_text(exit: Option<i32>) -> String {
    exit.map_or_else(
        || "no exit code".to_owned(),
        |code| format!("exit code {code}"),
    )
}

pub(super) fn docker_create_arguments(spec: &CreateSpec) -> Result<Vec<String>, String> {
    let mut args: Vec<String> = vec!["create".to_owned(), "--name".to_owned(), spec.name.clone()];
    if spec.read_only_root {
        args.push("--read-only".to_owned());
    }
    if let Some(user) = spec.user {
        args.push("--user".to_owned());
        args.push(format!("{}:{}", user.uid, user.gid));
    }
    if spec.open_stdin {
        args.push("--interactive".to_owned());
    }
    for (key, value) in &spec.labels {
        args.push("--label".to_owned());
        args.push(format!("{key}={value}"));
    }
    for mount in &spec.mounts {
        args.push("--mount".to_owned());
        args.push(mount_argument(mount)?);
    }
    for (key, value) in &spec.env {
        args.push("--env".to_owned());
        args.push(format!("{key}={value}"));
    }
    if let Some(workdir) = &spec.workdir {
        args.push("--workdir".to_owned());
        args.push(workdir.clone());
    }
    args.push(spec.image_id.clone());
    args.extend(spec.command.iter().cloned());
    Ok(args)
}

pub(super) struct ImageInspectionRaw {
    pub(super) id: String,
    digests: Vec<String>,
    tags: Vec<String>,
}

pub(super) fn parse_image_inspection(
    op: RuntimeOp,
    reference: &str,
    text: &str,
) -> Result<ImageInspectionRaw, RuntimeError> {
    let line = text.lines().next().unwrap_or_default();
    let fields: Vec<&str> = line.split('\u{1f}').collect();
    let id = fields
        .first()
        .copied()
        .unwrap_or_default()
        .trim()
        .to_owned();
    if id.is_empty() {
        return Err(RuntimeError::Failed {
            operation: op,
            detail: format!("`docker image inspect {reference}` reported no image id"),
        });
    }
    Ok(ImageInspectionRaw {
        id,
        digests: split_list(fields.get(1).copied().unwrap_or_default()),
        tags: split_list(fields.get(2).copied().unwrap_or_default()),
    })
}

pub(super) fn image_environment_of(
    id: &str,
    text: &str,
) -> Result<Option<Vec<(String, String)>>, RuntimeError> {
    let malformed = |why: &str| RuntimeError::Failed {
        operation: RuntimeOp::InspectImageById,
        detail: format!(
            "`docker image inspect {id}` reported an image environment this runner cannot read \
             ({why})"
        ),
    };
    let line = text.lines().next().unwrap_or_default();
    let Some((reported, environment)) = line.split_once('\u{1f}') else {
        return Err(malformed("the answer carries no environment field"));
    };
    if reported.trim() != id {
        return Ok(None);
    }
    let entries: Option<Vec<String>> = serde_json::from_str(environment.trim())
        .map_err(|error| malformed(&format!("the environment is not a JSON list: {error}")))?;
    entries
        .unwrap_or_default()
        .into_iter()
        .map(|entry| {
            entry
                .split_once('=')
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
                .ok_or_else(|| malformed(&format!("the entry `{entry}` names no value")))
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

impl ImageInspectionRaw {
    pub(super) fn into_inspection(self) -> runtime::ImageInspection {
        runtime::ImageInspection {
            id: self.id,
            digest: self
                .digests
                .into_iter()
                .next()
                .and_then(|entry| entry.rsplit('@').next().map(str::to_owned)),
            references: self.tags,
        }
    }
}

fn split_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(str::to_owned)
        .collect()
}

pub(super) const PS_FIELD_SEPARATOR: char = '\u{1f}';

pub(super) const CONTAINER_STATE_FORMAT: &str = "{{.Names}}\u{1f}{{.State}}";

pub(super) fn listed_state<'a>(listing: &'a str, name: &str) -> Option<&'a str> {
    listing
        .lines()
        .filter_map(|line| line.split_once(PS_FIELD_SEPARATOR))
        .find(|(listed, _)| listed.trim() == name)
        .map(|(_, state)| state.trim())
}

pub(super) fn liveness_of(listed: Option<&str>) -> Liveness {
    match listed {
        None => Liveness::Gone,
        Some("running" | "restarting" | "paused" | "removing") => Liveness::Running,
        Some(_) => Liveness::Exited,
    }
}

pub(super) const PS_FORMAT: &str = "{{.Names}}\u{1f}{{.Label \"upstroke.private_root\"}}\
     \u{1f}{{.Label \"upstroke.run\"}}\u{1f}{{.Label \"upstroke.run_dir\"}}\
     \u{1f}{{.Label \"upstroke.incarnation\"}}\u{1f}{{.Label \"upstroke.invocation\"}}";

pub(super) const PS_LABELS: &[&str] = &[
    intent::LABEL_PRIVATE_ROOT,
    intent::LABEL_RUN,
    intent::LABEL_RUN_DIR,
    intent::LABEL_INCARNATION,
    intent::LABEL_INVOCATION,
];

pub(super) fn parse_ps_output(text: &str) -> Result<Vec<DiscoveredContainer>, RuntimeError> {
    let expected = 1 + PS_LABELS.len();
    let mut found = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let fields: Vec<&str> = line.split(PS_FIELD_SEPARATOR).collect();
        if fields.len() != expected {
            return Err(RuntimeError::Failed {
                operation: RuntimeOp::ListByLabel,
                detail: format!(
                    "`docker ps` rendered {} field(s) for one container and this format asks for \
                     {expected}: {line:?}. A label value carrying the field separator or a line \
                     terminator makes the values stop lining up with their names, and a census \
                     that guessed which field was the owner's run directory would probe another \
                     run's lock",
                    fields.len()
                ),
            });
        }
        let name = fields[0].trim().to_owned();
        if name.is_empty() {
            continue;
        }
        let mut labels = BTreeMap::new();
        for (key, value) in PS_LABELS.iter().zip(&fields[1..]) {
            if !value.is_empty() {
                labels.insert((*key).to_owned(), (*value).to_owned());
            }
        }
        found.push(DiscoveredContainer { name, labels });
    }
    Ok(found)
}

pub(super) fn mount_option_refusal(value: &str) -> Option<&'static str> {
    if value.is_empty() {
        Some("is empty")
    } else if value.trim() != value {
        Some("begins or ends with whitespace, which the runtime's option parser may trim")
    } else if value.contains(',') {
        Some("contains `,`, which separates the fields of the runtime's mount option")
    } else if value.contains('"') {
        Some("contains `\"`, which quotes a field of the runtime's mount option")
    } else if value.chars().any(char::is_control) {
        Some("contains a control character, which the runtime's mount option cannot carry")
    } else {
        None
    }
}

pub(super) fn mount_argument(mount: &runtime::Mount) -> Result<String, String> {
    let checked = |what: &str, value: &str| match mount_option_refusal(value) {
        Some(reason) => Err(format!("the mount's {what} `{value}` {reason}")),
        None => Ok(format!("{what}={value}")),
    };
    let mut parts = Vec::new();
    match mount {
        runtime::Mount::Path { source, target, .. } => {
            let Some(spelled) = source.to_str() else {
                return Err(format!(
                    "the mount's source `{}` is not valid UTF-8, so the runtime's mount option \
                     cannot carry it exactly",
                    source.display()
                ));
            };
            parts.push("type=bind".to_owned());
            parts.push(checked("source", &host_spelling(spelled))?);
            parts.push(checked("target", target)?);
        }
        runtime::Mount::Volume { name, target, .. } => {
            parts.push("type=volume".to_owned());
            parts.push(checked("source", name)?);
            parts.push(checked("target", target)?);
        }
        runtime::Mount::Tmpfs { target } => {
            parts.push("type=tmpfs".to_owned());
            parts.push(checked("target", target)?);
        }
    }
    if mount.read_only() {
        parts.push("readonly".to_owned());
    }
    Ok(parts.join(","))
}

#[cfg(windows)]
fn host_spelling(path: &str) -> String {
    path.replace('\\', "/")
}

#[cfg(not(windows))]
fn host_spelling(path: &str) -> String {
    path.to_owned()
}
