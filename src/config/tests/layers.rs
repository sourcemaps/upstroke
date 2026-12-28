#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn machine_level_settings_apply_where_the_repository_is_silent_and_the_repository_wins() {
    let layers = Layers::new(
        "config-layers-merge",
        Some(
            "[engine]\nmax_parallel = 3\nmax_merge_repairs = 5\n\n[budgets]\nrun_usd = 20.0\n\n\
             [routing.strategy]\nmode = \"value-max\"\n",
        ),
        Some("[engine]\nmax_merge_repairs = 4\n\n[budgets]\ntask_usd = 2.0\n"),
    );
    let mut warnings = Vec::new();
    let cfg = layers.load(&mut warnings).expect("both layers load");
    assert_eq!(
        cfg.max_parallel, 3,
        "the machine's, the repository is silent"
    );
    assert_eq!(cfg.max_merge_repairs, 4, "the repository's, both speak");
    assert_eq!(cfg.budgets.run_usd, Some(20.0));
    assert_eq!(cfg.budgets.task_usd, Some(2.0));
    assert_eq!(cfg.strategy.mode, "value-max");
    assert_eq!(cfg.machine_settings, Some(layers.machine_file()));
    assert_eq!(cfg.machine_dir, Some(layers.machine_dir.clone()));
    let said: Vec<&String> = warnings
        .iter()
        .filter(|warning| warning.starts_with("machine-level settings from "))
        .collect();
    assert_eq!(said.len(), 1, "{warnings:?}");
    let said = said[0];
    assert!(
        said.contains(&layers.machine_file().display().to_string())
            && said.contains(&layers.repo_file().display().to_string()),
        "the note names both files: {said}"
    );
    assert!(
        said.ends_with(": budgets.run_usd, engine.max_parallel, routing.strategy.mode"),
        "the note lists exactly what the machine file decided: {said}"
    );
}

#[test]
fn a_repository_with_no_settings_file_takes_the_machine_level_ones_whole() {
    let layers = Layers::new(
        "config-layers-zero-config",
        Some("[engine]\nmax_parallel = 2\n\n[[gates]]\nname = \"test\"\ncmd = \"make test\"\n"),
        None,
    );
    let mut warnings = Vec::new();
    let cfg = layers
        .load(&mut warnings)
        .expect("the machine layer alone loads");
    assert_eq!(cfg.max_parallel, 2);
    assert_eq!(
        cfg.gates.as_deref().map(|gates| gates
            .iter()
            .map(|gate| gate.name.as_str())
            .collect::<Vec<_>>()),
        Some(vec!["test"])
    );
    assert!(
        warnings
            .iter()
            .any(|warning| warning.ends_with(": engine.max_parallel, gates")),
        "{warnings:?}"
    );
}

#[test]
fn a_repository_that_writes_gates_runs_its_own_and_none_of_the_machines() {
    let layers = Layers::new(
        "config-layers-gates",
        Some(
            "[[gates]]\nname = \"lint\"\ncmd = \"make lint\"\n\n[[gates]]\nname = \"test\"\n\
             cmd = \"make test\"\n",
        ),
        Some("[[gates]]\nname = \"check\"\ncmd = \"cargo check\"\n"),
    );
    let mut warnings = Vec::new();
    let cfg = layers.load(&mut warnings).expect("both layers load");
    let names: Vec<&str> = cfg
        .gates
        .as_deref()
        .expect("gates are configured")
        .iter()
        .map(|gate| gate.name.as_str())
        .collect();
    assert_eq!(
        names,
        vec!["check"],
        "an array is replaced whole, never appended to"
    );
    assert_eq!(
        cfg.machine_settings, None,
        "the machine file decided nothing here, so the run does not claim it did"
    );
    assert!(
        !warnings
            .iter()
            .any(|warning| warning.starts_with("machine-level settings from ")),
        "{warnings:?}"
    );
}

