#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::Path;

use serde::Serialize;

use crate::error::UpstrokeError;
use crate::events::{self, SelectionOrigin};
use crate::ir::{Effort, TaskKind, Tier, Usage};
use crate::ladder::{FailureKind, FailureOrigin};

use super::{AttemptKey, decimal, review_outcome};

pub(super) fn selection_origin(value: Option<SelectionOrigin>) -> &'static str {
    match value {
        None => "unknown",
        Some(SelectionOrigin::Auto) => "auto",
        Some(SelectionOrigin::Pin) => "pin",
        Some(SelectionOrigin::UserOverride) => "user_override",
        Some(SelectionOrigin::Exploration) => "exploration",
    }
}

pub(super) fn effort(value: Effort) -> &'static str {
    match value {
        Effort::Low => "low",
        Effort::Medium => "medium",
        Effort::High => "high",
        Effort::XHigh => "xhigh",
        Effort::Max => "max",
    }
}

pub(super) fn task_kind(value: TaskKind) -> &'static str {
    match value {
        TaskKind::Design => "design",
        TaskKind::Implement => "implement",
        TaskKind::Fix => "fix",
        TaskKind::Refactor => "refactor",
        TaskKind::Test => "test",
        TaskKind::Docs => "docs",
        TaskKind::Chore => "chore",
    }
}

pub(super) fn tier(value: Tier) -> &'static str {
    match value {
        Tier::Small => "small",
        Tier::Mid => "mid",
        Tier::Frontier => "frontier",
    }
}

pub(super) fn failure_kind(value: FailureKind) -> &'static str {
    match value {
        FailureKind::NoChain => "no_chain",
        FailureKind::EmptyDiff => "empty_diff",
        FailureKind::AgentError => "agent_error",
        FailureKind::Timeout => "timeout",
        FailureKind::RateLimited => "rate_limited",
        FailureKind::GateFailed => "gate_failed",
        FailureKind::TestProvenance => "test_provenance",
        FailureKind::ReviewInputTooLarge => "review_input_too_large",
        FailureKind::ReviewInputOpaque => "review_input_opaque",
        FailureKind::ReviewFailed => "review_failed",
        FailureKind::ReviewUnavailable => "review_unavailable",
        FailureKind::NeedsHuman => "needs_human",
        FailureKind::Declined => "declined",
        FailureKind::Interrupted => "interrupted",
    }
}

pub(super) fn failure_origin(value: FailureOrigin) -> &'static str {
    match value {
        FailureOrigin::Worker => "worker",
        FailureOrigin::Reviewer => "reviewer",
    }
}

#[derive(Serialize)]
pub(super) struct Review {
    pub(super) pass: String,
    pub(super) adapter_id: String,
    pub(super) adapter_cli_version: Option<String>,
    pub(super) model: String,
    pub(super) effort: Option<&'static str>,
    pub(super) pool: Option<String>,
    pub(super) cost_usd: Option<f64>,
    pub(super) outcome: &'static str,
}

// Rows outlive the parsed events, so each review owns its strings.
pub(super) fn review(value: &events::ReviewRecord) -> Review {
    Review {
        pass: value.pass.clone(),
        adapter_id: value.adapter.clone().unwrap_or_else(|| value.agent.clone()),
        adapter_cli_version: value.preflight_cli_version.clone(),
        model: value.model.clone(),
        effort: value.effort.map(effort),
        pool: value.pool.clone(),
        cost_usd: value.cost_usd,
        outcome: review_outcome(value.outcome),
    }
}

#[derive(Serialize)]
pub(super) struct ExportUsage {
    pub(super) input_tokens: Option<u64>,
    pub(super) output_tokens: Option<u64>,
    pub(super) cache_creation_input_tokens: Option<u64>,
    pub(super) cache_read_input_tokens: Option<u64>,
    pub(super) num_turns: Option<u32>,
    pub(super) reasoning_output_tokens: Option<u64>,
}

pub(super) fn export_usage(value: &Usage) -> ExportUsage {
    ExportUsage {
        input_tokens: value.input_tokens,
        output_tokens: value.output_tokens,
        cache_creation_input_tokens: value.cache_creation_input_tokens,
        cache_read_input_tokens: value.cache_read_input_tokens,
        num_turns: value.num_turns,
        reasoning_output_tokens: value.reasoning_output_tokens,
    }
}

