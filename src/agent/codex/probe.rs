#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

use super::{ADAPTER_ID, effort_flag};
use crate::agent::proc::ProcessOutput;
use crate::agent::{ListedModel, advertises_flag};
use crate::catalog;
use crate::error::UpstrokeError;
use crate::ir::Effort;
use crate::util;

pub(super) const CONFIG_PROBE_UNKNOWN_KEY: &str = "upstroke_probe_deliberately_unknown";
pub(super) const CONFIG_PROBE_SCHEMA_FILE: &str = "upstroke-output-schema-must-not-exist.json";
pub(super) const CONFIG_PROBE_RESUME_ID: &str = "00000000-0000-0000-0000-000000000000";

const REQUIRED_EXEC_FLAGS: [&str; 5] = ["--json", "--sandbox", "--model", "-c", "--config"];
const REQUIRED_RESUME_FLAGS: [&str; 4] = ["--json", "--model", "-c", "--config"];

#[derive(Debug, Deserialize)]
pub(super) struct DebugModels {
    pub(super) models: Vec<DebugModel>,
}

#[derive(Debug, Deserialize)]
pub(super) struct DebugModel {
    pub(super) slug: String,
    #[serde(default)]
    supported_reasoning_levels: Vec<DebugReasoningLevel>,
    /// Kept as it came, so that no form of this optional object makes the whole list unreadable.
    #[serde(default)]
    upgrade: Value,
}

impl DebugModels {
    pub(super) fn into_listed(self) -> Vec<ListedModel> {
        self.models
            .into_iter()
            .map(|model| ListedModel {
                efforts: model.efforts(),
                retirement_at: model
                    .upgrade
                    .get("retirement_at")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                name: model.slug,
            })
            .collect()
    }
}

impl DebugModel {
    /// The listed levels Upstroke knows, each once.
    fn efforts(&self) -> Vec<Effort> {
        let listed: Vec<Effort> = self
            .supported_reasoning_levels
            .iter()
            .filter_map(|level| Effort::parse(&level.effort))
            .collect();
        Effort::ALL
            .into_iter()
            .filter(|effort| listed.contains(effort))
            .collect()
    }
}

#[derive(Debug, Deserialize)]
struct DebugReasoningLevel {
    effort: String,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum ConfigProbeSurface {
    Fresh,
    Resume,
}

impl ConfigProbeSurface {
    fn label(self) -> &'static str {
        match self {
            Self::Fresh => "exec",
            Self::Resume => "exec resume",
        }
    }

    pub(super) const fn index(self) -> u32 {
        match self {
            Self::Fresh => 0,
            Self::Resume => 1,
        }
    }
}

pub(super) fn checked_help(
    program: &str,
    surface: &str,
    output: &ProcessOutput,
) -> Result<String, UpstrokeError> {
    if output.output_limited {
        return Err(UpstrokeError::Agent {
            message: format!(
                "`{program} {surface} --help` exceeded the output limit; reasoning configuration support could not be verified"
            ),
        });
    }
    if output.timed_out {
        return Err(UpstrokeError::Agent {
            message: format!(
                "`{program} {surface} --help` timed out; reasoning configuration support could \
                 not be verified"
            ),
        });
    }
    if output.code != Some(0) {
        return Err(UpstrokeError::Agent {
            message: format!(
                "`{program} {surface} --help` exited with {:?}: {}",
                output.code,
                output.stderr.trim()
            ),
        });
    }
    let text = format!("{}\n{}", output.stdout, output.stderr);
    if text.trim().is_empty() {
        return Err(UpstrokeError::Agent {
            message: format!(
                "`{program} {surface} --help` returned no output; reasoning configuration \
                 support could not be verified"
            ),
        });
    }
    Ok(text)
}

pub(super) fn validate_probe_contract(
    version: &str,
    fresh_help: &str,
    resume_help: &str,
) -> Result<(), UpstrokeError> {
    for (surface, help, required) in [
        ("exec", fresh_help, REQUIRED_EXEC_FLAGS.as_slice()),
        ("exec resume", resume_help, REQUIRED_RESUME_FLAGS.as_slice()),
    ] {
        let missing: Vec<&str> = required
            .iter()
            .copied()
            .filter(|flag| !advertises_flag(help, flag))
            .collect();
        if !missing.is_empty() {
            return Err(UpstrokeError::Agent {
                message: format!(
                    "codex {version} does not advertise required `{surface}` flag(s): {}. The \
                     reasoning override must work on both fresh and resumed attempts — upgrade \
                     upstroke or pin an older codex.",
                    missing.join(", ")
                ),
            });
        }
    }
    Ok(())
}

pub(super) fn config_probe_args(
    surface: ConfigProbeSurface,
    assignment: &str,
    schema_path: &Path,
) -> Vec<String> {
    let mut args = vec!["exec".to_owned()];
    if matches!(surface, ConfigProbeSurface::Resume) {
        args.extend(["resume".to_owned(), CONFIG_PROBE_RESUME_ID.to_owned()]);
    }
    args.extend([
        "--ignore-user-config".to_owned(),
        "--strict-config".to_owned(),
        "-c".to_owned(),
        assignment.to_owned(),
        "--output-schema".to_owned(),
        schema_path.to_string_lossy().into_owned(),
        "upstroke-config-parser-probe".to_owned(),
    ]);
    args
}

