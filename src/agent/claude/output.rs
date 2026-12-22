#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::PathBuf;

use serde_json::Value;

use crate::agent::proc::ProcessOutput;
use crate::agent::{AuthState, Discovery, looks_rate_limited};
use crate::capacity::PoolKind;
use crate::ir::{Outcome, OutcomeStatus, Usage};

pub(super) fn parse_output(out: &ProcessOutput) -> Outcome {
    let mut outcome = Outcome {
        status: OutcomeStatus::AgentError,
        diff: String::new(),
        detail: None,
        session_id: None,
        usage: None,
        cost_usd: None,
        transcript_path: PathBuf::new(),
        duration: out.duration,
    };

    let payload: Option<Value> = serde_json::from_str(out.stdout.trim()).ok();
    let mut result_text: Option<String> = None;
    let mut subtype: Option<String> = None;
    if let Some(payload) = &payload {
        outcome.session_id = payload
            .get("session_id")
            .and_then(Value::as_str)
            .map(str::to_owned);
        outcome.cost_usd = payload
            .get("total_cost_usd")
            .or_else(|| payload.get("cost_usd"))
            .and_then(Value::as_f64);
        outcome.usage = parse_usage(payload);
        result_text = payload
            .get("result")
            .and_then(Value::as_str)
            .map(str::to_owned);
        subtype = payload
            .get("subtype")
            .and_then(Value::as_str)
            .map(str::to_owned);
    }

    if out.output_limited {
        outcome.status = OutcomeStatus::AgentError;
        outcome.detail = Some("agent exceeded the stdout/stderr output limit".to_owned());
        return outcome;
    }

    if out.timed_out {
        outcome.status = OutcomeStatus::Timeout;
        outcome.detail = Some("attempt exceeded its wall-clock timeout".to_owned());
        return outcome;
    }

    let is_error = payload
        .as_ref()
        .is_some_and(|p| p.get("is_error").and_then(Value::as_bool).unwrap_or(false));
    let failed = out.code != Some(0) || payload.is_none() || is_error;
    if !failed {
        outcome.status = OutcomeStatus::Completed;
        outcome.detail = result_text;
        return outcome;
    }

    let rate_limited = looks_rate_limited(&out.stderr)
        || result_text.as_deref().is_some_and(looks_rate_limited)
        || subtype.as_deref().is_some_and(looks_rate_limited);
    outcome.status = if rate_limited {
        OutcomeStatus::RateLimited
    } else {
        OutcomeStatus::AgentError
    };
    outcome.detail = first_non_empty([
        result_text.as_deref(),
        subtype.as_deref(),
        Some(out.stderr.trim()),
        (payload.is_none() && !out.stdout.trim().is_empty())
            .then_some("agent produced unparseable output"),
    ]);
    outcome
}

pub(super) fn parse_auth_status(out: &ProcessOutput) -> Discovery {
    let mut discovery = Discovery::unknown();
    if out.timed_out {
        return discovery.with_note("`claude auth status --json` timed out; auth state unknown");
    }
    let Some(payload): Option<Value> = serde_json::from_str(out.stdout.trim()).ok() else {
        return discovery.with_note(format!(
            "`claude auth status --json` did not return JSON (exit {:?}); auth state unknown — \
             this CLI may predate the subcommand",
            out.code
        ));
    };
    discovery.auth = match payload.get("loggedIn").and_then(Value::as_bool) {
        Some(true) => AuthState::Authenticated,
        Some(false) => AuthState::NotAuthenticated,
        None => AuthState::Unknown,
    };
    let method = payload
        .get("authMethod")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let provider = payload
        .get("apiProvider")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let subscription = payload
        .get("subscriptionType")
        .and_then(Value::as_str)
        .unwrap_or_default();
    discovery.shape = classify_shape(method, provider, subscription);
    if !method.is_empty() || !provider.is_empty() {
        let plan = if subscription.is_empty() {
            String::new()
        } else {
            format!(", plan `{subscription}`")
        };
        discovery.notes.push(format!(
            "auth method `{method}`, provider `{provider}`{plan}"
        ));
    }
    if discovery.shape.is_none() {
        discovery.notes.push(
            "the CLI did not say whether this account bills as a subscription window or as api \
             dollars, so the pool below takes a default — change `kind` if it is wrong"
                .to_owned(),
        );
    }
    discovery
}

fn classify_shape(method: &str, provider: &str, subscription_type: &str) -> Option<PoolKind> {
    const API: [&str; 6] = ["api", "apikey", "api_key", "key", "bedrock", "vertex"];
    const SUBSCRIPTION: [&str; 8] = [
        "subscription",
        "claudeai",
        "claude.ai",
        "oauth",
        "max",
        "pro",
        "team",
        "enterprise",
    ];
    let tokens: Vec<String> = format!("{method} {provider} {subscription_type}")
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
        .filter(|token| !token.is_empty())
        .map(str::to_owned)
        .collect();
    let matches = |set: &[&str]| tokens.iter().any(|t| set.contains(&t.as_str()));
    match (matches(&API), matches(&SUBSCRIPTION)) {
        (true, false) => Some(PoolKind::ApiKey),
        (false, true) => Some(PoolKind::SubscriptionWindow),
        _ => None,
    }
}

fn first_non_empty<'a>(candidates: impl IntoIterator<Item = Option<&'a str>>) -> Option<String> {
    candidates
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|c| !c.is_empty())
        .map(str::to_owned)
}

fn parse_usage(payload: &Value) -> Option<Usage> {
    let usage = payload.get("usage")?;
    let field = |name: &str| usage.get(name).and_then(Value::as_u64);
    Some(Usage {
        input_tokens: field("input_tokens"),
        output_tokens: field("output_tokens"),
        cache_creation_input_tokens: field("cache_creation_input_tokens"),
        cache_read_input_tokens: field("cache_read_input_tokens"),
        num_turns: payload
            .get("num_turns")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok()),
        reasoning_output_tokens: None,
    })
}
