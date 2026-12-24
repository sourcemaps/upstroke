#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::fmt;

use serde::de::{Deserialize, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};

use super::{Model, ModelWindows, Reason, Window, WindowPeriod, WindowState, Windows};

pub(crate) const REQUEST_ID: &str = "usage-only";
pub(crate) const MAX_ANSWER_AGE: u64 = 120;
pub(crate) const MAX_ANSWER_LEAD: u64 = 300;
pub(crate) const MAX_MODEL_WINDOWS: usize = 16;
pub(crate) const TIMES_FROM: u64 = 1_577_836_800;
pub(crate) const TIMES_BEFORE: u64 = 4_102_444_800;

// In percent. The document's reader takes digits and a point only and rounds half-up to hundredths
// of a percent, so a smaller share reads as zero there. serde_json prints a very small share with
// an exponent and negative zero with a sign, which that reader refuses.
const LEAST_SHARE_ABOVE_ZERO: f64 = 0.005;

pub(crate) const ARGUMENTS: [&str; 12] = [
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

pub(crate) const REQUEST: &str = concat!(
    r#"{"type":"control_request","request_id":"usage-only","#,
    r#""request":{"subtype":"get_usage","skip_behaviors":true}}"#,
    "\n",
);

struct StrictValue(Value);

struct StrictVisitor;

impl<'de> Deserialize<'de> for StrictValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(StrictVisitor)
    }
}

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = StrictValue;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_bool<E: Error>(self, value: bool) -> Result<Self::Value, E> {
        Ok(StrictValue(Value::Bool(value)))
    }

    fn visit_i64<E: Error>(self, value: i64) -> Result<Self::Value, E> {
        Ok(StrictValue(Value::Number(Number::from(value))))
    }

    fn visit_u64<E: Error>(self, value: u64) -> Result<Self::Value, E> {
        Ok(StrictValue(Value::Number(Number::from(value))))
    }

    fn visit_f64<E: Error>(self, value: f64) -> Result<Self::Value, E> {
        match Number::from_f64(value) {
            Some(number) => Ok(StrictValue(Value::Number(number))),
            None => Err(E::custom("a number no float holds")),
        }
    }

    fn visit_str<E: Error>(self, value: &str) -> Result<Self::Value, E> {
        Ok(StrictValue(Value::String(String::from(value))))
    }

    fn visit_string<E: Error>(self, value: String) -> Result<Self::Value, E> {
        Ok(StrictValue(Value::String(value)))
    }

    fn visit_unit<E: Error>(self) -> Result<Self::Value, E> {
        Ok(StrictValue(Value::Null))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut values = Vec::new();
        while let Some(StrictValue(value)) = seq.next_element::<StrictValue>()? {
            values.push(value);
        }
        Ok(StrictValue(Value::Array(values)))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut members = Map::new();
        while let Some(name) = map.next_key::<String>()? {
            let StrictValue(value) = map.next_value::<StrictValue>()?;
            if members.insert(name, value).is_some() {
                return Err(Error::custom("a member name repeated"));
            }
        }
        Ok(StrictValue(Value::Object(members)))
    }
}

pub(super) fn read_lines(stdout: &str) -> Result<Vec<Map<String, Value>>, Reason> {
    if stdout.contains(char::REPLACEMENT_CHARACTER) {
        return Err(Reason::CliAnswerUnrecognised);
    }
    let Some(lines) = stdout.strip_suffix('\n') else {
        return Err(Reason::CliAnswerUnrecognised);
    };
    lines
        .split('\n')
        .map(|line| match serde_json::from_str::<StrictValue>(line) {
            Ok(StrictValue(Value::Object(members))) => Ok(members),
            _ => Err(Reason::CliAnswerUnrecognised),
        })
        .collect()
}

