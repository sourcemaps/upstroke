#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

// ---------------------------------------------------------------------------
// G7: the container capability observation record
// ---------------------------------------------------------------------------
//
// One ignored, cfg-free test. It asks the container CLI the version-2 contract's bounded,
// read-only questions (E0, P1-P5) through the product's own process path, reduces
// every endpoint-sensitive answer in memory, and prints the reduced record as
// numbered hex lines under the PR355 framing with a marker of its own.

/// The first field of every line of the record's framing.
pub(super) const CAPABILITY_MARKER: &str = "UPSTROKE-CONTAINER-CAPABILITY-RECORD";

/// The framing's version, the second field of every line.
pub(super) const CAPABILITY_FRAMING: &str = "v1";

/// Record bytes per chunk line: 192 hex characters.
pub(super) const CAPABILITY_CHUNK: usize = 96;

pub(super) const CAPABILITY_RECORD_KIND: &str = "upstroke-container-capability-record";

pub(super) const CAPABILITY_PROTOCOL_VERSION: u64 = 1;

pub(super) const CAPABILITY_TEST: &str = "runner::container::tests::container_capability_record";

/// The pass line libtest prints for the observation, which a reader of its stream requires
/// exactly once.
pub(super) const CAPABILITY_PASS_LINE: &str =
    "test runner::container::tests::container_capability_record ... ok";

/// The only CI names the record reads: the run, attempt, job and runner a reader can check
/// it against. Provenance, never proof.
pub(super) const CAPABILITY_CI_VARIABLES: [&str; 9] = [
    "GITHUB_RUN_ID",
    "GITHUB_RUN_ATTEMPT",
    "GITHUB_JOB",
    "GITHUB_SHA",
    "RUNNER_NAME",
    "RUNNER_OS",
    "RUNNER_ARCH",
    "ImageOS",
    "ImageVersion",
];

/// The Docker selectors E0 reads: `DOCKER_HOST` by presence and, in memory only, by its
/// reduced class; the other two by presence only.
pub(super) const CAPABILITY_SELECTORS: [&str; 3] =
    ["DOCKER_HOST", "DOCKER_CONTEXT", "DOCKER_CONFIG"];

/// The names that select another repository's Git context, removed from the binding's git
/// children, so the record names the checkout this test binary was built from.
pub(super) const CAPABILITY_GIT_CONTEXT: [&str; 10] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_IMPLICIT_WORK_TREE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_CONFIG",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_PARAMETERS",
];

pub(super) const CAPABILITY_GIT_BOUND: Duration = Duration::from_secs(60);

pub(super) const CAPABILITY_P2: [&str; 4] = [
    "context",
    "inspect",
    "--format",
    "{{.Endpoints.docker.Host}}",
];

pub(super) const CAPABILITY_P2_BOUND: Duration = Duration::from_secs(10);

pub(super) const CAPABILITY_P3: [&str; 3] = ["version", "--format", "{{.Server.Version}}"];

pub(super) const CAPABILITY_P3_BOUND: Duration = Duration::from_secs(60);

pub(super) const CAPABILITY_P4: [&str; 3] = [
    "version",
    "--format",
    "{{.Client.Version}}\u{1f}{{.Client.Os}}\u{1f}{{.Client.Arch}}\u{1f}{{.Server.Platform.Name}}\
     \u{1f}{{.Server.Version}}\u{1f}{{.Server.Os}}\u{1f}{{.Server.Arch}}",
];

pub(super) const CAPABILITY_P4_BOUND: Duration = Duration::from_secs(20);

pub(super) const CAPABILITY_P4_FIELDS: [(&str, CapabilityGrammar); 7] = [
    ("client_version", CapabilityGrammar::Version),
    ("client_os", CapabilityGrammar::Os),
    ("client_arch", CapabilityGrammar::Arch),
    ("daemon_platform_name", CapabilityGrammar::PlatformName),
    ("daemon_version", CapabilityGrammar::Version),
    ("daemon_os", CapabilityGrammar::Os),
    ("daemon_arch", CapabilityGrammar::Arch),
];

pub(super) const CAPABILITY_P5_REFERENCES: [&str; 3] =
    ["alpine:3.20", "busybox:latest", "debian:stable-slim"];

pub(super) const CAPABILITY_P5_FORMAT: &str =
    "{{.Id}}\u{1f}{{.Os}}\u{1f}{{.Architecture}}\u{1f}{{.Variant}}";

pub(super) const CAPABILITY_P5_BOUND: Duration = Duration::from_secs(15);

