use serde::de::{DeserializeOwned, Deserializer};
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
