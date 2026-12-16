#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn engine_limits_default_when_nothing_configures_them() {
    let mut warnings = Vec::new();
    let cfg = load(None, &hermetic(), Some(&missing()), &mut warnings).expect("defaults");
    assert_eq!(cfg.max_parallel, DEFAULT_MAX_PARALLEL);
    assert_eq!(cfg.max_merge_repairs, DEFAULT_MAX_MERGE_REPAIRS);
    assert_eq!(cfg.max_per_agent, DEFAULT_MAX_PARALLEL);
    assert_eq!(cfg.max_per_pool, DEFAULT_MAX_PARALLEL);
    assert!(warnings.is_empty(), "warnings: {warnings:?}");

    let path = scratch("engineshellonly.toml", "[engine]\nshell = \"bash\"\n");
    let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");
    assert_eq!(cfg.max_parallel, DEFAULT_MAX_PARALLEL);
    assert_eq!(cfg.max_merge_repairs, DEFAULT_MAX_MERGE_REPAIRS);
    assert_eq!(cfg.max_per_agent, DEFAULT_MAX_PARALLEL);
    assert_eq!(cfg.max_per_pool, DEFAULT_MAX_PARALLEL);
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
}

#[test]
fn max_parallel_above_one_is_refused_rather_than_read_past() {
    let mut warnings = Vec::new();
    for parallel in [2u32, 4, 64] {
        let path = scratch(
            "manyparallel.toml",
            &format!("[engine]\nmax_parallel = {parallel}\n"),
        );
        let error = load_limits(
            Some(&path),
            &hermetic(),
            Some(&missing()),
            EngineLimits::Fresh,
            &mut warnings,
        )
        .expect_err("a ceiling the sequential engine cannot honour must not load");
        let message = error.to_string();
        assert!(
            message.contains(&format!("max_parallel = {parallel}")),
            "names what was written: {message}"
        );
        assert!(
            message.contains("max_parallel = 1"),
            "names the one accepted value: {message}"
        );

        for limits in [EngineLimits::Topology, EngineLimits::TopologyResume] {
            let mut accepted = Vec::new();
            let cfg = load_limits(
                Some(&path),
                &hermetic(),
                Some(&missing()),
                limits,
                &mut accepted,
            )
            .expect("a schema-4 run honours the ceiling");
            assert_eq!(cfg.max_parallel, parallel, "{limits:?}");
            assert_eq!(
                cfg.max_per_agent, parallel,
                "{limits:?}: defaults to the width"
            );
            assert_eq!(
                cfg.max_per_pool, parallel,
                "{limits:?}: defaults to the width"
            );
            assert!(accepted.is_empty(), "{limits:?}: {accepted:?}");
        }
    }

    warnings.clear();
    let path = scratch("oneparallel.toml", "[engine]\nmax_parallel = 1\n");
    let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");
    assert_eq!(cfg.max_parallel, 1);
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
}

#[test]
fn a_sequential_resume_warns_about_an_impossible_ceiling_rather_than_refusing_it() {
    let path = scratch("resumeparallel.toml", "[engine]\nmax_parallel = 3\n");
    let mut warnings = Vec::new();
    let cfg = load_limits(
        Some(&path),
        &hermetic(),
        Some(&missing()),
        EngineLimits::SequentialResume,
        &mut warnings,
    )
    .expect("a legacy run must stay reachable");
    assert_eq!(
        cfg.max_parallel, DEFAULT_MAX_PARALLEL,
        "and the ceiling it continues on is its own, not the file's"
    );
    assert!(
        warnings.iter().any(|warning| {
            warning.contains("max_parallel = 3") && warning.contains("not acted on")
        }),
        "the value is named and disowned: {warnings:?}"
    );

    let mut fresh_warnings = Vec::new();
    load_limits(
        Some(&path),
        &hermetic(),
        Some(&missing()),
        EngineLimits::Fresh,
        &mut fresh_warnings,
    )
    .expect_err("a run being created now must still refuse it");

    for key in [
        "max_parallel",
        "max_merge_repairs",
        "max_per_agent",
        "max_per_pool",
    ] {
        let path = scratch("resumezero.toml", &format!("[engine]\n{key} = 0\n"));
        let error = load_limits(
            Some(&path),
            &hermetic(),
            Some(&missing()),
            EngineLimits::SequentialResume,
            &mut warnings,
        )
        .expect_err("a zero limit must error on a resume too");
        assert!(error.to_string().contains(key), "names the key: {error}");
    }
}