pub(super) const CAPABILITY_P5_FIELDS: [(&str, CapabilityGrammar); 4] = [
    ("image_id", CapabilityGrammar::ImageId),
    ("image_os", CapabilityGrammar::Os),
    ("image_arch", CapabilityGrammar::Arch),
    ("image_variant", CapabilityGrammar::Variant),
];

/// Strings only an unreduced endpoint would put in the record. The decoder refuses a record
/// holding any of them, so the test refuses to print one.
pub(super) const CAPABILITY_UNREDUCED: [&str; 4] = ["://", "/pipe/", "\\pipe\\", ".sock"];

pub(super) const CAPABILITY_ENDPOINT_CLASSES: [&str; 8] = [
    "unix-socket-path",
    "npipe-local-name-syntax",
    "REJECTED unix-malformed-syntax",
    "REJECTED npipe-non-local-syntax",
    "REJECTED tcp",
    "REJECTED ssh",
    "REJECTED other-scheme",
    "ENDPOINT_UNKNOWN",
];

pub(super) const CAPABILITY_OUTCOMES: [&str; 7] = [
    "SPAWN_FAILED",
    "COMMAND_FAILED_SETTLED",
    "OUTPUT_LIMIT",
    "TIMEOUT",
    "SIGNAL",
    "EXITED_0",
    "EXITED_NONZERO",
];

pub(super) const CAPABILITY_ROWS: [&str; 11] = [
    "ENDPOINT_UNKNOWN",
    "EXECUTABLE_ABSENT",
    "ENDPOINT_REJECTED",
    "SPAWN_FAILED",
    "COMMAND_FAILED_SETTLED",
    "TIMEOUT",
    "SIGNAL",
    "OUTPUT_LIMIT",
    "DAEMON_UNREACHABLE",
    "DAEMON_ERROR",
    "DAEMON_ANSWERED",
];

/// The contract's field grammars, as character-class checks: `version`
/// `^[0-9A-Za-z][0-9A-Za-z.+~-]{0,63}$`, `os` `^[a-z][a-z0-9]{0,15}$`, `arch`
/// `^[a-z0-9][a-z0-9_]{0,15}$`, `platform_name` `^[A-Za-z0-9][A-Za-z0-9 ._()+-]{0,63}$`,
/// `image_id` `^sha256:[0-9a-f]{64}$` and `variant` `^(v[0-9]{1,2})?$`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CapabilityGrammar {
    Version,
    Os,
    Arch,
    PlatformName,
    ImageId,
    Variant,
}

impl CapabilityGrammar {
    pub(super) fn admits(self, text: &str) -> bool {
        let bytes = text.as_bytes();
        let Some((&first, rest)) = bytes.split_first() else {
            return self == Self::Variant;
        };
        match self {
            Self::Version => {
                bytes.len() <= 64
                    && first.is_ascii_alphanumeric()
                    && rest
                        .iter()
                        .all(|b| b.is_ascii_alphanumeric() || b".+~-".contains(b))
            }
            Self::Os => {
                bytes.len() <= 16
                    && first.is_ascii_lowercase()
                    && rest
                        .iter()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            }
            Self::Arch => {
                bytes.len() <= 16
                    && (first.is_ascii_lowercase() || first.is_ascii_digit())
                    && rest
                        .iter()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
            }
            Self::PlatformName => {
                bytes.len() <= 64
                    && first.is_ascii_alphanumeric()
                    && rest
                        .iter()
                        .all(|b| b.is_ascii_alphanumeric() || b" ._()+-".contains(b))
            }
            Self::ImageId => text
                .strip_prefix("sha256:")
                .is_some_and(|hex| capability_lower_hex(hex, 64)),
            Self::Variant => {
                first == b'v'
                    && (1..=2).contains(&rest.len())
                    && rest.iter().all(u8::is_ascii_digit)
            }
        }
    }
}

