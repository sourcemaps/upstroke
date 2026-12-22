#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

/// The record's bytes as numbered lines, PR355's framing under this record's marker: a
/// `BEGIN` summary, one line of [`CAPABILITY_CHUNK`] bytes in lowercase hex per chunk, and an
/// `END` summary repeating the `BEGIN` one. The summary is the tag (the digest's first
/// sixteen characters, which every chunk line repeats), the chunk count, the byte count and
/// the whole record's SHA-256.
pub(super) fn capability_frame(record: &[u8]) -> String {
    let digest = capability_sha256(record);
    let tag = &digest[..16];
    let chunks: Vec<&[u8]> = record.chunks(CAPABILITY_CHUNK).collect();
    let summary = format!("{tag} {} {} {digest}", chunks.len(), record.len());
    let mut lines = vec![format!(
        "{CAPABILITY_MARKER} {CAPABILITY_FRAMING} BEGIN {summary}"
    )];
    lines.extend(chunks.iter().enumerate().map(|(index, chunk)| {
        format!(
            "{CAPABILITY_MARKER} {CAPABILITY_FRAMING} {tag} {} {}",
            index + 1,
            capability_hex(chunk)
        )
    }));
    lines.push(format!(
        "{CAPABILITY_MARKER} {CAPABILITY_FRAMING} END {summary}"
    ));
    lines.join("\n") + "\n"
}

/// Why the decoder refused: fixed text with counts and indices, never the record's bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CapabilityRefusal(pub(super) String);

pub(super) fn capability_refused<T>(why: impl Into<String>) -> Result<T, CapabilityRefusal> {
    Err(CapabilityRefusal(why.into()))
}

pub(super) fn capability_require(ok: bool, what: &str) -> Result<(), CapabilityRefusal> {
    if ok {
        Ok(())
    } else {
        capability_refused(format!("{what} is not what the protocol fixes"))
    }
}

pub(super) fn capability_count(text: &str) -> Option<usize> {
    let decimal = !text.is_empty()
        && text.len() <= 12
        && text.bytes().all(|b| b.is_ascii_digit())
        && (text == "0" || !text.starts_with('0'));
    if !decimal {
        return None;
    }
    text.parse().ok()
}

pub(super) fn capability_unhex(hex: &str) -> Option<Vec<u8>> {
    let digit = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    if hex.len() % 2 == 1 {
        return None;
    }
    hex.as_bytes()
        .chunks(2)
        .map(|pair| Some((digit(pair[0])? << 4) | digit(pair[1])?))
        .collect()
}

/// The decode procedure: the stream's frame lines (a marker anywhere but at the start of a
/// line refuses), `BEGIN` first and `END` last with one summary, chunk `k` at position `k`
/// with the tag and its exact length, the reconstruction's length and SHA-256, strict JSON
/// in its canonical serialization, no unreduced endpoint string, and the record's shape.
pub(super) fn capability_decode(stream: &str) -> Result<serde_json::Value, CapabilityRefusal> {
    let mut frame: Vec<Vec<&str>> = Vec::new();
    for line in stream.split('\n') {
        if line.split(' ').next() == Some(CAPABILITY_MARKER) {
            frame.push(line.split(' ').collect());
        } else if line.contains(CAPABILITY_MARKER) {
            return capability_refused(
                "a frame marker stands somewhere other than the start of a line",
            );
        }
    }
    let [begin, chunk_lines @ .., end] = frame.as_slice() else {
        return capability_refused("the stream holds fewer than two frame lines");
    };
    if begin.len() != 7 || begin[1] != CAPABILITY_FRAMING || begin[2] != "BEGIN" {
        return capability_refused("the first frame line is not a v1 BEGIN summary");
    }
    if end.len() != 7 || end[1] != CAPABILITY_FRAMING || end[2] != "END" {
        return capability_refused("the last frame line is not a v1 END summary");
    }
    if begin[3..] != end[3..] {
        return capability_refused("the BEGIN and END summaries differ");
    }
    let (tag, digest) = (begin[3], begin[6]);
    let (Some(chunks), Some(bytes)) = (capability_count(begin[4]), capability_count(begin[5]))
    else {
        return capability_refused("the summary's chunk or byte count is not a decimal number");
    };
    if !capability_lower_hex(tag, 16)
        || !capability_lower_hex(digest, 64)
        || !digest.starts_with(tag)
    {
        return capability_refused(
            "the summary's tag or digest is not lowercase hex, or the tag does not open the \
             digest",
        );
    }
    if bytes == 0 || chunks != bytes.div_ceil(CAPABILITY_CHUNK) || chunks != chunk_lines.len() {
        return capability_refused(format!(
            "the summary declares {chunks} chunk(s) of {bytes} byte(s) and the stream holds {} \
             chunk line(s)",
            chunk_lines.len()
        ));
    }
    let mut record = Vec::with_capacity(bytes);
    for (position, line) in chunk_lines.iter().enumerate() {
        let index = position + 1;
        if line.len() != 5
            || line[1] != CAPABILITY_FRAMING
            || line[2] != tag
            || line[3] != index.to_string()
        {
            return capability_refused(format!(
                "frame line {index} is not chunk {index} of this record"
            ));
        }
        let expected = if index < chunks {
            2 * CAPABILITY_CHUNK
        } else {
            2 * (bytes - (chunks - 1) * CAPABILITY_CHUNK)
        };
        if line[4].len() != expected {
            return capability_refused(format!(
                "chunk {index} is not {expected} hex characters long"
            ));
        }
        let Some(decoded) = capability_unhex(line[4]) else {
            return capability_refused(format!(
                "chunk {index} holds a character that is not lowercase hex"
            ));
        };
        record.extend(decoded);
    }
    if record.len() != bytes || capability_sha256(&record) != digest {
        return capability_refused("the reconstruction's length or SHA-256 is not the summary's");
    }
    let Ok(text) = std::str::from_utf8(&record) else {
        return capability_refused("the record is not UTF-8");
    };
    if CAPABILITY_UNREDUCED
        .iter()
        .any(|unreduced| text.contains(unreduced))
    {
        return capability_refused("the record holds a string only an unreduced endpoint would");
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return capability_refused("the record is not JSON");
    };
    if serde_json::to_vec(&value).ok().as_deref() != Some(record.as_slice()) {
        return capability_refused(
            "the record is not in its canonical serialization (key order, spacing or a \
             duplicated key)",
        );
    }
    capability_validate(&value)?;
    Ok(value)
}

