#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::harness::{
    answer, answered, ask_with, claude_pool, directory, output, pool, profiled, received,
    received_at, states,
};
use super::*;
use crate::agent::claude::ADAPTER_ID;
use crate::runner::{AgentId, RunnerError};

pub(super) fn a_timeout_and_a_failed_exit_each_have_their_own_reason() {
    let text = answer(ASKED_AT);
    let timed_out = |code: Option<i32>| ProcessOutput {
        timed_out: true,
        ..output(code, &text)
    };
    let outcomes = vec![
        Ok(timed_out(Some(0))),
        Ok(timed_out(None)),
        Ok(output(Some(1), &text)),
        Ok(output(None, &text)),
    ];
    let pools = profiled(&["src", "docs", "design", "effects"]);
    let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
    let document = asked.result.expect("the read succeeds");
    let expected = [
        PoolState::Unavailable(Reason::CliTimedOut),
        PoolState::Unavailable(Reason::CliTimedOut),
        PoolState::Unavailable(Reason::CliFailed),
        PoolState::Unavailable(Reason::CliFailed),
    ];
    assert_eq!(states(&document), expected);
    assert_eq!(asked.requests.len(), 4);
}

pub(super) fn output_the_runner_limited_is_too_large_whatever_its_size() {
    let text = answer(ASKED_AT);
    let limited = |code: Option<i32>| ProcessOutput {
        output_limited: true,
        ..output(code, &text)
    };
    let outcomes = vec![Ok(limited(Some(0))), Ok(limited(None))];
    let pools = profiled(&["src", "docs"]);
    let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
    let document = asked.result.expect("the read succeeds");
    let too_large = PoolState::Unavailable(Reason::CliOutputTooLarge);
    assert_eq!(states(&document), [too_large.clone(), too_large]);
}

pub(super) fn output_over_the_body_limit_is_too_large_though_the_runner_did_not_limit_it() {
    let limit = crate::tracker::transport::MAX_BODY_BYTES;
    let over = format!("\u{e9}{}", "a".repeat(limit - 1));
    assert_eq!(over.len(), limit + 1);
    assert_eq!(over.chars().count(), limit);
    let exact = "a".repeat(limit);
    assert_eq!(exact.len(), limit);
    let outcomes = vec![Ok(output(Some(0), &over)), Ok(output(Some(0), &exact))];
    let pools = profiled(&["src", "docs"]);
    let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
    let document = asked.result.expect("the read succeeds");
    let too_large = PoolState::Unavailable(Reason::CliOutputTooLarge);
    assert_eq!(document.pools[0].state, too_large);
    assert_ne!(document.pools[1].state, too_large);
}

pub(super) fn a_runner_error_is_read_by_its_fate() {
    let target = crate::runner::ProbeTarget::Agent(AgentId::new(ADAPTER_ID));
    let invocation = crate::runner::InvocationId::probe(target, 0);
    let invocation = invocation.expect("a probe identity");
    let failed = |fate: ProcessFate| -> Result<ProcessOutput, RunnerError> {
        let source = UpstrokeError::Refused {
            message: String::from("the runner could not run the CLI"),
        };
        Err(RunnerError::new(&invocation, fate, source))
    };
    let never_started = failed(ProcessFate::NeverStarted);
    let gone = failed(ProcessFate::Gone);
    let outcomes = vec![never_started, gone];
    let pools = profiled(&["src", "docs"]);
    let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
    let document = asked.result.expect("the read succeeds");
    let expected = [
        PoolState::Unavailable(Reason::CliNotStarted),
        PoolState::Unavailable(Reason::CliOutputLost),
    ];
    assert_eq!(states(&document), expected);
    assert_eq!(asked.requests.len(), 2);
}

pub(super) fn one_accounts_failure_does_not_stop_the_next_accounts_read() {
    let target = crate::runner::ProbeTarget::Agent(AgentId::new(ADAPTER_ID));
    let invocation = crate::runner::InvocationId::probe(target, 0);
    let invocation = invocation.expect("a probe identity");
    let source = UpstrokeError::Refused {
        message: String::from("the CLI did not start"),
    };
    let never_started = RunnerError::new(&invocation, ProcessFate::NeverStarted, source);
    let timed_out = ProcessOutput {
        timed_out: true,
        ..output(Some(0), &answer(ASKED_AT))
    };
    let fresh = output(Some(0), &answer(ASKED_AT));
    let outcomes = vec![Err(never_started), Ok(timed_out), Ok(fresh)];
    let pools = profiled(&["src", "docs", "design"]);
    let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
    let document = asked.result.expect("the read succeeds");
    assert_eq!(asked.requests.len(), 3);
    let not_started = PoolState::Unavailable(Reason::CliNotStarted);
    assert_eq!(document.pools[0].state, not_started);
    let too_slow = PoolState::Unavailable(Reason::CliTimedOut);
    assert_eq!(document.pools[1].state, too_slow);
    assert_eq!(received_at(&document.pools[2]), ASKED_AT + 3);
}