/// One field's class: `VALID` with its value when in grammar (the variant grammar admits the
/// empty string), `FIELD_UNKNOWN` when empty or `<no value>`, and otherwise `MALFORMED`
/// with only the length and digest of its text.
pub(super) fn capability_field(text: &str, grammar: CapabilityGrammar) -> serde_json::Value {
    if grammar.admits(text) {
        serde_json::json!({"class": "VALID", "value": text})
    } else if text.is_empty() || text == "<no value>" {
        serde_json::json!({"class": "FIELD_UNKNOWN"})
    } else {
        serde_json::json!({
            "class": "MALFORMED",
            "text_utf8_bytes": text.len(),
            "text_utf8_sha256": capability_sha256(text.as_bytes()),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CapabilityNotOneRecord {
    Empty,
    Lines,
    ControlBytes,
}

impl CapabilityNotOneRecord {
    fn reason(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Lines => "not-one-record",
            Self::ControlBytes => "control-bytes",
        }
    }
}

/// The one record a command printed: one final CRLF or LF removed, then non-empty, with no
/// further line break and no other control byte. U+001F is admitted only where `separated`
/// says the format uses it between fields.
pub(super) fn capability_one_record(
    text: &str,
    separated: bool,
) -> Result<&str, CapabilityNotOneRecord> {
    let record = text
        .strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .unwrap_or(text);
    if record.is_empty() {
        return Err(CapabilityNotOneRecord::Empty);
    }
    if record.contains(['\n', '\r']) {
        return Err(CapabilityNotOneRecord::Lines);
    }
    if record
        .chars()
        .any(|c| c.is_ascii_control() && !(separated && c == '\u{1f}'))
    {
        return Err(CapabilityNotOneRecord::ControlBytes);
    }
    Ok(record)
}

/// An endpoint reduced to its class. The spelling it was read from is never kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CapabilityEndpoint {
    UnixSocketPath,
    NpipeLocalName,
    Rejected(&'static str),
    Unknown(&'static str),
}

impl CapabilityEndpoint {
    pub(super) fn class(self) -> &'static str {
        match self {
            Self::UnixSocketPath => "unix-socket-path",
            Self::NpipeLocalName => "npipe-local-name-syntax",
            Self::Rejected(class) => class,
            Self::Unknown(_) => "ENDPOINT_UNKNOWN",
        }
    }

    pub(super) fn reason(self) -> Option<&'static str> {
        match self {
            Self::Unknown(reason) => Some(reason),
            _ => None,
        }
    }
}

/// P2's record, or `DOCKER_HOST`'s value, reduced in memory: one exact record; then an exact
/// absolute Unix socket spelling or a local named-pipe spelling is accepted as a transport
/// class, every other scheme or malformed spelling is rejected, and what cannot be parsed
/// is unknown. Syntax only: the class is not proof of where the endpoint is.
pub(super) fn capability_endpoint(text: &str) -> CapabilityEndpoint {
    let record = match capability_one_record(text, false) {
        Ok(record) => record,
        Err(why) => return CapabilityEndpoint::Unknown(why.reason()),
    };
    if record == "<no value>" {
        return CapabilityEndpoint::Unknown("no-value");
    }
    let Some((scheme, rest)) = record.split_once("://") else {
        return CapabilityEndpoint::Unknown("unparsed");
    };
    let mut letters = scheme.chars();
    let spelled = letters.next().is_some_and(|c| c.is_ascii_alphabetic())
        && letters.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'));
    if !spelled {
        return CapabilityEndpoint::Unknown("unparsed");
    }
    match scheme {
        "unix" if capability_absolute_path(rest) => CapabilityEndpoint::UnixSocketPath,
        "unix" => CapabilityEndpoint::Rejected("REJECTED unix-malformed-syntax"),
        "npipe"
            if rest
                .strip_prefix("//./pipe/")
                .is_some_and(capability_pipe_name) =>
        {
            CapabilityEndpoint::NpipeLocalName
        }
        "npipe" => CapabilityEndpoint::Rejected("REJECTED npipe-non-local-syntax"),
        "tcp" => CapabilityEndpoint::Rejected("REJECTED tcp"),
        "ssh" => CapabilityEndpoint::Rejected("REJECTED ssh"),
        _ => CapabilityEndpoint::Rejected("REJECTED other-scheme"),
    }
}

/// An exact absolute path: `/`-separated segments, none empty, `.` or `..`, each of
/// `[A-Za-z0-9._~+@%=,:-]`, and no trailing `/`.
pub(super) fn capability_absolute_path(path: &str) -> bool {
    path.strip_prefix('/').is_some_and(|inner| {
        !inner.is_empty()
            && inner.split('/').all(|segment| {
                !segment.is_empty()
                    && segment != "."
                    && segment != ".."
                    && segment.chars().all(|c| {
                        c.is_ascii_alphanumeric()
                            || matches!(
                                c,
                                '.' | '_' | '~' | '+' | '@' | '%' | '=' | ',' | ':' | '-'
                            )
                    })
            })
    })
}

/// A local pipe's name after `//./pipe/`: one segment of `[A-Za-z0-9._-]`, at most 128 long.
pub(super) fn capability_pipe_name(name: &str) -> bool {
    (1..=128).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// One process question of P2-P5: its id, the P5 reference it inspects, its arguments after
/// `docker`, and its bound.
pub(super) struct CapabilityQuestion {
    pub(super) id: &'static str,
    pub(super) reference: Option<&'static str>,
    pub(super) args: Vec<&'static str>,
    pub(super) bound: Duration,
}

impl CapabilityQuestion {
    pub(super) fn argv(&self) -> Vec<String> {
        std::iter::once(super::super::DOCKER_PROGRAM)
            .chain(self.args.iter().copied())
            .map(str::to_owned)
            .collect()
    }
}

/// P2, P3, P4 and the three P5 inspections, in the order the gates allow them.
pub(super) fn capability_questions() -> Vec<CapabilityQuestion> {
    let mut questions = vec![
        CapabilityQuestion {
            id: "P2",
            reference: None,
            args: CAPABILITY_P2.to_vec(),
            bound: CAPABILITY_P2_BOUND,
        },
        CapabilityQuestion {
            id: "P3",
            reference: None,
            args: CAPABILITY_P3.to_vec(),
            bound: CAPABILITY_P3_BOUND,
        },
        CapabilityQuestion {
            id: "P4",
            reference: None,
            args: CAPABILITY_P4.to_vec(),
            bound: CAPABILITY_P4_BOUND,
        },
    ];
    for reference in CAPABILITY_P5_REFERENCES {
        questions.push(CapabilityQuestion {
            id: "P5",
            reference: Some(reference),
            args: vec![
                "image",
                "inspect",
                reference,
                "--format",
                CAPABILITY_P5_FORMAT,
            ],
            bound: CAPABILITY_P5_BOUND,
        });
    }
    questions
}

/// The fate of a process that returned no output. `Unresolved` never gets here: it fails the
/// observer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CapabilityUnanswered {
    NeverStarted,
    Gone,
}

pub(super) type CapabilityAnswer = Result<crate::agent::ProcessOutput, CapabilityUnanswered>;

/// What one bounded question returned, and the wall time the observer measured around it.
pub(super) struct CapabilityAsked {
    pub(super) answer: CapabilityAnswer,
    pub(super) wall: Duration,
}

/// A settled answer: the process's output, the fate of one that returned none, or -- for a
/// process the product's supervision could not establish gone -- the observer's integrity
/// failure. The failure's error text is never kept: it can name what the record must not.
pub(super) fn capability_settled(
    id: &str,
    outcome: Result<crate::agent::ProcessOutput, crate::agent::proc::ProcessFailure>,
) -> CapabilityAnswer {
    match outcome {
        Ok(output) => Ok(output),
        Err(failure) => match failure.fate {
            crate::error::ProcessFate::NeverStarted => Err(CapabilityUnanswered::NeverStarted),
            crate::error::ProcessFate::Gone => Err(CapabilityUnanswered::Gone),
            crate::error::ProcessFate::Unresolved => panic!(
                "OBSERVER_INTEGRITY_FAILURE: `{id}` ended its supervision without establishing \
                 its process gone (ProcessFate::Unresolved); no record is printed"
            ),
        },
    }
}

/// The process outcome, kept apart from what the command's text means.
pub(super) fn capability_outcome(answer: &CapabilityAnswer) -> &'static str {
    match answer {
        Err(CapabilityUnanswered::NeverStarted) => "SPAWN_FAILED",
        Err(CapabilityUnanswered::Gone) => "COMMAND_FAILED_SETTLED",
        Ok(output) if output.output_limited => "OUTPUT_LIMIT",
        Ok(output) if output.timed_out => "TIMEOUT",
        Ok(output) => match output.code {
            None => "SIGNAL",
            Some(0) => "EXITED_0",
            Some(_) => "EXITED_NONZERO",
        },
    }
}

pub(super) fn capability_millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// A captured stream reduced to the length and digest of its text. The process API returns
/// text that drain decoded lossily, so this is the captured UTF-8, not the original bytes.
pub(super) fn capability_text(text: &str) -> serde_json::Value {
    serde_json::json!({
        "text_utf8_bytes": text.len(),
        "text_utf8_sha256": capability_sha256(text.as_bytes()),
    })
}

/// A command's class, why it is that class when the reason is not the class itself, and
/// the fields it kept.
pub(super) struct CapabilityVerdict {
    pub(super) class: &'static str,
    pub(super) reason: Option<&'static str>,
    pub(super) fields: serde_json::Value,
}

/// One question that ran: its literal argv and bound, the process facts kept apart (result,
/// fate, exit, timeout, output limit, durations), the outcome class, the reduced streams, and
/// the command's verdict.
pub(super) fn capability_asked_json(
    question: &CapabilityQuestion,
    asked: &CapabilityAsked,
    verdict: CapabilityVerdict,
) -> serde_json::Value {
    let (process, streams) = match &asked.answer {
        Ok(output) => (
            serde_json::json!({
                "result": "output",
                "fate": null,
                "exit_code": output.code,
                "timed_out": output.timed_out,
                "output_limited": output.output_limited,
                "duration_ms": capability_millis(output.duration),
                "wall_ms": capability_millis(asked.wall),
            }),
            serde_json::json!({
                "capture_representation": "utf8_lossy",
                "stdout": capability_text(&output.stdout),
                "stderr": capability_text(&output.stderr),
            }),
        ),
        Err(fate) => {
            let fate = match fate {
                CapabilityUnanswered::NeverStarted => "NeverStarted",
                CapabilityUnanswered::Gone => "Gone",
            };
            (
                serde_json::json!({
                    "result": "failure",
                    "fate": fate,
                    "exit_code": null,
                    "timed_out": null,
                    "output_limited": null,
                    "duration_ms": null,
                    "wall_ms": capability_millis(asked.wall),
                }),
                serde_json::json!({
                    "capture_representation": "utf8_lossy",
                    "stdout": null,
                    "stderr": null,
                }),
            )
        }
    };
    serde_json::json!({
        "id": question.id,
        "reference": question.reference,
        "argv": question.argv(),
        "bound_s": question.bound.as_secs(),
        "ran": true,
        "process": process,
        "outcome_class": capability_outcome(&asked.answer),
        "streams": streams,
        "class": verdict.class,
        "reason": verdict.reason,
        "fields": verdict.fields,
        "reduction_applied": true,
    })
}

/// A question its gate did not let run: listed with its literal argv, never asked.
pub(super) fn capability_not_run_json(
    question: &CapabilityQuestion,
    gated_by: &str,
) -> serde_json::Value {
    serde_json::json!({
        "id": question.id,
        "reference": question.reference,
        "argv": question.argv(),
        "bound_s": question.bound.as_secs(),
        "ran": false,
        "class": "NOT_OBSERVED",
        "reason": format!("gated-by-{gated_by}"),
    })
}

pub(super) fn capability_e0_json(both_selectors: bool) -> serde_json::Value {
    let (class, reason) = if both_selectors {
        ("ENDPOINT_UNKNOWN", Some("both-selectors-present"))
    } else {
        ("PROCEEDS", None)
    };
    serde_json::json!({
        "id": "E0",
        "kind": "in-process",
        "ran": true,
        "class": class,
        "reason": reason,
    })
}

pub(super) fn capability_p1_json(present: Option<bool>) -> serde_json::Value {
    let (ran, class, reason) = match present {
        Some(true) => (true, "PRESENT", None),
        Some(false) => (true, "EXECUTABLE_ABSENT", None),
        None => (false, "NOT_OBSERVED", Some("gated-by-E0")),
    };
    serde_json::json!({
        "id": "P1",
        "kind": "in-process",
        "ran": ran,
        "present": present,
        "class": class,
        "reason": reason,
    })
}
/// The product's own reading of a failed question's diagnostic: unreachable only for one of
/// its seven shapes with no `error response from daemon:` line.
pub(super) fn capability_daemon_class(stderr: &str) -> &'static str {
    if is_unreachable_diagnostic(stderr.trim()) {
        "DAEMON_UNREACHABLE"
    } else {
        "DAEMON_ERROR"
    }
}

