#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn the_fake_runtime_reports_the_environment_its_image_declares() {
    let runtime = FakeRuntime::new(ContainerTrace::off());
    runtime.add_image("sha256:abc", None);
    assert_eq!(
        runtime.image_environment("sha256:abc"),
        Ok(Some(Vec::new())),
        "an image starts with no environment"
    );
    runtime.set_image_environment("sha256:abc", &[("PATH", "/usr/bin")]);
    assert_eq!(
        runtime.image_environment("sha256:abc"),
        Ok(Some(vec![("PATH".to_owned(), "/usr/bin".to_owned())]))
    );
    assert_eq!(
        runtime.image_environment("sha256:absent"),
        Ok(None),
        "an id the runtime does not hold is absent"
    );
}

#[test]
fn an_exit_status_the_runtime_reports_is_read_as_a_number_or_refused() {
    for (status, code) in [("0\n", 0), ("137", 137), (" -1 ", -1)] {
        assert_eq!(
            super::super::exit_status_of("upstroke-collected", status),
            Ok(code),
            "{status:?}"
        );
    }
    for status in ["", "\n", "running", "0x1", "137 1"] {
        let refused = super::super::exit_status_of("upstroke-collected", status)
            .expect_err("an exit status that is not a number is not a missing one");
        let RuntimeError::Failed { operation, detail } = &refused else {
            panic!("{status:?}: {refused:?}");
        };
        assert_eq!(*operation, RuntimeOp::Collect, "{status:?}");
        assert!(
            detail.contains("upstroke-collected") && detail.contains("not a number"),
            "{status:?}: {detail}"
        );
    }
}

#[test]
fn the_capability_endpoint_classifier_accepts_only_exact_local_spellings() {
    let cases: [(&str, &str, Option<&str>); 31] = [
        ("unix:///var/run/docker.sock\n", "unix-socket-path", None),
        ("unix:///var/run/docker.sock\r\n", "unix-socket-path", None),
        ("unix:///var/run/docker.sock", "unix-socket-path", None),
        (
            "unix:///Users/runner/.colima/default/docker.sock\n",
            "unix-socket-path",
            None,
        ),
        (
            "npipe:////./pipe/docker_engine\n",
            "npipe-local-name-syntax",
            None,
        ),
        (
            "npipe:////./pipe/dockerDesktopLinuxEngine\r\n",
            "npipe-local-name-syntax",
            None,
        ),
        (
            "npipe:////server/pipe/docker_engine\n",
            "REJECTED npipe-non-local-syntax",
            None,
        ),
        (
            "npipe://./pipe/docker_engine\n",
            "REJECTED npipe-non-local-syntax",
            None,
        ),
        (
            "npipe:////./pipe/\n",
            "REJECTED npipe-non-local-syntax",
            None,
        ),
        (
            "npipe:////./pipe/a/b\n",
            "REJECTED npipe-non-local-syntax",
            None,
        ),
        (
            "unix://var/run/docker.sock\n",
            "REJECTED unix-malformed-syntax",
            None,
        ),
        ("unix:///\n", "REJECTED unix-malformed-syntax", None),
        ("unix:///var/run/\n", "REJECTED unix-malformed-syntax", None),
        (
            "unix:///var//docker.sock\n",
            "REJECTED unix-malformed-syntax",
            None,
        ),
        (
            "unix:///var/../docker.sock\n",
            "REJECTED unix-malformed-syntax",
            None,
        ),
        (
            "unix:///var/run/docker sock\n",
            "REJECTED unix-malformed-syntax",
            None,
        ),
        ("tcp://127.0.0.1:2375\n", "REJECTED tcp", None),
        ("ssh://user@host:22\n", "REJECTED ssh", None),
        ("fd://\n", "REJECTED other-scheme", None),
        (
            "UNIX:///var/run/docker.sock\n",
            "REJECTED other-scheme",
            None,
        ),
        ("", "ENDPOINT_UNKNOWN", Some("empty")),
        ("\n", "ENDPOINT_UNKNOWN", Some("empty")),
        (
            "unix:///var/run/docker.sock\nunix:///var/run/docker.sock\n",
            "ENDPOINT_UNKNOWN",
            Some("not-one-record"),
        ),
        (
            "unix:///var/run/docker.sock\n\n",
            "ENDPOINT_UNKNOWN",
            Some("not-one-record"),
        ),
        (
            "unix:///var/run/docker.sock\r",
            "ENDPOINT_UNKNOWN",
            Some("not-one-record"),
        ),
        (
            "unix:///var/run/docker\0.sock\n",
            "ENDPOINT_UNKNOWN",
            Some("control-bytes"),
        ),
        (
            "unix:///var/run/\tdocker.sock\n",
            "ENDPOINT_UNKNOWN",
            Some("control-bytes"),
        ),
        ("<no value>\n", "ENDPOINT_UNKNOWN", Some("no-value")),
        (
            "/var/run/docker.sock\n",
            "ENDPOINT_UNKNOWN",
            Some("unparsed"),
        ),
        ("://x\n", "ENDPOINT_UNKNOWN", Some("unparsed")),
        ("1tcp://x\n", "ENDPOINT_UNKNOWN", Some("unparsed")),
    ];
    for (text, class, reason) in cases {
        let endpoint = capability_endpoint(text);
        assert_eq!(
            (endpoint.class(), endpoint.reason()),
            (class, reason),
            "{text:?}"
        );
        assert!(
            CAPABILITY_ENDPOINT_CLASSES.contains(&endpoint.class()),
            "{text:?}: a class outside the record's vocabulary"
        );
    }
}