#[test]
fn with_no_machine_level_file_nothing_is_layered_and_nothing_is_said() {
    let layers = Layers::new(
        "config-layers-absent",
        None,
        Some("[engine]\nmax_parallel = 2\n"),
    );
    let mut warnings = Vec::new();
    let cfg = layers
        .load(&mut warnings)
        .expect("the repository file loads");
    assert_eq!(cfg.max_parallel, 2);
    assert_eq!(cfg.machine_settings, None);
    assert_eq!(cfg.machine_dir, Some(layers.machine_dir.clone()));
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn a_refused_machine_level_file_is_refused_under_its_own_name() {
    let layers = Layers::new(
        "config-layers-machine-typo",
        Some("[engin]\nmax_parallel = 3\n"),
        Some("[engine]\nmax_parallel = 2\n"),
    );
    let mut warnings = Vec::new();
    let error = layers
        .load(&mut warnings)
        .expect_err("a misspelled section is a typo in whichever file holds it");
    let UpstrokeError::Config { path, message } = &error else {
        panic!("a config error: {error}");
    };
    assert_eq!(path, &layers.machine_file());
    assert!(message.contains("engin"), "{message}");
    assert!(message.contains("machine-level settings file"), "{message}");
}

#[test]
fn a_machine_level_file_must_be_a_valid_configuration_on_its_own() {
    let layers = Layers::new(
        "config-layers-machine-alone",
        Some("[runner]\nkind = \"container\"\n"),
        Some("[runner]\nimage = \"upstroke-dev:1\"\n"),
    );
    let mut warnings = Vec::new();
    let error = layers.load(&mut warnings).expect_err(
        "the machine file is what a repository with no settings of its own would run under",
    );
    let UpstrokeError::Config { path, message } = &error else {
        panic!("a config error: {error}");
    };
    assert_eq!(path, &layers.machine_file());
    assert!(message.contains("without `image`"), "{message}");
}

#[test]
fn a_refusal_only_the_two_files_together_earn_names_both() {
    let layers = Layers::new(
        "config-layers-combination",
        Some("[runner]\nkind = \"container\"\nimage = \"upstroke-dev:1\"\n"),
        Some("[runner]\nkind = \"host\"\n"),
    );
    let mut warnings = Vec::new();
    let error = layers
        .load(&mut warnings)
        .expect_err("a host runner with the machine file's image is neither file's intent");
    let UpstrokeError::Config { path, message } = &error else {
        panic!("a config error: {error}");
    };
    assert_eq!(path, &layers.repo_file());
    assert!(
        message.contains("the host runner has no image"),
        "{message}"
    );
    assert!(
        message.contains(&layers.machine_file().display().to_string()),
        "the refusal says a second file is involved: {message}"
    );
}

#[test]
fn a_warning_about_a_machine_level_key_names_the_machine_file_once() {
    let layers = Layers::new(
        "config-layers-warning",
        Some("[routing]\nfixx = { chain = [\"small\"] }\n"),
        Some("[routing]\nimplment = { chain = [\"mid\"] }\n"),
    );
    let mut warnings = Vec::new();
    layers.load(&mut warnings).expect("unknown kinds only warn");
    let about = |kind: &str| -> Vec<&String> {
        warnings
            .iter()
            .filter(|warning| warning.contains(&format!("unknown routing kind `{kind}`")))
            .collect()
    };
    let machine = about("fixx");
    assert_eq!(machine.len(), 1, "{warnings:?}");
    assert!(
        machine[0].contains(&layers.machine_file().display().to_string()),
        "a key the machine file wrote is reported against the machine file: {warnings:?}"
    );
    let repo = about("implment");
    assert_eq!(repo.len(), 1, "{warnings:?}");
    assert!(
        repo[0].contains(&layers.repo_file().display().to_string()),
        "{warnings:?}"
    );
}

#[test]
fn replaced_routing_records_no_comparison_text() {
    let mut machine = String::from("[routing]\n\"$__toml_private_datetime\" = '2000-01-01'\n");
    for i in 0..64 {
        machine.push_str(&format!("{}{i:04} = 1\n", "q".repeat(61)));
    }
    let layers = Layers::new(
        "review-replaced-routing",
        Some(&machine),
        Some("[routing]\n"),
    );
    let mut warnings = Vec::new();
    let work = comparison_work_of(&layers, EngineLimits::Topology, &mut warnings);
    assert_eq!(warnings.len(), 65);
    assert!(
        warnings
            .iter()
            .all(|w| w.contains(&layers.machine_file().display().to_string()))
    );
    assert_eq!(work, (0, 0));
}

#[test]
fn a_refused_merge_needs_no_whole_key_texts() {
    let machine = "[engine]\nshell = 'not-a-shell'\n";
    let repo = format!(
        "[routing]\n{} = 1\n[capacity]\nscope = 'invalid'\n",
        "r".repeat(65)
    );
    let layers = Layers::new("review-refused-merge", Some(machine), Some(&repo));
    let mut warnings = Vec::new();
    let work = interpretations::comparison_work(|| {
        let error = layers
            .load(&mut warnings)
            .expect_err("the invalid scope refuses the merge");
        assert!(error.to_string().contains("scope"));
    });
    assert!(warnings.is_empty());
    assert_eq!(work, (0, 0));
}

#[test]
fn a_layered_load_is_interpreted_twice_when_neither_file_warns() {
    let layers = Layers::new(
        "config-layers-quiet-count",
        Some("[engine]\nmax_parallel = 3\n"),
        Some("[budgets]\ntask_usd = 2.0\n"),
    );
    let mut warnings = Vec::new();
    let interpretations = interpretations_of(&layers, &mut warnings);
    assert!(
        warnings
            .iter()
            .all(|warning| warning.starts_with("machine-level settings from ")),
        "neither file warns: {warnings:?}"
    );
    assert_eq!(
        interpretations, 2,
        "the machine file alone, then the merge: nothing is interpreted a third time"
    );
}

#[test]
fn a_layered_load_is_interpreted_twice_when_both_files_warn() {
    let layers = Layers::new(
        "config-layers-warned-count",
        Some("[routing]\nfixx = { chain = [\"small\"] }\n"),
        Some(
            "[routing]\nimplment = { chain = [\"mid\"] }\n\n\
             [[routing.overrides]]\npaths = [\"*.rs\"]\nstart_at = \"mid\"\n",
        ),
    );
    let mut warnings = Vec::new();
    let interpretations = interpretations_of(&layers, &mut warnings);
    for kind in ["fixx", "implment"] {
        let about = format!("unknown routing kind `{kind}`");
        assert_eq!(
            warnings
                .iter()
                .filter(|warning| warning.contains(&about))
                .count(),
            1,
            "each file warns once: {warnings:?}"
        );
    }
    assert_eq!(
        interpretations, 2,
        "the machine file alone, then the merge: each warning's whole-key text is recorded \
         there, so nothing is interpreted a third time"
    );
}

#[test]
fn a_file_loaded_alone_makes_no_whole_key_text() {
    let key = "q".repeat(65);
    let gate = "[[gates]]\nname = \"check\"\ncmd = \"cargo check\"\n";
    let repo = format!("[routing]\n{key} = {{}}\n\n{gate}{key} = 1\n");
    let layers = Layers::new("config-alone-no-whole-text", None, Some(&repo));
    for limits in [
        EngineLimits::TopologyResume,
        EngineLimits::SequentialResumeWithRecordedGates,
    ] {
        let mut warnings = Vec::new();
        let work = comparison_work_of(&layers, limits, &mut warnings);
        assert!(
            warnings
                .iter()
                .any(|warning| warning.starts_with("unknown routing kind ")),
            "the routing kind is warned about: {warnings:?}"
        );
        assert!(
            warnings
                .iter()
                .any(|warning| warning.starts_with("[[gates]] entry ")),
            "the gate's key is warned about: {warnings:?}"
        );
        assert_eq!(
            work,
            (0, 0),
            "a file loaded alone is compared with nothing, so no whole-key text is made"
        );
    }
}

#[test]
fn a_layered_load_compares_only_when_both_files_warn() {
    let pin = "[[pins]]\ntier = \"mid\"\nagent = \"claude-code\"\nmodel = \"claude-sonnet-5\"\n";
    let long_kind = |key: &str| format!("[routing]\n{} = {{}}\n", key.repeat(65));

    let machine_only = Layers::new(
        "config-compare-machine-only",
        Some(&pin.repeat(2)),
        Some("pins = []\n"),
    );
    let mut warnings = Vec::new();
    let work = comparison_work_of(&machine_only, EngineLimits::Topology, &mut warnings);
    assert!(
        warnings
            .iter()
            .any(|warning| warning.starts_with("duplicate pin for tier ")),
        "the machine file warns: {warnings:?}"
    );
    assert_eq!(
        work,
        (0, 0),
        "the merge is quiet: it records no whole-key text and nothing is compared"
    );

    let repo_only = Layers::new(
        "config-compare-repo-only",
        Some("[engine]\nmax_parallel = 3\n"),
        Some(&long_kind("r")),
    );
    let mut warnings = Vec::new();
    let work = comparison_work_of(&repo_only, EngineLimits::Topology, &mut warnings);
    let repo_file = repo_only.repo_file().display().to_string();
    assert!(
        warnings.iter().any(|warning| {
            warning.starts_with("unknown routing kind ") && warning.contains(&repo_file)
        }),
        "the repository's file warns: {warnings:?}"
    );
    assert_eq!(
        work,
        (0, 0),
        "the machine file is quiet: the merge records no whole-key text, nothing is compared"
    );

    let both = Layers::new(
        "config-compare-both",
        Some(&long_kind("m")),
        Some(&long_kind("r")),
    );
    let mut warnings = Vec::new();
    let work = comparison_work_of(&both, EngineLimits::Topology, &mut warnings);
    assert_eq!(
        warnings
            .iter()
            .filter(|warning| warning.starts_with("unknown routing kind "))
            .count(),
        2,
        "each file keeps its warning: {warnings:?}"
    );
    assert_eq!(
        work,
        (3, 1),
        "the machine file's kind, then both kinds in the merge, are recorded and compared once"
    );
}

#[test]
fn a_short_routing_kind_on_a_quiet_merge_makes_no_whole_key_text() {
    let key = "q".repeat(64);
    let machine = format!("[routing]\n\"$__toml_private_datetime\" = '2000-01-01'\n{key} = 1\n");
    let layers = Layers::new(
        "config-short-kind-quiet-merge",
        Some(&machine),
        Some("[routing]\n"),
    );
    let mut warnings = Vec::new();
    let work = comparison_work_of(&layers, EngineLimits::Topology, &mut warnings);
    let machine_file = layers.machine_file().display().to_string();
    assert!(
        warnings.iter().any(|warning| {
            warning.starts_with(&format!("unknown routing kind `{key}`"))
                && warning.contains(&machine_file)
        }),
        "the machine file's kind of 64 characters is shown whole: {warnings:?}"
    );
    assert_eq!(
        work,
        (0, 0),
        "a kind shown whole needs no record, so a quiet merge leaves none unused"
    );
}

#[test]
fn a_short_routing_kind_on_a_refused_merge_makes_no_whole_key_text() {
    let key = "q".repeat(64);
    let layers = Layers::new(
        "config-short-kind-refused-merge",
        Some(&format!("[routing]\n{key} = 1\n")),
        Some("[routing]\nimplment = 1\n\n[capacity]\nscope = 'invalid'\n"),
    );
    let mut warnings = Vec::new();
    let work = interpretations::comparison_work(|| {
        let refused = layers
            .load(&mut warnings)
            .expect_err("the repository's scope refuses the merge");
        assert!(refused.to_string().contains("scope"), "{refused}");
    });
    assert_eq!(
        work,
        (0, 0),
        "kinds shown whole need no record, so a refused merge leaves none unused"
    );
}

#[test]
fn an_empty_gate_entry_on_a_quiet_merge_makes_no_whole_key_text() {
    let layers = Layers::new(
        "config-empty-gate-quiet-merge",
        Some("gates = [{}]\n"),
        Some("gates = []\n"),
    );
    for limits in [
        EngineLimits::TopologyResume,
        EngineLimits::SequentialResumeWithRecordedGates,
    ] {
        let mut warnings = Vec::new();
        let work = comparison_work_of(&layers, limits, &mut warnings);
        assert!(
            warnings
                .iter()
                .any(|warning| warning.starts_with("[[gates]] entry 1 is missing ")),
            "the machine file's entry is warned about: {warnings:?}"
        );
        assert_eq!(
            work,
            (0, 0),
            "a warning naming no key needs no record, so a quiet merge leaves none unused"
        );
    }
}

#[test]
fn an_empty_gate_entry_on_a_refused_merge_makes_no_whole_key_text() {
    let layers = Layers::new(
        "config-empty-gate-refused-merge",
        Some("gates = [{}]\n"),
        Some("[capacity]\nscope = 'invalid'\n"),
    );
    for limits in [
        EngineLimits::TopologyResume,
        EngineLimits::SequentialResumeWithRecordedGates,
    ] {
        let mut warnings = Vec::new();
        let work = interpretations::comparison_work(|| {
            let refused = load_with(
                None,
                &layers.repo,
                Some(&layers.machine_dir.join("pools.toml")),
                &|_| true,
                limits,
                &mut warnings,
            )
            .expect_err("the repository's scope refuses the merge");
            assert!(refused.to_string().contains("scope"), "{refused}");
        });
        assert_eq!(
            work,
            (0, 0),
            "a warning naming no key needs no record, so a refused merge leaves none unused"
        );
    }
}

#[test]
fn an_unknown_routing_kind_past_sixty_four_characters_is_redacted_in_its_warning() {
    let pasted = format!("github_pat_{}", "Z".repeat(54));
    let repo = format!("[routing]\n{pasted} = {{ chain = [\"small\"] }}\n");
    let layers = Layers::new("config-layers-long-routing-kind", None, Some(&repo));
    let mut warnings = Vec::new();
    assert!(
        layers.load(&mut warnings).is_ok(),
        "[routing]: an unknown routing kind must load with a warning"
    );
    let redacted = "unknown routing kind `<redacted: 65 characters>`";
    assert!(
        warnings.iter().any(|warning| warning.contains(redacted)),
        "[routing]: a kind past 64 characters must be redacted to its length"
    );
    assert!(
        !warnings.iter().any(|warning| warning.contains(&pasted)),
        "[routing]: a kind past 64 characters must not be repeated"
    );
}

#[test]
fn distinct_long_keys_of_one_length_keep_a_warning_for_each_file() {
    let machine_key = "m".repeat(65);
    let repo_key = "r".repeat(65);
    let layers = Layers::new(
        "config-layers-equal-length-routing",
        Some(&format!("[routing]\n{machine_key} = {{}}\n")),
        Some(&format!("[routing]\n{repo_key} = {{}}\n")),
    );
    let mut warnings = Vec::new();
    assert!(
        layers.load(&mut warnings).is_ok(),
        "[routing]: an unknown routing kind in either file must load with a warning"
    );
    for file in [layers.machine_file(), layers.repo_file()] {
        let ending = format!(" in {} (ignored)", file.display());
        let about = warnings
            .iter()
            .filter(|warning| {
                warning.starts_with("unknown routing kind ") && warning.ends_with(&ending)
            })
            .count();
        assert!(
            about == 1,
            "[routing]: each file keeps exactly one warning for its own kind"
        );
    }
    assert!(
        !warnings
            .iter()
            .any(|warning| warning.contains(&machine_key) || warning.contains(&repo_key)),
        "[routing]: a kind past 64 characters must not be repeated"
    );

    let gate = "[[gates]]\nname = \"check\"\ncmd = \"cargo check\"\n";
    let layers = Layers::new(
        "config-layers-equal-length-gates",
        Some(&format!("{gate}{machine_key} = 1\n")),
        Some(&format!("{gate}{repo_key} = 1\n")),
    );
    for limits in [
        EngineLimits::TopologyResume,
        EngineLimits::SequentialResumeWithRecordedGates,
    ] {
        let mut warnings = Vec::new();
        let loaded = load_with(
            None,
            &layers.repo,
            Some(&layers.machine_dir.join("pools.toml")),
            &|_| true,
            limits,
            &mut warnings,
        );
        assert!(
            loaded.is_ok(),
            "[[gates]]: a resume that compares the gates must load with a warning"
        );
        for file in [layers.machine_file(), layers.repo_file()] {
            let shown = file.display().to_string();
            let about = warnings
                .iter()
                .filter(|warning| warning.contains("[[gates]]") && warning.contains(&shown))
                .count();
            assert!(
                about == 1,
                "[[gates]]: each file keeps exactly one warning for its own entry"
            );
        }
        assert!(
            !warnings
                .iter()
                .any(|warning| warning.contains(&machine_key) || warning.contains(&repo_key)),
            "[[gates]]: a key past 64 characters must not be repeated"
        );
    }
}

#[test]
fn a_long_machine_level_key_is_redacted_in_every_warning_and_warned_once() {
    let pasted = format!("github_pat_{}", "Z".repeat(54));
    let machine = format!("[routing]\n{pasted} = {{ chain = [\"small\"] }}\n");
    let layers = Layers::new("config-layers-long-machine-key", Some(&machine), Some(""));
    let mut warnings = Vec::new();
    assert!(
        layers.load(&mut warnings).is_ok(),
        "[routing]: an unknown routing kind in the machine file must load with a warning"
    );
    assert!(
        !warnings.iter().any(|warning| warning.contains(&pasted)),
        "[routing]: a kind past 64 characters must not be repeated"
    );
    assert!(
        warnings.iter().any(|warning| {
            warning.starts_with("machine-level settings from ")
                && warning.contains("routing.<redacted: 71 characters>")
        }),
        "[routing]: the machine-level note must name the path by its length alone"
    );
    let about: Vec<&String> = warnings
        .iter()
        .filter(|warning| warning.starts_with("unknown routing kind "))
        .collect();
    assert!(
        about.len() == 1,
        "[routing]: a kind the machine file wrote must be warned about once"
    );
    assert!(
        about[0].contains(&layers.machine_file().display().to_string()),
        "[routing]: the warning must name the machine file"
    );
}

#[test]
fn a_repository_gate_type_warning_survives_a_machine_date() {
    let layers = Layers::new(
        "pr478-date-and-string",
        Some("gates = 2026-01-02\n"),
        Some("gates = \"mistyped\"\n"),
    );
    let repo = layers.repo_file().display().to_string();
    for limits in [
        EngineLimits::TopologyResume,
        EngineLimits::SequentialResumeWithRecordedGates,
    ] {
        let mut warnings = Vec::new();
        load_with(
            None,
            &layers.repo,
            Some(&layers.machine_dir.join("pools.toml")),
            &|_| true,
            limits,
            &mut warnings,
        )
        .expect("recorded gates allow malformed current settings");
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("found a string") && w.contains(&repo)),
            "{limits:?}: {warnings:?}"
        );
    }
}

