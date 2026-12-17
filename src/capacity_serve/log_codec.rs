//! Pure, strict `log_version: 1` JSONL codec for `upstroke capacity serve`
//! decision records (DESIGN.md §13, §27).

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::fmt;
use std::marker::PhantomData;

use serde::Deserialize;
use serde::de::value::MapAccessDeserializer;
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};
use thiserror::Error;

use crate::capacity::handler::Record;
use crate::capacity::protocol::{
    self, Refusal, Time, parse_answer, parse_close, parse_close_answer, parse_request,
};
use crate::capacity::usage::unix_from_rfc3339;
use crate::util::rfc3339_utc;

#[cfg_attr(not(any(unix, test)), allow(dead_code))]
pub(super) const LOG_VERSION: u32 = 1;

#[cfg_attr(not(any(unix, test)), allow(dead_code))]
pub(super) const MAX_LOG_LINE_BYTES: usize = 2 * protocol::MAX_LINE_BYTES + 4_096;

/// Structured decoding error for a `capacity serve` JSONL log.
/// Never carries raw refused input bytes.
#[cfg_attr(not(any(unix, test)), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(super) enum LogCodecError {
    #[error("capacity serve log line is empty")]
    EmptyLine,
    #[error("capacity serve log line exceeds {MAX_LOG_LINE_BYTES} bytes")]
    LineTooLong,
    #[error("capacity serve log line is not valid UTF-8")]
    InvalidUtf8,
    #[error("capacity serve log line contains a CR or LF byte")]
    UnexpectedControlByte,
    #[error("capacity serve log line is not a valid strict JSON object")]
    InvalidJson,
    #[error("capacity serve log line has unsupported log_version {found}; expected {LOG_VERSION}")]
    UnsupportedLogVersion { found: u32 },
    #[error("capacity serve log line has an unknown record kind")]
    UnknownKind,
    #[error("capacity serve log line does not match the schema for its record kind")]
    MalformedRecord,
    #[error("capacity serve log line contains an invalid protocol message: {0}")]
    InvalidProtocolMessage(#[from] Refusal),
    #[error("capacity serve log ends without a trailing line feed")]
    UnterminatedLine,
    #[error("capacity serve log line {line}: {source}")]
    AtLine {
        line: usize,
        #[source]
        source: Box<Self>,
    },
}

/// Encodes one [`Record`] as a single printable-ASCII JSON line with no trailing
/// LF, zero CR/LF bytes, and zero raw refused input bytes.
// Wired into the accept loop in Task 2.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn encode_record(record: &Record) -> String {
    match record {
        Record::Asked { request, answer } => format!(
            r#"{{"log_version":{LOG_VERSION},"kind":"asked","request":{},"answer":{}}}"#,
            request.render(),
            answer.render(),
        ),
        Record::Closed { close, answer } => format!(
            r#"{{"log_version":{LOG_VERSION},"kind":"closed","close":{},"answer":{}}}"#,
            close.render(),
            answer.render(),
        ),
        Record::Refused { refusal, at } => {
            let code = refusal.reason();
            let found = match refusal {
                Refusal::UnsupportedVersion { found } => found.to_string(),
                Refusal::LineTooLong
                | Refusal::Unreadable
                | Refusal::UnknownType
                | Refusal::Malformed => String::from("null"),
            };
            let at_text = rfc3339_utc(at.unix_seconds());
            format!(
                r#"{{"log_version":{LOG_VERSION},"kind":"refused","refusal":"{}","found":{found},"at":"{at_text}","answer":{}}}"#,
                code.as_str(),
                record.line(),
            )
        }
    }
}

