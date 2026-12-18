#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use serde_json::json;

use super::*;
use crate::agent::claude::ADAPTER_ID;
use crate::runner::{RunFuture, RunnerCall, RunnerError};

pub(super) fn pool(
    name: &str,
    agent: &str,
    account: Option<Account>,
    state: PoolState,
) -> PoolReading {
    PoolReading {
        pool: String::from(name),
        agent: String::from(agent),
        account,
        state,
    }
}

pub(super) fn account_windows(five_hour: WindowState, week: WindowState) -> Windows {
    Windows { five_hour, week }
}

pub(super) fn percent(used_percent: serde_json::Number, resets_at: Option<u64>) -> WindowState {
    WindowState::Read {
        used_percent,
        resets_at,
    }
}

pub(super) fn number(text: &str) -> serde_json::Number {
    serde_json::from_str::<serde_json::Number>(text).expect("the text is a JSON number")
}

pub(super) fn members(value: &serde_json::Value, key: &str) -> serde_json::Value {
    let printed = value["pools"].as_array().expect("an array of pools");
    printed
        .iter()
        .map(|entry| entry.get(key).expect("the member is printed").clone())
        .collect()
}

type Call = (RunnerRequest, Option<Vec<u8>>);

struct Recorded<'a> {
    requests: &'a Mutex<Vec<Call>>,
    outcomes: Mutex<VecDeque<Result<ProcessOutput, RunnerError>>>,
    clock: &'a AtomicU64,
    step: u64,
}

impl Runner for Recorded<'_> {
    fn run<'a>(&'a self, request: &'a RunnerRequest, call: RunnerCall<'a>) -> RunFuture<'a> {
        let marker = call.into_parts().input_marker.map(<[u8]>::to_vec);
        Box::pin(async move {
            self.requests
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((request.clone(), marker));
            self.clock.fetch_add(self.step, Ordering::SeqCst);
            self.outcomes
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop_front()
                .expect("an outcome is left for each request")
        })
    }
}

pub(super) struct Asked {
    pub(super) result: Result<Document, UpstrokeError>,
    pub(super) started: Vec<Vec<(OsString, OsString)>>,
    pub(super) requests: Vec<RunnerRequest>,
    pub(super) markers: Vec<Option<Vec<u8>>>,
}

pub(super) fn claude_pool(name: &str, profile: Option<&str>) -> Pool {
    Pool {
        name: String::from(name),
        kind: PoolKind::SubscriptionWindow,
        agent: String::from(ADAPTER_ID),
        window: Some(Duration::from_secs(5 * 3_600)),
        weekly: true,
        sources: Vec::new(),
        safety_margin: crate::capacity::DEFAULT_SAFETY_MARGIN,
        reserve: crate::capacity::DEFAULT_RESERVE,
        monthly_allowance: crate::capacity::Allowance::Auto,
        endpoint: None,
        profile: profile.map(String::from),
        usage: None,
        usable: true,
    }
}

pub(super) fn output(code: Option<i32>, stdout: &str) -> ProcessOutput {
    ProcessOutput {
        code,
        stdout: String::from(stdout),
        stderr: String::new(),
        duration: Duration::ZERO,
        timed_out: false,
        output_limited: false,
    }
}

pub(super) fn answer(as_of: u64) -> String {
    let five_hour = json!({"utilization": 70, "resets_at": rfc3339_utc(as_of + 3_600)});
    let week = json!({"utilization": 74, "resets_at": rfc3339_utc(as_of + 604_800)});
    let line = json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": claude::REQUEST_ID,
            "response": {
                "rate_limits_available": true,
                "rate_limits": {
                    "five_hour": five_hour,
                        "seven_day": week,
                    "seven_day_breakdown": {"as_of": rfc3339_utc(as_of)}
                }
            }
        }
    });
    format!("{line}\n")
}

pub(super) fn directory(parts: &[&str]) -> String {
    let mut path = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for part in parts {
        path.push(part);
    }
    let text = path.into_os_string().into_string();
    text.expect("the manifest directory is Unicode")
}

pub(super) fn environment(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    pairs
        .iter()
        .map(|&(name, value)| (OsString::from(name), OsString::from(value)))
        .collect()
}

pub(super) fn answered(count: usize) -> Vec<Result<ProcessOutput, RunnerError>> {
    (0..count)
        .map(|_| Ok(output(Some(0), &answer(ASKED_AT))))
        .collect()
}

pub(super) fn profiled(parts: &[&str]) -> Vec<Pool> {
    let mut pools = Vec::new();
    for (index, &part) in parts.iter().enumerate() {
        let name = format!("pool-{index}");
        let profile = directory(&[part]);
        pools.push(claude_pool(&name, Some(profile.as_str())));
    }
    pools
}

pub(super) fn under(parts: &[&str]) -> Vec<Option<PathBuf>> {
    parts
        .iter()
        .map(|&part| Some(PathBuf::from(directory(&[part]))))
        .collect()
}