#[test]
fn the_capability_field_grammars_admit_what_the_contract_writes() {
    let long_version = "9".repeat(65);
    let long_os = "a".repeat(17);
    let image_id = format!("sha256:{}", "0123456789abcdef".repeat(4));
    let short_id = format!("sha256:{}", "a".repeat(63));
    let upper_id = format!("sha256:{}", "A".repeat(64));
    let admitted = [
        (CapabilityGrammar::Version, "27.5.1"),
        (CapabilityGrammar::Version, "20.10.24+dfsg1"),
        (CapabilityGrammar::Version, "1.2.3-rc.1~ubuntu"),
        (CapabilityGrammar::Os, "linux"),
        (CapabilityGrammar::Os, "windows"),
        (CapabilityGrammar::Arch, "amd64"),
        (CapabilityGrammar::Arch, "arm64"),
        (CapabilityGrammar::Arch, "x86_64"),
        (CapabilityGrammar::Arch, "386"),
        (CapabilityGrammar::PlatformName, "Docker Engine - Community"),
        (
            CapabilityGrammar::PlatformName,
            "Docker Desktop 4.37.1 (178610)",
        ),
        (CapabilityGrammar::ImageId, image_id.as_str()),
        (CapabilityGrammar::Variant, ""),
        (CapabilityGrammar::Variant, "v8"),
        (CapabilityGrammar::Variant, "v10"),
    ];
    let refused = [
        (CapabilityGrammar::Version, ""),
        (CapabilityGrammar::Version, "-1"),
        (CapabilityGrammar::Version, "27.5.1 "),
        (CapabilityGrammar::Version, long_version.as_str()),
        (CapabilityGrammar::Os, "Linux"),
        (CapabilityGrammar::Os, "1linux"),
        (CapabilityGrammar::Os, long_os.as_str()),
        (CapabilityGrammar::Arch, "AMD64"),
        (CapabilityGrammar::Arch, "_x86"),
        (CapabilityGrammar::Arch, "amd-64"),
        (CapabilityGrammar::PlatformName, " Docker"),
        (CapabilityGrammar::PlatformName, "Docker/Engine"),
        (CapabilityGrammar::ImageId, short_id.as_str()),
        (CapabilityGrammar::ImageId, upper_id.as_str()),
        (CapabilityGrammar::Variant, "v"),
        (CapabilityGrammar::Variant, "v123"),
        (CapabilityGrammar::Variant, "8"),
        (CapabilityGrammar::Variant, "<no value>"),
    ];
    for (grammar, text) in admitted {
        assert!(grammar.admits(text), "{grammar:?} refuses {text:?}");
    }
    for (grammar, text) in refused {
        assert!(!grammar.admits(text), "{grammar:?} admits {text:?}");
    }
    assert_eq!(
        capability_field("", CapabilityGrammar::Os),
        serde_json::json!({"class": "FIELD_UNKNOWN"})
    );
    assert_eq!(
        capability_field("<no value>", CapabilityGrammar::Variant),
        serde_json::json!({"class": "FIELD_UNKNOWN"})
    );
    assert_eq!(
        capability_field("", CapabilityGrammar::Variant),
        serde_json::json!({"class": "VALID", "value": ""}),
        "the variant grammar admits the empty string: no variant"
    );
    assert_eq!(
        capability_field("Linux OS", CapabilityGrammar::Os),
        serde_json::json!({
            "class": "MALFORMED",
            "text_utf8_bytes": 8,
            "text_utf8_sha256": capability_sha256(b"Linux OS"),
        })
    );
}

