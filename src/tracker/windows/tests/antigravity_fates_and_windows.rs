#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use serde_json::json;

use super::harness::{
    ANTIGRAVITY, ANTIGRAVITY_FIVE_HOUR_REMAINING, ANTIGRAVITY_WEEKLY_REMAINING, account_windows,
    antigravity_answer, antigravity_pool, ask_with, codex_answer, codex_pool, number, output,
    percent, pool,
};
use super::*;
use crate::runner::{AgentId, RunnerError};

pub(super) fn antigravity_subprocess_failure_fates_map_to_their_unavailable_reasons() {
    let pools = [antigravity_pool("antigravity", None)];
    let valid = antigravity_answer(
        ANTIGRAVITY_FIVE_HOUR_REMAINING,
        ANTIGRAVITY_WEEKLY_REMAINING,
    );
    let limit = crate::tracker::transport::MAX_BODY_BYTES;
    let over = format!("\u{e9}{}", "a".repeat(limit - 1));
    assert_eq!(over.len(), limit + 1);
    let target = crate::runner::ProbeTarget::Agent(AgentId::new(ANTIGRAVITY));
    let invocation = crate::runner::InvocationId::probe(target, 0).expect("a probe identity");
    let failed = |fate: ProcessFate| -> Result<ProcessOutput, RunnerError> {
        let source = UpstrokeError::Refused {
            message: String::from("the runner could not run the CLI"),
        };
        Err(RunnerError::new(&invocation, fate, source))
    };
    let cases = [
        (
            "non-zero exit",
            Ok(output(Some(1), &valid)),
            Reason::CliFailed,
        ),
        ("signal exit", Ok(output(None, &valid)), Reason::CliFailed),
        (
            "timed out with zero exit",
            Ok(ProcessOutput {
                timed_out: true,
                ..output(Some(0), &valid)
            }),
            Reason::CliTimedOut,
        ),
        (
            "timed out without exit code",
            Ok(ProcessOutput {
                timed_out: true,
                ..output(None, &valid)
            }),
            Reason::CliTimedOut,
        ),
        (
            "output limited with zero exit",
            Ok(ProcessOutput {
                output_limited: true,
                ..output(Some(0), &valid)
            }),
            Reason::CliOutputTooLarge,
        ),
        (
            "output limited without exit code",
            Ok(ProcessOutput {
                output_limited: true,
                ..output(None, &valid)
            }),
            Reason::CliOutputTooLarge,
        ),
        (
            "stdout over body limit",
            Ok(output(Some(0), &over)),
            Reason::CliOutputTooLarge,
        ),
        (
            "never started",
            failed(ProcessFate::NeverStarted),
            Reason::CliNotStarted,
        ),
        ("gone", failed(ProcessFate::Gone), Reason::CliOutputLost),
    ];
    for (label, outcome, reason) in cases {
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, vec![outcome], 1);
        let document = asked.result.expect("the read succeeds");
        assert_eq!(asked.requests.len(), 1, "{label}");
        let expected = [pool(
            "antigravity",
            ANTIGRAVITY,
            Some(Account::Default),
            PoolState::Unavailable(reason),
        )];
        assert_eq!(document.pools, expected, "{label}");
    }
}