/// Fields separated by U+001F in one record, each classified by its grammar; `None` when the
/// output is not one record of exactly that many fields.
pub(super) fn capability_separated(
    text: &str,
    spec: &[(&str, CapabilityGrammar)],
) -> Option<serde_json::Map<String, serde_json::Value>> {
    let record = capability_one_record(text, true).ok()?;
    let parts: Vec<&str> = record.split('\u{1f}').collect();
    (parts.len() == spec.len()).then(|| {
        spec.iter()
            .zip(parts)
            .map(|((name, grammar), part)| ((*name).to_owned(), capability_field(part, *grammar)))
            .collect()
    })
}

pub(super) fn capability_all_valid(fields: &serde_json::Map<String, serde_json::Value>) -> bool {
    fields.values().all(|field| field["class"] == "VALID")
}

/// P3, the product's own probe: answered only with exit 0 and a version in grammar.
pub(super) fn capability_p3(answer: &CapabilityAnswer) -> CapabilityVerdict {
    let outcome = capability_outcome(answer);
    let Ok(output) = answer else {
        return CapabilityVerdict {
            class: outcome,
            reason: None,
            fields: serde_json::json!({"server_version": "NOT_OBSERVED"}),
        };
    };
    let version = match capability_one_record(&output.stdout, false) {
        Ok(record) => capability_field(record, CapabilityGrammar::Version),
        Err(CapabilityNotOneRecord::Empty) => serde_json::json!({"class": "FIELD_UNKNOWN"}),
        Err(_) => capability_field(&output.stdout, CapabilityGrammar::Version),
    };
    let (class, reason) = match outcome {
        "EXITED_0" if version["class"] == "VALID" => ("DAEMON_ANSWERED", None),
        "EXITED_0" => ("DAEMON_ERROR", Some("exited-0-version-not-valid")),
        "EXITED_NONZERO" => (capability_daemon_class(&output.stderr), None),
        other => (other, None),
    };
    CapabilityVerdict {
        class,
        reason,
        fields: serde_json::json!({"server_version": version}),
    }
}

