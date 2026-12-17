#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::{
    DEFAULT_GATE_TIMEOUT, Duration, EngineLimits, GateConfig, Keys, Path, RawGate, UpstrokeError,
    Warnings, bounded_name, toml_error_message,
};
use super::config_error;

const MAX_GATE_TIMEOUT_SECS: u64 = u64::MAX / 1000;

pub(in crate::config) fn parse_gates(
    raw: Option<toml::Value>,
    repo_path: &Path,
    limits: EngineLimits,
    warnings: &mut Warnings<'_>,
) -> Result<Option<Vec<GateConfig>>, UpstrokeError> {
    let reading = match limits {
        EngineLimits::Fresh | EngineLimits::Topology | EngineLimits::SequentialResume => {
            GatesReading::Governs
        }
        EngineLimits::TopologyResume | EngineLimits::SequentialResumeWithRecordedGates => {
            GatesReading::ComparedOnly
        }
    };
    let Some(value) = raw else { return Ok(None) };
    let toml::Value::Array(entries) = value else {
        let problem = format!(
            "`gates` must be an array of tables — write `[[gates]]` entries (double brackets, \
             one per gate), found a {}",
            value.type_str()
        );
        refuse_or_announce(reading, problem, repo_path, warnings, Keys::None)?;

        warnings.warn(
            format!(
                "today's `gates` in {} cannot be compared with the gates this run recorded, because it \
                 is not a list of entries; if a difference is reported below, it is between the \
                 record and the gates derived from the repository's shape, not between the record \
                 and this file",
                repo_path.display()
            ),
            format_args!("today's `gates` in "),
            Keys::None,
        );
        return Ok(None);
    };
    let mut list: Vec<GateConfig> = Vec::with_capacity(entries.len());
    for (index, entry) in entries.into_iter().enumerate() {
        let n = index + 1;
        let g: RawGate = match entry.try_into() {
            Ok(g) => g,
            Err(e) => {
                let e = toml_error_message(&e, None);
                let problem = format!(
                    "[[gates]] entry {n}: {e} (each entry takes `name`, `cmd`, and an optional \
                     `timeout_secs` integer)"
                );
                refuse_or_announce(reading, problem, repo_path, warnings, Keys::None)?;

                continue;
            }
        };
        let unknown: Vec<String> = g.unknown.keys().map(|key| bounded_name(key)).collect();

        let (name, cmd) = match (g.name, g.cmd) {
            (Some(name), Some(cmd)) => (name, cmd),
            (name, cmd) => {
                let missing: Vec<&str> = [("name", name.is_none()), ("cmd", cmd.is_none())]
                    .into_iter()
                    .filter_map(|(key, absent)| absent.then_some(key))
                    .collect();
                let problem = |names: &[String]| {
                    let mut problem = format!(
                        "[[gates]] entry {n} is missing `{}`",
                        missing.join("` and `")
                    );
                    if !unknown.is_empty() {
                        problem.push_str(&format!(
                            " and has unknown key `{}` — a misspelling of what is missing?",
                            names.join("`, `")
                        ));
                    }
                    problem.push_str(
                        " (each entry takes `name`, `cmd`, and an optional `timeout_secs` integer)",
                    );
                    problem
                };
                refuse_or_announce(
                    reading,
                    problem(&unknown),
                    repo_path,
                    warnings,
                    Keys::Gate(g.unknown),
                )?;

                continue;
            }
        };
        let blank: Vec<&str> = [
            ("name", name.trim().is_empty()),
            ("cmd", cmd.trim().is_empty()),
        ]
        .into_iter()
        .filter_map(|(key, is_blank)| is_blank.then_some(key))
        .collect();
        if !blank.is_empty() {
            refuse_or_announce(
                reading,
                format!(
                    "[[gates]] entry {n}: `{}` is blank — each entry needs a non-empty `name` \
                     and `cmd`",
                    blank.join("` and `")
                ),
                repo_path,
                warnings,
                Keys::None,
            )?;
        }
        if !unknown.is_empty() {
            refuse_or_announce(
                reading,
                format!(
                    "[[gates]] entry {n} (`{name}`) has unknown key `{}` (each entry takes \
                     `name`, `cmd`, and an optional `timeout_secs` integer)",
                    unknown.join("`, `")
                ),
                repo_path,
                warnings,
                Keys::Gate(g.unknown),
            )?;
        }
        if let Some((earlier, first)) = list
            .iter()
            .enumerate()
            .find(|(_, gate)| gate.name.eq_ignore_ascii_case(&name))
        {
            refuse_or_announce(
                reading,
                format!(
                    "[[gates]] entry {n} repeats the name `{name}` of entry {} (`{}`; names are \
                     compared without regard to ASCII case, because a case-insensitive \
                     filesystem keeps one log file for both): a gate's name is what its log \
                     file and its failure report carry, so two gates cannot share one — give \
                     each gate a name of its own",
                    earlier + 1,
                    first.name
                ),
                repo_path,
                warnings,
                Keys::None,
            )?;
        }
        if g.timeout_secs == Some(0) {
            refuse_or_announce(
                reading,
                format!(
                    "[[gates]] entry {n} (`{name}`): timeout_secs must be at least 1 — omit it \
                     for the {}s default",
                    DEFAULT_GATE_TIMEOUT.as_secs()
                ),
                repo_path,
                warnings,
                Keys::None,
            )?;
        }
        if let Some(secs) = g.timeout_secs.filter(|secs| *secs > MAX_GATE_TIMEOUT_SECS) {
            refuse_or_announce(
                reading,
                format!(
                    "[[gates]] entry {n} (`{name}`): timeout_secs = {secs} is more than the run \
                     record can hold — at most {MAX_GATE_TIMEOUT_SECS} seconds, because \
                     `run_started` records a gate's timeout in milliseconds as a 64-bit count and \
                     a larger value would be recorded saturated and resumed smaller than this file \
                     says"
                ),
                repo_path,
                warnings,
                Keys::None,
            )?;
        }
        list.push(GateConfig {
            name,
            cmd,

            timeout: g
                .timeout_secs
                .map_or(DEFAULT_GATE_TIMEOUT, Duration::from_secs),
        });
    }
    Ok(Some(list))
}