/// The decoder's refusals: a frame with a chunk missing, reordered, doubled, cut short or
/// corrupted, a marker inside a line, a record outside its canonical serialization, a field
/// outside its grammar, an unreduced endpoint string; and a stream that ran no test, an
/// ignored one or two. Each refusal is fixed text: none carries the bytes it refused.
#[test]
fn the_capability_decoder_refuses_without_printing_what_it_refused() {
    let sample = capability_sample_record();
    let frame = |record: &serde_json::Value| {
        capability_frame(&serde_json::to_vec(record).expect("the record serializes"))
    };
    let stream = |framed: &str| {
        format!(
            "\nrunning 1 test\n{framed}{CAPABILITY_PASS_LINE}\n\ntest result: ok. 1 passed; 0 \
             failed; 0 ignored; 0 measured; 2017 filtered out; finished in 0.01s\n\n"
        )
    };
    let accepted = frame(&sample);
    assert_eq!(capability_decode(&accepted), Ok(sample.clone()));
    assert_eq!(capability_decode(&stream(&accepted)), Ok(sample.clone()));
    assert_eq!(capability_stream_verdict(&stream(&accepted)), Ok(()));

    let lines: Vec<&str> = accepted.lines().collect();
    assert!(lines.len() >= 5, "the sample spans at least three chunks");
    let chunk_hex = |line: &str| line.rsplit(' ').next().unwrap_or_default().to_owned();
    let refuse = |what: &str, stream: &str, refused: &[&str]| {
        let refusal = capability_decode(stream).expect_err(what);
        for bytes in refused {
            assert!(
                !bytes.is_empty() && !refusal.0.contains(bytes),
                "{what}: the refusal carries what it refused"
            );
        }
    };
    let joined = |lines: &[&str]| {
        lines
            .iter()
            .map(|line| format!("{line}\n"))
            .collect::<String>()
    };

    let mut missing = lines.clone();
    let dropped = chunk_hex(missing.remove(2));
    refuse("a missing chunk", &joined(&missing), &[dropped.as_str()]);

    let mut reordered = lines.clone();
    reordered.swap(1, 2);
    refuse(
        "reordered chunks",
        &joined(&reordered),
        &[chunk_hex(lines[1]).as_str()],
    );

    let mut doubled = lines.clone();
    doubled.insert(2, lines[1]);
    refuse(
        "a doubled chunk",
        &joined(&doubled),
        &[chunk_hex(lines[1]).as_str()],
    );

    let cut = lines[1][..lines[1].len() - 2].to_owned();
    let mut short = lines.clone();
    short[1] = cut.as_str();
    refuse(
        "a chunk cut short",
        &joined(&short),
        &[chunk_hex(&cut).as_str()],
    );

    let corrupted_hex = chunk_hex(lines[1])
        .chars()
        .map(|c| {
            if c == '0' {
                '1'
            } else if c == '1' {
                '0'
            } else {
                c
            }
        })
        .collect::<String>();
    let corrupted = lines[1].replace(&chunk_hex(lines[1]), &corrupted_hex);
    let mut flipped = lines.clone();
    flipped[1] = corrupted.as_str();
    refuse(
        "a corrupted chunk",
        &joined(&flipped),
        &[corrupted_hex.as_str()],
    );

    let indented = format!("  {}", lines[1]);
    let mut shifted = lines.clone();
    shifted[1] = indented.as_str();
    refuse(
        "a marker inside a line",
        &joined(&shifted),
        &[chunk_hex(lines[1]).as_str()],
    );

    let pretty = serde_json::to_vec_pretty(&sample).expect("the record serializes");
    refuse(
        "a record outside its canonical serialization",
        &capability_frame(&pretty),
        &[CAPABILITY_RECORD_KIND],
    );

    let mut outside = sample.clone();
    outside["platform"]["daemon_os"] =
        serde_json::json!({"class": "VALID", "value": "Linux-Not-In-Grammar"});
    refuse(
        "a field outside its grammar",
        &frame(&outside),
        &["Linux-Not-In-Grammar"],
    );

    let mut unreduced = sample.clone();
    unreduced["selectors"]["DOCKER_HOST_reduced_class"] =
        serde_json::json!("unix:///run/g7-secret/docker.sock");
    refuse(
        "an unreduced socket",
        &frame(&unreduced),
        &["g7-secret", "unix:"],
    );

    let mut piped = sample.clone();
    piped["scope"]["limits"] = serde_json::json!("npipe:////fileserver-g7/pipe/docker_engine");
    refuse("an unreduced pipe", &frame(&piped), &["fileserver-g7"]);

    for (what, refused) in [
        (
            "no test ran",
            "\nrunning 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; \
             2018 filtered out; finished in 0.00s\n"
                .to_owned(),
        ),
        (
            "the test was ignored",
            format!(
                "\nrunning 1 test\ntest {CAPABILITY_TEST} ... ignored, container capability \
                 observation record\n\ntest result: ok. 0 passed; 0 failed; 1 ignored; 0 \
                 measured; 2017 filtered out; finished in 0.00s\n"
            ),
        ),
        (
            "two tests ran",
            format!(
                "\nrunning 2 tests\n{accepted}{CAPABILITY_PASS_LINE}\ntest \
                 runner::container::tests::other ... ok\n\ntest result: ok. 2 passed; 0 \
                 failed; 0 ignored; 0 measured; 2016 filtered out; finished in 0.01s\n"
            ),
        ),
        (
            "the pass line is split by the record",
            format!(
                "\nrunning 1 test\ntest {CAPABILITY_TEST} ... {accepted}ok\n\ntest result: ok. 1 \
                 passed; 0 failed; 0 ignored; 0 measured; 2017 filtered out; finished in 0.01s\n"
            ),
        ),
    ] {
        assert!(
            capability_stream_verdict(&refused).is_err(),
            "{what}: the stream was accepted"
        );
    }
}