/// P4, asked only after P3 answered: complete when it exits 0 with seven fields all in
/// grammar, incomplete otherwise. Either way the earlier answer stands.
pub(super) fn capability_p4(
    answer: &CapabilityAnswer,
) -> (
    CapabilityVerdict,
    Option<serde_json::Map<String, serde_json::Value>>,
) {
    let outcome = capability_outcome(answer);
    let (metadata, stderr_class) = match answer {
        Ok(output) => (
            capability_separated(&output.stdout, &CAPABILITY_P4_FIELDS),
            (outcome == "EXITED_NONZERO").then(|| capability_daemon_class(&output.stderr)),
        ),
        Err(_) => (None, None),
    };
    let complete = outcome == "EXITED_0" && metadata.as_ref().is_some_and(capability_all_valid);
    let (class, reason) = if complete {
        ("METADATA_COMPLETE", None)
    } else if outcome != "EXITED_0" {
        ("METADATA_INCOMPLETE", Some(outcome))
    } else if metadata.is_none() {
        ("METADATA_INCOMPLETE", Some("record-malformed"))
    } else {
        ("METADATA_INCOMPLETE", Some("fields-not-valid"))
    };
    let verdict = CapabilityVerdict {
        class,
        reason,
        fields: serde_json::json!({"metadata": metadata, "stderr_class": stderr_class}),
    };
    (verdict, metadata)
}