pub(super) fn an_unresolved_antigravity_start_names_antigravity() {
    let name = "antigravity-window";
    let pools = [antigravity_pool(name, None), codex_pool("next", None)];
    let target = crate::runner::ProbeTarget::Agent(AgentId::new(ANTIGRAVITY));
    let invocation = crate::runner::InvocationId::probe(target, 0).expect("a probe identity");
    let source = UpstrokeError::Refused {
        message: String::from("the runner could not tell whether the CLI ended"),
    };
    let undecided = RunnerError::new(&invocation, ProcessFate::Unresolved, source);
    let outcomes = vec![Err(undecided), Ok(output(Some(0), &codex_answer(40)))];
    let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
    assert_eq!(asked.requests.len(), 1);
    assert_eq!(asked.requests[0].agent, Some(AgentId::new(ANTIGRAVITY)));
    let refused = asked.result.expect_err("the read is refused");
    assert!(matches!(refused, UpstrokeError::Refused { .. }));
    let shown = serde_json::Value::String(String::from(name)).to_string();
    assert_eq!(shown, r#""antigravity-window""#);
    let expected = format!(
        "the window reader started Antigravity for pool {shown} and could not establish \
         that every process of that start has ended; one may still be running. No \
         document was printed"
    );
    let message = refused.to_string();
    assert_eq!(message, expected);
    assert!(message.contains("Antigravity"), "{message}");
    assert!(!message.contains("Claude Code"), "{message}");
    assert!(!message.contains("Codex"), "{message}");
}

pub(super) fn model_windows_render_their_own_period_and_third_party_model_label() {
    assert_eq!(WindowPeriod::FiveHour.name(), "five_hour");
    assert_eq!(WindowPeriod::Week.name(), "week");
    assert_eq!(Model::ThirdParty.name(), "third_party");

    let five_hour_3p = Window {
        period: WindowPeriod::FiveHour,
        model: Model::ThirdParty,
        state: percent(number("44.24"), Some(1_796_220_600)),
    };
    let week_3p = Window {
        period: WindowPeriod::Week,
        model: Model::ThirdParty,
        state: percent(number("22.12"), Some(1_796_644_800)),
    };
    let account = account_windows(
        percent(number("22.6"), Some(1_796_220_600)),
        percent(number("61.26"), Some(1_796_644_800)),
    );
    let state = PoolState::Read(Reading {
        received_at: RECEIVED_AT,
        as_of: None,
        windows: account.clone(),
        model_windows: ModelWindows::Read(vec![five_hour_3p.clone(), week_3p]),
    });
    let value = read_back(vec![pool(
        "antigravity",
        ANTIGRAVITY,
        Some(Account::Default),
        state,
    )]);
    let entry = &value["pools"][0];
    assert_eq!(entry["model_windows"], "read");
    let expected_windows = json!([
        {
            "window": "five_hour",
                "model": null,
            "state": "read",
            "used_percent": 22.6,
            "resets_at": "2026-12-02T14:10:00Z",
        },
        {
            "window": "week",
            "model": null,
            "state": "read",
            "used_percent": 61.26,
            "resets_at": "2026-12-07T12:00:00Z",
        },
        {
            "window": "five_hour",
                "model": "third_party",
            "state": "read",
            "used_percent": 44.24,
            "resets_at": "2026-12-02T14:10:00Z",
        },
        {
            "window": "week",
            "model": "third_party",
            "state": "read",
            "used_percent": 22.12,
            "resets_at": "2026-12-07T12:00:00Z",
        },
    ]);
    assert_eq!(entry["windows"], expected_windows);

    let truncated_state = PoolState::Read(Reading {
        received_at: RECEIVED_AT,
        as_of: None,
        windows: account,
        model_windows: ModelWindows::Truncated(vec![five_hour_3p]),
    });
    let truncated_value = read_back(vec![pool(
        "antigravity",
        ANTIGRAVITY,
        Some(Account::Default),
        truncated_state,
    )]);
    let truncated_entry = &truncated_value["pools"][0];
    assert_eq!(truncated_entry["model_windows"], "truncated");
    let truncated_windows = truncated_entry["windows"]
        .as_array()
        .expect("an array of windows");
    assert_eq!(truncated_windows.len(), 3);
    assert_eq!(
        truncated_windows.get(2),
        Some(&json!({
            "window": "five_hour",
                "model": "third_party",
            "state": "read",
            "used_percent": 44.24,
            "resets_at": "2026-12-02T14:10:00Z",
        }))
    );
}

pub(super) fn antigravity_read_round_trips_third_party_absent_and_unreadable_states() {
    let pools = [antigravity_pool("antigravity", None)];
    let gemini_5h_reset = rfc3339_utc(ASKED_AT + 3_600);
    let gemini_week_reset = rfc3339_utc(ASKED_AT + 604_800);
    let third_party_5h_reset = rfc3339_utc(ASKED_AT + 7_200);
    let third_party_week_reset = rfc3339_utc(ASKED_AT + 432_000);
    let gemini_group = json!({
        "name": "Gemini models",
        "buckets": [
            {
                "id": "gemini-5h",
                "window": "5h",
                "remaining_fraction": ANTIGRAVITY_FIVE_HOUR_REMAINING,
                "reset_time": gemini_5h_reset,
            },
            {
                "id": "gemini-weekly",
                "window": "weekly",
                "remaining_fraction": ANTIGRAVITY_WEEKLY_REMAINING,
                "reset_time": gemini_week_reset,
            },
        ],
    });
    let wrap = |groups: serde_json::Value| {
        format!(
            "{}\n",
            json!({
                "status": "SUCCESS",
                "command": {
                    "name": "usage",
                    "data": {
                        "groups": groups,
                    },
                },
            })
        )
    };

    let with_third_party = wrap(json!([
        gemini_group,
        {
            "name": "Claude and GPT models",
            "buckets": [
                {
                    "id": "3p-5h",
                    "window": "5h",
                    "remaining_fraction": 0.5576,
                    "reset_time": third_party_5h_reset,
                },
                {
                    "id": "3p-weekly",
                    "window": "weekly",
                    "remaining_fraction": 0.7788,
                    "reset_time": third_party_week_reset,
                },
            ],
        },
    ]));
    let asked = ask_with(
        &pools,
        &[],
        KeyCase::Sensitive,
        vec![Ok(output(Some(0), &with_third_party))],
        1,
    );
    let document = asked.result.expect("Antigravity with 3p group is read");
    let text = document.render_json().expect("the document prints");
    let value = parse(&text);
    let entry = &value["pools"][0];
    assert_eq!(entry["state"], "read");
    assert_eq!(entry["model_windows"], "read");
    assert_eq!(
        entry["windows"],
        json!([
            {
                "window": "five_hour",
                    "model": null,
                "state": "read",
                "used_percent": 22.6,
                "resets_at": gemini_5h_reset,
            },
            {
                "window": "week",
                "model": null,
                "state": "read",
                "used_percent": 61.26,
                "resets_at": gemini_week_reset,
            },
            {
                "window": "five_hour",
                    "model": "third_party",
                "state": "read",
                "used_percent": 44.24,
                "resets_at": third_party_5h_reset,
            },
            {
                "window": "week",
                "model": "third_party",
                "state": "read",
                "used_percent": 22.12,
                "resets_at": third_party_week_reset,
            },
        ])
    );

    let expected_gemini_rows = json!([
        {
            "window": "five_hour",
                "model": null,
            "state": "read",
            "used_percent": 22.6,
            "resets_at": gemini_5h_reset,
        },
        {
            "window": "week",
            "model": null,
            "state": "read",
            "used_percent": 61.26,
            "resets_at": gemini_week_reset,
        },
    ]);

    let gemini_only = wrap(json!([gemini_group]));
    let asked = ask_with(
        &pools,
        &[],
        KeyCase::Sensitive,
        vec![Ok(output(Some(0), &gemini_only))],
        1,
    );
    let document = asked.result.expect("Gemini-only Antigravity is read");
    let value = parse(&document.render_json().expect("the document prints"));
    let entry = &value["pools"][0];
    assert_eq!(entry["state"], "read");
    assert_eq!(entry["model_windows"], "absent");
    assert_eq!(entry["windows"], expected_gemini_rows);

    let malformed_third_party = wrap(json!([
        gemini_group,
        {
            "name": "Claude and GPT models",
            "buckets": [
                {
                    "id": "3p-5h",
                    "window": "5h",
                    "remaining_fraction": 0.5576,
                },
                {
                    "id": "3p-5h-dup",
                    "window": "5h",
                    "remaining_fraction": 0.7788,
                },
            ],
        },
    ]));
    let asked = ask_with(
        &pools,
        &[],
        KeyCase::Sensitive,
        vec![Ok(output(Some(0), &malformed_third_party))],
        1,
    );
    let document = asked
        .result
        .expect("Antigravity with malformed 3p group still reads Gemini");
    let value = parse(&document.render_json().expect("the document prints"));
    let entry = &value["pools"][0];
    assert_eq!(entry["state"], "read");
    assert_eq!(entry["model_windows"], "unreadable");
    assert_eq!(entry["windows"], expected_gemini_rows);
}