#[cfg(unix)]
#[test]
fn the_capability_observer_rejects_a_network_named_pipe_before_any_daemon_question() {
    let fake = capability_fake(
        "printf '%s\\n' 'npipe:////fileserver-g7/pipe/docker_engine'",
        CAPABILITY_FAKE_UNASKED,
        CAPABILITY_FAKE_UNASKED,
        CAPABILITY_FAKE_UNASKED,
    );
    let control = capability_control("capability-network-pipe", Some(&fake), &[]);
    assert_eq!(
        control.row(),
        ("ENDPOINT_REJECTED", Some("REJECTED npipe-non-local-syntax"))
    );
    assert_eq!(control.asked(), [capability_asked_line(0)]);
    assert_eq!(
        control.ran(),
        [true, true, true, false, false, false, false, false]
    );
    control.assert_absent("network-pipe", &["fileserver-g7", "/pipe/"]);
}

#[cfg(unix)]
#[test]
fn the_capability_observer_refuses_a_multiline_endpoint_before_any_daemon_question() {
    let fake = capability_fake(
        "printf '%s\\n' 'unix:///var/run/docker.sock' 'unix:///var/run/g7-second.sock'",
        CAPABILITY_FAKE_UNASKED,
        CAPABILITY_FAKE_UNASKED,
        CAPABILITY_FAKE_UNASKED,
    );
    let control = capability_control("capability-multiline", Some(&fake), &[]);
    assert_eq!(control.row(), ("ENDPOINT_UNKNOWN", Some("not-one-record")));
    assert_eq!(control.asked(), [capability_asked_line(0)]);
    assert_eq!(
        control.record["platform"]["endpoint_transport"],
        "ENDPOINT_UNKNOWN"
    );
    control.assert_absent("multiline", &["g7-second", "/var/run"]);
}