/// One P5 inspection: present only with exit 0 and four fields in grammar; absent only by the
/// product's own reading of the daemon's answer about this reference.
pub(super) fn capability_p5(reference: &str, answer: &CapabilityAnswer) -> CapabilityVerdict {
    let outcome = capability_outcome(answer);
    let Ok(output) = answer else {
        return CapabilityVerdict {
            class: outcome,
            reason: None,
            fields: serde_json::json!({"image": null}),
        };
    };
    let image = capability_separated(&output.stdout, &CAPABILITY_P5_FIELDS);
    let (class, reason) = match outcome {
        "EXITED_0" if image.as_ref().is_some_and(capability_all_valid) => ("IMAGE_PRESENT", None),
        "EXITED_0" => ("IMAGE_ERROR", Some("exited-0-fields-not-valid")),
        "EXITED_NONZERO" if super::super::is_absent(reference, output.stderr.trim()) => {
            ("IMAGE_ABSENT", None)
        }
        "EXITED_NONZERO" => ("IMAGE_ERROR", None),
        other => (other, None),
    };
    CapabilityVerdict {
        class,
        reason,
        fields: serde_json::json!({"image": image}),
    }
}
pub(super) fn capability_sha256(bytes: &[u8]) -> String {
    format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(bytes))
}

pub(super) fn capability_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        hex.push(char::from(DIGITS[usize::from(byte >> 4)]));
        hex.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    hex
}