#[test]
fn a_sequential_resume_announces_gate_shapes_a_fresh_run_refuses() {
    let path = scratch(
        "resumegates.toml",
        "[[gates]]\nname = \"check\"\ncmd = \"cargo check\"\ntimeout_sec = 900\n\
         [[gates]]\nname = \"Check\"\ncmd = \"cargo clippy\"\n",
    );
    for limits in [EngineLimits::Fresh, EngineLimits::SequentialResume] {
        let mut strict_warnings = Vec::new();
        let error = load_limits(
            Some(&path),
            &hermetic(),
            Some(&missing()),
            limits,
            &mut strict_warnings,
        )
        .expect_err("a run whose gates come from this file refuses it");
        assert!(
            error.to_string().contains("[[gates]] entry 1"),
            "{limits:?}: the first refusal is the unknown key, in entry order: {error}"
        );
        assert!(
            strict_warnings.is_empty(),
            "{limits:?}: {strict_warnings:?}"
        );
    }

    let mut warnings = Vec::new();
    let cfg = load_limits(
        Some(&path),
        &hermetic(),
        Some(&missing()),
        EngineLimits::SequentialResumeWithRecordedGates,
        &mut warnings,
    )
    .expect("a recorded run stays reachable through the same file");
    let gates = cfg.gates.expect("the section was present");
    assert_eq!(
        gates
            .iter()
            .map(|gate| gate.name.as_str())
            .collect::<Vec<_>>(),
        vec!["check", "Check"],
        "both entries are kept, so the record can be compared with them"
    );
    assert_eq!(
        gates.first().map(|gate| gate.timeout),
        Some(DEFAULT_GATE_TIMEOUT),
        "the misspelled timeout bought nothing"
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("`timeout_sec`") && w.contains("recorded")),
        "the unknown key is named and the recorded gates are named as what runs: {warnings:?}"
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("entry 2 repeats the name `Check`") && w.contains("recorded")),
        "the repeated name is named the same way: {warnings:?}"
    );
}

#[test]
fn the_engine_limit_reading_follows_the_schema_the_run_recorded() {
    for schema in 1..=LAST_SEQUENTIAL_SCHEMA {
        assert_eq!(
            EngineLimits::for_resume(schema, true),
            EngineLimits::SequentialResumeWithRecordedGates,
            "schema {schema} with a gate record compares today's section with it"
        );

        assert_eq!(
            EngineLimits::for_resume(schema, false),
            EngineLimits::SequentialResume,
            "schema {schema} without a gate record settles its gates from today's file"
        );
    }
    for gates_recorded in [true, false] {
        assert_eq!(
            EngineLimits::for_resume(LAST_SEQUENTIAL_SCHEMA + 1, gates_recorded),
            EngineLimits::TopologyResume,
            "a schema-4 run's resume reads today's file against its own record"
        );
    }
}

#[test]
fn zero_and_non_integer_engine_limits_are_config_errors() {
    let mut warnings = Vec::new();
    for key in [
        "max_parallel",
        "max_merge_repairs",
        "max_per_agent",
        "max_per_pool",
    ] {
        let path = scratch("zerolimit.toml", &format!("[engine]\n{key} = 0\n"));
        let error = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("a zero limit must error");
        let message = error.to_string();
        assert!(message.contains(key), "names the key: {message}");
        assert!(
            message.contains("at least 1"),
            "says what is acceptable: {message}"
        );
    }

    for body in [
        "max_parallel = \"1\"",
        "max_merge_repairs = 1.5",
        "max_per_agent = -1",
        "max_per_pool = true",
    ] {
        let path = scratch("shapelimit.toml", &format!("[engine]\n{body}\n"));
        let error = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("a non-integer limit must error");
        assert!(
            error.to_string().contains("[engine]"),
            "names the section: {error}"
        );
    }
}