#[cfg(unix)]
#[test]
fn the_capability_observer_reads_an_unreachable_daemon_without_its_socket_path() {
    let fake = capability_fake(
        CAPABILITY_FAKE_UNIX,
        "printf '%s\\n' 'Cannot connect to the Docker daemon at unix:///var/run/docker.sock. \
         Is the docker daemon running?' >&2; exit 1",
        CAPABILITY_FAKE_UNASKED,
        CAPABILITY_FAKE_UNASKED,
    );
    let control = capability_control("capability-unreachable", Some(&fake), &[]);
    assert_eq!(control.row(), ("DAEMON_UNREACHABLE", None));
    assert_eq!(
        control.record["platform"]["endpoint_transport"],
        "unix-socket-path"
    );
    assert_eq!(control.command(3)["outcome_class"], "EXITED_NONZERO");
    assert_eq!(
        control.ran(),
        [true, true, true, true, false, false, false, false]
    );
    assert_eq!(
        control.asked(),
        [capability_asked_line(0), capability_asked_line(1)]
    );
    control.assert_absent(
        "unreachable",
        &["/var/run", "docker.sock", "Cannot connect"],
    );
}

#[cfg(unix)]
#[test]
fn the_capability_observer_lets_a_daemon_answer_line_override_the_unreachable_shapes() {
    let answer = "Error response from daemon: client version 1.99 is too new";
    let unreachable = "Cannot connect to the Docker daemon. Is the docker daemon running?";
    assert!(
        is_unreachable_diagnostic(unreachable)
            && !is_unreachable_diagnostic(&format!("{answer}\n{unreachable}")),
        "the premise: the second line alone is an unreachable shape, and the daemon's line \
         overrides it"
    );
    let fake = capability_fake(
        CAPABILITY_FAKE_UNIX,
        &format!("printf '%s\\n' '{answer}' '{unreachable}' >&2; exit 1"),
        CAPABILITY_FAKE_UNASKED,
        CAPABILITY_FAKE_UNASKED,
    );
    let control = capability_control("capability-daemon-answer", Some(&fake), &[]);
    assert_eq!(control.row(), ("DAEMON_ERROR", None));
    assert_eq!(control.command(3)["class"], "DAEMON_ERROR");
    control.assert_absent("daemon-answer", &["too new", "Cannot connect"]);
}

#[cfg(unix)]
#[test]
fn the_capability_observer_reads_a_question_past_its_bound_as_a_timeout_not_unreachable() {
    let fake = capability_fake(
        CAPABILITY_FAKE_UNIX,
        "exec sleep 120",
        CAPABILITY_FAKE_UNASKED,
        CAPABILITY_FAKE_UNASKED,
    );
    let control = capability_control("capability-timeout", Some(&fake), &[]);
    assert_eq!(control.row(), ("TIMEOUT", None));
    let p3 = control.command(3);
    assert_eq!(p3["class"], "TIMEOUT");
    assert_eq!(p3["outcome_class"], "TIMEOUT");
    assert_eq!(
        p3["process"]["result"], "output",
        "the product's supervision settled the process and returned"
    );
    assert_eq!(p3["process"]["timed_out"], true);
    assert_eq!(p3["bound_s"], 60);
    assert!(
        p3["process"]["wall_ms"]
            .as_u64()
            .is_some_and(|wall| wall >= 60_000),
        "{p3}"
    );
    assert_eq!(
        control.ran(),
        [true, true, true, true, false, false, false, false]
    );
}