pub(super) fn failure_projection(kind: FailureKind) -> (&'static str, &'static str) {
    match kind {
        FailureKind::GateFailed => ("capability", "gate"),
        FailureKind::ReviewFailed => ("capability", "review"),
        FailureKind::AgentError | FailureKind::RateLimited | FailureKind::ReviewUnavailable => {
            ("provider", "none")
        }
        FailureKind::Timeout | FailureKind::Interrupted => ("infrastructure", "none"),
        FailureKind::NoChain | FailureKind::NeedsHuman | FailureKind::Declined => {
            ("policy", "none")
        }
        FailureKind::EmptyDiff | FailureKind::TestProvenance => ("policy", "engine"),
        FailureKind::ReviewInputTooLarge | FailureKind::ReviewInputOpaque => ("policy", "review"),
    }
}

pub(super) fn duration_ms(
    path: &Path,
    identity: &str,
    value: std::time::Duration,
) -> Result<u64, UpstrokeError> {
    u64::try_from(value.as_millis()).map_err(|_| UpstrokeError::EventLog {
        path: path.to_owned(),
        message: format!("attempt duration exceeds export schema range for {identity}"),
    })
}

pub(super) fn validate_cost(
    path: &Path,
    label: &str,
    cost: Option<f64>,
) -> Result<(), UpstrokeError> {
    if let Some(cost) = cost {
        if !cost.is_finite() || cost < 0.0 {
            return Err(UpstrokeError::EventLog {
                path: path.to_owned(),
                message: format!("{label} cost must be finite and non-negative, got {cost}"),
            });
        }
    }
    Ok(())
}

pub(super) fn validate_timestamp(
    path: &Path,
    label: &str,
    value: &str,
) -> Result<(), UpstrokeError> {
    if !is_supported_rfc3339(value) {
        return Err(UpstrokeError::EventLog {
            path: path.to_owned(),
            message: format!(
                "{label} timestamp `{value}` is not RFC 3339 in upstroke's supported \
                 no-leap-second profile"
            ),
        });
    }
    Ok(())
}

pub(super) fn is_supported_rfc3339(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() < 20
        || bytes.get(4) != Some(&b'-')
        || bytes.get(7) != Some(&b'-')
        || !matches!(bytes.get(10), Some(b'T' | b't'))
        || bytes.get(13) != Some(&b':')
        || bytes.get(16) != Some(&b':')
    {
        return false;
    }
    let Some(year) = decimal(bytes, 0, 4) else {
        return false;
    };
    let Some(month) = decimal(bytes, 5, 2) else {
        return false;
    };
    let Some(day) = decimal(bytes, 8, 2) else {
        return false;
    };
    let Some(hour) = decimal(bytes, 11, 2) else {
        return false;
    };
    let Some(minute) = decimal(bytes, 14, 2) else {
        return false;
    };
    let Some(second) = decimal(bytes, 17, 2) else {
        return false;
    };
    let leap_year = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap_year => 29,
        2 => 28,
        _ => return false,
    };
    if day == 0 || day > days || hour > 23 || minute > 59 || second > 59 {
        return false;
    }

    let mut zone = 19;
    if bytes.get(zone) == Some(&b'.') {
        zone += 1;
        let fraction_start = zone;
        while bytes.get(zone).is_some_and(u8::is_ascii_digit) {
            zone += 1;
        }
        if zone == fraction_start {
            return false;
        }
    }
    match bytes.get(zone..) {
        Some([b'Z' | b'z']) => true,
        Some([b'+' | b'-', _, _, b':', _, _]) => {
            decimal(bytes, zone + 1, 2).is_some_and(|value| value <= 23)
                && decimal(bytes, zone + 4, 2).is_some_and(|value| value <= 59)
        }
        _ => false,
    }
}

pub(super) fn key_text(key: &AttemptKey) -> String {
    format!("task `{}`, attempt {}, rung {}", key.0, key.1, key.2)
}
pub(super) fn bad_join(path: &Path, task: &str, source: &str) -> UpstrokeError {
    UpstrokeError::EventLog {
        path: path.to_owned(),
        message: format!("attempt task `{task}` is absent from {source}"),
    }
}
pub(super) fn invalid<T>(path: &Path, message: String) -> Result<T, UpstrokeError> {
    Err(UpstrokeError::EventLog {
        path: path.to_owned(),
        message,
    })
}
