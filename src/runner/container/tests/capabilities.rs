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

/// The observer's entries and the facts its questions established.
#[derive(Default)]
pub(super) struct CapabilityObserver {
    commands: Vec<serde_json::Value>,
    asked: usize,
    endpoint_transport: Option<&'static str>,
    metadata: Option<serde_json::Map<String, serde_json::Value>>,
    metadata_complete: Option<bool>,
    images: Vec<serde_json::Value>,
}

impl CapabilityObserver {
    /// One question through the product's bounded, contained and settled process path, the
    /// one `DockerCli::question` takes: `docker_command`, the Spawn/Terminate sites, no
    /// stdin, no leases, no stop predicate, no hooks.
    fn ask(&mut self, question: &CapabilityQuestion) -> CapabilityAsked {
        self.asked += 1;
        let began = crate::util::test_ambient::instant_now();
        let outcome = crate::agent::proc::run_with_timeout_classified(
            crate::topology::effects::ProcessSite::Spawn,
            crate::topology::effects::ProcessSite::Terminate,
            super::super::docker_command(&question.args),
            &[],
            None,
            question.bound,
            &[],
            &|| false,
            &mut crate::agent::proc::NoHooks,
        );
        let wall = began.elapsed();
        CapabilityAsked {
            answer: capability_settled(question.id, outcome),
            wall,
        }
    }

    fn gate(&mut self, questions: &[CapabilityQuestion], from: usize, gated_by: &str) {
        for question in &questions[from..] {
            self.commands
                .push(capability_not_run_json(question, gated_by));
        }
    }
}
/// E0, then P1-P5 under their gates. Returns the reduced selectors and the row: the first
/// terminal class, in order E0, P1, P2, P3, with its reason.
pub(super) fn capability_observe(
    observer: &mut CapabilityObserver,
) -> (serde_json::Value, &'static str, Option<&'static str>) {
    let questions = capability_questions();

    // E0, by name only. DOCKER_HOST's value is classified here and dropped with this scope.
    let [host_name, context_name, config_name] = CAPABILITY_SELECTORS;
    let host = crate::util::test_ambient::env_var_os(host_name)
        .map(|value| capability_endpoint(&value.to_string_lossy()));
    let context = crate::util::test_ambient::env_var_os(context_name).is_some();
    let config = crate::util::test_ambient::env_var_os(config_name).is_some();
    let presence = |present: bool| if present { "present" } else { "absent" };
    let selectors = serde_json::json!({
        "DOCKER_HOST": presence(host.is_some()),
        "DOCKER_HOST_reduced_class": host.map(CapabilityEndpoint::class),
        "DOCKER_CONTEXT": presence(context),
        "DOCKER_CONFIG": presence(config),
    });
    let both = host.is_some() && context;
    observer.commands.push(capability_e0_json(both));
    if both {
        observer.commands.push(capability_p1_json(None));
        observer.gate(&questions, 0, "E0");
        return (
            selectors,
            "ENDPOINT_UNKNOWN",
            Some("both-selectors-present"),
        );
    }

    // P1, in process, as DockerCli::available asks it. The path is not kept.
    let present = crate::util::find_program(super::super::DOCKER_PROGRAM).is_some();
    observer.commands.push(capability_p1_json(Some(present)));
    if !present {
        observer.gate(&questions, 0, "P1");
        return (selectors, "EXECUTABLE_ABSENT", None);
    }

    // P2: the endpoint the CLI resolved, reduced in memory and cross-checked.
    let p2 = observer.ask(&questions[0]);
    let endpoint = match &p2.answer {
        Ok(output) if capability_outcome(&p2.answer) == "EXITED_0" => {
            capability_endpoint(&output.stdout)
        }
        _ => CapabilityEndpoint::Unknown(capability_outcome(&p2.answer)),
    };
    let agreement = host.map(|host| host.class() == endpoint.class());
    observer.endpoint_transport = Some(endpoint.class());
    observer.commands.push(capability_asked_json(
        &questions[0],
        &p2,
        CapabilityVerdict {
            class: endpoint.class(),
            reason: endpoint.reason(),
            fields: serde_json::json!({
                "endpoint_transport": endpoint.class(),
                "selector_agreement": agreement,
            }),
        },
    ));
    if let CapabilityEndpoint::Unknown(reason) = endpoint {
        observer.gate(&questions, 1, "P2");
        return (selectors, "ENDPOINT_UNKNOWN", Some(reason));
    }
    if agreement == Some(false) {
        observer.gate(&questions, 1, "P2");
        return (selectors, "ENDPOINT_UNKNOWN", Some("selector-disagreement"));
    }
    if let CapabilityEndpoint::Rejected(class) = endpoint {
        observer.gate(&questions, 1, "P2");
        return (selectors, "ENDPOINT_REJECTED", Some(class));
    }

    // P3: the daemon's answer, through the product's own probe and classifier.
    let p3 = observer.ask(&questions[1]);
    let verdict = capability_p3(&p3.answer);
    let (class, reason) = (verdict.class, verdict.reason);
    observer
        .commands
        .push(capability_asked_json(&questions[1], &p3, verdict));
    if class != "DAEMON_ANSWERED" {
        observer.gate(&questions, 2, "P3");
        return (selectors, class, reason);
    }

    // P4: selected client and daemon fields; their completeness is reported apart.
    let p4 = observer.ask(&questions[2]);
    let (verdict, metadata) = capability_p4(&p4.answer);
    observer.metadata_complete = Some(verdict.class == "METADATA_COMPLETE");
    observer.metadata = metadata;
    observer
        .commands
        .push(capability_asked_json(&questions[2], &p4, verdict));

    // P5: three literal references, inspected and never pulled.
    for question in &questions[3..] {
        let asked = observer.ask(question);
        let reference = question.reference.unwrap_or_default();
        let verdict = capability_p5(reference, &asked.answer);
        observer
            .images
            .push(serde_json::json!({"reference": reference, "class": verdict.class}));
        observer
            .commands
            .push(capability_asked_json(question, &asked, verdict));
    }
    (selectors, "DAEMON_ANSWERED", None)
}