/// An object with exactly `keys`; `what` names it in a refusal, never its content.
pub(super) fn capability_object<'a>(
    value: &'a serde_json::Value,
    keys: &[&str],
    what: &str,
) -> Result<&'a serde_json::Map<String, serde_json::Value>, CapabilityRefusal> {
    match value.as_object() {
        Some(map) if map.len() == keys.len() && keys.iter().all(|key| map.contains_key(*key)) => {
            Ok(map)
        }
        _ => capability_refused(format!("{what} is not an object with exactly its fields")),
    }
}

/// A field object as [`capability_field`] makes it: `VALID` with a value in `grammar`,
/// `FIELD_UNKNOWN`, or `MALFORMED` with a length and a digest.
pub(super) fn capability_field_ok(field: &serde_json::Value, grammar: CapabilityGrammar) -> bool {
    let Some(object) = field.as_object() else {
        return false;
    };
    match object.get("class").and_then(serde_json::Value::as_str) {
        Some("VALID") => {
            object.len() == 2
                && object
                    .get("value")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|value| grammar.admits(value))
        }
        Some("FIELD_UNKNOWN") => object.len() == 1,
        Some("MALFORMED") => object.len() == 3 && capability_digest_ok(field),
        _ => false,
    }
}

pub(super) fn capability_digest_ok(value: &serde_json::Value) -> bool {
    value
        .get("text_utf8_bytes")
        .is_some_and(serde_json::Value::is_u64)
        && value
            .get("text_utf8_sha256")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|digest| capability_lower_hex(digest, 64))
}

/// Fields separated in one record, as [`capability_separated`] makes them, or null.
pub(super) fn capability_fields_ok(
    fields: &serde_json::Value,
    spec: &[(&str, CapabilityGrammar)],
) -> bool {
    fields.is_null()
        || fields.as_object().is_some_and(|map| {
            map.len() == spec.len()
                && spec.iter().all(|(name, grammar)| {
                    map.get(*name)
                        .is_some_and(|f| capability_field_ok(f, *grammar))
                })
        })
}