#[test]
fn an_unknown_engine_key_is_refused_by_name_instead_of_vanishing() {
    let path = scratch(
        "unknownengine.toml",
        "[engine]\nmax_paralel = 4\non_task_failur = \"continue\"\n",
    );
    for limits in [
        EngineLimits::Fresh,
        EngineLimits::Topology,
        EngineLimits::TopologyResume,
        EngineLimits::SequentialResume,
        EngineLimits::SequentialResumeWithRecordedGates,
    ] {
        let mut warnings = Vec::new();
        let error = load_limits(
            Some(&path),
            &hermetic(),
            Some(&missing()),
            limits,
            &mut warnings,
        )
        .expect_err("an unknown [engine] key must refuse the load");
        let message = error.to_string();
        assert!(message.contains("`max_paralel`"), "{limits:?}: {message}");
        assert!(
            message.contains("`on_task_failur`"),
            "{limits:?}: every unknown key is named: {message}"
        );
        assert!(
            message.contains("[engine]"),
            "{limits:?}: located: {message}"
        );
        assert!(
            message.contains("`on_task_failure`"),
            "{limits:?}: the accepted keys are listed: {message}"
        );
        assert!(warnings.is_empty(), "{limits:?}: {warnings:?}");
    }
}

#[test]
fn topology_only_limits_are_kept_and_announced_as_inert() {
    let path = scratch(
        "topologylimits.toml",
        "[engine]\nmax_merge_repairs = 5\nmax_per_agent = 3\nmax_per_pool = 2\n",
    );
    let mut warnings = Vec::new();
    let cfg = load_limits(
        Some(&path),
        &hermetic(),
        Some(&missing()),
        EngineLimits::Fresh,
        &mut warnings,
    )
    .expect("load");
    assert_eq!(cfg.max_merge_repairs, 5);
    assert_eq!(cfg.max_per_agent, 3);
    assert_eq!(cfg.max_per_pool, 2);
    for key in ["max_merge_repairs", "max_per_agent", "max_per_pool"] {
        assert!(
            warnings
                .iter()
                .any(|w| w.contains(key) && w.contains("not acted on")),
            "`{key}` must say it is not acted on: {warnings:?}"
        );
    }

    for limits in [EngineLimits::Topology, EngineLimits::TopologyResume] {
        let mut acted_on = Vec::new();
        let cfg = load_limits(
            Some(&path),
            &hermetic(),
            Some(&missing()),
            limits,
            &mut acted_on,
        )
        .expect("load");
        assert_eq!(cfg.max_merge_repairs, 5, "{limits:?}");
        assert_eq!(cfg.max_per_agent, 3, "{limits:?}");
        assert_eq!(cfg.max_per_pool, 2, "{limits:?}");
        assert!(
            acted_on.is_empty(),
            "{limits:?}: a schema-4 run acts on all three: {acted_on:?}"
        );
    }

    warnings.clear();
    let path = scratch(
        "defaultlimits.toml",
        "[engine]\nmax_parallel = 1\nmax_merge_repairs = 2\nmax_per_agent = 1\n\
         max_per_pool = 1\n",
    );
    let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");
    assert_eq!(cfg.max_merge_repairs, DEFAULT_MAX_MERGE_REPAIRS);
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
}

#[test]
fn the_new_engine_limits_sit_beside_the_keys_that_already_worked() {
    let path = scratch(
        "engineall.toml",
        "[engine]\nshell = \"powershell\"\non_task_failure = \"continue\"\n\
         max_parallel = 1\nmax_merge_repairs = 3\n",
    );
    let mut warnings = Vec::new();
    let cfg = load_limits(
        Some(&path),
        &hermetic(),
        Some(&missing()),
        EngineLimits::Fresh,
        &mut warnings,
    )
    .expect("load");
    assert_eq!(cfg.shell, ShellKind::PowerShell);
    assert_eq!(cfg.on_task_failure, OnTaskFailure::Continue);
    assert_eq!(cfg.max_merge_repairs, 3);
    assert_eq!(
        warnings.len(),
        1,
        "only the inert repair ceiling is announced: {warnings:?}"
    );
    assert!(warnings[0].contains("max_merge_repairs"), "{warnings:?}");

    warnings.clear();
    let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");
    assert_eq!(cfg.max_merge_repairs, 3);
    assert!(
        warnings.is_empty(),
        "the default reading is a schema-4 run's, which acts on the ceiling: {warnings:?}"
    );
}