/// Decodes one complete `log_version: 1` JSONL line (without trailing LF).
///
/// # Errors
///
/// Returns [`LogCodecError`] if the line is empty, overlong, non-UTF-8, contains
/// CR/LF, is not strict duplicate-free JSON, carries an unsupported version or
/// unknown kind, or fails protocol validation.
#[cfg_attr(not(any(unix, test)), allow(dead_code))]
pub(super) fn decode_record(line: &[u8]) -> Result<Record, LogCodecError> {
    if line.is_empty() {
        return Err(LogCodecError::EmptyLine);
    }
    if line.len() > MAX_LOG_LINE_BYTES {
        return Err(LogCodecError::LineTooLong);
    }
    if line.contains(&b'\r') || line.contains(&b'\n') {
        return Err(LogCodecError::UnexpectedControlByte);
    }
    let text = std::str::from_utf8(line).map_err(|_| LogCodecError::InvalidUtf8)?;
    let opening = line.iter().find(|&&byte| byte != b' ' && byte != b'\t');
    if opening != Some(&b'{') {
        return Err(LogCodecError::InvalidJson);
    }
    let Object(raw) = serde_json::from_str::<Object<RawLogRecord>>(text)
        .map_err(|_| LogCodecError::InvalidJson)?;
    if raw.log_version != LOG_VERSION {
        return Err(LogCodecError::UnsupportedLogVersion {
            found: raw.log_version,
        });
    }
    match raw.kind.as_str() {
        "asked" => decode_asked(raw),
        "closed" => decode_closed(raw),
        "refused" => decode_refused(raw),
        _ => Err(LogCodecError::UnknownKind),
    }
}

/// Decodes a sequence of LF-terminated `log_version: 1` JSONL lines.
///
/// # Errors
///
/// Returns [`LogCodecError`] if `bytes` is non-empty without a trailing LF or if
/// any line fails [`decode_record`].
#[cfg_attr(not(any(unix, test)), allow(dead_code))]
pub(super) fn decode_log_lines(bytes: &[u8]) -> Result<Vec<Record>, LogCodecError> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let Some(body) = bytes.strip_suffix(b"\n") else {
        return Err(LogCodecError::UnterminatedLine);
    };
    let mut records = Vec::new();
    for (index, line) in body.split(|&byte| byte == b'\n').enumerate() {
        let record = decode_record(line).map_err(|source| LogCodecError::AtLine {
            line: index + 1,
            source: Box::new(source),
        })?;
        records.push(record);
    }
    Ok(records)
}

#[cfg_attr(not(any(unix, test)), allow(dead_code))]
fn decode_asked(raw: RawLogRecord) -> Result<Record, LogCodecError> {
    let (
        Presence::Present(request_json),
        Presence::Absent,
        Presence::Absent,
        Presence::Absent,
        Presence::Absent,
    ) = (raw.request, raw.close, raw.refusal, raw.found, raw.at)
    else {
        return Err(LogCodecError::MalformedRecord);
    };
    let request_bytes = encode_nested_object(&request_json)?;
    let answer_bytes = encode_nested_object(&raw.answer)?;
    let request = parse_request(&request_bytes)?;
    let answer = parse_answer(&answer_bytes)?;
    Ok(Record::Asked { request, answer })
}

#[cfg_attr(not(any(unix, test)), allow(dead_code))]
fn decode_closed(raw: RawLogRecord) -> Result<Record, LogCodecError> {
    let (
        Presence::Absent,
        Presence::Present(close_json),
        Presence::Absent,
        Presence::Absent,
        Presence::Absent,
    ) = (raw.request, raw.close, raw.refusal, raw.found, raw.at)
    else {
        return Err(LogCodecError::MalformedRecord);
    };
    let close_bytes = encode_nested_object(&close_json)?;
    let answer_bytes = encode_nested_object(&raw.answer)?;
    let close = parse_close(&close_bytes)?;
    let answer = parse_close_answer(&answer_bytes)?;
    Ok(Record::Closed { close, answer })
}

#[cfg_attr(not(any(unix, test)), allow(dead_code))]
fn decode_refused(raw: RawLogRecord) -> Result<Record, LogCodecError> {
    let (
        Presence::Absent,
        Presence::Absent,
        Presence::Present(code),
        Presence::Present(found),
        Presence::Present(at_text),
    ) = (raw.request, raw.close, raw.refusal, raw.found, raw.at)
    else {
        return Err(LogCodecError::MalformedRecord);
    };
    let refusal = match (code.as_str(), found) {
        ("line-too-long", None) => Refusal::LineTooLong,
        ("unreadable", None) => Refusal::Unreadable,
        ("unsupported-version", Some(version)) if version != protocol::VERSION => {
            Refusal::UnsupportedVersion { found: version }
        }
        ("unknown-type", None) => Refusal::UnknownType,
        ("malformed", None) => Refusal::Malformed,
        _ => return Err(LogCodecError::MalformedRecord),
    };
    let at = unix_from_rfc3339(&at_text)
        .and_then(Time::from_unix)
        .filter(|parsed| rfc3339_utc(parsed.unix_seconds()) == at_text)
        .ok_or(LogCodecError::MalformedRecord)?;
    let answer_bytes = encode_nested_object(&raw.answer)?;
    let answer = parse_answer(&answer_bytes)?;
    let record = Record::Refused { refusal, at };
    if answer.render() != record.line() {
        return Err(LogCodecError::MalformedRecord);
    }
    Ok(record)
}