/// The whole record: the binding, the reduced selectors, every command in order, the row, the
/// image sub-rows, and the platform facts kept apart.
pub(super) fn capability_record(
    binding: serde_json::Value,
    selectors: serde_json::Value,
    observer: &CapabilityObserver,
    class: &str,
    reason: Option<&str>,
) -> serde_json::Value {
    let fact = |name: &str| {
        observer
            .metadata
            .as_ref()
            .and_then(|fields| fields.get(name))
            .cloned()
            .unwrap_or_else(|| serde_json::json!("NOT_OBSERVED"))
    };
    let images: Vec<serde_json::Value> = if observer.images.is_empty() {
        CAPABILITY_P5_REFERENCES
            .iter()
            .map(|reference| serde_json::json!({"reference": reference, "class": "NOT_OBSERVED"}))
            .collect()
    } else {
        observer.images.clone()
    };
    let role = if std::env::consts::OS == "linux" {
        "CONTROL"
    } else {
        "OBSERVATION"
    };
    let metadata = match observer.metadata_complete {
        Some(true) => "COMPLETE",
        Some(false) => "INCOMPLETE",
        None => "NOT_OBSERVED",
    };
    serde_json::json!({
        "record_kind": CAPABILITY_RECORD_KIND,
        "protocol_version": CAPABILITY_PROTOCOL_VERSION,
        "test": CAPABILITY_TEST,
        "binding": binding,
        "selectors": selectors,
        "commands": observer.commands,
        "docker_commands_asked": observer.asked,
        "row": {"class": class, "reason": reason, "role": role},
        "daemon_metadata": metadata,
        "images": images,
        "platform": {
            "coordinator_os": std::env::consts::OS,
            "coordinator_arch": std::env::consts::ARCH,
            "client_os": fact("client_os"),
            "client_arch": fact("client_arch"),
            "daemon_os": fact("daemon_os"),
            "daemon_arch": fact("daemon_arch"),
            "daemon_platform_name": fact("daemon_platform_name"),
            "endpoint_transport": observer.endpoint_transport.unwrap_or("NOT_OBSERVED"),
            "execution_location": "NOT_ESTABLISHED",
        },
        "m2_effect": "NONE",
        "scope": {
            "questions": "read-only questions to the container CLI and, through it, its daemon: \
                          E0 and P1-P5 of the version-2 contract, each through the product's \
                          bounded process path; no pull, create, start or configuration",
            "reduction": "endpoint-sensitive output is classified in memory; the record keeps \
                          classes, grammar-checked fields, and UTF-8 text lengths and SHA-256 \
                          digests (capture_representation utf8_lossy), never an endpoint, a \
                          path, a context name or diagnostic text",
            "limits": "a capability class is an observation, not M2 acceptance, N/A or a \
                       waiver; endpoint_transport is syntax, not proof of a physical machine; \
                       execution_location is NOT_ESTABLISHED; a Linux row is an observer \
                       CONTROL",
        },
    })
}
/// The record's shape: its constants, binding, selectors, every command, the row, the images
/// and the platform facts, each field a value its grammar admits.
pub(super) fn capability_validate(record: &serde_json::Value) -> Result<(), CapabilityRefusal> {
    let top = capability_object(
        record,
        &[
            "binding",
            "commands",
            "daemon_metadata",
            "docker_commands_asked",
            "images",
            "m2_effect",
            "platform",
            "protocol_version",
            "record_kind",
            "row",
            "scope",
            "selectors",
            "test",
        ],
        "the record",
    )?;
    capability_require(
        top["record_kind"] == CAPABILITY_RECORD_KIND
            && top["protocol_version"] == CAPABILITY_PROTOCOL_VERSION
            && top["test"] == CAPABILITY_TEST
            && top["m2_effect"] == "NONE",
        "the record's kind, protocol version, test or M2 effect",
    )?;

    let binding = capability_object(
        &top["binding"],
        &[
            "ci",
            "crate_version",
            "github_sha_equals_source_head",
            "runner_os_agrees",
            "source_head",
            "source_tracked_changes",
            "source_tree",
            "test_exe_bytes",
            "test_exe_sha256",
        ],
        "the binding",
    )?;
    capability_require(
        binding["source_head"]
            .as_str()
            .is_some_and(capability_object_id)
            && binding["source_tree"]
                .as_str()
                .is_some_and(capability_object_id)
            && binding["source_tracked_changes"].is_boolean()
            && binding["test_exe_sha256"]
                .as_str()
                .is_some_and(|digest| capability_lower_hex(digest, 64))
            && binding["test_exe_bytes"]
                .as_u64()
                .is_some_and(|bytes| bytes > 0)
            && binding["crate_version"]
                .as_str()
                .is_some_and(|version| CapabilityGrammar::Version.admits(version))
            && (binding["runner_os_agrees"].is_null() || binding["runner_os_agrees"] == true)
            && (binding["github_sha_equals_source_head"].is_null()
                || binding["github_sha_equals_source_head"].is_boolean()),
        "the binding's head, tree, executable, crate version or provenance flags",
    )?;
    let ci = capability_object(&binding["ci"], &["state", "variables"], "the CI provenance")?;
    let variables = capability_object(&ci["variables"], &CAPABILITY_CI_VARIABLES, "the CI fields")?;
    let set = variables.values().filter(|value| !value.is_null()).count();
    capability_require(
        variables
            .values()
            .all(|value| value.is_null() || value.is_string())
            && ci["state"] == if set > 0 { "present" } else { "absent" },
        "the CI provenance's state or fields",
    )?;

    let selectors = capability_object(
        &top["selectors"],
        &[
            "DOCKER_CONFIG",
            "DOCKER_CONTEXT",
            "DOCKER_HOST",
            "DOCKER_HOST_reduced_class",
        ],
        "the selectors",
    )?;
    let presence = |value: &serde_json::Value| value == "present" || value == "absent";
    let reduced = &selectors["DOCKER_HOST_reduced_class"];
    capability_require(
        presence(&selectors["DOCKER_HOST"])
            && presence(&selectors["DOCKER_CONTEXT"])
            && presence(&selectors["DOCKER_CONFIG"])
            && if selectors["DOCKER_HOST"] == "present" {
                reduced
                    .as_str()
                    .is_some_and(|class| CAPABILITY_ENDPOINT_CLASSES.contains(&class))
            } else {
                reduced.is_null()
            },
        "the selectors' presence or DOCKER_HOST's reduced class",
    )?;

    let questions = capability_questions();
    let Some(commands) = top["commands"]
        .as_array()
        .filter(|commands| commands.len() == 2 + questions.len())
    else {
        return capability_refused("the record does not list E0, P1 and six questions");
    };
    let e0 = capability_object(
        &commands[0],
        &["class", "id", "kind", "ran", "reason"],
        "E0",
    )?;
    capability_require(
        e0["id"] == "E0"
            && e0["kind"] == "in-process"
            && e0["ran"] == true
            && ((e0["class"] == "PROCEEDS" && e0["reason"].is_null())
                || (e0["class"] == "ENDPOINT_UNKNOWN" && e0["reason"] == "both-selectors-present")),
        "E0",
    )?;
    let p1 = capability_object(
        &commands[1],
        &["class", "id", "kind", "present", "ran", "reason"],
        "P1",
    )?;
    capability_require(
        p1["id"] == "P1"
            && p1["kind"] == "in-process"
            && match (p1["ran"].as_bool(), p1["class"].as_str()) {
                (Some(true), Some("PRESENT")) => p1["present"] == true && p1["reason"].is_null(),
                (Some(true), Some("EXECUTABLE_ABSENT")) => {
                    p1["present"] == false && p1["reason"].is_null()
                }
                (Some(false), Some("NOT_OBSERVED")) => {
                    p1["present"].is_null() && p1["reason"] == "gated-by-E0"
                }
                _ => false,
            },
        "P1",
    )?;
    for (question, entry) in questions.iter().zip(&commands[2..]) {
        capability_command_ok(question, entry)?;
    }

    let row = capability_object(&top["row"], &["class", "reason", "role"], "the row")?;
    capability_require(
        row["class"]
            .as_str()
            .is_some_and(|class| CAPABILITY_ROWS.contains(&class))
            && (row["role"] == "CONTROL" || row["role"] == "OBSERVATION")
            && (row["reason"].is_null() || row["reason"].is_string()),
        "the row",
    )?;
    capability_require(
        top["daemon_metadata"]
            .as_str()
            .is_some_and(|metadata| ["COMPLETE", "INCOMPLETE", "NOT_OBSERVED"].contains(&metadata))
            && top["docker_commands_asked"]
                .as_u64()
                .is_some_and(|asked| asked <= 6),
        "the daemon metadata status or the count of questions asked",
    )?;
    let Some(images) = top["images"].as_array().filter(|images| images.len() == 3) else {
        return capability_refused("the record does not list the three image references");
    };
    for (image, reference) in images.iter().zip(CAPABILITY_P5_REFERENCES) {
        let image = capability_object(image, &["class", "reference"], "an image sub-row")?;
        capability_require(
            image["reference"] == reference
                && image["class"].as_str().is_some_and(|class| {
                    [
                        "IMAGE_PRESENT",
                        "IMAGE_ABSENT",
                        "IMAGE_ERROR",
                        "NOT_OBSERVED",
                    ]
                    .contains(&class)
                        || CAPABILITY_OUTCOMES.contains(&class)
                }),
            "an image sub-row",
        )?;
    }

    let platform = capability_object(
        &top["platform"],
        &[
            "client_arch",
            "client_os",
            "coordinator_arch",
            "coordinator_os",
            "daemon_arch",
            "daemon_os",
            "daemon_platform_name",
            "endpoint_transport",
            "execution_location",
        ],
        "the platform facts",
    )?;
    capability_require(
        platform["execution_location"] == "NOT_ESTABLISHED"
            && platform["coordinator_os"] == std::env::consts::OS
            && platform["coordinator_arch"]
                .as_str()
                .is_some_and(|arch| CapabilityGrammar::Arch.admits(arch))
            && (platform["endpoint_transport"] == "NOT_OBSERVED"
                || platform["endpoint_transport"]
                    .as_str()
                    .is_some_and(|class| CAPABILITY_ENDPOINT_CLASSES.contains(&class))),
        "the platform facts",
    )?;
    for (name, grammar) in [
        ("client_os", CapabilityGrammar::Os),
        ("client_arch", CapabilityGrammar::Arch),
        ("daemon_os", CapabilityGrammar::Os),
        ("daemon_arch", CapabilityGrammar::Arch),
        ("daemon_platform_name", CapabilityGrammar::PlatformName),
    ] {
        capability_require(
            platform[name] == "NOT_OBSERVED" || capability_field_ok(&platform[name], grammar),
            "a platform fact read from P4",
        )?;
    }
    capability_require(
        top["scope"]
            .as_object()
            .is_some_and(|scope| scope.values().all(serde_json::Value::is_string)),
        "the scope statements",
    )
}
/// A record the decoder accepts, made without a daemon or a binding: the executable-absent
/// row with fixed provenance.
pub(super) fn capability_sample_record() -> serde_json::Value {
    let questions = capability_questions();
    let mut observer = CapabilityObserver::default();
    observer.commands.push(capability_e0_json(false));
    observer.commands.push(capability_p1_json(Some(false)));
    observer.gate(&questions, 0, "P1");
    let variables: serde_json::Map<String, serde_json::Value> = CAPABILITY_CI_VARIABLES
        .iter()
        .map(|name| ((*name).to_owned(), serde_json::Value::Null))
        .collect();
    let binding = serde_json::json!({
        "source_head": "a".repeat(40),
        "source_tree": "b".repeat(40),
        "source_tracked_changes": false,
        "test_exe_sha256": "c".repeat(64),
        "test_exe_bytes": 1024,
        "crate_version": env!("CARGO_PKG_VERSION"),
        "ci": {"state": "absent", "variables": variables},
        "runner_os_agrees": null,
        "github_sha_equals_source_head": null,
    });
    let selectors = serde_json::json!({
        "DOCKER_HOST": "absent",
        "DOCKER_HOST_reduced_class": null,
        "DOCKER_CONTEXT": "absent",
        "DOCKER_CONFIG": "absent",
    });
    capability_record(binding, selectors, &observer, "EXECUTABLE_ABSENT", None)
}
#[cfg(unix)]
#[test]
fn the_capability_observer_rejects_an_ssh_endpoint_and_keeps_its_parts_out_of_the_record() {
    let fake = capability_fake(
        "printf '%s\\n' 'ssh://user@host:22'",
        CAPABILITY_FAKE_UNASKED,
        CAPABILITY_FAKE_UNASKED,
        CAPABILITY_FAKE_UNASKED,
    );
    let control = capability_control("capability-ssh", Some(&fake), &[]);
    assert_eq!(control.row(), ("ENDPOINT_REJECTED", Some("REJECTED ssh")));
    assert_eq!(
        control.record["platform"]["endpoint_transport"],
        "REJECTED ssh"
    );
    assert_eq!(
        control.ran(),
        [true, true, true, false, false, false, false, false]
    );
    assert_eq!(control.asked(), [capability_asked_line(0)]);
    assert_eq!(control.record["docker_commands_asked"], 1);
    control.assert_absent("ssh", &["user", "host:22"]);
}

#[cfg(unix)]
#[test]
fn the_capability_observer_spawns_nothing_without_a_docker_executable() {
    let control = capability_control("capability-no-executable", None, &[]);
    assert_eq!(control.row(), ("EXECUTABLE_ABSENT", None));
    assert!(control.invocations.is_none(), "{:?}", control.invocations);
    assert_eq!(control.record["docker_commands_asked"], 0);
    assert_eq!(control.command(1)["present"], false);
    assert_eq!(
        control.ran(),
        [true, true, false, false, false, false, false, false]
    );
    assert_eq!(control.record["daemon_metadata"], "NOT_OBSERVED");
}
