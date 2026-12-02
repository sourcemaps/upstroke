#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the judge has no caller until the window reader starts the CLI"
    )
)]
#![cfg_attr(
    test,
    allow(
        dead_code,
        reason = "no test calls the judge until its test tasks land"
    )
)]
#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::fmt;

use serde::de::{Deserialize, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};

use super::Reason;

pub(crate) const REQUEST_ID: &str = "usage-only";
pub(crate) const MAX_ANSWER_AGE: u64 = 120;
pub(crate) const MAX_ANSWER_LEAD: u64 = 300;
pub(crate) const MAX_MODEL_WINDOWS: usize = 16;
pub(crate) const TIMES_FROM: u64 = 1_577_836_800;
pub(crate) const TIMES_BEFORE: u64 = 4_102_444_800;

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

fn read_lines(stdout: &str) -> Result<Vec<Map<String, Value>>, Reason> {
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