#[cfg(unix)]
#[test]
fn the_capability_observer_keeps_a_daemon_answer_when_its_metadata_is_malformed() {
    let malformed = "MALFORMED-DAEMON-OS-".repeat(15);
    assert_eq!(malformed.len(), 300);
    let fake = capability_fake(
        CAPABILITY_FAKE_UNIX,
        CAPABILITY_FAKE_ANSWERED,
        &capability_fake_metadata(&malformed),
        CAPABILITY_FAKE_NO_IMAGE,
    );
    let control = capability_control("capability-malformed-metadata", Some(&fake), &[]);
    assert_eq!(control.row(), ("DAEMON_ANSWERED", None));
    assert_eq!(control.record["daemon_metadata"], "INCOMPLETE");
    assert_eq!(control.command(4)["class"], "METADATA_INCOMPLETE");
    assert_eq!(control.command(4)["reason"], "fields-not-valid");
    assert_eq!(
        control.record["platform"]["daemon_os"],
        serde_json::json!({
            "class": "MALFORMED",
            "text_utf8_bytes": 300,
            "text_utf8_sha256": capability_sha256(malformed.as_bytes()),
        })
    );
    assert_eq!(
        control.record["platform"]["daemon_arch"],
        serde_json::json!({"class": "VALID", "value": "amd64"})
    );
    assert_eq!(control.ran(), [true; 8]);
    control.assert_absent("malformed-metadata", &["MALFORMED-DAEMON-OS"]);
}

#[cfg(unix)]
#[test]
fn the_capability_observer_asks_nothing_when_both_selectors_are_present() {
    let fake = capability_fake(
        CAPABILITY_FAKE_UNIX,
        CAPABILITY_FAKE_ANSWERED,
        &capability_fake_metadata("linux"),
        CAPABILITY_FAKE_NO_IMAGE,
    );
    let control = capability_control(
        "capability-both-selectors",
        Some(&fake),
        &[
            ("DOCKER_HOST", "unix:///var/run/docker.sock"),
            ("DOCKER_CONTEXT", "g7-context-name"),
        ],
    );
    assert_eq!(
        control.row(),
        ("ENDPOINT_UNKNOWN", Some("both-selectors-present"))
    );
    assert!(control.invocations.is_none(), "{:?}", control.invocations);
    assert_eq!(control.record["docker_commands_asked"], 0);
    assert_eq!(
        control.ran(),
        [true, false, false, false, false, false, false, false]
    );
    assert_eq!(control.record["selectors"]["DOCKER_CONTEXT"], "present");
    assert_eq!(
        control.record["selectors"]["DOCKER_HOST_reduced_class"],
        "unix-socket-path"
    );
    control.assert_absent("both-selectors", &["g7-context-name", "/var/run"]);
}

#[cfg(unix)]
#[test]
fn the_capability_observer_reads_disagreeing_selectors_as_unknown() {
    let fake = capability_fake(
        CAPABILITY_FAKE_UNIX,
        CAPABILITY_FAKE_ANSWERED,
        &capability_fake_metadata("linux"),
        CAPABILITY_FAKE_NO_IMAGE,
    );
    let control = capability_control(
        "capability-disagreement",
        Some(&fake),
        &[("DOCKER_HOST", "tcp://127.0.0.1:2375")],
    );
    assert_eq!(
        control.row(),
        ("ENDPOINT_UNKNOWN", Some("selector-disagreement"))
    );
    assert_eq!(
        control.record["selectors"]["DOCKER_HOST_reduced_class"],
        "REJECTED tcp"
    );
    assert_eq!(control.command(2)["fields"]["selector_agreement"], false);
    assert_eq!(control.asked(), [capability_asked_line(0)]);
    control.assert_absent("disagreement", &["127.0.0.1", "/var/run"]);
}