pub(super) fn capability_lower_hex(text: &str, length: usize) -> bool {
    text.len() == length
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(super) fn capability_object_id(text: &str) -> bool {
    capability_lower_hex(text, 40) || capability_lower_hex(text, 64)
}

/// Git in the checkout this test binary was compiled from, with [`CAPABILITY_GIT_CONTEXT`]
/// removed, through the same bounded process path. Anything but exit 0 is a binding failure.
pub(super) fn capability_git(args: &[&str]) -> String {
    let mut spec = CommandSpec::new("git")
        .arg("-C")
        .arg(env!("CARGO_MANIFEST_DIR"));
    for arg in args {
        spec = spec.arg(*arg);
    }
    let mut git = host::test_support::build_command(&spec);
    for name in CAPABILITY_GIT_CONTEXT {
        git.env_remove(name);
    }
    let outcome = crate::agent::proc::run_with_timeout_classified(
        crate::topology::effects::ProcessSite::Spawn,
        crate::topology::effects::ProcessSite::Terminate,
        git,
        &[],
        None,
        CAPABILITY_GIT_BOUND,
        &[],
        &|| false,
        &mut crate::agent::proc::NoHooks,
    );
    let answer = capability_settled("git", outcome);
    match &answer {
        Ok(output) if capability_outcome(&answer) == "EXITED_0" => output.stdout.clone(),
        _ => panic!(
            "OBSERVER_INTEGRITY_FAILURE: binding: `git {}` in the harness checkout ended {}",
            args.join(" "),
            capability_outcome(&answer)
        ),
    }
}

/// The running test binary's SHA-256 and length, streamed, and checked against its length on
/// disk. Its path is not kept.
pub(super) fn capability_current_exe() -> (String, u64) {
    use std::io::Read as _;

    let exe = std::env::current_exe()
        .expect("OBSERVER_INTEGRITY_FAILURE: binding: the test binary's own path");
    let mut file = fs::File::open(&exe)
        .expect("OBSERVER_INTEGRITY_FAILURE: binding: the test binary opens for reading");
    let mut hasher = <sha2::Sha256 as sha2::Digest>::new();
    let mut buffer = vec![0_u8; 1 << 20];
    let mut bytes: u64 = 0;
    loop {
        let read = file
            .read(&mut buffer)
            .expect("OBSERVER_INTEGRITY_FAILURE: binding: the test binary reads");
        if read == 0 {
            break;
        }
        sha2::Digest::update(&mut hasher, &buffer[..read]);
        bytes += u64::try_from(read).expect("one read fits in u64");
    }
    let on_disk = fs::metadata(&exe)
        .expect("OBSERVER_INTEGRITY_FAILURE: binding: the test binary's metadata")
        .len();
    assert_eq!(
        bytes, on_disk,
        "OBSERVER_INTEGRITY_FAILURE: binding: the whole test binary was hashed"
    );
    (format!("{:x}", sha2::Digest::finalize(hasher)), bytes)
}

/// Source head and tree, the test binary, the crate version and the allowlisted CI fields. A
/// `RUNNER_OS` naming another OS than this binary's is a binding failure; `GITHUB_SHA` is
/// provenance only, its equality with the head recorded and never required.
pub(super) fn capability_binding() -> serde_json::Value {
    let head = capability_git(&["rev-parse", "HEAD"]).trim().to_owned();
    let tree = capability_git(&["rev-parse", "HEAD^{tree}"])
        .trim()
        .to_owned();
    let status = capability_git(&[
        "--no-optional-locks",
        "status",
        "--porcelain",
        "--untracked-files=no",
    ]);
    assert!(
        capability_object_id(&head) && capability_object_id(&tree),
        "OBSERVER_INTEGRITY_FAILURE: binding: the harness checkout's HEAD or tree is not an \
         object id"
    );
    let (exe_sha256, exe_bytes) = capability_current_exe();
    let mut variables = serde_json::Map::new();
    for name in CAPABILITY_CI_VARIABLES {
        let value = crate::util::test_ambient::env_var_os(name)
            .map_or(serde_json::Value::Null, |value| {
                serde_json::Value::String(value.to_string_lossy().into_owned())
            });
        variables.insert(name.to_owned(), value);
    }
    let runner_os_agrees = variables
        .get("RUNNER_OS")
        .and_then(serde_json::Value::as_str)
        .map(|os| os.eq_ignore_ascii_case(std::env::consts::OS));
    assert!(
        runner_os_agrees != Some(false),
        "OBSERVER_INTEGRITY_FAILURE: binding: RUNNER_OS names another OS than the one this \
         test binary was built for"
    );
    let github_sha_equals_source_head = variables
        .get("GITHUB_SHA")
        .and_then(serde_json::Value::as_str)
        .map(|sha| sha == head);
    let state = if variables.values().any(|value| !value.is_null()) {
        "present"
    } else {
        "absent"
    };
    let tracked_changes = !status.trim().is_empty();
    serde_json::json!({
        "source_head": head,
        "source_tree": tree,
        "source_tracked_changes": tracked_changes,
        "test_exe_sha256": exe_sha256,
        "test_exe_bytes": exe_bytes,
        "crate_version": env!("CARGO_PKG_VERSION"),
        "ci": {"state": state, "variables": variables},
        "runner_os_agrees": runner_os_agrees,
        "github_sha_equals_source_head": github_sha_equals_source_head,
    })
}
/// What a control's child observation left: its streams, its decoded record and that
/// record's text, and the fake docker's logged invocations (`None` when it never ran).
#[cfg(unix)]
pub(super) struct CapabilityControl {
    pub(super) stdout: String,
    pub(super) stderr: String,
    pub(super) record: serde_json::Value,
    pub(super) text: String,
    pub(super) invocations: Option<Vec<String>>,
}

#[cfg(unix)]
impl CapabilityControl {
    pub(super) fn row(&self) -> (&str, Option<&str>) {
        (
            self.record["row"]["class"].as_str().unwrap_or_default(),
            self.record["row"]["reason"].as_str(),
        )
    }

    pub(super) fn ran(&self) -> Vec<bool> {
        self.record["commands"]
            .as_array()
            .map_or_else(Vec::new, |commands| {
                commands
                    .iter()
                    .map(|command| command["ran"] == true)
                    .collect()
            })
    }

    pub(super) fn command(&self, index: usize) -> &serde_json::Value {
        &self.record["commands"][index]
    }

    pub(super) fn asked(&self) -> Vec<&str> {
        self.invocations
            .iter()
            .flatten()
            .map(String::as_str)
            .collect()
    }

    pub(super) fn assert_absent(&self, tag: &str, needles: &[&str]) {
        for needle in needles {
            assert!(
                !self.text.contains(needle)
                    && !self.stdout.contains(needle)
                    && !self.stderr.contains(needle),
                "[{tag}] `{needle}` reached the record or the child's streams"
            );
        }
    }
}

/// A fake `docker`: it logs each invocation's arguments to the file the control names, then
/// answers P2, P3, P4 and P5 with the given shell snippets, in which `$us` holds U+001F and
/// `$3` is P5's reference. Anything else exits 97.
#[cfg(unix)]
pub(super) fn capability_fake(endpoint: &str, server: &str, metadata: &str, image: &str) -> String {
    format!(
        "#!/bin/sh\n\
         printf '%s\\n' \"$*\" >> \"$UPSTROKE_TEST_FAKE_DOCKER_LOG\"\n\
         us=$(printf '\\037')\n\
         case \"$1 $2\" in\n\
         'context inspect') {endpoint} ;;\n\
         'version --format')\n\
         case \"$3\" in\n\
         '{{{{.Server.Version}}}}') {server} ;;\n\
         *) {metadata} ;;\n\
         esac ;;\n\
         'image inspect') {image} ;;\n\
         *) exit 97 ;;\n\
         esac\n"
    )
}

/// A snippet printing one record of `fields` separated by U+001F.
#[cfg(unix)]
pub(super) fn capability_fake_record(fields: &[&str]) -> String {
    format!("printf '%s\\n' \"{}\"", fields.join("${us}"))
}

#[cfg(unix)]
pub(super) const CAPABILITY_FAKE_UNIX: &str = "printf '%s\\n' 'unix:///var/run/docker.sock'";

#[cfg(unix)]
pub(super) const CAPABILITY_FAKE_ANSWERED: &str = "printf '%s\\n' '27.5.1'";

#[cfg(unix)]
pub(super) const CAPABILITY_FAKE_UNASKED: &str = "exit 96";

#[cfg(unix)]
pub(super) const CAPABILITY_FAKE_NO_IMAGE: &str = "printf '%s\\n' '[]'; printf '%s\\n' \"Error response from \
                                        daemon: No such image: $3\" >&2; exit 1";

#[cfg(unix)]
pub(super) fn capability_fake_metadata(daemon_os: &str) -> String {
    capability_fake_record(&[
        "27.5.1",
        "linux",
        "amd64",
        "Docker Engine - Community",
        "27.5.1",
        daemon_os,
        "amd64",
    ])
}

/// The arguments the fake logs for question `index` of [`capability_questions`].
#[cfg(unix)]
pub(super) fn capability_asked_line(index: usize) -> String {
    capability_questions()[index].args.join(" ")
}

#[cfg(unix)]
pub(super) const CAPABILITY_CONTROL_BOUND: Duration = Duration::from_secs(150);