#[test]
fn an_absent_runner_section_is_the_unconfigured_host_runner() {
    let mut warnings = Vec::new();
    let cfg = load(None, &hermetic(), Some(&missing()), &mut warnings).expect("defaults");
    assert_eq!(cfg.runner.kind, RunnerKind::Host);
    assert_eq!(cfg.runner.image, None);
    assert!(cfg.runner.credential_volumes.is_empty());
    assert!(cfg.runner.mounts.is_empty());
    assert!(
        !cfg.runner.from_config,
        "an absent section reported itself as configured"
    );
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn the_runner_section_parses_kind_image_volumes_and_mounts() {
    let raw: toml::Value = toml::from_str(
        r#"
kind = "container"
image = "upstroke/ci:3.2"
credential_volumes = { claude-code = "creds-cc", codex = "creds-cx" }
mounts = [
  { source = "/opt/toolchain", target = "/opt/toolchain" },
  { source = "/var/cache/models", target = "/models", read_only = false },
]
"#,
    )
    .expect("fixture parses as toml");
    let selection = read_runner(Some(raw), Path::new("upstroke.toml")).expect("parses");

    assert_eq!(selection.kind, RunnerKind::Container);
    assert_eq!(selection.image.as_deref(), Some("upstroke/ci:3.2"));
    assert_eq!(
        selection.credential_volumes,
        [
            ("claude-code".to_owned(), "creds-cc".to_owned()),
            ("codex".to_owned(), "creds-cx".to_owned()),
        ]
        .into_iter()
        .collect::<BTreeMap<_, _>>()
    );
    assert_eq!(
        selection.mounts,
        vec![
            RunnerMount {
                source: PathBuf::from("/opt/toolchain"),
                target: "/opt/toolchain".to_owned(),

                read_only: true,
            },
            RunnerMount {
                source: PathBuf::from("/var/cache/models"),
                target: "/models".to_owned(),
                read_only: false,
            },
        ]
    );
    assert!(selection.from_config);

    assert_eq!(
        selection
            .mounts
            .iter()
            .map(|mount| mount.read_only)
            .collect::<Vec<_>>(),
        vec![true, false]
    );
}

#[test]
fn the_runner_section_refuses_every_shape_it_cannot_act_on() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "unknown key",
            "knid = \"container\"\n",
            "unknown key `knid` in [runner]",
        ),
        (
            "unknown kind",
            "kind = \"vm\"\n",
            "[runner] `kind = \"vm\"` is not recognized",
        ),
        (
            "host with an image",
            "kind = \"host\"\nimage = \"upstroke/ci:3.2\"\n",
            "[runner] `kind = \"host\"` with `image`",
        ),
        (
            "host with volumes and mounts",
            "credential_volumes = { claude-code = \"c\" }\nmounts = []\n",
            "with `credential_volumes`, `mounts`",
        ),
        (
            "container without an image",
            "kind = \"container\"\n",
            "[runner] `kind = \"container\"` without `image`",
        ),
        (
            "empty image",
            "kind = \"container\"\nimage = \"  \"\n",
            "[runner] `image` is empty",
        ),
        (
            "empty volume name",
            "kind = \"container\"\nimage = \"i\"\ncredential_volumes = { claude-code = \"\" }\n",
            "both the agent id and the volume name must be non-empty",
        ),
        (
            "empty mount target",
            "kind = \"container\"\nimage = \"i\"\nmounts = [{ source = \"/a\", target = \"\" }]\n",
            "a mount has an empty `target`",
        ),
        (
            "empty mount source",
            "kind = \"container\"\nimage = \"i\"\nmounts = [{ source = \"\", target = \"/b\" }]\n",
            "the mount at `/b` has an empty `source`",
        ),
        (
            "unknown mount key",
            "kind = \"container\"\nimage = \"i\"\nmounts = [{ source = \"/a\", target = \"/b\", ro = true }]\n",
            "[runner]:",
        ),
        ("not a table", "", "[runner]:"),
    ];

    let mut refused = 0;
    for (label, body, needle) in cases {
        let raw: toml::Value = if *label == "not a table" {
            toml::Value::String("container".to_owned())
        } else {
            toml::from_str(body).expect("fixture parses as toml")
        };
        let error =
            read_runner(Some(raw), Path::new("upstroke.toml")).expect_err("this shape is refused");
        let UpstrokeError::Config { message, .. } = &error else {
            panic!("`{label}`: refused as {error:?}, not as a config error");
        };
        assert!(
            message.contains(needle),
            "`{label}`: the message does not name the problem: {message}"
        );
        refused += 1;
    }
    assert_eq!(refused, cases.len(), "every shape was driven");

    let ok: toml::Value =
        toml::from_str("kind = \"container\"\nimage = \"upstroke/ci:3.2\"\n").expect("toml");
    read_runner(Some(ok), Path::new("upstroke.toml")).expect("the base shape is accepted");
}

