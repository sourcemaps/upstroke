use serde::de::{DeserializeOwned, Deserializer, Error as _};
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
/// the form, never the content. A key only one side has, the typed reader has already judged.
pub(crate) fn line<T>(text: &str) -> Result<T, serde_json::Error>
where
    T: DeserializeOwned + Serialize,
{
    let event: T = serde_json::from_str(text)?;
    let read: Value = serde_json::from_str(text)?;
    if keys_written(text) != keys_kept(&read) {
        return Err(serde_json::Error::custom(
            "a key is written twice in one object",
        ));
    }
    match rewritten(&read, &serde_json::to_value(&event)?, "") {
        Some(path) => Err(serde_json::Error::custom(format!(
            "`{path}` is not in the form this program writes"
        ))),
        None => Ok(event),
    }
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
            rewritten(value, written.get(key)?, &path)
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

/// The keys in a text that has parsed as JSON: its colons outside strings.
fn keys_written(text: &str) -> usize {
    let (mut keys, mut quoted, mut escaped) = (0, false, false);
    for byte in text.bytes() {
        match byte {
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b'"' => quoted = !quoted,
            b':' if !quoted => keys += 1,
            _ => {}
        }
    }
    keys
}

fn keys_kept(value: &Value) -> usize {
    match value {
        Value::Object(object) => object.len() + object.values().map(keys_kept).sum::<usize>(),
        Value::Array(list) => list.iter().map(keys_kept).sum(),
        _ => 0,
    }
}