pub(super) fn ask_with(
    pools: &[Pool],
    variables: &[(&str, &str)],
    case: KeyCase,
    outcomes: Vec<Result<ProcessOutput, RunnerError>>,
    step: u64,
) -> Asked {
    ask_under(RunnerKind::Host, pools, variables, case, outcomes, step)
}

pub(super) fn ask_under(
    runner: RunnerKind,
    pools: &[Pool],
    variables: &[(&str, &str)],
    case: KeyCase,
    outcomes: Vec<Result<ProcessOutput, RunnerError>>,
    step: u64,
) -> Asked {
    let requests = Mutex::new(Vec::new());
    let clock = AtomicU64::new(ASKED_AT);
    let recorded = Recorded {
        requests: &requests,
        outcomes: Mutex::new(VecDeque::from(outcomes)),
        clock: &clock,
        step,
    };
    let mut started = Vec::new();
    let start = |given: Vec<(OsString, OsString)>| {
        started.push(given);
        recorded
    };
    let now = || clock.load(Ordering::SeqCst);
    let result = read(pools, runner, environment(variables), case, start, &now);
    let seen = requests
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    let (requests, markers) = seen.into_iter().unzip();
    Asked {
        result,
        started,
        requests,
        markers,
    }
}

pub(super) fn received_at(reading: &PoolReading) -> u64 {
    let PoolState::Read(got) = &reading.state else {
        panic!("pool {} is not read: {:?}", reading.pool, reading.state);
    };
    got.received_at
}

pub(super) fn received(document: &Document) -> Vec<u64> {
    document.pools.iter().map(received_at).collect()
}

pub(super) fn states(document: &Document) -> Vec<PoolState> {
    document
        .pools
        .iter()
        .map(|reading| reading.state.clone())
        .collect()
}

pub(super) fn accounts(document: &Document) -> Vec<Option<Account>> {
    document
        .pools
        .iter()
        .map(|reading| reading.account)
        .collect()
}

pub(super) fn credential_profiles(requests: &[RunnerRequest]) -> Vec<Option<PathBuf>> {
    requests
        .iter()
        .map(|request| request.credential_profile.clone())
        .collect()
}

pub(super) const CODEX: &str = crate::agent::codex::ADAPTER_ID;

pub(super) fn codex_pool(name: &str, profile: Option<&str>) -> Pool {
    Pool {
        agent: String::from(CODEX),
        ..claude_pool(name, profile)
    }
}

pub(super) fn codex_answer(percent: u64) -> String {
    let hello = json!({"id": "upstroke-windows-hello", "result": {"platformOs": "linux"}});
    let week = json!({"usedPercent": percent, "windowDurationMins": 10_080});
    let limits = json!({"primary": week, "secondary": null});
    let read = json!({"id": "upstroke-windows-read", "result": {"rateLimits": limits}});
    format!("{hello}\n{read}\n")
}

pub(super) fn codex_answered(count: usize) -> Vec<Result<ProcessOutput, RunnerError>> {
    (0..count)
        .map(|_| Ok(output(Some(0), &codex_answer(40))))
        .collect()
}

pub(super) fn printed(document: &Document, key: &str) -> serde_json::Value {
    let text = document.render_json().expect("the document prints");
    members(&parse(&text), key)
}

pub(super) const ANTIGRAVITY: &str = crate::agent::antigravity::ADAPTER_ID;
pub(super) const ANTIGRAVITY_FIVE_HOUR_REMAINING: f64 = 0.773_978_948_593_139_6;
pub(super) const ANTIGRAVITY_WEEKLY_REMAINING: f64 = 0.387_421_160_936_355_6;

pub(super) fn antigravity_pool(name: &str, profile: Option<&str>) -> Pool {
    Pool {
        agent: String::from(ANTIGRAVITY),
        ..claude_pool(name, profile)
    }
}

pub(super) fn antigravity_answer(five_hour_remaining: f64, weekly_remaining: f64) -> String {
    let five_hour_reset = rfc3339_utc(ASKED_AT + 3_600);
    let weekly_reset = rfc3339_utc(ASKED_AT + 604_800);
    let envelope = json!({
        "status": "SUCCESS",
        "usage": {"input_tokens": 0, "output_tokens": 0},
        "command": {
            "name": "usage",
            "description": "Quota usage",
            "data": {
                "description": "Model quota usage",
                "groups": [
                    {
                        "name": "Gemini models",
                        "buckets": [
                            {
                                "id": "gemini-5h",
                                "window": "5h",
                                "remaining_fraction": five_hour_remaining,
                                "reset_time": five_hour_reset,
                            },
                            {
                                "id": "gemini-weekly",
                                "window": "weekly",
                                "remaining_fraction": weekly_remaining,
                                "reset_time": weekly_reset,
                            },
                        ],
                    },
                    {
                        "name": "Claude and GPT models",
                        "buckets": [
                            {
                                "id": "3p-5h",
                                "window": "5h",
                                "remaining_fraction": 1,
                            },
                            {
                                "id": "3p-weekly",
                                "window": "weekly",
                                "remaining_fraction": 1,
                            },
                        ],
                    },
                ],
            },
        },
    });
    format!("{envelope}\n")
}