#[cfg(unix)]
#[test]
fn the_capability_observer_reads_an_absent_image_without_pulling_it() {
    let present = capability_fake_record(&[
        &format!("sha256:{}", "0123456789abcdef".repeat(4)),
        "linux",
        "amd64",
        "",
    ]);
    let image = format!(
        "case \"$3\" in\n\
         alpine:3.20) {present} ;;\n\
         busybox:latest) printf '%s\\n' '[]'; printf '%s\\n' 'Error response from daemon: No \
         such image: busybox:latest' >&2; exit 1 ;;\n\
         *) printf '%s\\n' 'Error response from daemon: the image store is unavailable' >&2; \
         exit 1 ;;\n\
         esac"
    );
    let fake = capability_fake(
        CAPABILITY_FAKE_UNIX,
        CAPABILITY_FAKE_ANSWERED,
        &capability_fake_metadata("linux"),
        &image,
    );
    let control = capability_control("capability-absent-image", Some(&fake), &[]);
    assert_eq!(control.row(), ("DAEMON_ANSWERED", None));
    assert_eq!(control.record["daemon_metadata"], "COMPLETE");
    assert_eq!(
        control.record["images"],
        serde_json::json!([
            {"reference": "alpine:3.20", "class": "IMAGE_PRESENT"},
            {"reference": "busybox:latest", "class": "IMAGE_ABSENT"},
            {"reference": "debian:stable-slim", "class": "IMAGE_ERROR"},
        ])
    );
    assert_eq!(
        control.command(5)["fields"]["image"]["image_variant"],
        serde_json::json!({"class": "VALID", "value": ""})
    );
    assert_eq!(
        control.record["platform"]["daemon_os"],
        serde_json::json!({"class": "VALID", "value": "linux"})
    );
    let asked = control.asked();
    assert_eq!(
        asked,
        (0..6).map(capability_asked_line).collect::<Vec<_>>(),
        "every question once, in order"
    );
    let recorded: Vec<&str> = control.record["commands"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|command| command["argv"].as_array())
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .collect();
    assert!(
        !recorded.is_empty()
            && asked.iter().all(|line| !line.contains("pull"))
            && recorded.iter().all(|arg| !arg.contains("pull")),
        "a pull was asked or recorded: {asked:?} {recorded:?}"
    );
    control.assert_absent("absent-image", &["image store", "/var/run"]);
}

#[test]
fn an_unanswered_docker_question_names_the_end_it_met_and_the_time_it_ran() {
    use crate::agent::ProcessOutput;
    let cli = DockerCli::default();
    let op = RuntimeOp::ListByLabel;
    let args = ["ps", "--all"];
    let signal = ProcessOutput {
        code: None,
        stdout: String::new(),
        stderr: String::new(),
        duration: Duration::from_micros(4_999),
        timed_out: false,
        output_limited: false,
    };
    let bound = ProcessOutput {
        duration: Duration::from_millis(60_012),
        timed_out: true,
        ..signal.clone()
    };
    let bound_and_limit = ProcessOutput {
        duration: Duration::from_millis(60_004),
        timed_out: true,
        output_limited: true,
        ..signal.clone()
    };
    let limit = ProcessOutput {
        duration: Duration::from_millis(2_740),
        output_limited: true,
        ..signal.clone()
    };
    assert_eq!(
        cli.answer_within(op, "census", &args, Ok(bound)),
        Err(RuntimeError::Failed {
            operation: op,
            detail: "`docker ps --all` ended before it answered: the bound it was asked under \
                     passed, its invocation was cancelled, or a signal ended it; the end it met \
                     was its bound, after 60012 ms"
                .to_owned(),
        })
    );
    assert_eq!(
        cli.answer_within(op, "census", &args, Ok(bound_and_limit)),
        Err(RuntimeError::Failed {
            operation: op,
            detail: "`docker ps --all` ended before it answered: the bound it was asked under \
                     passed, its invocation was cancelled, or a signal ended it; the end it met \
                     was its bound, after 60004 ms"
                .to_owned(),
        })
    );
    assert_eq!(
        cli.answer_within(op, "census", &args, Ok(limit)),
        Err(RuntimeError::Failed {
            operation: op,
            detail: "`docker ps --all` ended before it answered: the bound it was asked under \
                     passed, its invocation was cancelled, or a signal ended it; the end it met \
                     was the output limit or a signal, after 2740 ms"
                .to_owned(),
        })
    );
    assert_eq!(
        cli.answer_within(op, "census", &args, Ok(signal)),
        Err(RuntimeError::Failed {
            operation: op,
            detail: "`docker ps --all` ended before it answered: the bound it was asked under \
                     passed, its invocation was cancelled, or a signal ended it; the end it met \
                     was a signal, after 4 ms"
                .to_owned(),
        })
    );
}