#[derive(Clone, Copy)]
enum GatesReading {
    Governs,

    ComparedOnly,
}

fn refuse_or_announce(
    reading: GatesReading,
    problem: String,
    repo_path: &Path,
    warnings: &mut Warnings<'_>,
    keys: Keys,
) -> Result<(), UpstrokeError> {
    match reading {
        GatesReading::Governs => Err(config_error(repo_path, problem)),
        GatesReading::ComparedOnly => {
            warnings.warn(
                announcement(&problem, repo_path),
                format_args!("{problem}; in "),
                keys,
            );
            Ok(())
        }
    }
}

fn announcement(problem: &str, repo_path: &Path) -> String {
    format!(
        "{problem}; in {} this resume runs the gates its log recorded, so today's \
         [[gates]] is read only to be compared with them — a fresh run, or a resume of \
         a log with no gate record, refuses this shape",
        repo_path.display()
    )
}

#[cfg(test)]
mod tests {
    use super::super::tests::{parse_gates, path, refused, section};
    use super::{DEFAULT_GATE_TIMEOUT, Duration, EngineLimits, MAX_GATE_TIMEOUT_SECS};

    #[test]
    fn an_unknown_gate_key_is_refused_on_a_fresh_run_and_announced_on_a_resume() {
        let body = "[[gates]]\nname = \"test\"\ncmd = \"cargo test\"\ntimeout_sec = 3600\n";
        let mut warnings = Vec::new();
        let message = refused(
            parse_gates(
                section(body).get("gates").cloned(),
                path(),
                EngineLimits::Fresh,
                &mut warnings,
            ),
            "timeout_sec",
        );
        assert!(message.contains("[[gates]] entry 1 (`test`)"), "{message}");
        assert!(
            message.contains("`timeout_sec`"),
            "the message must name the key: {message}"
        );
        assert!(
            message.contains("`timeout_secs`"),
            "the message must name what is accepted: {message}"
        );
        assert!(
            warnings.is_empty(),
            "a refusal is not also a warning: {warnings:?}"
        );

        let mut warnings = Vec::new();
        let gates = parse_gates(
            section(body).get("gates").cloned(),
            path(),
            EngineLimits::SequentialResumeWithRecordedGates,
            &mut warnings,
        )
        .expect("a resume is not refused over a section it only compares")
        .expect("the section was present");
        assert_eq!(
            gates.iter().map(|gate| gate.timeout).collect::<Vec<_>>(),
            vec![DEFAULT_GATE_TIMEOUT]
        );
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(
            warnings.first().is_some_and(|warning| {
                warning.contains("`timeout_sec`") && warning.contains("recorded")
            }),
            "{warnings:?}"
        );

        let mut warnings = Vec::new();
        let message = refused(
            parse_gates(
                section(body).get("gates").cloned(),
                path(),
                EngineLimits::SequentialResume,
                &mut warnings,
            ),
            "timeout_sec on a resume with no gate record",
        );
        assert!(message.contains("`timeout_sec`"), "{message}");
        assert!(warnings.is_empty(), "{warnings:?}");

        let mut warnings = Vec::new();
        let gates = parse_gates(
            section("[[gates]]\nname = \"test\"\ncmd = \"cargo test\"\ntimeout_secs = 3600\n")
                .get("gates")
                .cloned(),
            path(),
            EngineLimits::Fresh,
            &mut warnings,
        )
        .expect("the accepted keys load")
        .expect("the section was present");
        assert_eq!(
            gates.iter().map(|gate| gate.timeout).collect::<Vec<_>>(),
            vec![Duration::from_secs(3600)]
        );
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn two_gates_with_one_name_are_refused_on_a_fresh_run_and_announced_on_a_resume() {
        let repeated = "[[gates]]\nname = \"check\"\ncmd = \"cargo check\"\n\
                        [[gates]]\nname = \"test\"\ncmd = \"cargo test\"\n\
                        [[gates]]\nname = \"check\"\ncmd = \"cargo clippy\"\n";
        let mut warnings = Vec::new();
        let message = refused(
            parse_gates(
                section(repeated).get("gates").cloned(),
                path(),
                EngineLimits::Fresh,
                &mut warnings,
            ),
            "a repeated name",
        );
        assert!(message.contains("[[gates]] entry 3"), "{message}");
        assert!(message.contains("`check`"), "names the name: {message}");
        assert!(
            message.contains("of entry 1"),
            "names the earlier entry: {message}"
        );
        assert!(warnings.is_empty(), "{warnings:?}");

        let mut warnings = Vec::new();
        let message = refused(
            parse_gates(
                section(
                    "[[gates]]\nname = \"check\"\ncmd = \"cargo check\"\n\
                     [[gates]]\nname = \"Check\"\ncmd = \"cargo clippy\"\n",
                )
                .get("gates")
                .cloned(),
                path(),
                EngineLimits::Fresh,
                &mut warnings,
            ),
            "a name repeated in another case",
        );
        assert!(
            message.contains("entry 2 repeats the name `Check` of entry 1 (`check`"),
            "{message}"
        );
        assert!(message.contains("ASCII case"), "says why: {message}");

        let mut warnings = Vec::new();
        refused(
            parse_gates(
                section(repeated).get("gates").cloned(),
                path(),
                EngineLimits::SequentialResume,
                &mut warnings,
            ),
            "a repeated name on a resume with no gate record",
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        let mut warnings = Vec::new();
        let gates = parse_gates(
            section(repeated).get("gates").cloned(),
            path(),
            EngineLimits::SequentialResumeWithRecordedGates,
            &mut warnings,
        )
        .expect("a resume is not refused over a section it only compares")
        .expect("the section was present");
        assert_eq!(
            gates
                .iter()
                .map(|gate| gate.name.as_str())
                .collect::<Vec<_>>(),
            vec!["check", "test", "check"]
        );
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(
            warnings.first().is_some_and(|warning| {
                warning.contains("entry 3 repeats the name `check`") && warning.contains("recorded")
            }),
            "{warnings:?}"
        );

        let mut warnings = Vec::new();
        let gates = parse_gates(
            section(
                "[[gates]]\nname = \"check\"\ncmd = \"cargo check\"\n\
                 [[gates]]\nname = \"test\"\ncmd = \"cargo test\"\n\
                 [[gates]]\nname = \"clippy\"\ncmd = \"cargo clippy\"\n",
            )
            .get("gates")
            .cloned(),
            path(),
            EngineLimits::Fresh,
            &mut warnings,
        )
        .expect("distinct names load")
        .expect("the section was present");
        assert_eq!(
            gates
                .iter()
                .map(|gate| gate.name.as_str())
                .collect::<Vec<_>>(),
            vec!["check", "test", "clippy"]
        );
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn a_blank_gate_field_is_named() {
        for (body, expected) in [
            ("name = \"\"\ncmd = \"cargo test\"\n", "`name` is blank"),
            ("name = \"test\"\ncmd = \" \"\n", "`cmd` is blank"),
            ("name = \"\"\ncmd = \"\"\n", "`name` and `cmd` is blank"),
        ] {
            for limits in [EngineLimits::Fresh, EngineLimits::SequentialResume] {
                let mut warnings = Vec::new();
                let message = refused(
                    parse_gates(
                        section(&format!("[[gates]]\n{body}")).get("gates").cloned(),
                        path(),
                        limits,
                        &mut warnings,
                    ),
                    expected,
                );
                assert!(message.contains(expected), "{limits:?}: {message}");
                assert!(
                    message.contains("[[gates]] entry 1"),
                    "{limits:?}: {message}"
                );
                assert!(warnings.is_empty(), "{limits:?}: {warnings:?}");
            }
            let mut warnings = Vec::new();
            let gates = parse_gates(
                section(&format!("[[gates]]\n{body}")).get("gates").cloned(),
                path(),
                EngineLimits::SequentialResumeWithRecordedGates,
                &mut warnings,
            )
            .expect("compared only: announced, never refused")
            .expect("the section was present");
            assert_eq!(gates.len(), 1, "the entry is kept for the comparison");
            assert!(
                warnings
                    .first()
                    .is_some_and(|w| w.contains(expected) && w.contains("recorded")),
                "{warnings:?}"
            );
        }
    }

    #[test]
    fn a_compared_only_gates_section_is_never_refused_over() {
        let zero = "[[gates]]\nname = \"test\"\ncmd = \"cargo test\"\ntimeout_secs = 0\n";
        let mut warnings = Vec::new();
        let gates = parse_gates(
            section(zero).get("gates").cloned(),
            path(),
            EngineLimits::SequentialResumeWithRecordedGates,
            &mut warnings,
        )
        .expect("compared only")
        .expect("present");
        assert_eq!(
            gates.iter().map(|gate| gate.timeout).collect::<Vec<_>>(),
            vec![Duration::ZERO],
            "carried as written, for the comparison"
        );
        assert!(
            warnings.first().is_some_and(
                |w| w.contains("timeout_secs must be at least 1") && w.contains("recorded")
            ),
            "{warnings:?}"
        );

        let not_a_table = "gates = [\"cargo test\"]\n";
        let mut warnings = Vec::new();
        let gates = parse_gates(
            section(not_a_table).get("gates").cloned(),
            path(),
            EngineLimits::SequentialResumeWithRecordedGates,
            &mut warnings,
        )
        .expect("compared only")
        .expect("present");
        assert!(
            gates.is_empty(),
            "the unbuildable entry is skipped: {gates:?}"
        );
        assert!(
            warnings
                .first()
                .is_some_and(|w| w.contains("[[gates]] entry 1") && w.contains("recorded")),
            "{warnings:?}"
        );

        let not_an_array = "[gates]\ncheck = \"cargo check\"\n";
        let mut warnings = Vec::new();
        let gates = parse_gates(
            section(not_an_array).get("gates").cloned(),
            path(),
            EngineLimits::SequentialResumeWithRecordedGates,
            &mut warnings,
        )
        .expect("compared only");
        assert!(gates.is_none(), "nothing to compare: {gates:?}");
        assert!(
            warnings
                .first()
                .is_some_and(|w| w.contains("must be an array") && w.contains("recorded")),
            "{warnings:?}"
        );

        assert!(
            warnings.iter().skip(1).any(|w| {
                w.contains("cannot be compared") && w.contains("derived from the repository")
            }),
            "the comparison is disowned: {warnings:?}"
        );

        for body in [zero, not_a_table, not_an_array] {
            for limits in [EngineLimits::Fresh, EngineLimits::SequentialResume] {
                let mut warnings = Vec::new();
                refused(
                    parse_gates(
                        section(body).get("gates").cloned(),
                        path(),
                        limits,
                        &mut warnings,
                    ),
                    body,
                );
                assert!(warnings.is_empty(), "{limits:?}: {warnings:?}");
            }
        }
    }

    #[test]
    fn a_missing_gate_key_is_named_beside_the_unknown_key_that_replaced_it() {
        let typo = "[[gates]]\nnmae = \"check\"\ncmd = \"cargo check\"\n";
        for limits in [EngineLimits::Fresh, EngineLimits::SequentialResume] {
            let mut warnings = Vec::new();
            let message = refused(
                parse_gates(
                    section(typo).get("gates").cloned(),
                    path(),
                    limits,
                    &mut warnings,
                ),
                "a misspelled required key",
            );
            assert!(
                message.contains("[[gates]] entry 1 is missing `name`"),
                "{limits:?}: {message}"
            );
            assert!(
                message.contains("has unknown key `nmae`"),
                "{limits:?}: the misspelling is named: {message}"
            );
            assert!(warnings.is_empty(), "{limits:?}: {warnings:?}");
        }
        let mut warnings = Vec::new();
        let gates = parse_gates(
            section(typo).get("gates").cloned(),
            path(),
            EngineLimits::SequentialResumeWithRecordedGates,
            &mut warnings,
        )
        .expect("compared only")
        .expect("present");
        assert!(
            gates.is_empty(),
            "an entry without a name cannot be built: {gates:?}"
        );
        assert!(
            warnings.first().is_some_and(|w| {
                w.contains("missing `name`") && w.contains("`nmae`") && w.contains("recorded")
            }),
            "{warnings:?}"
        );

        let mut warnings = Vec::new();
        let message = refused(
            parse_gates(
                section("[[gates]]\nname = \"check\"\n")
                    .get("gates")
                    .cloned(),
                path(),
                EngineLimits::Fresh,
                &mut warnings,
            ),
            "a missing cmd",
        );
        assert!(message.contains("is missing `cmd`"), "{message}");
        assert!(!message.contains("unknown key"), "{message}");
    }

    #[test]
    fn a_gate_timeout_the_record_cannot_hold_is_refused() {
        assert!(
            u64::try_from(Duration::from_secs(MAX_GATE_TIMEOUT_SECS).as_millis()).is_ok(),
            "the bound itself is representable"
        );
        assert!(
            u64::try_from(Duration::from_secs(MAX_GATE_TIMEOUT_SECS + 1).as_millis()).is_err(),
            "one second more is not"
        );

        let over = format!(
            "[[gates]]\nname = \"slow\"\ncmd = \"cargo test\"\ntimeout_secs = {}\n",
            MAX_GATE_TIMEOUT_SECS + 1
        );
        for limits in [EngineLimits::Fresh, EngineLimits::SequentialResume] {
            let mut warnings = Vec::new();
            let message = refused(
                parse_gates(
                    section(&over).get("gates").cloned(),
                    path(),
                    limits,
                    &mut warnings,
                ),
                "a timeout the record cannot hold",
            );
            assert!(
                message.contains("more than the run record can hold"),
                "{limits:?}: {message}"
            );
            assert!(
                message.contains(&MAX_GATE_TIMEOUT_SECS.to_string()),
                "{limits:?}: names the bound: {message}"
            );
            assert!(warnings.is_empty(), "{limits:?}: {warnings:?}");
        }

        let mut warnings = Vec::new();
        let gates = parse_gates(
            section(&over).get("gates").cloned(),
            path(),
            EngineLimits::SequentialResumeWithRecordedGates,
            &mut warnings,
        )
        .expect("compared only")
        .expect("present");
        assert_eq!(
            gates.iter().map(|gate| gate.timeout).collect::<Vec<_>>(),
            vec![Duration::from_secs(MAX_GATE_TIMEOUT_SECS + 1)]
        );
        assert!(
            warnings
                .first()
                .is_some_and(|w| w.contains("record can hold") && w.contains("recorded")),
            "{warnings:?}"
        );

        let at = format!(
            "[[gates]]\nname = \"slow\"\ncmd = \"cargo test\"\ntimeout_secs = {MAX_GATE_TIMEOUT_SECS}\n"
        );
        for limits in [
            EngineLimits::Fresh,
            EngineLimits::SequentialResume,
            EngineLimits::SequentialResumeWithRecordedGates,
        ] {
            let mut warnings = Vec::new();
            let gates = parse_gates(
                section(&at).get("gates").cloned(),
                path(),
                limits,
                &mut warnings,
            )
            .expect("the bound loads")
            .expect("present");
            assert_eq!(
                gates.iter().map(|gate| gate.timeout).collect::<Vec<_>>(),
                vec![Duration::from_secs(MAX_GATE_TIMEOUT_SECS)],
                "{limits:?}"
            );
            assert!(warnings.is_empty(), "{limits:?}: {warnings:?}");
        }
    }
}