#[test]
fn a_container_section_parses_into_the_selection_resolution_consumes() {
    use crate::runner::container::FakeRuntime;
    use crate::runner::container::resolve::{MountContext, resolve_container};
    use crate::runner::container::runtime::ContainerTrace;

    let raw: toml::Value = toml::from_str(
        r#"
kind = "container"
image = "upstroke/ci:3.2"
credential_volumes = { claude-code = "creds-cc" }
"#,
    )
    .expect("toml");
    let selection = read_runner(Some(raw), Path::new("upstroke.toml")).expect("parses");

    let runtime = FakeRuntime::new(ContainerTrace::off());
    runtime.add_image("sha256:abc", Some("sha256:def"));
    runtime.tag("upstroke/ci:3.2", "sha256:abc");
    runtime.add_volume("creds-cc");

    let policy =
        resolve_container(&runtime, &selection, &MountContext::unbound()).expect("resolves");
    let image = policy.image.as_ref().expect("image");
    assert_eq!(image.reference, "upstroke/ci:3.2", "from the TOML");
    assert_eq!(image.id, "sha256:abc", "from the runtime");
    assert_eq!(image.digest.as_deref(), Some("sha256:def"));
    assert_eq!(
        policy.credential_volumes.as_ref().expect("volumes")["claude-code"],
        "creds-cc",
        "from the TOML"
    );
    policy.completeness().expect("a complete record");

    let empty = FakeRuntime::new(ContainerTrace::off());
    resolve_container(&empty, &selection, &MountContext::unbound())
        .expect_err("a runtime holding nothing cannot resolve it");
}

#[test]
fn the_legacy_refusal_is_about_the_kind_and_about_nothing_else() {
    for (limits, expected) in [
        (
            EngineLimits::Fresh,
            "is being created by the schema-1..3 engine",
        ),
        (
            EngineLimits::SequentialResume,
            "keeps the boundary it started with",
        ),
        (
            EngineLimits::SequentialResumeWithRecordedGates,
            "keeps the boundary it started with",
        ),
    ] {
        let container = RunnerSelection {
            kind: RunnerKind::Container,
            image: Some("upstroke/ci:3.2".to_owned()),
            credential_volumes: BTreeMap::new(),
            mounts: Vec::new(),
            from_config: true,
        };
        let host = RunnerSelection {
            kind: RunnerKind::Host,
            ..container.clone()
        };

        assert_eq!(
            RunnerSelection {
                kind: container.kind,
                ..host.clone()
            },
            container
        );

        let error =
            refuse_legacy_container_selection(&container, Path::new("upstroke.toml"), limits)
                .expect_err("a container selection is refused");
        let UpstrokeError::Config { message, .. } = &error else {
            panic!("{limits:?}: refused as {error:?}");
        };
        assert!(
            message.contains("[runner] `kind = \"container\"` is refused"),
            "{limits:?}: {message}"
        );

        assert!(message.contains(expected), "{limits:?}: {message}");
        refuse_legacy_container_selection(&host, Path::new("upstroke.toml"), limits)
            .expect("a host selection is not refused");
    }
}

#[test]
fn a_schema_4_reading_accepts_a_container_selection() {
    for limits in [EngineLimits::Topology, EngineLimits::TopologyResume] {
        let container = RunnerSelection {
            kind: RunnerKind::Container,
            image: Some("upstroke/ci:3.2".to_owned()),
            credential_volumes: BTreeMap::new(),
            mounts: Vec::new(),
            from_config: true,
        };
        refuse_legacy_container_selection(&container, Path::new("upstroke.toml"), limits)
            .expect("a schema-4 run selects the container boundary");
    }
}

#[test]
fn a_schema_4_resume_compares_todays_gates_and_a_new_run_governs_by_them() {
    let path = scratch(
        "topologygates.toml",
        "[[gates]]\nname = \"check\"\ncmd = \"cargo check\"\ntimeout_sec = 900\n",
    );
    let mut warnings = Vec::new();
    load_limits(
        Some(&path),
        &hermetic(),
        Some(&missing()),
        EngineLimits::Topology,
        &mut warnings,
    )
    .expect_err("a run being created governs by today's gates and refuses the typo");

    let mut warnings = Vec::new();
    load_limits(
        Some(&path),
        &hermetic(),
        Some(&missing()),
        EngineLimits::TopologyResume,
        &mut warnings,
    )
    .expect("a schema-4 run records its gates, so today's file is compared, not obeyed");
    assert!(
        warnings.iter().any(|w| w.contains("`timeout_sec`")),
        "the unknown key is announced: {warnings:?}"
    );
}