#[test]
fn an_unanswered_docker_question_names_its_cancellation_only_when_its_stop_fired() {
    use crate::agent::ProcessOutput;
    let cli = DockerCli::default();
    let op = RuntimeOp::Observe;
    let args = ["ps", "--all"];
    let signal = ProcessOutput {
        code: None,
        stdout: String::new(),
        stderr: String::new(),
        duration: Duration::from_millis(1_250),
        timed_out: false,
        output_limited: false,
    };
    let cancelled = crate::runner::Cancellation::new();
    cancelled.cancel();
    let live = crate::runner::Cancellation::new();

    let mut cancelled_answer = None;
    let stopped = cli.answer_recording_stop(op, "container", &args, &cancelled, |stop| {
        cancelled_answer = Some(stop());
        Ok(signal.clone())
    });
    assert_eq!(cancelled_answer, Some(true));
    assert_eq!(
        stopped,
        Err(RuntimeError::Failed {
            operation: op,
            detail: "`docker ps --all` ended before it answered: the bound it was asked under \
                     passed, its invocation was cancelled, or a signal ended it; the end it met \
                     was its invocation's cancellation, after 1250 ms"
                .to_owned(),
        })
    );

    let mut live_answer = None;
    let unstopped = cli.answer_recording_stop(op, "container", &args, &live, |stop| {
        live_answer = Some(stop());
        Ok(signal.clone())
    });
    assert_eq!(live_answer, Some(false));
    assert_eq!(
        unstopped,
        Err(RuntimeError::Failed {
            operation: op,
            detail: "`docker ps --all` ended before it answered: the bound it was asked under \
                     passed, its invocation was cancelled, or a signal ended it; the end it met \
                     was a signal, after 1250 ms"
                .to_owned(),
        })
    );

    assert_eq!(
        cli.answer_recording_stop(op, "container", &args, &cancelled, |_| Ok(signal)),
        Err(RuntimeError::Failed {
            operation: op,
            detail: "`docker ps --all` ended before it answered: the bound it was asked under \
                     passed, its invocation was cancelled, or a signal ended it; the end it met \
                     was a signal, after 1250 ms"
                .to_owned(),
        })
    );
}

#[test]
fn an_unanswered_docker_question_names_its_cancellation_even_when_its_output_was_limited() {
    use crate::agent::ProcessOutput;
    let cli = DockerCli::default();
    let op = RuntimeOp::Observe;
    let args = ["ps", "--all"];
    let limited = ProcessOutput {
        code: None,
        stdout: String::new(),
        stderr: String::new(),
        duration: Duration::from_millis(27),
        timed_out: false,
        output_limited: true,
    };
    let cancelled = crate::runner::Cancellation::new();
    cancelled.cancel();

    let mut cancelled_answer = None;
    let stopped = cli.answer_recording_stop(op, "container", &args, &cancelled, |stop| {
        cancelled_answer = Some(stop());
        Ok(limited)
    });
    assert_eq!(cancelled_answer, Some(true));
    assert_eq!(
        stopped,
        Err(RuntimeError::Failed {
            operation: op,
            detail: "`docker ps --all` ended before it answered: the bound it was asked under \
                     passed, its invocation was cancelled, or a signal ended it; the end it met \
                     was its invocation's cancellation, after 27 ms"
                .to_owned(),
        })
    );
}