#[cfg_attr(not(any(unix, test)), allow(dead_code))]
fn encode_nested_object(value: &StrictJson) -> Result<Vec<u8>, LogCodecError> {
    if !matches!(value.0, Value::Object(_)) {
        return Err(LogCodecError::MalformedRecord);
    }
    serde_json::to_vec(&value.0).map_err(|_| LogCodecError::InvalidJson)
}

#[derive(Default)]
enum Presence<T> {
    #[default]
    Absent,
    Present(T),
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Presence<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        T::deserialize(deserializer).map(Self::Present)
    }
}

/// Outer log record envelope. `#[serde(deny_unknown_fields)]` rejects unknown
/// and duplicate outer keys while [`StrictJson`] rejects duplicate nested keys
/// at every depth.
#[cfg_attr(not(any(unix, test)), allow(dead_code))]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLogRecord {
    log_version: u32,
    kind: String,
    #[serde(default)]
    request: Presence<StrictJson>,
    #[serde(default)]
    close: Presence<StrictJson>,
    #[serde(default)]
    refusal: Presence<String>,
    #[serde(default)]
    found: Presence<Option<u32>>,
    #[serde(default)]
    at: Presence<String>,
    answer: StrictJson,
}

/// Ensures deserialization from a JSON object only, never a positional array.
struct Object<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer
            .deserialize_map(ObjectVisitor::<T>(PhantomData))
            .map(Self)
    }
}

struct ObjectVisitor<T>(PhantomData<T>);

impl<'de, T: Deserialize<'de>> Visitor<'de> for ObjectVisitor<T> {
    type Value = T;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON object")
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
        T::deserialize(MapAccessDeserializer::new(map))
    }
}

/// Duplicate-key-rejecting JSON value deserializer, mirroring
/// `src/tracker/windows/claude.rs`.
struct StrictJson(Value);

struct StrictJsonVisitor;

impl<'de> Deserialize<'de> for StrictJson {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(StrictJsonVisitor)
    }
}