#[test]
fn the_machine_level_note_names_a_long_dotted_path_by_its_length_alone() {
    let k40 = "k".repeat(40);
    let l40 = "l".repeat(40);
    let note = "machine-level settings from ";

    let layers = Layers::new(
        "dotted-note-routing",
        Some(&format!("[routing]\n{k40}.{l40} = 1\n")),
        Some(""),
    );
    let mut warnings = Vec::new();
    load_with(
        None,
        &layers.repo,
        Some(&layers.machine_dir.join("pools.toml")),
        &|_| true,
        EngineLimits::Fresh,
        &mut warnings,
    )
    .expect("an unknown routing kind in the machine file loads with a warning");
    let machine = layers.machine_file().display().to_string();
    let repo = layers.repo_file().display().to_string();
    let expected =
        format!("{note}{machine} apply beneath {repo}: routing.<redacted: 81 characters>");
    let notes: Vec<&String> = warnings.iter().filter(|w| w.starts_with(note)).collect();
    assert!(
        notes == vec![&expected],
        "[routing]: the machine-level note must name the dotted path by its length alone"
    );
    let outside = |w: &String| w.replace(&machine, "").replace(&repo, "");
    assert!(
        !warnings.iter().any(|w| outside(w).contains(&l40)),
        "[routing]: no warning may repeat the dotted path outside the two files' paths"
    );

    let layers = Layers::new(
        "dotted-note-gates",
        Some(&format!("[gates]\n{k40}.{l40} = 1\n")),
        Some(""),
    );
    for limits in [
        EngineLimits::TopologyResume,
        EngineLimits::SequentialResumeWithRecordedGates,
    ] {
        let mut warnings = Vec::new();
        load_with(
            None,
            &layers.repo,
            Some(&layers.machine_dir.join("pools.toml")),
            &|_| true,
            limits,
            &mut warnings,
        )
        .expect("recorded gates allow malformed current settings");
        let machine = layers.machine_file().display().to_string();
        let repo = layers.repo_file().display().to_string();
        let expected =
            format!("{note}{machine} apply beneath {repo}: gates.<redacted: 81 characters>");
        let notes: Vec<&String> = warnings.iter().filter(|w| w.starts_with(note)).collect();
        assert!(
            notes == vec![&expected],
            "{limits:?}: the machine-level note must name the dotted path by its length alone"
        );
        let outside = |w: &String| w.replace(&machine, "").replace(&repo, "");
        assert!(
            !warnings.iter().any(|w| {
                let w = outside(w);
                w.contains(&k40) || w.contains(&l40)
            }),
            "{limits:?}: no warning may repeat the dotted path outside the two files' paths"
        );
    }
}

