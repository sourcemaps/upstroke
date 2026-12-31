use std::fmt;

use serde::de::{DeserializeOwned, Deserializer, Error as _, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::Value;

fn unclaimed(input: &Value, echo: &Value, at: &str, found: &mut Vec<String>) {
    match (input, echo) {
        (Value::Object(supplied), Value::Object(claimed)) => {
            for (key, value) in supplied {
                let path = if at.is_empty() {
                    key.clone()
                } else {
                    format!("{at}.{key}")
                };
                match claimed.get(key) {
                    Some(mirror) => unclaimed(value, mirror, &path, found),
                    None => found.push(path),
                }
            }
        }
        (Value::Array(supplied), Value::Array(claimed)) => {
            for (index, (value, mirror)) in supplied.iter().zip(claimed).enumerate() {
                unclaimed(value, mirror, &format!("{at}[{index}]"), found);
            }
        }
        _ => {}
    }
}

fn checked<E, T>(input: Value) -> Result<T, E>
where
    E: serde::de::Error,
    T: DeserializeOwned + Serialize,
{
    let record: T = serde_json::from_value(input.clone()).map_err(E::custom)?;
    let echo = serde_json::to_value(&record).map_err(E::custom)?;
    let mut found = Vec::new();
    unclaimed(&input, &echo, "", &mut found);
    match found.first() {
        Some(path) => Err(E::custom(format!(
            "unknown field `{path}` in a record embedded in a schema-4 transaction payload"
        ))),
        None => Ok(record),
    }
}

pub(crate) fn field<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Serialize,
{
    checked(Value::deserialize(deserializer)?)
}

pub(crate) fn boxed<'de, D, T>(deserializer: D) -> Result<Box<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Serialize,
{
    checked(Value::deserialize(deserializer)?).map(Box::new)
}

pub(crate) fn list<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Serialize,
{
    checked(Value::deserialize(deserializer)?)
}

pub(crate) fn optional<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Serialize,
{
    checked(Value::deserialize(deserializer)?)
}

pub(crate) fn required<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::deserialize(deserializer)
}

/// A field a later record always carries and an earlier one may lack: absent it is `None`
/// (through `#[serde(default)]`), and present it must be a value, never `null`.
pub(crate) fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

/// Reads one line of a schema-4 log and refuses it when it is not in the form this program
/// writes: a value of another shape or spelling, or a key written twice in one object. It judges
/// the form, never the content. A key only one side has, the typed reader has already judged; a
/// private key of serde_json is refused there, because with the `raw_value` feature that reader
/// takes the key's text for the value itself.
pub(crate) fn line<T>(text: &str) -> Result<T, serde_json::Error>
where
    T: DeserializeOwned + Serialize,
{
    let event: T = serde_json::from_str(text)?;
    let read = keys_once(&serde_json::to_string(&keys_once(text)?)?)?;
    let written = keys_once(&serde_json::to_string(&event)?)?;
    match rewritten(&read, &written, "") {
        Some(path) => Err(serde_json::Error::custom(format!(
            "`{path}` is not in the form this program writes"
        ))),
        None => Ok(event),
    }
}

/// The value a line holds, for a text that has parsed before: a repeated key is all that is left to
/// refuse. The line and what its event is written as are both read here, so a serde_json feature
/// that hands over a number or a key in another way does so on both sides. The line is written and
/// read once more first, because each reading can move a small amount by its last digit.
fn keys_once(text: &str) -> Result<Value, serde_json::Error> {
    serde_json::from_str(text)
        .map(|Unrepeated(value)| value)
        .map_err(|_| serde_json::Error::custom("a key is written twice in one object"))
}

/// The first place where a line holds something other than what its event is written as.
fn rewritten(read: &Value, written: &Value, at: &str) -> Option<String> {
    match (read, written) {
        (Value::Object(read), Value::Object(written)) => read.iter().find_map(|(key, value)| {
            let path = if at.is_empty() {
                key.clone()
            } else {
                format!("{at}.{key}")
            };
            match written.get(key) {
                Some(mirror) => rewritten(value, mirror, &path),
                None => key.starts_with("$serde_json::private::").then_some(path),
            }
        }),
        (Value::Array(read), Value::Array(written)) if read.len() == written.len() => read
            .iter()
            .zip(written)
            .enumerate()
            .find_map(|(index, (value, mirror))| {
                rewritten(value, mirror, &format!("{at}[{index}]"))
            }),
        _ => (read != written).then(|| at.to_owned()),
    }
}

/// A JSON value whose objects hold every key once. `Value`'s own reader keeps the last of two equal
/// keys, and with serde_json's `raw_value` feature it takes one private key for something else.
struct Unrepeated(Value);

impl<'de> Deserialize<'de> for Unrepeated {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(UnrepeatedVisitor)
    }
}

struct UnrepeatedVisitor;

impl<'de> Visitor<'de> for UnrepeatedVisitor {
    type Value = Unrepeated;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_unit<E>(self) -> Result<Unrepeated, E> {
        Ok(Unrepeated(Value::Null))
    }

    fn visit_bool<E>(self, value: bool) -> Result<Unrepeated, E> {
        Ok(Unrepeated(value.into()))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Unrepeated, E> {
        Ok(Unrepeated(value.into()))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Unrepeated, E> {
        Ok(Unrepeated(value.into()))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Unrepeated, E> {
        Ok(Unrepeated(value.into()))
    }

    fn visit_str<E>(self, value: &str) -> Result<Unrepeated, E> {
        Ok(Unrepeated(value.into()))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Unrepeated, A::Error> {
        let mut list = Vec::new();
        while let Some(Unrepeated(item)) = items.next_element()? {
            list.push(item);
        }
        Ok(Unrepeated(list.into()))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<Unrepeated, A::Error> {
        let mut object = serde_json::Map::new();
        while let Some((key, Unrepeated(value))) = entries.next_entry::<String, _>()? {
            if object.insert(key, value).is_some() {
                return Err(A::Error::custom("a repeated key"));
            }
        }
        Ok(Unrepeated(object.into()))
    }
}