pub(super) fn validate_unknown_config_control(
    version: &str,
    surface: ConfigProbeSurface,
    output: &ProcessOutput,
) -> Result<(), UpstrokeError> {
    if output.output_limited {
        return Err(UpstrokeError::Agent {
            message: format!(
                "codex {version} `{}` strict-config control exceeded the output limit; truncated output cannot prove local parser behavior",
                surface.label()
            ),
        });
    }
    let text = config_probe_text(output);
    let lower = text.to_ascii_lowercase();
    if !output.timed_out
        && output.code.is_some_and(|code| code != 0)
        && text.contains(CONFIG_PROBE_UNKNOWN_KEY)
        && (lower.contains("unknown") || lower.contains("unrecognized"))
        && !text.contains(CONFIG_PROBE_SCHEMA_FILE)
    {
        return Ok(());
    }
    Err(UpstrokeError::Agent {
        message: format!(
            "codex {version} `{}` did not reject the strict-config control before the local \
             missing-schema guard; exact reasoning-key support cannot be proven without spend \
             (exit {:?}, timeout {}, output: {})",
            surface.label(),
            output.code,
            output.timed_out,
            util::head(&text, 400)
        ),
    })
}

pub(super) fn validate_effort_config_probe(
    version: &str,
    surface: ConfigProbeSurface,
    effort: Effort,
    output: &ProcessOutput,
) -> Result<(), UpstrokeError> {
    if output.output_limited {
        return Err(UpstrokeError::Agent {
            message: format!(
                "codex {version} `{}` reasoning-key probe exceeded the output limit; truncated output cannot prove `model_reasoning_effort={}`",
                surface.label(),
                effort_flag(effort)
            ),
        });
    }
    let text = config_probe_text(output);
    if !output.timed_out
        && output.code.is_some_and(|code| code != 0)
        && text.contains(CONFIG_PROBE_SCHEMA_FILE)
        && text.to_ascii_lowercase().contains("schema")
    {
        return Ok(());
    }
    Err(UpstrokeError::Agent {
        message: format!(
            "codex {version} `{}` did not accept exact local override \
             `model_reasoning_effort={}` before the zero-spend missing-schema guard (exit {:?}, \
             timeout {}, output: {})",
            surface.label(),
            effort_flag(effort),
            output.code,
            output.timed_out,
            util::head(&text, 400)
        ),
    })
}

fn config_probe_text(output: &ProcessOutput) -> String {
    format!("{}\n{}", output.stdout, output.stderr)
}

pub(super) fn checked_model_catalog(
    program: &str,
    output: &ProcessOutput,
) -> Result<String, UpstrokeError> {
    if output.output_limited {
        return Err(UpstrokeError::Agent {
            message: format!(
                "`{program} debug models` exceeded the output limit; a list that is not whole \
                 proves nothing about a model that is missing from it"
            ),
        });
    }
    if output.timed_out {
        return Err(UpstrokeError::Agent {
            message: format!(
                "`{program} debug models` timed out; model effort support could not be verified"
            ),
        });
    }
    if output.code != Some(0) {
        return Err(UpstrokeError::Agent {
            message: format!(
                "`{program} debug models` exited with {:?}: {}",
                output.code,
                output.stderr.trim()
            ),
        });
    }
    if output.stdout.trim().is_empty() {
        return Err(UpstrokeError::Agent {
            message: format!(
                "`{program} debug models` returned no catalog; model effort support could not be \
                 verified"
            ),
        });
    }
    Ok(output.stdout.clone())
}

pub(super) fn parse_debug_models(text: &str) -> Result<DebugModels, UpstrokeError> {
    serde_json::from_str(text).map_err(|error| UpstrokeError::Agent {
        message: format!("`codex debug models` returned an unreadable catalog: {error}"),
    })
}

pub(super) fn validate_model_efforts(
    version: &str,
    models: &DebugModels,
) -> Result<(), UpstrokeError> {
    const EARLIER_ROSTER: [&str; 2] = ["gpt-6-astra", "gpt-5.6-sol"];
    for slug in EARLIER_ROSTER {
        validate_model_effort(version, models, slug)?;
    }
    for slug in catalog::known_models(ADAPTER_ID)
        .into_iter()
        .filter(|slug| !EARLIER_ROSTER.contains(slug))
    {
        validate_model_effort(version, models, slug).map_err(|error| {
            UpstrokeError::CodexRosterUpgrade {
                message: error.to_string(),
            }
        })?;
    }
    Ok(())
}

fn validate_model_effort(
    version: &str,
    models: &DebugModels,
    slug: &str,
) -> Result<(), UpstrokeError> {
    let model = models
        .models
        .iter()
        .find(|model| model.slug == slug)
        .ok_or_else(|| UpstrokeError::Agent {
            message: format!(
                "codex {version}'s local model catalog does not contain known model `{slug}`; \
                 refusing before a configured `--model` fails at runtime"
            ),
        })?;
    let supported = model.efforts();
    let missing: Vec<Effort> = Effort::ALL
        .into_iter()
        .filter(|effort| !supported.contains(effort))
        .collect();
    if !missing.is_empty() {
        return Err(UpstrokeError::Agent {
            message: format!(
                "codex {version} model `{slug}` does not advertise required reasoning \
                 level(s): {}. Refusing before `model_reasoning_effort` can fail an attempt.",
                missing
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        });
    }
    Ok(())
}