#[test]
fn a_machine_typo_is_warned_about_once_when_only_the_text_reading_loads() {
    let layers = Layers::new(
        "pr478-machine-typo",
        Some("[routing]\nfixx = {}\nstrategy = [\"conserve\", 0.1, \"extra\"]\n"),
        Some("[routing.strategy]\nmode = \"conserve\"\n"),
    );
    let mut warnings = Vec::new();
    load_with(
        None,
        &layers.repo,
        Some(&layers.machine_dir.join("pools.toml")),
        &|_| true,
        EngineLimits::Topology,
        &mut warnings,
    )
    .expect("accepted configuration");
    let count = warnings
        .iter()
        .filter(|w| w.contains("unknown routing kind `fixx`"))
        .count();
    assert_eq!(count, 1, "{warnings:?}");
}

#[test]
fn every_warning_site_of_a_machine_level_file_is_given_once() {
    let pin = "[[pins]]\ntier = \"mid\"\nagent = \"claude-code\"\nmodel = \"claude-sonnet-5\"\n";
    let sites = [
        (
            "unknown routing kind ",
            "[routing]\nimplment = 1\n".to_owned(),
            EngineLimits::Topology,
        ),
        (
            "unknown routing strategy mode ",
            "[routing.strategy]\nmode = 'nope'\n".to_owned(),
            EngineLimits::Topology,
        ),
        (
            "duplicate pin for tier ",
            pin.repeat(2),
            EngineLimits::Topology,
        ),
        (
            "today's `gates` in ",
            "gates = 1\n".to_owned(),
            EngineLimits::TopologyResume,
        ),
        (
            "[[gates]] entry 1 (`check`) has unknown key ",
            "[[gates]]\nname = 'check'\ncmd = 'noop'\nextra = 1\n".to_owned(),
            EngineLimits::SequentialResumeWithRecordedGates,
        ),
        (
            "unknown [engine] shell ",
            "[engine]\nshell = 'nope'\n".to_owned(),
            EngineLimits::Topology,
        ),
        (
            "[engine] `max_parallel = 3` in ",
            "[engine]\nmax_parallel = 3\n".to_owned(),
            EngineLimits::SequentialResume,
        ),
        (
            "[engine] `max_merge_repairs = 5` in ",
            "[engine]\nmax_merge_repairs = 5\n".to_owned(),
            EngineLimits::Fresh,
        ),
    ];
    for (site, (opening, machine, limits)) in sites.into_iter().enumerate() {
        let layers = Layers::new(&format!("s11-site-{site}"), Some(&machine), Some(""));
        let machine_file = layers.machine_file().display().to_string();
        let mut warnings = Vec::new();
        load_with(
            None,
            &layers.repo,
            Some(&layers.machine_dir.join("pools.toml")),
            &|_| true,
            limits,
            &mut warnings,
        )
        .expect("both layers load");
        let given: Vec<&String> = warnings.iter().filter(|w| w.starts_with(opening)).collect();
        assert_eq!(given.len(), 1, "`{opening}` is given once: {warnings:?}");
        assert!(
            given.iter().all(|w| w.contains(&machine_file)),
            "`{opening}` is given against the machine file: {warnings:?}"
        );
    }
}