pub(super) fn read_object(stdout: &str) -> Result<Map<String, Value>, Reason> {
    if stdout.contains(char::REPLACEMENT_CHARACTER) {
        return Err(Reason::CliAnswerUnrecognised);
    }
    match serde_json::from_str::<StrictValue>(stdout) {
        Ok(StrictValue(Value::Object(members))) => Ok(members),
        _ => Err(Reason::CliAnswerUnrecognised),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Judged {
    pub(crate) as_of: u64,
    pub(crate) windows: Windows,
    pub(crate) model_windows: ModelWindows,
}

pub(crate) fn judge(stdout: &str, received: u64) -> Result<Judged, Reason> {
    let lines = read_lines(stdout)?;
    let mut candidates = lines.iter().filter_map(|line| {
        let response = line.get("response").and_then(Value::as_object)?;
        let answers = is_string(line.get("type"), "control_response")
            && is_string(response.get("request_id"), REQUEST_ID);
        answers.then_some(response)
    });
    let (Some(response), None) = (candidates.next(), candidates.next()) else {
        return Err(Reason::CliAnswerUnrecognised);
    };
    if !is_string(response.get("subtype"), "success") {
        return Err(Reason::CliAnswerUnrecognised);
    }
    let Some(payload) = response.get("response").and_then(Value::as_object) else {
        return Err(Reason::CliAnswerUnrecognised);
    };
    match payload.get("rate_limits_available") {
        Some(Value::Bool(true)) => {}
        Some(Value::Bool(false)) => return Err(Reason::CliReportsWindowsUnavailable),
        _ => return Err(Reason::CliAnswerUnrecognised),
    }
    let Some(rate_limits) = payload.get("rate_limits").and_then(Value::as_object) else {
        return Err(Reason::CliAnswerUnrecognised);
    };
    let as_of = rate_limits
        .get("seven_day_breakdown")
        .and_then(|breakdown| breakdown.get("as_of"))
        .and_then(time_in_range)
        .ok_or(Reason::CliAnswerUndated)?;
    if as_of > received.saturating_add(MAX_ANSWER_LEAD) {
        return Err(Reason::CliAnswerDatedAhead);
    }
    if as_of < received.saturating_sub(MAX_ANSWER_AGE) {
        return Err(Reason::CliAnswerStale);
    }
    let after = received.max(as_of);
    let windows = Windows {
        five_hour: judge_window(rate_limits.get("five_hour"), after),
        week: judge_window(rate_limits.get("seven_day"), after),
    };
    let model_windows = match rate_limits.get("model_scoped") {
        None | Some(Value::Null) => ModelWindows::Absent,
        Some(Value::Array(entries)) => {
            let listed: Vec<Window> = entries
                .iter()
                .take(MAX_MODEL_WINDOWS)
                .map(|entry| Window {
                    period: WindowPeriod::Week,
                    model: model_of(entry),
                    state: judge_window(Some(entry), after),
                })
                .collect();
            let listed = one_row_per_known_model(listed);
            if entries.len() > MAX_MODEL_WINDOWS {
                ModelWindows::Truncated(listed)
            } else {
                ModelWindows::Read(listed)
            }
        }
        Some(_) => ModelWindows::Unreadable,
    };
    Ok(Judged {
        as_of,
        windows,
        model_windows,
    })
}

/// Keeps one row for each known model, where that model's first row stood.
///
/// The document's reader refuses a pool with two rows for one model. It skips an unreadable row, so
/// a readable one is kept over it. Rows that are the same are one limit under two names and keep
/// their reset. Rows that differ may be two limits, so the one row has the highest use and no
/// reset: with the earlier reset, a limit that still runs would be gone once that reset passes, and
/// a caller that compares two readings takes rows with the same reset for one limit. The cost is
/// that `upstroke capacity --windows` gives no reset time for such a model. Rows of unknown models
/// may be of different models, and the reader skips them, so all of them stay.
fn one_row_per_known_model(listed: Vec<Window>) -> Vec<Window> {
    let mut rows: Vec<Window> = Vec::with_capacity(listed.len());
    for window in listed {
        let earlier = match window.model {
            Model::Opus | Model::Sonnet | Model::Haiku | Model::Fable => {
                rows.iter_mut().find(|row| row.model == window.model)
            }
            Model::ThirdParty | Model::Unknown => None,
        };
        match earlier {
            Some(row) => merge_state(&mut row.state, window.state),
            None => rows.push(window),
        }
    }
    rows
}

/// Merges a later row of a model into its one row. A reset once dropped never comes back, so the
/// order of the rows does not matter.
fn merge_state(kept: &mut WindowState, later: WindowState) {
    match (kept, later) {
        (
            WindowState::Read {
                used_percent,
                resets_at,
            },
            WindowState::Read {
                used_percent: later_use,
                resets_at: later_reset,
            },
        ) => {
            if used_percent.as_f64() != later_use.as_f64() || *resets_at != later_reset {
                *resets_at = None;
            }
            if later_use.as_f64() > used_percent.as_f64() {
                *used_percent = later_use;
            }
        }
        (kept, later @ WindowState::Read { .. }) => *kept = later,
        (_, WindowState::Unreadable | WindowState::Absent) => {}
    }
}

fn is_string(value: Option<&Value>, wanted: &str) -> bool {
    value.and_then(Value::as_str) == Some(wanted)
}

fn judge_window(value: Option<&Value>, after: u64) -> WindowState {
    let window = match value {
        None | Some(Value::Null) => return WindowState::Absent,
        Some(Value::Object(window)) => window,
        Some(_) => return WindowState::Unreadable,
    };
    let Some(Value::Number(used_percent)) = window.get("utilization") else {
        return WindowState::Unreadable;
    };
    let share = match used_percent.as_f64() {
        Some(share) if (0.0..=100.0).contains(&share) => share,
        _ => return WindowState::Unreadable,
    };
    let resets_at = match window.get("resets_at") {
        None | Some(Value::Null) => None,
        Some(reset) => match time_in_range(reset) {
            Some(time) if time > after => Some(time),
            _ => return WindowState::Unreadable,
        },
    };
    WindowState::Read {
        used_percent: if share < LEAST_SHARE_ABOVE_ZERO {
            Number::from(0_u64)
        } else {
            // The state outlives the parsed answer this number is borrowed from.
            used_percent.clone()
        },
        resets_at,
    }
}

fn model_of(entry: &Value) -> Model {
    match entry.get("display_name") {
        Some(Value::String(name)) => model_named(name),
        _ => Model::Unknown,
    }
}

fn model_named(display_name: &str) -> Model {
    let lower = display_name.to_ascii_lowercase();
    match lower.strip_prefix("claude ").unwrap_or(lower.as_str()) {
        "opus" => Model::Opus,
        "sonnet" => Model::Sonnet,
        "haiku" => Model::Haiku,
        "fable" => Model::Fable,
        _ => Model::Unknown,
    }
}

pub(super) fn time_in_range(value: &Value) -> Option<u64> {
    let time = crate::capacity::usage::unix_from_rfc3339(value.as_str()?)?;
    (TIMES_FROM..TIMES_BEFORE).contains(&time).then_some(time)
}

#[cfg(test)]
mod tests {
    use super::super::{Account, Document, PoolReading, PoolState, Reading};
    use super::*;
    use crate::capacity::PoolKind;
    use crate::capacity::calibrate::{
        self, BucketPeriod, BucketScope, BurnEvidence, Calibrator, ClosedGrantView, LedgerView,
        ModelScope, PollCapture, PoolSpec, SnapshotDefect, WindowObservation, WindowsSnapshot,
        decode_cli_windows_json,
    };
    use crate::capacity::protocol::{Name, Outcome};

    const FABLE_OPEN_RECEIVED: u64 = 1_796_214_048;
    const FABLE_FULL_RECEIVED: u64 = 1_796_214_049;

    const ANSWER_HEAD: &str = concat!(
        r#"{"type":"control_response","response":{"subtype":"success","#,
        r#""request_id":"usage-only","response":{"session":{"total_cost_usd":0,"#,
        r#""total_api_duration_ms":0,"total_duration_ms":0,"total_lines_added":0,"#,
        r#""total_lines_removed":0,"model_usage":{}},"subscription_type":"abc","#,
        r#""rate_limits_available":true,"rate_limits":"#,
    );

    const ANSWER_TAIL: &str = r#","behaviors":null}}}"#;

    const FABLE_OPEN_FIVE_HOUR: &str = concat!(
        r#"{"utilization":70,"utilization_precise":0.7,"#,
        r#""resets_at":"2026-12-02T14:10:00.354557+00:00","#,
        r#""limit_dollars":null,"used_dollars":null,"remaining_dollars":null,"#,
        r#""locked_reason":null}"#,
    );

    const FABLE_OPEN_SEVEN_DAY: &str = concat!(
        r#"{"utilization":74,"utilization_precise":0.74,"#,
        r#""resets_at":"2026-12-07T12:00:00.354577+00:00","#,
        r#""limit_dollars":null,"used_dollars":null,"remaining_dollars":null,"#,
        r#""locked_reason":null}"#,
    );

    const FABLE_OPEN_EXTRA_USAGE: &str = concat!(
        r#"{"is_enabled":false,"user_disabled":false,"spend_limit_reached":false,"#,
        r#""credits_ever_enabled":false,"utilization":0,"monthly_limit":null,"#,
        r#""used_credits":null,"decimal_places":null,"currency":null,"#,
        r#""disabled_reason":null,"credits_can_pay":"no","daily":null,"weekly":null}"#,
    );

    const FABLE_OPEN_LIMITS: &str = concat!(
        r#"[{"kind":"session","group":"session","percent":70,"severity":"normal","#,
        r#""resets_at":"2026-12-02T14:10:00.354557+00:00","scope":null,"is_active":true,"#,
        r#""percent_precise":0.7},"#,
        r#"{"kind":"weekly_all","group":"weekly","percent":74,"severity":"normal","#,
        r#""resets_at":"2026-12-07T12:00:00.354577+00:00","scope":null,"is_active":true,"#,
        r#""percent_precise":0.74},"#,
        r#"{"kind":"weekly_scoped","group":"weekly","percent":37,"severity":"normal","#,
        r#""resets_at":"2026-12-07T12:00:00.354717+00:00","#,
        r#""scope":{"model":{"id":null,"display_name":"Fable"},"surface":null},"#,
        r#""is_active":true,"percent_precise":0.37}]"#,
    );

    const FABLE_OPEN_SPEND: &str = concat!(
        r#"{"used":{"amount_minor":0,"currency":"USD","exponent":2},"#,
        r#""limit":null,"percent":0,"severity":"normal","enabled":false,"#,
        r#""disabled_reason":null,"cap":null,"balance":null,"auto_reload":null,"#,
        r#""disclaimer":"text","can_purchase_credits":false,"can_toggle":false}"#,
    );

    // The two answers in these tests, `fable_open`'s and `fable_full`'s, are rebuilt from the
    // record of two answers captured on 2026-12-02. Fable's week stands at 37 percent in the first
    // and at 100 in the second. The record kept `seven_day_breakdown.as_of` only as a string of 32
    // characters, so this constant's `as_of` and `FABLE_FULL_SEVEN_DAY_BREAKDOWN`'s are
    // reconstructed: the tests that use them show the recorded figures and resets are read, not
    // that the judge took the dates those answers carried.
    const FABLE_OPEN_SEVEN_DAY_BREAKDOWN: &str = concat!(
        r#"{"as_of":"2026-12-02T12:20:47.412345+00:00","#,
        r#""window_started_at":"2026-11-30T12:00:00.000000+00:00","rows":["#,
        r#"{"key":"a","display_name":"A","percent":1,"percent_of_limit":1},"#,
        r#"{"key":"b","display_name":"B","percent":2,"percent_of_limit":2},"#,
        r#"{"key":"c","display_name":"C","percent":3,"percent_of_limit":3},"#,
        r#"{"key":"d","display_name":"D","percent":4,"percent_of_limit":4}]}"#,
    );

    const FABLE_OPEN_WEEKLY_SCOPED_SHARES: &str = concat!(
        r#"[{"limit_index":2,"used_percent_of_weekly":10,"#,
        r#""allowance_percent_of_weekly":20}]"#,
    );

    const FABLE_OPEN_MODEL_SCOPED: &str = concat!(
        r#"[{"display_name":"Fable","utilization":37,"#,
        r#""resets_at":"2026-12-07T12:00:00.354717+00:00"}]"#,
    );

    const FABLE_FULL_FIVE_HOUR: &str = concat!(
        r#"{"utilization":0,"utilization_precise":0.0,"resets_at":null,"#,
        r#""limit_dollars":null,"used_dollars":null,"remaining_dollars":null,"#,
        r#""locked_reason":null}"#,
    );

    const FABLE_FULL_SEVEN_DAY: &str = concat!(
        r#"{"utilization":99,"utilization_precise":0.99,"#,
        r#""resets_at":"2026-12-05T08:59:59.536141+00:00","#,
        r#""limit_dollars":null,"used_dollars":null,"remaining_dollars":null,"#,
        r#""locked_reason":null}"#,
    );

    const FABLE_FULL_EXTRA_USAGE: &str = concat!(
        r#"{"is_enabled":false,"user_disabled":false,"spend_limit_reached":false,"#,
        r#""credits_ever_enabled":false,"utilization":null,"monthly_limit":null,"#,
        r#""used_credits":null,"decimal_places":null,"currency":null,"#,
        r#""disabled_reason":null,"credits_can_pay":"no","daily":null,"weekly":null}"#,
    );

    const FABLE_FULL_LIMITS: &str = concat!(
        r#"[{"kind":"session","group":"session","percent":0,"severity":"normal","#,
        r#""resets_at":null,"scope":null,"is_active":true,"#,
        r#""percent_precise":0.0},"#,
        r#"{"kind":"weekly_all","group":"weekly","percent":99,"severity":"normal","#,
        r#""resets_at":"2026-12-05T08:59:59.536141+00:00","scope":null,"is_active":true,"#,
        r#""percent_precise":0.99},"#,
        r#"{"kind":"weekly_scoped","group":"weekly","percent":100,"severity":"normal","#,
        r#""resets_at":"2026-12-05T08:59:59.536301+00:00","#,
        r#""scope":{"model":{"id":null,"display_name":"Fable"},"surface":null},"#,
        r#""is_active":true,"percent_precise":1.0}]"#,
    );

    const FABLE_FULL_SEVEN_DAY_BREAKDOWN: &str = concat!(
        r#"{"as_of":"2026-12-02T12:20:48.612345+00:00","#,
        r#""window_started_at":"2026-11-30T12:00:00.000000+00:00","rows":["#,
        r#"{"key":"a","display_name":"A","percent":1,"percent_of_limit":1},"#,
        r#"{"key":"b","display_name":"B","percent":2,"percent_of_limit":2},"#,
        r#"{"key":"c","display_name":"C","percent":3,"percent_of_limit":3},"#,
        r#"{"key":"d","display_name":"D","percent":4,"percent_of_limit":4}]}"#,
    );

    const FABLE_FULL_MODEL_SCOPED: &str = concat!(
        r#"[{"display_name":"Fable","utilization":100,"#,
        r#""resets_at":"2026-12-05T08:59:59.536301+00:00"}]"#,
    );

    fn owned(members: &[(&str, &str)]) -> Vec<(String, String)> {
        members
            .iter()
            .map(|&(name, value)| (String::from(name), String::from(value)))
            .collect()
    }

    fn fable_open() -> Vec<(String, String)> {
        let members = [
            ("five_hour", FABLE_OPEN_FIVE_HOUR),
            ("seven_day", FABLE_OPEN_SEVEN_DAY),
            ("seven_day_oauth_apps", "null"),
            ("seven_day_opus", "null"),
            ("seven_day_sonnet", "null"),
            ("seven_day_cowork", "null"),
            ("seven_day_omelette", "null"),
            ("tangelo", "null"),
            ("iguana_necktie", "null"),
            ("omelette_promotional", "null"),
            ("nimbus_quill", "null"),
            ("cinder_cove", "null"),
            ("copper_kite", "null"),
            ("brass_thimble", "null"),
            ("harbor_lantern", "null"),
            ("maple_sundial", "null"),
            ("wattle_ember", "null"),
            ("promo_credits", "null"),
            ("amber_ladder", "null"),
            ("granite_teacup", "null"),
            ("amber_cistern", "null"),
            ("amber_cistern_offer", "null"),
            ("juniper_tide", "null"),
            ("starry_waterfall", "null"),
            ("amber_gauge", "null"),
            ("pace", "null"),
            ("indicator", "null"),
            ("message_limit", "null"),
            ("usage_scopes", "null"),
            ("usage_credits_settings_path", "null"),
            ("cedar_ember", "null"),
            ("extra_usage", FABLE_OPEN_EXTRA_USAGE),
            ("limits", FABLE_OPEN_LIMITS),
            ("spend", FABLE_OPEN_SPEND),
            ("member_dashboard_available", "false"),
            ("seven_day_breakdown", FABLE_OPEN_SEVEN_DAY_BREAKDOWN),
            ("weekly_scoped_shares", FABLE_OPEN_WEEKLY_SCOPED_SHARES),
            ("model_scoped", FABLE_OPEN_MODEL_SCOPED),
        ];
        owned(&members)
    }

    fn fable_full() -> Vec<(String, String)> {
        let mut members = fable_open();
        let changed = [
            ("five_hour", FABLE_FULL_FIVE_HOUR),
            ("seven_day", FABLE_FULL_SEVEN_DAY),
            ("extra_usage", FABLE_FULL_EXTRA_USAGE),
            ("limits", FABLE_FULL_LIMITS),
            ("seven_day_breakdown", FABLE_FULL_SEVEN_DAY_BREAKDOWN),
            ("model_scoped", FABLE_FULL_MODEL_SCOPED),
        ];
        for (name, value) in changed {
            set(&mut members, name, value);
        }
        members
    }

    fn object(members: &[(String, String)]) -> String {
        let listed: Vec<String> = members
            .iter()
            .map(|(name, value)| format!("\"{name}\":{value}"))
            .collect();
        format!("{{{}}}", listed.join(","))
    }

    fn answer(members: &[(String, String)]) -> String {
        let rate_limits = object(members);
        format!("{ANSWER_HEAD}{rate_limits}{ANSWER_TAIL}\n")
    }

    fn set(members: &mut Vec<(String, String)>, name: &str, value: &str) {
        let Some(index) = members.iter().position(|(held, _)| held == name) else {
            panic!("no member is named {name}");
        };
        members.remove(index);
        members.insert(index, (String::from(name), String::from(value)));
    }

    fn without(members: &[(String, String)], name: &str) -> Vec<(String, String)> {
        let Some(index) = members.iter().position(|(held, _)| held == name) else {
            panic!("no member is named {name}");
        };
        let mut kept = members.to_vec();
        kept.remove(index);
        kept
    }

    fn window(utilization: &str, resets_at: &str) -> String {
        let members = [
            ("utilization", utilization),
            ("utilization_precise", "0.5"),
            ("resets_at", resets_at),
            ("limit_dollars", "null"),
            ("used_dollars", "null"),
            ("remaining_dollars", "null"),
            ("locked_reason", "null"),
        ];
        object(&owned(&members))
    }

    fn breakdown(as_of: &str) -> String {
        let members = [
            ("as_of", as_of),
            ("window_started_at", "\"2026-11-30T12:00:00.000000+00:00\""),
            ("rows", "[]"),
        ];
        object(&owned(&members))
    }

    fn swap_once(text: &str, from: &str, to: &str) -> String {
        assert_eq!(text.matches(from).count(), 1, "{from} in {text}");
        text.replace(from, to)
    }

    fn fable_open_with(name: &str, value: &str) -> String {
        let mut members = fable_open();
        set(&mut members, name, value);
        answer(&members)
    }

    fn fable_open_five_hour() -> WindowState {
        WindowState::Read {
            used_percent: Number::from(70_u64),
            resets_at: Some(1_796_220_600),
        }
    }

    #[test]
    fn the_answer_is_the_one_control_response_that_carries_this_requests_id() {
        let alone = answer(&fable_open());
        let other_request = swap_once(
            &alone,
            r#""request_id":"usage-only""#,
            r#""request_id":"other""#,
        );
        let other_answer = swap_once(
            &other_request,
            r#""rate_limits_available":true"#,
            r#""rate_limits_available":false"#,
        );
        let init = "{\"type\":\"system\",\"subtype\":\"init\"}\n";
        let expected = judge(&alone, FABLE_OPEN_RECEIVED).expect("fable_open's answer is read");
        assert_eq!(expected.windows.five_hour, fable_open_five_hour());
        let expected = Ok(expected);
        for output in [
            format!("{other_answer}{init}{alone}"),
            format!("{alone}{other_answer}{init}"),
        ] {
            assert_eq!(judge(&output, FABLE_OPEN_RECEIVED), expected);
        }
    }

    #[test]
    fn two_responses_to_this_request_are_no_answer_whatever_their_subtypes() {
        let success = answer(&fable_open());
        let error = swap_once(&success, r#""subtype":"success""#, r#""subtype":"error""#);
        let unrecognised = Err(Reason::CliAnswerUnrecognised);
        for output in [
            format!("{success}{success}"),
            format!("{success}{error}"),
            format!("{error}{success}"),
        ] {
            assert_eq!(judge(&output, FABLE_OPEN_RECEIVED), unrecognised);
        }
    }

    #[test]
    fn a_response_that_is_not_a_success_is_no_answer() {
        let success = answer(&fable_open());
        let error = swap_once(&success, r#""subtype":"success""#, r#""subtype":"error""#);
        let missing = swap_once(&success, r#""subtype":"success","#, "");
        let unrecognised = Err(Reason::CliAnswerUnrecognised);
        for output in [error, missing] {
            assert_eq!(judge(&output, FABLE_OPEN_RECEIVED), unrecognised);
        }
    }

    #[test]
    fn a_line_that_is_not_one_json_object_voids_the_read() {
        let success = answer(&fable_open());
        let unrecognised = Err(Reason::CliAnswerUnrecognised);
        for line in ["not json", "[1]", "\"text\"", "{} {}", "{\"a\":1}x", ""] {
            let output = format!("{line}\n{success}");
            assert_eq!(judge(&output, FABLE_OPEN_RECEIVED), unrecognised);
        }
    }

    #[test]
    fn a_repeated_member_name_at_any_depth_voids_the_read() {
        let in_envelope = swap_once(
            &answer(&fable_open()),
            r#"{"type":"control_response","#,
            r#"{"type":"control_response","type":"control_response","#,
        );
        let mut in_rate_limits = fable_open();
        in_rate_limits.push((String::from("five_hour"), window("70", "null")));
        let in_window = fable_open_with(
            "five_hour",
            r#"{"utilization":70,"utilization":71,"resets_at":null}"#,
        );
        let spend = swap_once(
            FABLE_OPEN_SPEND,
            r#""currency":"USD""#,
            r#""currency":"USD","currency":"USD""#,
        );
        let unrecognised = Err(Reason::CliAnswerUnrecognised);
        for output in [
            in_envelope,
            answer(&in_rate_limits),
            in_window,
            fable_open_with("spend", &spend),
        ] {
            assert_eq!(judge(&output, FABLE_OPEN_RECEIVED), unrecognised);
        }
    }

    #[test]
    fn a_number_no_float_can_hold_voids_the_read_wherever_it_is() {
        let five_hour = swap_once(
            FABLE_OPEN_FIVE_HOUR,
            r#""utilization_precise":0.7"#,
            r#""utilization_precise":1e400"#,
        );
        let session = swap_once(
            &answer(&fable_open()),
            r#""total_cost_usd":0"#,
            r#""total_cost_usd":1e400"#,
        );
        let model_scoped = swap_once(
            FABLE_OPEN_MODEL_SCOPED,
            r#""utilization":37"#,
            r#""utilization":1e400"#,
        );
        let shares = swap_once(
            FABLE_OPEN_WEEKLY_SCOPED_SHARES,
            r#""limit_index":2"#,
            r#""limit_index":-1e400"#,
        );
        let unrecognised = Err(Reason::CliAnswerUnrecognised);
        for output in [
            fable_open_with("five_hour", &five_hour),
            session,
            fable_open_with("model_scoped", &model_scoped),
            fable_open_with("weekly_scoped_shares", &shares),
        ] {
            assert_eq!(judge(&output, FABLE_OPEN_RECEIVED), unrecognised);
        }
    }

    #[test]
    fn output_with_the_replacement_character_or_no_final_line_feed_is_no_answer() {
        let success = answer(&fable_open());
        let unended = success.strip_suffix('\n').expect("ends in a line feed");
        let replaced = swap_once(
            &success,
            r#""subscription_type":"abc""#,
            "\"subscription_type\":\"a\u{fffd}c\"",
        );
        let note = "{\"type\":\"system\",\"note\":\"\u{fffd}\"}\n";
        let noted = format!("{note}{success}");
        let unrecognised = Err(Reason::CliAnswerUnrecognised);
        for output in [unended, replaced.as_str(), noted.as_str(), ""] {
            assert_eq!(judge(output, FABLE_OPEN_RECEIVED), unrecognised);
        }
    }

    #[test]
    fn only_an_explicit_false_reports_windows_unavailable() {
        let success = answer(&fable_open());
        let available = r#""rate_limits_available":true"#;
        let unavailable = swap_once(&success, available, r#""rate_limits_available":false"#);
        assert_eq!(
            judge(&unavailable, FABLE_OPEN_RECEIVED),
            Err(Reason::CliReportsWindowsUnavailable)
        );
        let mut outputs = Vec::new();
        for value in ["null", "\"true\"", "1"] {
            let swapped = format!("\"rate_limits_available\":{value}");
            outputs.push(swap_once(&success, available, &swapped));
        }
        let removed = swap_once(&success, r#""rate_limits_available":true,"#, "");
        outputs.push(removed);
        let array_payload = concat!(
            r#"{"type":"control_response","response":{"subtype":"success","#,
            r#""request_id":"usage-only","response":[]}}"#,
            "\n",
        );
        let string_payload = swap_once(array_payload, r#""response":[]"#, r#""response":"x""#);
        outputs.push(String::from(array_payload));
        outputs.push(string_payload);
        let rate_limits = object(&fable_open());
        let present = format!("\"rate_limits\":{rate_limits},\"behaviors\"");
        for value in ["null", "[]"] {
            let replaced = format!("\"rate_limits\":{value},\"behaviors\"");
            outputs.push(swap_once(&success, &present, &replaced));
        }
        let unrecognised = Err(Reason::CliAnswerUnrecognised);
        for output in outputs {
            assert_eq!(judge(&output, FABLE_OPEN_RECEIVED), unrecognised);
        }
    }

    #[test]
    fn a_reading_is_dated_by_the_answers_own_as_of() {
        let open = answer(&fable_open());
        for received in [FABLE_OPEN_RECEIVED, FABLE_OPEN_RECEIVED + 100] {
            let judged = judge(&open, received).expect("fable_open's answer is read");
            assert_eq!(judged.as_of, 1_796_214_047);
        }
        let full = answer(&fable_full());
        let judged = judge(&full, FABLE_FULL_RECEIVED).expect("fable_full's answer is read");
        assert_eq!(judged.as_of, 1_796_214_048);
    }

    #[test]
    fn an_answer_with_no_readable_as_of_is_undated() {
        let no_as_of = r#"{"window_started_at":"2026-11-30T12:00:00.000000+00:00","rows":[]}"#;
        let mut breakdowns = vec![String::from(no_as_of)];
        for as_of in [
            "null",
            "1796214047",
            "\"1969-12-31T23:59:59Z\"",
            "\"2019-12-31T23:59:59Z\"",
            "\"2100-01-01T00:00:00Z\"",
            "\"soon\"",
        ] {
            breakdowns.push(breakdown(as_of));
        }
        breakdowns.push(String::from("null"));
        let mut outputs = Vec::new();
        for value in breakdowns {
            outputs.push(fable_open_with("seven_day_breakdown", &value));
        }
        outputs.push(answer(&without(&fable_open(), "seven_day_breakdown")));
        for output in outputs {
            assert_eq!(
                judge(&output, FABLE_OPEN_RECEIVED),
                Err(Reason::CliAnswerUndated)
            );
        }
    }

    #[test]
    fn an_answer_older_than_two_minutes_is_stale_and_keeps_no_figure() {
        let oldest = breakdown("\"2026-12-02T12:18:48Z\"");
        let output = fable_open_with("seven_day_breakdown", &oldest);
        let judged = judge(&output, FABLE_OPEN_RECEIVED).expect("read at 120 seconds old");
        assert_eq!(judged.as_of, 1_796_213_928);
        assert_eq!(judged.windows.five_hour, fable_open_five_hour());
        let stale = breakdown("\"2026-12-02T12:18:47Z\"");
        let output = fable_open_with("seven_day_breakdown", &stale);
        assert_eq!(
            judge(&output, FABLE_OPEN_RECEIVED),
            Err(Reason::CliAnswerStale)
        );
    }

    #[test]
    fn an_answer_dated_more_than_five_minutes_ahead_is_refused() {
        let latest = breakdown("\"2026-12-02T12:25:48Z\"");
        let output = fable_open_with("seven_day_breakdown", &latest);
        let judged = judge(&output, FABLE_OPEN_RECEIVED).expect("read at 300 seconds ahead");
        assert_eq!(judged.as_of, 1_796_214_348);
        let ahead = breakdown("\"2026-12-02T12:25:49Z\"");
        let output = fable_open_with("seven_day_breakdown", &ahead);
        assert_eq!(
            judge(&output, FABLE_OPEN_RECEIVED),
            Err(Reason::CliAnswerDatedAhead)
        );
    }

    const WEEK_RESET: u64 = 1_796_644_800;

    fn judged_with(name: &str, value: &str) -> Judged {
        let output = fable_open_with(name, value);
        judge(&output, FABLE_OPEN_RECEIVED).expect("fable_open's answer is read")
    }

    fn read_at(used_percent: &str, resets_at: Option<u64>) -> WindowState {
        let used_percent = serde_json::from_str::<Number>(used_percent).expect("a JSON number");
        WindowState::Read {
            used_percent,
            resets_at,
        }
    }

    fn printed(state: &WindowState) -> String {
        let WindowState::Read { used_percent, .. } = state else {
            panic!("the window is not read: {state:?}");
        };
        used_percent.to_string()
    }

    fn model_entry(display_name: &str, utilization: &str) -> String {
        let members = [
            ("display_name", display_name),
            ("utilization", utilization),
            ("resets_at", "\"2026-12-07T12:00:00.354717+00:00\""),
        ];
        object(&owned(&members))
    }

    #[test]
    fn each_window_is_judged_alone() {
        let judged = judged_with("five_hour", &window("\"25\"", "null"));
        assert_eq!(judged.windows.five_hour, WindowState::Unreadable);
        assert_eq!(judged.windows.week, read_at("74", Some(WEEK_RESET)));
        let fable = Window {
            period: WindowPeriod::Week,
            model: Model::Fable,
            state: read_at("37", Some(WEEK_RESET)),
        };
        let models = ModelWindows::Read(vec![fable.clone()]);
        assert_eq!(judged.model_windows, models);
        let entries = [
            model_entry("\"Fable\"", "37"),
            model_entry("\"Opus\"", "100.5"),
            model_entry("\"Sonnet\"", "12"),
        ];
        let list = format!("[{}]", entries.join(","));
        let judged = judged_with("model_scoped", &list);
        let opus = Window {
            period: WindowPeriod::Week,
            model: Model::Opus,
            state: WindowState::Unreadable,
        };
        let sonnet = Window {
            period: WindowPeriod::Week,
            model: Model::Sonnet,
            state: read_at("12", Some(WEEK_RESET)),
        };
        let models = ModelWindows::Read(vec![fable, opus, sonnet]);
        assert_eq!(judged.model_windows, models);
        assert_eq!(judged.windows.five_hour, fable_open_five_hour());
        assert_eq!(judged.windows.week, read_at("74", Some(WEEK_RESET)));
    }

    #[test]
    fn a_window_the_answer_does_not_hold_or_holds_as_null_is_absent_never_zero() {
        let output = answer(&without(&fable_open(), "five_hour"));
        let judged = judge(&output, FABLE_OPEN_RECEIVED).expect("read without five_hour");
        assert_eq!(judged.windows.five_hour, WindowState::Absent);
        assert_eq!(judged.windows.week, read_at("74", Some(WEEK_RESET)));
        let judged = judged_with("seven_day", "null");
        assert_eq!(judged.windows.week, WindowState::Absent);
        assert_eq!(judged.windows.five_hour, fable_open_five_hour());
        let judged = judged_with("model_scoped", "[null]");
        let unknown = Window {
            period: WindowPeriod::Week,
            model: Model::Unknown,
            state: WindowState::Absent,
        };
        assert_eq!(judged.model_windows, ModelWindows::Read(vec![unknown]));
    }

    #[test]
    fn an_idle_window_reads_zero_with_no_reset() {
        let bare = String::from(r#"{"utilization":0}"#);
        for value in [window("0", "null"), bare] {
            let judged = judged_with("five_hour", &value);
            assert_eq!(judged.windows.five_hour, read_at("0", None), "{value}");
        }
        let full = answer(&fable_full());
        let judged = judge(&full, FABLE_FULL_RECEIVED).expect("fable_full's answer is read");
        assert_eq!(judged.windows.five_hour, read_at("0", None));
    }

    #[test]
    fn a_percentage_outside_zero_to_one_hundred_or_not_a_number_is_unreadable() {
        let mut values = Vec::new();
        for used in ["100.5", "-0.2", "\"25\"", "true", "null", "{}"] {
            values.push(window(used, "null"));
        }
        values.push(String::from(r#"{"resets_at":null}"#));
        for value in values {
            let five_hour = judged_with("five_hour", &value).windows.five_hour;
            assert_eq!(five_hour, WindowState::Unreadable, "{value}");
        }
        for used in ["0", "100", "25.25"] {
            let judged = judged_with("five_hour", &window(used, "null"));
            assert_eq!(judged.windows.five_hour, read_at(used, None));
            assert_eq!(printed(&judged.windows.five_hour), used);
        }
    }

    #[test]
    fn a_reset_that_is_not_a_time_in_range_and_after_the_receipt_makes_the_window_unreadable() {
        for reset in [
            "1796220600",
            "\"soon\"",
            "\"2100-01-01T00:00:00Z\"",
            "\"2019-12-31T23:59:59Z\"",
            "\"2026-12-02T12:20:48Z\"",
            "\"2026-12-02T12:20:47Z\"",
            "true",
        ] {
            let value = window("70", reset);
            let five_hour = judged_with("five_hour", &value).windows.five_hour;
            assert_eq!(five_hour, WindowState::Unreadable, "{reset}");
        }
        let value = window("70", "\"2026-12-02T12:20:49Z\"");
        let five_hour = judged_with("five_hour", &value).windows.five_hour;
        assert_eq!(five_hour, read_at("70", Some(1_796_214_049)));
    }

    #[test]
    fn a_reset_not_after_the_answers_own_time_makes_the_window_unreadable() {
        let mut members = fable_open();
        let ahead = breakdown("\"2026-12-02T12:24:48Z\"");
        set(&mut members, "seven_day_breakdown", &ahead);
        for reset in ["\"2026-12-02T12:21:48Z\"", "\"2026-12-02T12:24:48Z\""] {
            set(&mut members, "five_hour", &window("70", reset));
            let output = answer(&members);
            let judged = judge(&output, FABLE_OPEN_RECEIVED).expect("read 240 seconds ahead");
            assert_eq!(judged.as_of, 1_796_214_288);
            assert_eq!(judged.windows.five_hour, WindowState::Unreadable);
        }
        let after = window("70", "\"2026-12-02T12:24:49Z\"");
        set(&mut members, "five_hour", &after);
        let output = answer(&members);
        let judged = judge(&output, FABLE_OPEN_RECEIVED).expect("read 240 seconds ahead");
        assert_eq!(judged.as_of, 1_796_214_288);
        let expected = read_at("70", Some(1_796_214_289));
        assert_eq!(judged.windows.five_hour, expected);
    }

    #[test]
    fn an_unread_member_changes_nothing() {
        let members = fable_open();
        assert_eq!(members.len(), 38);
        let open = answer(&members);
        let expected = judge(&open, FABLE_OPEN_RECEIVED).expect("fable_open's answer is read");
        let mut reordered = without(&members, "limits");
        reordered.reverse();
        assert_eq!(reordered.len(), 37);
        let expected = Ok(expected);
        let output = answer(&reordered);
        assert_eq!(judge(&output, FABLE_OPEN_RECEIVED), expected);
        let nested = String::from(r#"{"nested":[1,2,{"a":null}]}"#);
        reordered.push((String::from("new_member"), nested));
        let five_hour = swap_once(FABLE_OPEN_FIVE_HOUR, "}", r#","new_field":"x"}"#);
        let seven_day = swap_once(
            FABLE_OPEN_SEVEN_DAY,
            "}",
            r#","as_of":"2020-01-01T00:00:00Z"}"#,
        );
        let model_scoped = swap_once(FABLE_OPEN_MODEL_SCOPED, "}", r#","model_id":"x"}"#);
        set(&mut reordered, "five_hour", &five_hour);
        set(&mut reordered, "seven_day", &seven_day);
        set(&mut reordered, "model_scoped", &model_scoped);
        let output = answer(&reordered);
        assert_eq!(judge(&output, FABLE_OPEN_RECEIVED), expected);
    }

    #[test]
    fn a_model_name_outside_the_four_is_unknown_and_its_text_is_not_kept() {
        let named = [
            ("\"Claude Opus\"", Model::Opus),
            ("\"SONNET\"", Model::Sonnet),
            ("\"claude haiku\"", Model::Haiku),
            ("\"Fable\"", Model::Fable),
            ("\"Mystery 9\"", Model::Unknown),
            ("\"ClaudeOpus\"", Model::Unknown),
            ("\"Opus 4\"", Model::Unknown),
            ("5", Model::Unknown),
        ];
        let mut entries = Vec::new();
        let mut expected = Vec::new();
        for (name, model) in named {
            entries.push(model_entry(name, "1"));
            expected.push(Window {
                period: WindowPeriod::Week,
                model,
                state: read_at("1", Some(WEEK_RESET)),
            });
        }
        let unnamed = model_entry("null", "1");
        entries.push(swap_once(&unnamed, r#""display_name":null,"#, ""));
        expected.push(Window {
            period: WindowPeriod::Week,
            model: Model::Unknown,
            state: read_at("1", Some(WEEK_RESET)),
        });
        let list = format!("[{}]", entries.join(","));
        let judged = judged_with("model_scoped", &list);
        assert_eq!(judged.model_windows, ModelWindows::Read(expected));
        let text = format!("{judged:?}");
        assert!(!text.contains("Mystery"), "{text}");
        assert!(!text.contains("Opus 4"), "{text}");
    }

    #[test]
    fn a_missing_model_list_is_absent_and_an_empty_one_read() {
        let output = answer(&without(&fable_open(), "model_scoped"));
        let judged = judge(&output, FABLE_OPEN_RECEIVED).expect("read without model_scoped");
        assert_eq!(judged.model_windows, ModelWindows::Absent);
        let null = judged_with("model_scoped", "null");
        assert_eq!(null.model_windows, ModelWindows::Absent);
        let empty = judged_with("model_scoped", "[]");
        assert_eq!(empty.model_windows, ModelWindows::Read(Vec::new()));
        for value in ["\"x\"", "{}"] {
            let judged = judged_with("model_scoped", value);
            assert_eq!(judged.model_windows, ModelWindows::Unreadable);
        }
    }

    #[test]
    fn sixteen_model_windows_are_listed_and_a_seventeenth_marks_the_list_truncated() {
        assert_eq!(MAX_MODEL_WINDOWS, 16);
        let entries: Vec<String> = (0..17)
            .map(|used| model_entry("\"Mystery\"", &used.to_string()))
            .collect();
        let expected: Vec<Window> = (0..16)
            .map(|used| Window {
                period: WindowPeriod::Week,
                model: Model::Unknown,
                state: read_at(&used.to_string(), Some(WEEK_RESET)),
            })
            .collect();
        let sixteen = format!("[{}]", entries[..16].join(","));
        let judged = judged_with("model_scoped", &sixteen);
        assert_eq!(judged.model_windows, ModelWindows::Read(expected.clone()));
        let seventeen = format!("[{}]", entries.join(","));
        let judged = judged_with("model_scoped", &seventeen);
        assert_eq!(judged.model_windows, ModelWindows::Truncated(expected));
    }

    fn read_back(judged: Judged) -> Result<WindowsSnapshot, SnapshotDefect> {
        let document = Document {
            asked_at: FABLE_OPEN_RECEIVED,
            pools: vec![PoolReading {
                pool: String::from("work"),
                agent: String::from("claude-code"),
                account: Some(Account::Default),
                state: PoolState::Read(Reading {
                    received_at: FABLE_OPEN_RECEIVED,
                    as_of: Some(judged.as_of),
                    windows: judged.windows,
                    model_windows: judged.model_windows,
                }),
            }],
        };
        let text = document.render_json().expect("the document prints");
        decode_cli_windows_json(text.as_bytes())
    }

    #[test]
    fn a_known_model_listed_twice_is_one_row_and_the_document_reads_back() {
        let no_reset = |name: &str, used: &str| {
            let entry = model_entry(name, used);
            swap_once(&entry, "\"2026-12-07T12:00:00.354717+00:00\"", "null")
        };
        let row = |model: Model, state: WindowState| Window {
            period: WindowPeriod::Week,
            model,
            state,
        };
        let reset = Some(WEEK_RESET);
        let (fable, opus, mystery) = ("\"Fable\"", "\"Opus\"", "\"Mystery\"");
        let cases = [
            (
                vec![model_entry(fable, "37"), model_entry(fable, "12")],
                vec![row(Model::Fable, read_at("37", None))],
            ),
            (
                vec![model_entry(fable, "12"), no_reset("\"claude fable\"", "37")],
                vec![row(Model::Fable, read_at("37", None))],
            ),
            (
                vec![model_entry(fable, "20"), no_reset(fable, "20")],
                vec![row(Model::Fable, read_at("20", None))],
            ),
            (
                vec![model_entry(fable, "99"), model_entry(fable, "100.5")],
                vec![row(Model::Fable, read_at("99", reset))],
            ),
            (
                vec![model_entry(fable, "100.5"), model_entry(fable, "99")],
                vec![row(Model::Fable, read_at("99", reset))],
            ),
            (
                vec![
                    model_entry(fable, "12"),
                    model_entry(opus, "5"),
                    model_entry(fable, "37"),
                ],
                vec![
                    row(Model::Fable, read_at("37", None)),
                    row(Model::Opus, read_at("5", reset)),
                ],
            ),
            (
                vec![model_entry(mystery, "1"), model_entry(mystery, "1")],
                vec![
                    row(Model::Unknown, read_at("1", reset)),
                    row(Model::Unknown, read_at("1", reset)),
                ],
            ),
        ];
        for (entries, expected) in cases {
            let list = format!("[{}]", entries.join(","));
            let judged = judged_with("model_scoped", &list);
            assert_eq!(judged.model_windows, ModelWindows::Read(expected), "{list}");
            let back = read_back(judged);
            assert!(back.is_ok(), "{list}: {back:?}");
        }
        let entries: Vec<String> = (0..17)
            .map(|index| model_entry(if index < 2 { fable } else { mystery }, "1"))
            .collect();
        let judged = judged_with("model_scoped", &format!("[{}]", entries.join(",")));
        let ModelWindows::Truncated(listed) = &judged.model_windows else {
            panic!("seventeen entries are not truncated: {judged:?}");
        };
        assert_eq!(listed.len(), 15);
        let back = read_back(judged);
        assert!(back.is_ok(), "{back:?}");
    }

    const EARLY: &str = "\"2026-12-02T12:21:48Z\"";
    const LATE: &str = "\"2026-12-07T12:00:00.354717+00:00\"";
    const FABLE_WEEK: (BucketPeriod, BucketScope) =
        (BucketPeriod::Week, BucketScope::Model(ModelScope::Fable));

    // The use and the reset of each row, as JSON.
    type Rows = &'static [(&'static str, &'static str)];

    fn fable_entries(rows: Rows) -> Vec<String> {
        let names = ["\"Fable\"", "\"claude fable\""].into_iter().cycle();
        rows.iter()
            .zip(names)
            .map(|(&(used, reset), name)| swap_once(&model_entry(name, used), LATE, reset))
            .collect()
    }

    type Expected = (calibrate::WindowState, Option<u32>, Option<u64>);

    fn assert_one_fable_row(rows: Rows, (state, used_bp, resets_at): Expected) {
        let mut entries = fable_entries(rows);
        let (period, scope) = FABLE_WEEK;
        let expected = WindowObservation {
            period,
            scope,
            state,
            used_bp,
            resets_at,
        };
        for _ in 0..2 {
            let list = format!("[{}]", entries.join(","));
            let mut back = read_back(judged_with("model_scoped", &list)).expect("reads back");
            let rows = &mut back.pools[0].windows;
            rows.retain(|window| matches!(window.scope, BucketScope::Model(_)));
            assert_eq!(rows.as_slice(), std::slice::from_ref(&expected), "{list}");
            entries.reverse();
        }
    }

    #[test]
    fn rows_of_a_known_model_that_differ_are_one_row_with_the_highest_use_and_no_reset() {
        let late = Some(WEEK_RESET);
        let cases: [(Rows, u32, Option<u64>); 8] = [
            (&[("90", EARLY), ("85", LATE)], 9_000, None),
            (&[("90", LATE), ("85", LATE)], 9_000, None),
            (&[("100", EARLY), ("100", LATE)], 10_000, None),
            (&[("100", EARLY), ("100", "null")], 10_000, None),
            (&[("90", LATE), ("90", LATE)], 9_000, late),
            (&[("90", LATE), ("90.0", LATE)], 9_000, late),
            (&[("90", EARLY), ("85", LATE), ("40", "null")], 9_000, None),
            (&[("90", LATE), ("90", LATE), ("85", EARLY)], 9_000, None),
        ];
        for (rows, used_bp, resets_at) in cases {
            let expected = (calibrate::WindowState::Read, Some(used_bp), resets_at);
            assert_one_fable_row(rows, expected);
        }
    }

    #[test]
    fn a_readable_row_of_a_known_model_is_kept_over_an_unreadable_one() {
        use calibrate::WindowState::{Read, Unreadable};
        const OVER: (&str, &str) = ("100.5", LATE);
        const PASSED: (&str, &str) = ("100", "\"2026-12-02T12:20:48Z\"");
        let late = Some(WEEK_RESET);
        let cases: [(Rows, Expected); 4] = [
            (&[("100", LATE), OVER], (Read, Some(10_000), late)),
            (&[("85", LATE), PASSED], (Read, Some(8_500), late)),
            (
                &[OVER, ("85", LATE), ("90", EARLY)],
                (Read, Some(9_000), None),
            ),
            (&[OVER, PASSED], (Unreadable, None, None)),
        ];
        for (rows, expected) in cases {
            assert_one_fable_row(rows, expected);
        }
    }

    #[test]
    fn two_readings_of_a_model_listed_twice_never_mix_the_movement_of_two_limits() {
        const A: &str = LATE;
        const B: &str = "\"2026-12-07T12:01:00Z\"";
        let cases: [(&str, Rows, Rows, &[u32]); 5] = [
            (
                "A under both names",
                &[("40", A), ("40", A)],
                &[("60", A), ("60", A)],
                &[2_000],
            ),
            (
                "B overtakes A",
                &[("50", A), ("40", B)],
                &[("52", A), ("60", B)],
                &[],
            ),
            ("B appears", &[("50", A)], &[("52", A), ("60", B)], &[]),
            ("A goes", &[("50", A), ("40", B)], &[("60", B)], &[]),
            (
                "A and B start at zero",
                &[("0", A), ("0", B)],
                &[("5", A), ("20", B)],
                &[2_000],
            ),
        ];
        let pools = [PoolSpec {
            name: String::from("work"),
            agent: String::from("claude-code"),
            kind: PoolKind::SubscriptionWindow,
            profile: None,
            reserve_bp: 0,
            monthly_allowance_micros: None,
            monthly_spent_micros: None,
            usable: true,
            held: false,
        }];
        let ledger = LedgerView {
            closed: vec![ClosedGrantView {
                seq: 1,
                agent: String::from("claude-code"),
                pool_sha256: None,
                model: Name::of("claude-fable-5-2"),
                grant_at: FABLE_OPEN_RECEIVED + 10,
                closed_at: FABLE_OPEN_RECEIVED + 20,
                expected_micros: None,
                evidence: BurnEvidence::Complete(1_000_000),
                outcome: Outcome::Held,
            }],
            ..LedgerView::default()
        };
        for (case, first, second, expected) in cases {
            let mut calibrator = Calibrator::new();
            let mut poll = |rows: Rows, at: u64| {
                let list = format!("[{}]", fable_entries(rows).join(","));
                let mut back = read_back(judged_with("model_scoped", &list)).expect("reads back");
                back.asked_at = at;
                back.pools[0].received_at = Some(at);
                back.pools[0].as_of = Some(at);
                let capture = PollCapture {
                    windows: Some(back),
                };
                calibrator.ingest_poll(&capture, &ledger, &pools, at)
            };
            poll(first, FABLE_OPEN_RECEIVED);
            let calibration = poll(second, FABLE_OPEN_RECEIVED + 900).calibration;
            let bucket = calibration
                .buckets
                .iter()
                .find(|bucket| (bucket.key.period, bucket.key.scope) == FABLE_WEEK)
                .expect("the week of Fable has a bucket");
            let samples = bucket.sampler.samples.iter();
            let moved: Vec<u32> = samples.map(|sample| sample.moved_bp).collect();
            assert_eq!(moved, expected, "{case}");
        }
    }

    #[test]
    fn a_share_under_half_a_hundredth_prints_as_zero_and_the_document_reads_back() {
        for (share, prints, used_bp) in [
            ("1e-8", "0", 0),
            ("0.000001", "0", 0),
            ("0.0049", "0", 0),
            ("-0.0", "0", 0),
            ("0", "0", 0),
            ("0.005", "0.005", 1),
            ("0.01", "0.01", 1),
            ("25.25", "25.25", 2_525),
        ] {
            let own = window(share, "null");
            let list = format!("[{}]", model_entry("\"Fable\"", share));
            let places = [
                ("five_hour", &own),
                ("seven_day", &own),
                ("model_scoped", &list),
            ];
            for (index, (name, value)) in places.into_iter().enumerate() {
                let judged = judged_with(name, value);
                let ModelWindows::Read(listed) = &judged.model_windows else {
                    panic!("the model windows are not read: {judged:?}");
                };
                let states = [
                    &judged.windows.five_hour,
                    &judged.windows.week,
                    &listed[0].state,
                ];
                assert_eq!(printed(states[index]), prints, "{name} {share}");
                let back = read_back(judged).expect("the document reads back");
                let read = &back.pools[0].windows[index];
                assert_eq!(read.used_bp, Some(used_bp), "{name} {share}");
            }
        }
    }

    #[test]
    fn the_captured_answers_read_as_the_numbers_shape_md_recorded() {
        let open = answer(&fable_open());
        let judged = judge(&open, FABLE_OPEN_RECEIVED).expect("fable_open's answer is read");
        let fable = Window {
            period: WindowPeriod::Week,
            model: Model::Fable,
            state: read_at("37", Some(WEEK_RESET)),
        };
        let expected = Judged {
            as_of: 1_796_214_047,
            windows: Windows {
                five_hour: read_at("70", Some(1_796_220_600)),
                week: read_at("74", Some(WEEK_RESET)),
            },
            model_windows: ModelWindows::Read(vec![fable]),
        };
        assert_eq!(judged, expected);
        let ModelWindows::Read(listed) = &judged.model_windows else {
            panic!("fable_open's model windows are not read: {judged:?}");
        };
        let states = [
            &judged.windows.five_hour,
            &judged.windows.week,
            &listed[0].state,
        ];
        assert_eq!(states.map(printed), ["70", "74", "37"]);
        let full = answer(&fable_full());
        let judged = judge(&full, FABLE_FULL_RECEIVED).expect("fable_full's answer is read");
        let fable = Window {
            period: WindowPeriod::Week,
            model: Model::Fable,
            state: read_at("100", Some(1_796_461_199)),
        };
        let expected = Judged {
            as_of: 1_796_214_048,
            windows: Windows {
                five_hour: read_at("0", None),
                week: read_at("99", Some(1_796_461_199)),
            },
            model_windows: ModelWindows::Read(vec![fable]),
        };
        assert_eq!(judged, expected);
        let ModelWindows::Read(listed) = &judged.model_windows else {
            panic!("fable_full's model windows are not read: {judged:?}");
        };
        let states = [
            &judged.windows.five_hour,
            &judged.windows.week,
            &listed[0].state,
        ];
        assert_eq!(states.map(printed), ["0", "99", "100"]);
    }

    #[test]
    fn read_object_accepts_compact_and_pretty_printed_json_objects() {
        let compact_with_newline = "{\"status\":\"SUCCESS\",\"nested\":{\"a\":1}}\n";
        let compact_without_newline = "{\"status\":\"SUCCESS\",\"nested\":{\"a\":1}}";
        let pretty = "{\n  \"status\": \"SUCCESS\",\n  \"nested\": {\n    \"a\": 1\n  }\n}\n";
        let expected = read_object(compact_with_newline).expect("compact JSON with newline parses");
        assert_eq!(
            expected.get("status").and_then(Value::as_str),
            Some("SUCCESS")
        );
        assert_eq!(
            expected
                .get("nested")
                .and_then(|nested| nested.get("a"))
                .and_then(Value::as_u64),
            Some(1)
        );
        assert_eq!(read_object(compact_without_newline), Ok(expected.clone()));
        assert_eq!(read_object(pretty), Ok(expected));
    }

    #[test]
    fn read_object_rejects_empty_non_object_roots_and_trailing_tokens() {
        let unrecognised = Err(Reason::CliAnswerUnrecognised);
        for input in [
            "",
            "   \n",
            "not json",
            "[1]",
            "\"text\"",
            "7",
            "true",
            "null",
            "{} {}",
            "{\"a\":1}x",
            "{\"a\":1}\n{\"b\":2}\n",
        ] {
            assert_eq!(read_object(input), unrecognised, "{input:?}");
        }
    }

    #[test]
    fn read_object_rejects_replacement_character_duplicate_keys_and_unrepresentable_numbers() {
        let unrecognised = Err(Reason::CliAnswerUnrecognised);
        for input in [
            "{\"status\":\"a\u{fffd}b\"}\n",
            "{\"a\":1,\"a\":2}",
            "{\"outer\":{\"inner\":1,\"inner\":2}}\n",
            "{\"items\":[{\"id\":1,\"id\":2}]}",
            "{\"big\":1e400}",
            "{\"neg\":-1e400}",
            "{\"nested\":{\"items\":[1e400]}}\n",
            "{\"nested\":{\"items\":[-1e400]}}\n",
        ] {
            assert_eq!(read_object(input), unrecognised, "{input:?}");
        }
    }
}
