#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use crate::agent::proc::ProcessOutput;
use crate::agent::{advertises_flag, missing_effort_levels};
use crate::error::UpstrokeError;

const REQUIRED_FLAGS: [&str; 6] = [
    "--output-format",
    "--model",
    "--effort",
    "--settings",
    "--setting-sources",
    "--permission-mode",
];
const REQUIRED_SHORT_FLAGS: [&str; 1] = ["-p"];

pub(super) fn checked_help(program: &str, output: &ProcessOutput) -> Result<String, UpstrokeError> {
    if output.output_limited {
        return Err(UpstrokeError::Agent {
            message: format!(
                "`{program}` --help exceeded the output limit; effort support could not be verified"
            ),
        });
    }
    if output.timed_out {
        return Err(UpstrokeError::Agent {
            message: format!("`{program}` --help timed out; effort support could not be verified"),
        });
    }
    if output.code != Some(0) {
        return Err(UpstrokeError::Agent {
            message: format!(
                "`{program}` --help exited with {:?}: {}",
                output.code,
                output.stderr.trim()
            ),
        });
    }
    let text = format!("{}\n{}", output.stdout, output.stderr);
    if text.trim().is_empty() {
        return Err(UpstrokeError::Agent {
            message: format!(
                "`{program}` --help returned no output; effort support could not be verified"
            ),
        });
    }
    Ok(text)
}

pub(super) fn validate_help(version: &str, help: &str) -> Result<(), UpstrokeError> {
    let missing_flags: Vec<&str> = REQUIRED_FLAGS
        .into_iter()
        .filter(|flag| !advertises_flag(help, flag))
        .chain(
            REQUIRED_SHORT_FLAGS
                .into_iter()
                .filter(|flag| !advertises_flag(help, flag)),
        )
        .collect();
    if !missing_flags.is_empty() {
        return Err(UpstrokeError::Agent {
            message: format!(
                "claude {version} does not advertise required flag(s): {}. This adapter pins \
                 known-good behavior per version — upgrade upstroke or pin an older claude.",
                missing_flags.join(", ")
            ),
        });
    }
    let missing_efforts = missing_effort_levels(help);
    if !missing_efforts.is_empty() {
        return Err(UpstrokeError::Agent {
            message: format!(
                "claude {version} advertises `--effort` but not required level(s): {}. Refusing \
                 before spend because this run may request any shared effort level.",
                missing_efforts
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        });
    }
    Ok(())
}
