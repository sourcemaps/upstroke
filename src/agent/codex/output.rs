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
use crate::util;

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

    let mut message: Option<String> = None;
    let mut errors: Vec<String> = Vec::new();
    let mut usage: Option<Usage> = None;

    for line in out.stdout.lines() {
        let line = line.trim();
        if !line.starts_with('{') {
            continue;
        }
        let Ok(event): Result<Value, _> = serde_json::from_str(line) else {
            continue;
        };
        match event.get("type").and_then(Value::as_str) {
            Some("thread.started") => {
                outcome.session_id = event
                    .get("thread_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
            }
            Some("item.completed") => {
                let item = event.get("item");
                let is_message = item
                    .and_then(|i| i.get("type"))
                    .and_then(Value::as_str)
                    .is_some_and(|t| t == "agent_message");
                if is_message {
                    message = item
                        .and_then(|i| i.get("text"))
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                }
            }
            Some("turn.completed") => {
                usage = Some(add_usage(usage, event.get("usage")));
            }
            Some("error") => {
                if let Some(text) = event.get("message").and_then(Value::as_str) {
                    errors.push(text.to_owned());
                }
            }
            _ => {}
        }
    }
    outcome.usage = usage;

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

    if out.code == Some(0) {
        outcome.status = OutcomeStatus::Completed;
        outcome.detail = message;
        return outcome;
    }

    let joined = errors.join("\n");
    outcome.status = if looks_rate_limited(&joined) || looks_rate_limited(&out.stderr) {
        OutcomeStatus::RateLimited
    } else {
        OutcomeStatus::AgentError
    };
    outcome.detail = [
        (!joined.is_empty()).then(|| util::tail(&joined, 2000)),
        message,
        (!out.stderr.trim().is_empty()).then(|| util::tail(out.stderr.trim(), 2000)),
    ]
    .into_iter()
    .flatten()
    .next();
    outcome
}

fn add_usage(total: Option<Usage>, reported: Option<&Value>) -> Usage {
    let mut total = total.unwrap_or_default();
    let Some(reported) = reported else {
        return total;
    };
    let field = |name: &str| reported.get(name).and_then(Value::as_u64);
    let add = |slot: &mut Option<u64>, value: Option<u64>| {
        if let Some(value) = value {
            *slot = Some(slot.unwrap_or(0) + value);
        }
    };
    add(&mut total.input_tokens, field("input_tokens"));
    add(&mut total.output_tokens, field("output_tokens"));
    add(
        &mut total.cache_read_input_tokens,
        field("cached_input_tokens"),
    );
    add(
        &mut total.cache_creation_input_tokens,
        field("cache_write_input_tokens"),
    );
    add(
        &mut total.reasoning_output_tokens,
        field("reasoning_output_tokens"),
    );
    total.num_turns = Some(total.num_turns.unwrap_or(0) + 1);
    total
}

pub(super) fn parse_login_status(out: &ProcessOutput) -> Discovery {
    let mut discovery = Discovery::unknown();
    if out.timed_out {
        return discovery.with_note("`codex login status` timed out; auth state unknown");
    }
    let text = format!("{}{}", out.stdout, out.stderr).to_ascii_lowercase();
    if text.contains("not logged in") || text.contains("not authenticated") {
        discovery.auth = AuthState::NotAuthenticated;
        return discovery.with_note("`codex login status` reports no stored credentials");
    }
    if !text.contains("logged in") {
        return discovery.with_note(format!(
            "`codex login status` said something this adapter does not recognise: {}",
            util::head(text.trim(), 120)
        ));
    }
    discovery.auth = AuthState::Authenticated;
    if text.contains("chatgpt") {
        discovery.shape = Some(PoolKind::SubscriptionWindow);
        discovery = discovery.with_note(
            "signed in through a ChatGPT plan, so this pool is a rate-limit window rather than \
             metered dollars",
        );
    } else if text.contains("api key") {
        discovery.shape = Some(PoolKind::ApiKey);
        discovery = discovery.with_note(
            "signed in with an API key, so this pool is metered dollars rather than a rate-limit \
             window",
        );
    }
    discovery
}