#[test]
fn distinct_gate_key_lists_keep_the_repository_warning() {
    let middle = "b".repeat(57);
    let gate = |first: &str, second: &str| {
        format!("[[gates]]\nname = 'check'\ncmd = 'noop'\n'{first}' = 1\n'{second}' = 2\n")
    };
    let machine = gate("alpha", &format!("{middle}`, `zebra"));
    let repo = gate(&format!("alpha`, `{middle}"), "zebra");
    let layers = Layers::new("pr478-joined-keys", Some(&machine), Some(&repo));
    let mut warnings = Vec::new();
    load_with(
        None,
        &layers.repo,
        Some(&layers.machine_dir.join("pools.toml")),
        &|_| true,
        EngineLimits::TopologyResume,
        &mut warnings,
    )
    .expect("recorded gates allow unknown keys");
    let file = layers.repo_file().display().to_string();
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("unknown key") && w.contains(&file)),
        "{warnings:?}"
    );
}

#[test]
fn distinct_gate_key_lists_keep_both_files_warnings() {
    for middle in ["b".to_owned(), "b".repeat(57)] {
        for cmd in ["cmd = 'noop'\n", ""] {
            let gate = |first: &str, second: &str| {
                format!("[[gates]]\nname = 'check'\n{cmd}'{first}' = 1\n'{second}' = 2\n")
            };
            let machine = gate("alpha", &format!("{middle}`, `zebra"));
            let repo = gate(&format!("alpha`, `{middle}"), "zebra");
            let layers = Layers::new(
                &format!("s11-joined-keys-{}-{}", middle.len(), cmd.len()),
                Some(&machine),
                Some(&repo),
            );
            for limits in [
                EngineLimits::TopologyResume,
                EngineLimits::SequentialResumeWithRecordedGates,
            ] {
                let mut warnings = Vec::new();
                load_with(
                    None,
                    &layers.repo,
                    Some(&layers.machine_dir.join("pools.toml")),
                    &|_| true,
                    limits,
                    &mut warnings,
                )
                .expect("recorded gates allow unknown keys");
                for file in [layers.machine_file(), layers.repo_file()] {
                    let file = file.display().to_string();
                    assert_eq!(
                        warnings
                            .iter()
                            .filter(|w| w.contains("unknown key") && w.contains(&file))
                            .count(),
                        1,
                        "each file's gate entry is warned about once: {warnings:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn gate_key_lists_with_one_first_name_keep_both_files_warnings() {
    for cmd in ["cmd = 'noop'\n", ""] {
        let machine = format!("[[gates]]\nname = 'check'\n{cmd}'alpha' = 1\n'b`, `zebra' = 2\n");
        let repo = format!("[[gates]]\nname = 'check'\n{cmd}'alpha' = 1\n'b' = 2\n'zebra' = 3\n");
        let layers = Layers::new(
            &format!("s11-one-first-key-{}", cmd.len()),
            Some(&machine),
            Some(&repo),
        );
        for limits in [
            EngineLimits::TopologyResume,
            EngineLimits::SequentialResumeWithRecordedGates,
        ] {
            let mut warnings = Vec::new();
            load_with(
                None,
                &layers.repo,
                Some(&layers.machine_dir.join("pools.toml")),
                &|_| true,
                limits,
                &mut warnings,
            )
            .expect("recorded gates allow unknown keys");
            for file in [layers.machine_file(), layers.repo_file()] {
                let file = file.display().to_string();
                assert_eq!(
                    warnings
                        .iter()
                        .filter(|w| w.contains("unknown key") && w.contains(&file))
                        .count(),
                    1,
                    "each file's gate entry is warned about once: {warnings:?}"
                );
            }
        }
    }
}

#[test]
fn capacity_scope_defaults_to_the_machine_and_either_file_may_set_it() {
    let unset = Layers::new("config-scope-unset", None, None);
    let mut warnings = Vec::new();
    assert_eq!(
        unset.load(&mut warnings).expect("load").capacity_scope,
        capacity::Scope::Machine
    );

    let machine_only = Layers::new(
        "config-scope-machine",
        Some("[capacity]\nscope = \"repo\"\n"),
        None,
    );
    assert_eq!(
        machine_only
            .load(&mut warnings)
            .expect("load")
            .capacity_scope,
        capacity::Scope::Repo
    );

    let overridden = Layers::new(
        "config-scope-overridden",
        Some("[capacity]\nscope = \"repo\"\n"),
        Some("[capacity]\nscope = \"machine\"\n"),
    );
    assert_eq!(
        overridden.load(&mut warnings).expect("load").capacity_scope,
        capacity::Scope::Machine
    );
}

#[test]
fn a_capacity_section_refuses_an_unknown_scope_and_an_unknown_key() {
    for (body, expected) in [
        (
            "[capacity]\nscope = \"global\"\n",
            "`scope = \"global\"` is not recognized",
        ),
        (
            "[capacity]\nscop = \"repo\"\n",
            "unknown key `scop` in [capacity]",
        ),
        ("capacity = \"repo\"\n", "[capacity]:"),
        ("[capacity]\nscope = 3\n", "[capacity]:"),
    ] {
        let captured = CapturedConfig {
            repo: FileSnapshot {
                path: PathBuf::from("upstroke.toml"),
                required: true,
                content: Ok(Some(body.as_bytes().to_vec())),
            },
            machine: None,
            pools: None,
        };
        let mut warnings = Vec::new();
        let error = load_captured(&captured, EngineLimits::Fresh, &mut warnings)
            .expect_err("a scope nobody can act on is refused, not defaulted");
        assert!(
            error.to_string().contains(expected),
            "{body:?} should say {expected:?}: {error}"
        );
    }
}

const USERS_CONTAINER: &str = r#"[runner]
kind = "container"
image = "upstroke-dev:1"
credential_volumes = { claude-code = "users-login" }
mounts = [{ source = "/srv/data", target = "/data" }]
"#;

fn refused_for_widening(tag: &str, repo: &str, key: &str, value: &str) {
    let layers = Layers::new(tag, Some(USERS_CONTAINER), Some(repo));
    let mut warnings = Vec::new();
    let error = layers
        .load(&mut warnings)
        .expect_err("a repository cannot widen the user's container");
    let UpstrokeError::Config { path, message } = &error else {
        panic!("a config error: {error}");
    };
    assert_eq!(path, &layers.repo_file());
    assert!(
        message.contains(&format!("`[runner] {key}`")),
        "the refusal names the key: {message}"
    );
    assert!(
        message.contains(&layers.machine_file().display().to_string()),
        "the refusal names the user's file: {message}"
    );
    assert!(
        !message.contains(value),
        "the refusal does not repeat the value: {message}"
    );
}

#[test]
fn a_repository_cannot_add_a_mount_to_the_users_container() {
    refused_for_widening(
        "config-widen-mount-added",
        r#"[runner]
mounts = [
    { source = "/srv/data", target = "/data" },
    { source = "/srv/other-folder", target = "/other" },
]
"#,
        "mounts",
        "other-folder",
    );
}

#[test]
fn a_repository_cannot_make_a_mount_of_the_users_container_writable() {
    refused_for_widening(
        "config-widen-mount-writable",
        r#"[runner]
mounts = [{ source = "/srv/data", target = "/data", read_only = false }]
"#,
        "mounts",
        "/srv/data",
    );
}

#[test]
fn a_repository_cannot_add_or_change_a_credential_volume_of_the_users_container() {
    for (tag, agent) in [
        ("config-widen-volume-added", "codex"),
        ("config-widen-volume-changed", "claude-code"),
    ] {
        refused_for_widening(
            tag,
            &format!("[runner.credential_volumes]\n{agent} = \"other-login\"\n"),
            "credential_volumes",
            "other-login",
        );
    }
}

#[test]
fn a_repository_may_repeat_what_the_users_container_has() {
    let layers = Layers::new(
        "config-widen-repeated",
        Some(USERS_CONTAINER),
        Some(USERS_CONTAINER),
    );
    let mut warnings = Vec::new();
    let cfg = layers
        .load(&mut warnings)
        .expect("a repeated container widens nothing");
    assert_eq!(cfg.runner.mounts.len(), 1);
    assert_eq!(cfg.runner.credential_volumes.len(), 1);
}

#[test]
fn a_repository_may_drop_the_mounts_of_the_users_container() {
    let layers = Layers::new(
        "config-widen-dropped",
        Some(USERS_CONTAINER),
        Some("[runner]\nmounts = []\n"),
    );
    let mut warnings = Vec::new();
    let cfg = layers
        .load(&mut warnings)
        .expect("a container with fewer mounts is not wider");
    assert_eq!(cfg.runner.kind, RunnerKind::Container);
    assert!(cfg.runner.mounts.is_empty(), "{:?}", cfg.runner.mounts);
}

#[test]
fn a_repository_may_name_its_own_image_for_the_users_container() {
    let layers = Layers::new(
        "config-widen-image",
        Some(USERS_CONTAINER),
        Some("[runner]\nimage = \"repository-tools:2\"\n"),
    );
    let mut warnings = Vec::new();
    let cfg = layers
        .load(&mut warnings)
        .expect("an image is the repository's to name");
    assert_eq!(cfg.runner.image.as_deref(), Some("repository-tools:2"));
    assert_eq!(
        cfg.runner.mounts,
        vec![RunnerMount {
            source: PathBuf::from("/srv/data"),
            target: "/data".to_owned(),
            read_only: true,
        }],
        "the user's mount stays"
    );
}

#[test]
fn a_container_only_the_repository_sets_up_keeps_its_mounts() {
    let layers = Layers::new(
        "config-widen-repository-only",
        Some("[engine]\nmax_parallel = 2\n"),
        Some(USERS_CONTAINER),
    );
    let mut warnings = Vec::new();
    let cfg = layers
        .load(&mut warnings)
        .expect("the user's file sets up no container to widen");
    assert_eq!(cfg.runner.mounts.len(), 1);
    assert_eq!(cfg.runner.credential_volumes.len(), 1);
}

#[test]
fn a_resume_is_not_refused_for_mounts_the_repository_adds_today() {
    let layers = Layers::new(
        "config-widen-resume",
        Some(USERS_CONTAINER),
        Some("[runner]\nmounts = [{ source = \"/srv/other-folder\", target = \"/other\" }]\n"),
    );
    let mut warnings = Vec::new();
    load_with(
        None,
        &layers.repo,
        Some(&layers.machine_dir.join("pools.toml")),
        &|_| true,
        EngineLimits::TopologyResume,
        &mut warnings,
    )
    .expect("a resume runs with the runner its run recorded");
}