/// One process question's entry: its literal argv and bound, and -- when it ran -- process
/// facts consistent with its outcome class, reduced streams, and a class and fields its
/// command can have.
pub(super) fn capability_command_ok(
    question: &CapabilityQuestion,
    entry: &serde_json::Value,
) -> Result<(), CapabilityRefusal> {
    let what = question.id;
    let same = |map: &serde_json::Map<String, serde_json::Value>| {
        map["id"] == question.id
            && map["argv"] == serde_json::json!(question.argv())
            && map["bound_s"] == question.bound.as_secs()
            && match question.reference {
                Some(reference) => map["reference"] == reference,
                None => map["reference"].is_null(),
            }
    };
    if entry.get("ran") == Some(&serde_json::Value::Bool(false)) {
        let map = capability_object(
            entry,
            &[
                "argv",
                "bound_s",
                "class",
                "id",
                "ran",
                "reason",
                "reference",
            ],
            what,
        )?;
        return capability_require(
            same(map)
                && map["class"] == "NOT_OBSERVED"
                && map["reason"]
                    .as_str()
                    .is_some_and(|reason| reason.starts_with("gated-by-")),
            what,
        );
    }
    let map = capability_object(
        entry,
        &[
            "argv",
            "bound_s",
            "class",
            "fields",
            "id",
            "outcome_class",
            "process",
            "ran",
            "reason",
            "reduction_applied",
            "reference",
            "streams",
        ],
        what,
    )?;
    let process = capability_object(
        &map["process"],
        &[
            "duration_ms",
            "exit_code",
            "fate",
            "output_limited",
            "result",
            "timed_out",
            "wall_ms",
        ],
        what,
    )?;
    let streams = capability_object(
        &map["streams"],
        &["capture_representation", "stderr", "stdout"],
        what,
    )?;
    let digest = |value: &serde_json::Value| {
        value.as_object().is_some_and(|map| map.len() == 2) && capability_digest_ok(value)
    };
    let derived = match process["result"].as_str() {
        Some("output")
            if process["fate"].is_null()
                && process["duration_ms"].is_u64()
                && digest(&streams["stdout"])
                && digest(&streams["stderr"]) =>
        {
            match (
                process["output_limited"].as_bool(),
                process["timed_out"].as_bool(),
                &process["exit_code"],
            ) {
                (Some(true), Some(_), code) if code.is_null() || code.is_i64() => {
                    Some("OUTPUT_LIMIT")
                }
                (Some(false), Some(true), code) if code.is_null() || code.is_i64() => {
                    Some("TIMEOUT")
                }
                (Some(false), Some(false), code) if code.is_null() => Some("SIGNAL"),
                (Some(false), Some(false), code) if code == 0 => Some("EXITED_0"),
                (Some(false), Some(false), code) if code.is_i64() => Some("EXITED_NONZERO"),
                _ => None,
            }
        }
        Some("failure")
            if process["exit_code"].is_null()
                && process["timed_out"].is_null()
                && process["output_limited"].is_null()
                && process["duration_ms"].is_null()
                && streams["stdout"].is_null()
                && streams["stderr"].is_null() =>
        {
            match process["fate"].as_str() {
                Some("NeverStarted") => Some("SPAWN_FAILED"),
                Some("Gone") => Some("COMMAND_FAILED_SETTLED"),
                _ => None,
            }
        }
        _ => None,
    };
    let outcome = map["outcome_class"].as_str();
    capability_require(
        same(map)
            && map["ran"] == true
            && map["reduction_applied"] == true
            && streams["capture_representation"] == "utf8_lossy"
            && process["wall_ms"].is_u64()
            && derived.is_some()
            && derived == outcome
            && (map["reason"].is_null() || map["reason"].is_string()),
        what,
    )?;
    let class = map["class"].as_str().unwrap_or_default();
    let fields = &map["fields"];
    let not_exited = outcome.is_some_and(|outcome| !outcome.starts_with("EXITED"));
    let fits = match question.id {
        "P2" => {
            CAPABILITY_ENDPOINT_CLASSES.contains(&class)
                && capability_object(fields, &["endpoint_transport", "selector_agreement"], what)
                    .is_ok_and(|fields| {
                        fields["endpoint_transport"] == class
                            && (fields["selector_agreement"].is_null()
                                || fields["selector_agreement"].is_boolean())
                    })
        }
        "P3" => {
            (["DAEMON_ANSWERED", "DAEMON_UNREACHABLE", "DAEMON_ERROR"].contains(&class)
                || (not_exited && Some(class) == outcome))
                && capability_object(fields, &["server_version"], what).is_ok_and(|fields| {
                    fields["server_version"] == "NOT_OBSERVED"
                        || capability_field_ok(
                            &fields["server_version"],
                            CapabilityGrammar::Version,
                        )
                })
        }
        "P4" => {
            ["METADATA_COMPLETE", "METADATA_INCOMPLETE"].contains(&class)
                && capability_object(fields, &["metadata", "stderr_class"], what).is_ok_and(
                    |fields| {
                        capability_fields_ok(&fields["metadata"], &CAPABILITY_P4_FIELDS)
                            && (fields["stderr_class"].is_null()
                                || fields["stderr_class"] == "DAEMON_UNREACHABLE"
                                || fields["stderr_class"] == "DAEMON_ERROR")
                    },
                )
        }
        _ => {
            (["IMAGE_PRESENT", "IMAGE_ABSENT", "IMAGE_ERROR"].contains(&class)
                || (not_exited && Some(class) == outcome))
                && capability_object(fields, &["image"], what).is_ok_and(|fields| {
                    capability_fields_ok(&fields["image"], &CAPABILITY_P5_FIELDS)
                })
        }
    };
    capability_require(fits, what)
}
/// The observation command's stream as libtest printed it: exactly one `running 1 test`,
/// one summary and it `ok. 1 passed; 0 failed; 0 ignored;`, and the named test's pass line
/// once.
pub(super) fn capability_stream_verdict(stream: &str) -> Result<(), CapabilityRefusal> {
    let lines: Vec<&str> = stream.split('\n').collect();
    let count = |wanted: &dyn Fn(&str) -> bool| lines.iter().filter(|line| wanted(line)).count();
    if count(&|line| line == "running 1 test") != 1 {
        return capability_refused("the stream does not run exactly one test");
    }
    if count(&|line| line.starts_with("test result:")) != 1
        || count(&|line| line.starts_with("test result: ok. 1 passed; 0 failed; 0 ignored; ")) != 1
    {
        return capability_refused(
            "the stream's one summary is not `ok. 1 passed; 0 failed; 0 ignored;`",
        );
    }
    if count(&|line| line == CAPABILITY_PASS_LINE) != 1 {
        return capability_refused("the stream does not hold the observation's pass line once");
    }
    Ok(())
}