pub(super) fn the_request_is_the_adapters_program_with_one_fixed_line_no_prompt_no_tool_and_no_settings()
 {
    let pools = profiled(&["src"]);
    let asked = ask_with(&pools, &[], KeyCase::Sensitive, answered(1), 1);
    let document = asked.result.expect("the pool is read");
    assert_eq!(received(&document), [ASKED_AT + 1]);
    assert_eq!(asked.requests.len(), 1);
    let request = &asked.requests[0];
    let cli = crate::agent::bin::Invocation::named(crate::agent::claude::CLI);
    let spec = cli.spec(&[]).expect("the program resolves");
    let arguments = [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--no-session-persistence",
        "--strict-mcp-config",
        "--tools",
        "",
        "--setting-sources",
        "",
    ];
    assert_eq!(claude::ARGUMENTS, arguments);
    let command = &request.command;
    assert_eq!(command.program, spec.program);
    assert_eq!(command.args, claude::ARGUMENTS);
    assert!(command.env.is_empty());
    assert_eq!(command.stdin, claude::REQUEST.as_bytes());
    let whole_line = b"{\"type\":\"control_request\",\"request_id\":\"usage-only\",\
                       \"request\":{\"subtype\":\"get_usage\",\"skip_behaviors\":true}}\n";
    assert_eq!(command.stdin, whole_line);
    assert!(command.settings_file.is_none());
    assert_eq!(request.timeout, Duration::from_secs(20));
    let line = claude::REQUEST.strip_suffix('\n');
    let line = line.expect("the request ends with a line feed");
    assert!(!line.contains('\n'), "{line}");
    let value: serde_json::Value = serde_json::from_str(line).expect("the line is JSON");
    assert!(value.is_object(), "{value}");
    assert_eq!(value["request_id"], claude::REQUEST_ID);
    assert_eq!(value["request"]["subtype"], "get_usage");
}

pub(super) fn nothing_the_cli_or_the_runner_wrote_reaches_the_document() {
    let sentinels = [
        "SENTINEL-ON-THE-CLIS-STANDARD-ERROR",
        "SENTINEL-ON-THE-CLIS-STANDARD-OUTPUT",
        "SENTINEL-IN-THE-RUNNERS-ERROR",
    ];
    let target = crate::runner::ProbeTarget::Agent(AgentId::new(ADAPTER_ID));
    let invocation = crate::runner::InvocationId::probe(target, 0);
    let invocation = invocation.expect("a probe identity");
    let fresh = ProcessOutput {
        stderr: String::from(sentinels[0]),
        ..output(Some(0), &answer(ASKED_AT))
    };
    let failed = output(Some(1), sentinels[1]);
    let source = UpstrokeError::Refused {
        message: String::from(sentinels[2]),
    };
    let gone = RunnerError::new(&invocation, ProcessFate::Gone, source);
    let outcomes = vec![Ok(fresh), Ok(failed), Err(gone)];
    let pools = profiled(&["src", "docs", "design"]);
    let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
    let document = asked.result.expect("the read succeeds");
    assert_eq!(received_at(&document.pools[0]), ASKED_AT + 1);
    let exited = PoolState::Unavailable(Reason::CliFailed);
    assert_eq!(document.pools[1].state, exited);
    let lost = PoolState::Unavailable(Reason::CliOutputLost);
    assert_eq!(document.pools[2].state, lost);
    let text = document.render_json().expect("the document prints");
    for sentinel in sentinels {
        assert!(!text.contains(sentinel), "{sentinel}: {text}");
    }
}

pub(super) fn received_at_is_read_after_each_accounts_own_call() {
    let pools = profiled(&["src", "docs"]);
    let asked = ask_with(&pools, &[], KeyCase::Sensitive, answered(2), 5);
    let document = asked.result.expect("both pools are read");
    assert_eq!(document.asked_at, ASKED_AT);
    assert_eq!(received(&document), [ASKED_AT + 5, ASKED_AT + 10]);
}

pub(super) fn an_answer_600_seconds_ahead_is_refused_at_once_and_read_600_seconds_later_with_age_0()
{
    let cached = output(Some(0), &answer(ASKED_AT + 600));
    let ahead = PoolState::Unavailable(Reason::CliAnswerDatedAhead);
    assert_eq!(
        state_of(crate::agent::claude::ADAPTER_ID, &cached, ASKED_AT),
        ahead
    );
    let later = state_of(crate::agent::claude::ADAPTER_ID, &cached, ASKED_AT + 600);
    let PoolState::Read(got) = &later else {
        panic!("the answer is not read 600 seconds later: {later:?}");
    };
    assert_eq!(got.received_at, ASKED_AT + 600);
    assert_eq!(got.as_of, Some(ASKED_AT + 600));
    let printed = pool("cached", ADAPTER_ID, Some(Account::Profile), later);
    let value = read_back(vec![printed]);
    assert_eq!(value["pools"][0]["age_seconds"], 0);
}

pub(super) fn the_unresolved_failure_names_the_pool_as_the_document_prints_it() {
    let name = "a\"b\nc\u{202e}d\u{2028}e";
    let src = directory(&["src"]);
    let docs = directory(&["docs"]);
    let pools = [
        claude_pool(name, Some(src.as_str())),
        claude_pool("next", Some(docs.as_str())),
    ];
    let target = crate::runner::ProbeTarget::Agent(AgentId::new(ADAPTER_ID));
    let invocation = crate::runner::InvocationId::probe(target, 0);
    let invocation = invocation.expect("a probe identity");
    let source = UpstrokeError::Refused {
        message: String::from("the runner could not tell whether the CLI ended"),
    };
    let undecided = RunnerError::new(&invocation, ProcessFate::Unresolved, source);
    let fresh = output(Some(0), &answer(ASKED_AT));
    let outcomes = vec![Err(undecided), Ok(fresh)];
    let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
    assert_eq!(asked.requests.len(), 1);
    let refused = asked.result.expect_err("the read is refused");
    assert!(matches!(refused, UpstrokeError::Refused { .. }));
    let json = serde_json::Value::String(String::from(name)).to_string();
    let shown = escape_above_ascii(&json);
    assert_eq!(shown, r#""a\"b\nc\u202ed\u2028e""#);
    let expected = format!(
        "the window reader started Claude Code for pool {shown} and could not establish \
         that every process of that start has ended; one may still be running. No \
         document was printed"
    );
    assert_eq!(refused.to_string(), expected);
}
