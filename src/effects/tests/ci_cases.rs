#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

const PACKAGE: &str = "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";

pub(super) fn host_unit_cases() -> [(&'static str, String, bool, Option<&'static str>); 10] {
    [
        ("host-unit-plain", PACKAGE.to_owned(), false, None),
        (
            "host-unit-build-file",
            PACKAGE.to_owned(),
            true,
            Some("build.rs"),
        ),
        (
            "host-unit-named-build",
            format!("{PACKAGE}build = \"gen.rs\"\n"),
            false,
            Some("[package] build = \"gen.rs\""),
        ),
        (
            "host-unit-build-disabled",
            format!("{PACKAGE}build = false\n"),
            true,
            None,
        ),
        (
            "host-unit-proc-macro",
            format!("{PACKAGE}\n[lib]\nproc-macro = true\n"),
            false,
            Some("proc-macro"),
        ),
        (
            "host-unit-proc-macro-underscore",
            format!("{PACKAGE}\n[lib]\nproc_macro = true\n"),
            false,
            Some("proc_macro"),
        ),
        (
            "host-unit-crate-type-proc-macro",
            format!("{PACKAGE}\n[lib]\ncrate-type = [\"proc-macro\"]\n"),
            false,
            Some("crate-type"),
        ),
        (
            "host-unit-crate-type-underscore-proc-macro",
            format!("{PACKAGE}\n[lib]\ncrate_type = [\"proc-macro\"]\n"),
            false,
            Some("crate_type"),
        ),
        (
            "host-unit-crate-type-library",
            format!("{PACKAGE}\n[lib]\ncrate-type = [\"cdylib\", \"rlib\"]\n"),
            false,
            None,
        ),
        (
            "host-unit-workspace",
            format!("{PACKAGE}\n[workspace]\n"),
            false,
            Some("workspace"),
        ),
    ]
}

pub(super) fn assert_host_unit_complaints(tag: &str, complaints: &[String], cause: Option<&str>) {
    match cause {
        None => assert!(
            complaints.is_empty(),
            "{tag}: the package declares no host unit, yet: {complaints:?}"
        ),
        Some(cause) => {
            assert_eq!(
                complaints.len(),
                1,
                "{tag}: one host unit, so one complaint naming `{cause}`: {complaints:?}"
            );
            assert!(
                complaints.iter().all(|complaint| complaint.contains(cause)),
                "{tag}: the complaint does not name `{cause}`: {complaints:?}"
            );
        }
    }
}

#[cfg(target_os = "linux")]
pub(super) const HOSTED: &str = "TEST_WINDOWS_HOSTED_RESULT";

#[cfg(target_os = "linux")]
const NOT_SUCCESS: [&str; 4] = ["failure", "cancelled", "skipped", "abandoned"];

#[cfg(target_os = "linux")]
pub(super) fn assert_aggregate_gate_matrix(
    gates: &[&str],
    passes: impl Fn(&[(&str, &str)]) -> bool,
) {
    let mut wrong = Vec::new();
    let heavy_gates: Vec<&str> = gates
        .iter()
        .copied()
        .filter(|name| {
            name.ends_with("_RESULT")
                && *name != "CLASSIFY_RESULT"
                && *name != "FINDINGS_GATES_RESULT"
        })
        .collect();
    assert!(
        heavy_gates.contains(&HOSTED) && heavy_gates.len() > 1,
        "the aggregate does not read the hosted Windows shards and sibling heavy gates: \
         {heavy_gates:?}"
    );

    for (event, mode) in [
        ("merge_group", "full"),
        ("push", "full"),
        ("pull_request", "full"),
        ("pull_request", ""),
        ("pull_request", "unknown"),
    ] {
        let mut env: Vec<(&str, &str)> = vec![
            ("EVENT_NAME", event),
            ("CLASSIFY_MODE", mode),
            ("CLASSIFY_RESULT", "success"),
            ("FINDINGS_GATES_RESULT", "skipped"),
        ];
        for gate in &heavy_gates {
            env.push((*gate, "success"));
        }
        if !passes(&env) {
            wrong.push(format!(
                "event={event} mode={mode}: classify and every heavy gate succeeded, but the \
                 aggregate failed"
            ));
        }
        for result in NOT_SUCCESS {
            let mut bad = env.clone();
            bad[2].1 = result;
            if passes(&bad) {
                wrong.push(format!(
                    "event={event} mode={mode}: CLASSIFY_RESULT={result} passed the aggregate"
                ));
            }
        }
        for gate in &heavy_gates {
            for result in NOT_SUCCESS {
                let mut bad = env.clone();
                for (k, v) in &mut bad {
                    if k == gate {
                        *v = result;
                    }
                }
                if passes(&bad) {
                    wrong.push(format!(
                        "event={event} mode={mode}: `{gate}` was `{result}` and every other \
                         gate succeeded: the aggregate passed"
                    ));
                }
            }
        }
    }

    for event in ["merge_group", "push"] {
        let mut env: Vec<(&str, &str)> = vec![
            ("EVENT_NAME", event),
            ("CLASSIFY_MODE", "findings_only"),
            ("CLASSIFY_RESULT", "success"),
            ("FINDINGS_GATES_RESULT", "success"),
        ];
        for gate in &heavy_gates {
            env.push((*gate, "skipped"));
        }
        if passes(&env) {
            wrong.push(format!(
                "event={event} with CLASSIFY_MODE=findings_only and skipped heavy gates \
                 passed the aggregate"
            ));
        }
    }

    let mut fast_env: Vec<(&str, &str)> = vec![
        ("EVENT_NAME", "pull_request"),
        ("CLASSIFY_MODE", "findings_only"),
        ("CLASSIFY_RESULT", "success"),
        ("FINDINGS_GATES_RESULT", "success"),
    ];
    for gate in &heavy_gates {
        fast_env.push((*gate, "skipped"));
    }
    if !passes(&fast_env) {
        wrong.push(
            "findings_only pull_request with classify+findings-gates green and heavy gates \
             skipped failed the aggregate"
                .to_owned(),
        );
    }
    for result in NOT_SUCCESS {
        let mut bad_classify = fast_env.clone();
        bad_classify[2].1 = result;
        if passes(&bad_classify) {
            wrong.push(format!(
                "findings_only pull_request: CLASSIFY_RESULT={result} passed the aggregate"
            ));
        }
        let mut bad_fg = fast_env.clone();
        bad_fg[3].1 = result;
        if passes(&bad_fg) {
            wrong.push(format!(
                "findings_only pull_request: FINDINGS_GATES_RESULT={result} passed the \
                 aggregate"
            ));
        }
    }
    for gate in &heavy_gates {
        for result in ["failure", "cancelled", "abandoned"] {
            let mut bad = fast_env.clone();
            for (k, v) in &mut bad {
                if k == gate {
                    *v = result;
                }
            }
            if passes(&bad) {
                wrong.push(format!(
                    "findings_only pull_request: `{gate}` was `{result}` and passed the \
                     aggregate"
                ));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "the aggregate does not enforce the full and findings_only gate contracts:\n{}",
        wrong.join("\n")
    );
}