impl<'de> Visitor<'de> for StrictJsonVisitor {
    type Value = StrictJson;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a strict JSON value")
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Self::Value, E> {
        Ok(StrictJson(Value::Bool(value)))
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Self::Value, E> {
        Ok(StrictJson(Value::Number(Number::from(value))))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Self::Value, E> {
        Ok(StrictJson(Value::Number(Number::from(value))))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Self::Value, E> {
        match Number::from_f64(value) {
            Some(number) => Ok(StrictJson(Value::Number(number))),
            None => Err(E::custom("a number no float holds")),
        }
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
        Ok(StrictJson(Value::String(String::from(value))))
    }

    fn visit_string<E: de::Error>(self, value: String) -> Result<Self::Value, E> {
        Ok(StrictJson(Value::String(value)))
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(StrictJson(Value::Null))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut values = Vec::new();
        while let Some(StrictJson(value)) = seq.next_element::<StrictJson>()? {
            values.push(value);
        }
        Ok(StrictJson(Value::Array(values)))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut members = Map::new();
        while let Some(name) = map.next_key::<String>()? {
            let StrictJson(value) = map.next_value::<StrictJson>()?;
            if members.insert(name, value).is_some() {
                return Err(de::Error::custom("a member name repeated"));
            }
        }
        Ok(StrictJson(Value::Object(members)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capacity::handler::Ledger;
    use crate::capacity::protocol::{
        Answer, Binding, Candidate, Candidates, Close, CloseAnswer, CloseDeny, Closed, Deny, Grant,
        Name, Outcome, Profile, Request, Token, TokenCount, TokenUsage, UsdMicros, Wait,
    };

    fn tok(text: &str) -> Token {
        Token::new(text).expect("valid token")
    }

    fn ts(unix: u64) -> Time {
        Time::from_unix(unix).expect("valid time")
    }

    fn sample_multi_candidate_request() -> Request {
        let candidates = Candidates::new(vec![
            Candidate {
                agent: tok("claude-code"),
                model: Name::of("claude-opus-5-5"),
            },
            Candidate {
                agent: tok("antigravity"),
                model: Name::of("claude-opus-5-5"),
            },
        ])
        .expect("valid candidates");
        Request::new(
            tok("run-01m9:implement"),
            tok("implement"),
            candidates,
            UsdMicros::new(2_500_000),
            None,
        )
        .expect("valid multi-candidate request")
    }

    fn sample_session_request() -> Request {
        let candidates = Candidates::new(vec![Candidate {
            agent: tok("codex"),
            model: Name::of("gpt-5-codex"),
        }])
        .expect("valid single candidate");
        Request::new(
            tok("run-01m9:resume"),
            tok("implement"),
            candidates,
            None,
            Some(Name::of("sess-\u{00dc}NI-0042")),
        )
        .expect("valid session request")
    }

    #[test]
    fn roundtrip_path_b_asked_closed_and_refused_records() {
        let t0 = ts(1_796_704_200); // 2026-12-08T04:30:00Z
        let t1 = ts(1_796_720_400); // 2026-12-08T09:00:00Z
        let long_pool = "p".repeat(protocol::MAX_NAME_TEXT_BYTES + 16);

        let multi_req = sample_multi_candidate_request();
        let session_req = sample_session_request();

        let asked_grant_bound = Record::Asked {
            request: multi_req.clone(),
            answer: Answer::Grant(Grant {
                work: tok("run-01m9:implement"),
                grant: tok("g-0001"),
                agent: tok("claude-code"),
                binding: Some(Binding {
                    pool: Name::of(&long_pool),
                    profile: Some(Profile::new("/home/op/.claude-work").expect("profile")),
                }),
                at: t0,
                as_of: None,
            }),
        };

        let asked_grant_unbound = Record::Asked {
            request: multi_req.clone(),
            answer: Answer::Grant(Grant {
                work: tok("run-01m9:implement"),
                grant: tok("g-0002"),
                agent: tok("antigravity"),
                binding: None,
                at: t0,
                as_of: Some(t0),
            }),
        };

        let asked_wait = Record::Asked {
            request: multi_req,
            answer: Answer::Wait(Wait {
                work: tok("run-01m9:implement"),
                until: t1,
                reason: tok("pools-busy"),
                at: t0,
                as_of: None,
            }),
        };

        let asked_deny_mismatch = Record::Asked {
            request: session_req,
            answer: Answer::Deny(Deny {
                work: Some(tok("run-01m9:resume")),
                reason: tok("session-agent-mismatch"),
                at: t0,
                as_of: None,
            }),
        };

        let tokens = TokenUsage::new(
            TokenCount::new(42_000),
            TokenCount::new(8_500),
            TokenCount::new(12_000),
            TokenCount::new(310_000),
            TokenCount::new(1_200),
        )
        .expect("valid token usage");

        let close_limited = Close::new(
            tok("g-0001"),
            Outcome::Limited {
                resets_at: Some(t1),
            },
            UsdMicros::new(2_193_900),
            Some(tokens),
            Some(Name::of("sess-\u{00dc}NI-0042")),
        )
        .expect("valid limited close");

        let closed_ok = Record::Closed {
            close: close_limited.clone(),
            answer: CloseAnswer::Closed(Closed {
                grant: tok("g-0001"),
                at: t0,
            }),
        };

        let closed_deny = Record::Closed {
            close: close_limited,
            answer: CloseAnswer::Deny(CloseDeny {
                reason: tok("unknown-grant"),
                at: t0,
                as_of: None,
            }),
        };

        let refused_records = [
            Record::Refused {
                refusal: Refusal::LineTooLong,
                at: t0,
            },
            Record::Refused {
                refusal: Refusal::Unreadable,
                at: t0,
            },
            Record::Refused {
                refusal: Refusal::UnsupportedVersion { found: 2 },
                at: t0,
            },
            Record::Refused {
                refusal: Refusal::UnknownType,
                at: t0,
            },
            Record::Refused {
                refusal: Refusal::Malformed,
                at: t0,
            },
        ];

        let mut all = vec![
            asked_grant_bound,
            asked_grant_unbound,
            asked_wait,
            asked_deny_mismatch,
            closed_ok,
            closed_deny,
        ];
        all.extend(refused_records);

        let mut log_bytes = Vec::new();
        for record in &all {
            let encoded = encode_record(record);
            assert!(
                !encoded.contains('\n') && !encoded.contains('\r'),
                "encoded line must contain zero CR/LF: {encoded}"
            );
            assert!(
                encoded.bytes().all(|byte| (0x20..=0x7E).contains(&byte)),
                "encoded line must be printable ASCII: {encoded}"
            );
            if let Record::Refused { refusal, .. } = record {
                match refusal {
                    Refusal::UnsupportedVersion { found } => {
                        assert!(
                            encoded.contains(&format!("\"found\":{found},")),
                            "unsupported-version must encode numeric found: {encoded}"
                        );
                    }
                    _ => {
                        assert!(
                            encoded.contains("\"found\":null,"),
                            "non-version refusals must encode null found: {encoded}"
                        );
                    }
                }
            }
            let decoded = decode_record(encoded.as_bytes()).expect("record roundtrips");
            assert_eq!(decoded, *record);
            log_bytes.extend_from_slice(encoded.as_bytes());
            log_bytes.push(b'\n');
        }

        let batch = decode_log_lines(&log_bytes).expect("batch log decodes");
        assert_eq!(batch, all);
        assert!(decode_log_lines(b"").expect("empty log decodes").is_empty());
    }

    #[test]
    fn decoder_rejects_duplicate_keys_unknown_fields_wrong_version_bad_refused_and_never_logs_raw_bytes()
     {
        let t0 = ts(1_796_704_200);
        let req = sample_multi_candidate_request();
        let valid_asked = encode_record(&Record::Asked {
            request: req.clone(),
            answer: Answer::Grant(Grant {
                work: tok("run-01m9:implement"),
                grant: tok("g-0001"),
                agent: tok("claude-code"),
                binding: None,
                at: t0,
                as_of: None,
            }),
        });
        let valid_refused = encode_record(&Record::Refused {
            refusal: Refusal::UnsupportedVersion { found: 2 },
            at: t0,
        });

        // Duplicate outer key
        let dup_outer = valid_asked.replacen(
            r#""log_version":1,"#,
            r#""log_version":1,"log_version":1,"#,
            1,
        );
        assert!(decode_record(dup_outer.as_bytes()).is_err());

        // Duplicate nested key inside request
        let dup_nested_req = valid_asked.replacen(
            r#""work":"run-01m9:implement","#,
            r#""work":"run-01m9:implement","work":"run-01m9:implement","#,
            1,
        );
        assert!(decode_record(dup_nested_req.as_bytes()).is_err());

        // Duplicate nested key inside candidates[0]
        let dup_nested_cand = valid_asked.replacen(
            r#""agent":"claude-code","#,
            r#""agent":"claude-code","agent":"claude-code","#,
            1,
        );
        assert!(decode_record(dup_nested_cand.as_bytes()).is_err());

        // Duplicate nested key inside answer
        let dup_nested_ans = valid_asked.replacen(
            r#""grant":"g-0001","#,
            r#""grant":"g-0001","grant":"g-0001","#,
            1,
        );
        assert!(decode_record(dup_nested_ans.as_bytes()).is_err());

        // Unknown outer field
        let unknown_outer =
            valid_asked.replacen(r#""log_version":1,"#, r#""log_version":1,"extra":true,"#, 1);
        assert!(decode_record(unknown_outer.as_bytes()).is_err());

        // Cross-kind extra field (`found: null` on asked)
        let cross_kind =
            valid_asked.replacen(r#""kind":"asked","#, r#""kind":"asked","found":null,"#, 1);
        assert!(decode_record(cross_kind.as_bytes()).is_err());

        // Wrong log_version
        let wrong_version = valid_asked.replacen(r#""log_version":1,"#, r#""log_version":2,"#, 1);
        assert_eq!(
            decode_record(wrong_version.as_bytes()),
            Err(LogCodecError::UnsupportedLogVersion { found: 2 })
        );

        // Unknown kind
        let unknown_kind = valid_asked.replacen(r#""kind":"asked","#, r#""kind":"ping","#, 1);
        assert_eq!(
            decode_record(unknown_kind.as_bytes()),
            Err(LogCodecError::UnknownKind)
        );

        // Positional JSON array rejected
        assert_eq!(
            decode_record(b"[1,\"asked\",{},{}]"),
            Err(LogCodecError::InvalidJson)
        );

        // Bad refused: unsupported-version with found == protocol::VERSION (1)
        let bad_refused_v1 = valid_refused.replacen(r#""found":2,"#, r#""found":1,"#, 1);
        assert_eq!(
            decode_record(bad_refused_v1.as_bytes()),
            Err(LogCodecError::MalformedRecord)
        );

        // Bad refused: unsupported-version with found == null
        let bad_refused_null = valid_refused.replacen(r#""found":2,"#, r#""found":null,"#, 1);
        assert_eq!(
            decode_record(bad_refused_null.as_bytes()),
            Err(LogCodecError::MalformedRecord)
        );

        // Bad refused: non-version refusal carrying numeric found
        let malformed_refused = encode_record(&Record::Refused {
            refusal: Refusal::Malformed,
            at: t0,
        });
        let bad_refused_extra_found =
            malformed_refused.replacen(r#""found":null,"#, r#""found":2,"#, 1);
        assert_eq!(
            decode_record(bad_refused_extra_found.as_bytes()),
            Err(LogCodecError::MalformedRecord)
        );

        // Bad refused: missing found key
        let bad_refused_missing_found = malformed_refused.replacen(r#""found":null,"#, "", 1);
        assert_eq!(
            decode_record(bad_refused_missing_found.as_bytes()),
            Err(LogCodecError::MalformedRecord)
        );

        // Bad refused: synthesized answer mismatch (reason changed)
        let bad_refused_answer =
            malformed_refused.replacen(r#""reason":"malformed""#, r#""reason":"unreadable""#, 1);
        assert_eq!(
            decode_record(bad_refused_answer.as_bytes()),
            Err(LogCodecError::MalformedRecord)
        );

        // Overlong line
        let overlong = vec![b'a'; MAX_LOG_LINE_BYTES + 1];
        assert_eq!(decode_record(&overlong), Err(LogCodecError::LineTooLong));

        // CR and LF bytes inside single line
        let with_cr = format!("{valid_asked}\r");
        assert_eq!(
            decode_record(with_cr.as_bytes()),
            Err(LogCodecError::UnexpectedControlByte)
        );
        let with_lf = format!("{valid_asked}\n");
        assert_eq!(
            decode_record(with_lf.as_bytes()),
            Err(LogCodecError::UnexpectedControlByte)
        );

        // Empty line & invalid UTF-8
        assert_eq!(decode_record(b""), Err(LogCodecError::EmptyLine));
        assert_eq!(decode_record(b"\xff\xfe"), Err(LogCodecError::InvalidUtf8));
        assert!(decode_log_lines(b"\n").is_err());
        assert!(decode_log_lines(format!("{valid_asked}\n\n").as_bytes()).is_err());

        // Trailing garbage on line and unterminated trailing bytes in batch
        let trailing = format!("{valid_asked} garbage");
        assert_eq!(
            decode_record(trailing.as_bytes()),
            Err(LogCodecError::InvalidJson)
        );
        let unterminated = format!("{valid_asked}\n{{\"partial\":1");
        assert_eq!(
            decode_log_lines(unterminated.as_bytes()),
            Err(LogCodecError::UnterminatedLine)
        );

        // Refused records and decode errors never echo raw refused input bytes
        let secret = "SECRET_RAW_PAYLOAD_DO_NOT_LEAK_9f8e7d";
        let ledger = Ledger::new();
        let hostile_input = format!(r#"{{"protocol":1,"type":"request","secret":"{secret}"}}"#);
        let refused_record = ledger.decide(hostile_input.as_bytes(), t0, &[]);
        let encoded_refusal = encode_record(&refused_record);
        assert!(
            !encoded_refusal.contains(secret),
            "encoded refusal leaked raw input bytes: {encoded_refusal}"
        );
        let bad_log_line = format!(r#"{{"log_version":1,"kind":"{secret}","answer":{{}}}}"#);
        let decode_err = decode_record(bad_log_line.as_bytes())
            .expect_err("unknown kind carrying secret must fail");
        assert!(
            !decode_err.to_string().contains(secret),
            "decode error leaked raw input bytes: {decode_err}"
        );
    }
}
