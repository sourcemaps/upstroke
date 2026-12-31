#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

fn rust_sources(dir: &Path, into: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            rust_sources(&path, into);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            into.push(path);
        }
    }
}

/// Whether `source` defines `fn <name>(` carrying a `#[test]` attribute in
/// that item's own attribute header — stopping at any preceding item boundary
/// (`{`, `}`, or `;`) outside comments and string literals so a preceding thin
/// test wrapper's `#[test]` can never bleed into the next `fn`.
fn source_defines_test(source: &str, name: &str) -> bool {
    let needle = format!("fn {name}(");
    if !source.contains(&needle) {
        return false;
    }
    let code = crate::effects::blank_comments_and_strings(source);
    let bytes = code.as_bytes();
    let mut from = 0;
    while let Some(index) = code[from..].find(&needle) {
        let at = from + index;
        let starts_token =
            at == 0 || !(bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_');
        if starts_token {
            let item_start = code[..at]
                .rfind(['{', '}', ';'])
                .map_or(0, |boundary| boundary + 1);
            if code[item_start..at].contains("#[test]") {
                return true;
            }
        }
        from = at + needle.len();
    }
    false
}

/// Every file under `src/` that defines `#[test]` on `fn <name>(`, relative to
/// the repository root.
fn defining_files(name: &str) -> Vec<String> {
    let root = repo_root();
    let mut files = Vec::new();
    rust_sources(&root.join("src"), &mut files);
    let mut found = Vec::new();
    for path in files {
        let source = std::fs::read_to_string(&path).expect("a source file reads");
        if source_defines_test(&source, name) {
            found.push(
                path.strip_prefix(&root)
                    .expect("under the manifest")
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
    found
}

/// `engine::topology::recover::tests::name` is defined in
/// `src/engine/topology/recover/tests.rs` or in `src/engine/topology/recover.rs`
/// (an inline `mod tests`), and nowhere else.
fn expected_files(test: &str) -> Vec<String> {
    let mut segments: Vec<&str> = test.split("::").collect();
    segments.pop();
    let module = segments.join("/");
    let parent = segments[..segments.len().saturating_sub(1)].join("/");
    vec![format!("src/{module}.rs"), format!("src/{parent}.rs")]
}

/// A tracked evidence file: the synthetic records the workspace manager's
/// element test holds to what it constructs, and the residue-class
/// declarations. The two histograms — PR5's gitignored one under `effects/`,
/// the sequential one beside the observation export — are read elsewhere.
fn tracked(path: &str) -> String {
    std::fs::read_to_string(repo_root().join(path))
        .unwrap_or_else(|error| panic!("`{path}` is tracked: {error}"))
}

fn evidence() -> ResidueEvidence {
    ResidueEvidence::declared(
        &tracked(crate::effects::RESIDUE_SYNTHETIC_JSON),
        &tracked(crate::effects::RESIDUE_CLASSES_JSON),
    )
    .expect("the two tracked evidence files parse and name sites the enums generate")
}

fn exported_evidence() -> ResidueEvidence {
    let written = |path: &Path| {
        std::fs::read_to_string(path).unwrap_or_else(|error| {
            panic!(
                "`{}` is written by the sampler a full suite run executes: {error}",
                path.display()
            )
        })
    };
    ResidueEvidence::parse(
        &tracked(crate::effects::RESIDUE_SYNTHETIC_JSON),
        &[
            &written(&repo_root().join(crate::effects::RESIDUE_HISTOGRAM_JSON)),
            &written(&sequential_histogram_path(
                crate::util::test_ambient::env_var_os(OBSERVATIONS_ENV).as_deref(),
            )),
        ],
    )
    .expect("the three evidence files parse and name sites the enums generate")
}

/// The non-ignored half of the merge check: every required coordinate of
/// every site of the inventory, on both hosts, has exactly one claim; every
/// claim is inside the inventory and names a funnel execution; and the
/// document builds with one entry per claim, per residue class and per
/// fast-path site.
pub(super) fn the_inventory_is_claimed_at_every_required_phase_on_both_hosts() {
    let registry = registry(&evidence()).expect("every claim and every evidence entry is accepted");
    let sites = inventory();
    assert_eq!(sites.len(), 68, "the Topology- and Shared-scoped sites");
    let mut required = 0;
    for host in Host::ALL {
        for site in &sites {
            for phase in required_phases(*site, *host) {
                let claimed = CLAIMS
                    .iter()
                    .any(|claim| claim.site == *site && claim.phase == phase);
                required += 1;
                assert!(claimed, "{host}: `{site}` has no claim for `{phase}`");
            }
        }
    }
    assert_eq!(
        required, 327,
        "163 Unix and 164 Windows coordinates, none excused"
    );
    assert_eq!(
        CLAIMS.len(),
        168,
        "159 shared, four Unix-only and five Windows-only points"
    );
    for claim in CLAIMS {
        assert!(
            sites.contains(&claim.site),
            "`{}` is claimed and is not in the inventory",
            claim.site
        );
        assert!(
            Host::ALL
                .iter()
                .any(|host| required_phases(claim.site, *host).contains(&claim.phase)),
            "`{}`/`{}` is claimed and required on no host",
            claim.site,
            claim.phase
        );
        assert!(
            is_funnel_execution(claim.test),
            "`{}` is an adapter unit test, not a funnel execution",
            claim.test
        );
    }
    let mut keys: Vec<(EffectSiteId, EntryPhase)> = CLAIMS
        .iter()
        .map(|claim| (claim.site, claim.phase))
        .collect();
    let before = keys.len();
    keys.sort_by_key(|(site, phase)| format!("{site}/{phase}"));
    keys.dedup();
    assert_eq!(keys.len(), before, "two claims for one coordinate");

    let residue_sites: Vec<EffectSiteId> = sites
        .iter()
        .copied()
        .filter(|site| !site.residue_classes().is_empty())
        .collect();
    assert_eq!(residue_sites.len(), 9, "{residue_sites:?}");
    let fast_sites: Vec<EffectSiteId> = sites
        .iter()
        .copied()
        .filter(|site| site.skipped_on_fast_path())
        .collect();
    assert_eq!(fast_sites.len(), 3, "{fast_sites:?}");
    assert_eq!(
        registry.entries().len(),
        CLAIMS.len() + residue_sites.len() + fast_sites.len()
    );
    for site in residue_sites {
        assert!(
            registry.entries().iter().any(|entry| entry.site == site
                && matches!(entry.phase, EntryPhase::Residue { .. })
                && matches!(entry.evidence, Evidence::RecoveryProven { .. })),
            "`{site}` has no recovery-proven residue entry"
        );
    }
    for site in fast_sites {
        assert!(
            registry.entries().iter().any(|entry| entry.site == site
                && entry.phase == EntryPhase::NoExecution
                && matches!(&entry.evidence, Evidence::NotExecuted { sequences, .. } if sequences.len() == FAST_SEQUENCES.len())),
            "`{site}` has no no-execution record naming every fast sequence"
        );
    }
}

pub(super) fn every_claim_names_a_test_defined_exactly_once_under_src() {
    let mut names: Vec<&str> = CLAIMS.iter().map(|claim| claim.test).collect();
    names.push(FAST_PATH_TEST);
    names.sort_unstable();
    names.dedup();
    for name in names {
        let (module, bare) = name
            .rsplit_once("::")
            .expect("a claim names a test by its module path");
        let files = defining_files(bare);
        assert_eq!(
            files.len(),
            1,
            "`{name}` is defined as a test in {} files: {files:?}",
            files.len()
        );
        assert!(
            expected_files(name).contains(&files[0]),
            "`{name}` is defined in `{}`, which is not where `{module}` lives",
            files[0]
        );
    }
    assert!(
        defining_files("a_test_this_tree_does_not_contain_and_never_will").is_empty(),
        "the predicate finds a test that does not exist"
    );
    assert!(
        defining_files("st07_the_sequential_range_is_a_bijection_over_the_exported_observations")
            .len()
            == 1,
        "the predicate finds an ignored test defined in coverage/tests.rs"
    );
    assert!(
        !source_defines_test(
            "#[test]\nfn prev() { a(); }\n\nfn target() { b(); }\n",
            "target"
        ),
        "a preceding thin wrapper's `#[test]` must not bleed across its closing `}}` into a bare `fn`"
    );
    assert!(
        !source_defines_test("#[test]\nfn outer() {\n    fn inner() {}\n}\n", "inner"),
        "an enclosing `#[test]` must not bleed across `{{` into a nested helper"
    );
    assert!(
        !source_defines_test("// #[test]\nfn target() { b(); }\n", "target"),
        "a line-commented `#[test]` is not a test definition"
    );
    assert!(
        !source_defines_test("/* #[test] */\nfn target() { b(); }\n", "target"),
        "a block-commented `#[test]` is not a test definition"
    );
    assert!(
        !source_defines_test("const S: &str = \"#[test]\\nfn target() {}\";\n", "target"),
        "a string literal containing `#[test]` is not a test definition"
    );
    assert!(
        source_defines_test(
            "#[test]\n#[ignore = \"contains ; and {braces} and }\"]\n#[cfg(windows)]\nfn target() { b(); }\n",
            "target"
        ),
        "punctuation inside an attribute string must not hide the item's own `#[test]`"
    );
}

/// The pin: `effects/sequential-registry.json` is the document the
/// generator produces from the claims and the three evidence files, the
/// machine-varying histogram counts set aside; those are held to the files
/// by the merge check, and the pinned copy of them is well-formed.
pub(super) fn the_sequential_registry_is_pinned() {
    let generated = registry_document(&evidence()).expect("the document builds");
    let pinned_text = std::fs::read_to_string(repo_root().join(REGISTRY_JSON))
        .expect("effects/sequential-registry.json is tracked")
        .replace("\r\n", "\n");
    let pinned: RegistryDocument =
        serde_json::from_str(&pinned_text).expect("the pinned document parses");
    assert!(
        without_histograms(generated.clone()) == without_histograms(pinned.clone()),
        "`{REGISTRY_JSON}` is not the document `coverage::registry_document` generates \
         (histogram counts aside); regenerate it with `cargo test --lib -- --ignored \
         engine::topology::coverage::tests::write_the_sequential_registry`"
    );
    assert_eq!(pinned.entries.len(), CLAIMS.len() + 12);
    assert_eq!(
        pinned.range,
        inventory()
            .into_iter()
            .map(EffectSiteId::name)
            .collect::<Vec<_>>()
    );
    assert_eq!(pinned.fast_sequences, FAST_SEQUENCES);
    for entry in &pinned.entries {
        if let Evidence::RecoveryProven { sampling, .. } = &entry.evidence {
            assert_eq!(
                sampling.histogram.total() + u64::from(sampling.unclassified),
                u64::from(sampling.n),
                "`{}`: the pinned histogram accounts for every sample",
                entry.site
            );
        }
    }
}

pub(super) fn write_the_sequential_registry() {
    let generated = registry_json(&exported_evidence()).expect("the document serializes");
    crate::workspace_manager::fixture::write_file(
        &repo_root().join(REGISTRY_JSON),
        generated.as_bytes(),
    );
}

/// SWEEP-BIJECTION-005: the frozen `N` comes from the declarations file, and
/// an entry citing another number is refused by the gate that reads both.
pub(super) fn a_recovery_proven_entrys_n_is_held_to_the_declarations() {
    let declarations = std::fs::read_to_string(repo_root().join("effects/residue-classes.json"))
        .expect("the declarations are tracked");
    let site = EffectSiteId::Object(crate::topology::effects::ObjectSite::CandidateCommitTree);
    let frozen = frozen_sampling_n(&declarations, site)
        .expect("the declarations parse")
        .expect("the site is declared");
    assert_eq!(frozen, 8, "the frozen N the declarations carry");
    let entry = |n: u32| {
        let phase = EntryPhase::Residue {
            class: ResidueClass::ObjectInternal,
        };
        let semantics = site.semantics(phase);
        RegistryEntry {
            site,
            phase,
            order: site.observable_orders().first().copied(),
            fault_row: site.fault_row(),
            expected_residue: ExpectedResidue {
                rows: semantics.rows,
                detail: semantics.artifact.detail().to_owned(),
            },
            resume_action: semantics.action.text().to_owned(),
            label: EvidenceLabel::RecoveryProven,
            evidence: Evidence::RecoveryProven {
                synthetic: site
                    .residue_elements()
                    .iter()
                    .map(|element| SyntheticRecord {
                        element: *element,
                        constructed: true,
                        classified: ObjectResidue::Internal,
                        recovered: true,
                    })
                    .collect(),
                sampling: SamplingRecord {
                    n,
                    histogram: ClassHistogram {
                        none: n,
                        internal: 0,
                        after: 0,
                    },
                    unclassified: 0,
                    recovered: true,
                },
            },
        }
    };
    assert!(check_frozen_n(&[entry(8)], &declarations).is_empty());
    let problems = check_frozen_n(&[entry(1)], &declarations);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].contains("cites n = 1") && problems[0].contains("freeze 8"),
        "{problems:?}"
    );
    assert!(
        frozen_sampling_n(&declarations, EffectSiteId::Worktree(WorktreeSite::Remove))
            .expect("parses")
            .is_none(),
        "a pruning site freezes no N"
    );
    let entries = residue_entries(&evidence()).expect("every residue class has both halves");
    assert_eq!(entries.len(), 9, "one entry per residue-classified site");
    assert!(
        check_frozen_n(&entries, &declarations).is_empty(),
        "every residue entry cites the frozen N"
    );
    for entry in &entries {
        let Evidence::RecoveryProven { synthetic, .. } = &entry.evidence else {
            panic!("a residue entry is recovery-proven");
        };
        assert_eq!(
            synthetic.len(),
            entry.site.residue_elements().len(),
            "`{}`: one synthetic record per registered element",
            entry.site
        );
    }
}

/// ST-07's merge check over the whole inventory: run the suite with
/// `UPSTROKE_HOOK_OBSERVATIONS=<dir>` first (every adapter exports on drop and
/// before a kill, and the kill children inherit the variable), then this test
/// with the same variable. The bijection over the whole inventory must be
/// empty, the export's fast sequences must be the ones the no-execution
/// record names, every claim this host requires must be witnessed by its
/// named test, and every recovery-proven entry's N must be the
/// declarations'. The name keeps the range ST-07 called "sequential"; the
/// range is the inventory.
pub(super) fn st07_the_sequential_range_is_a_bijection_over_the_exported_observations() {
    let dir = crate::util::test_ambient::env_var(OBSERVATIONS_ENV)
        .unwrap_or_else(|_| panic!("{OBSERVATIONS_ENV} names the directory a suite run exported"));
    let records = load_observations(Path::new(&dir)).expect("the export loads");
    assert!(
        records.len() > 100,
        "the export holds {} records; a full run of the suite writes more",
        records.len()
    );
    let executions: Vec<ObservationRecord> = records
        .iter()
        .filter(|record| is_funnel_execution(&record.test))
        .cloned()
        .collect();
    let harness = harness_from(&executions);
    let evidence = exported_evidence();
    let registry = registry(&evidence).expect("the document builds");
    let host = Host::current();
    let inventory = inventory();
    let failures = check_bijection(&inventory, &harness, registry.entries(), host);
    assert!(failures.is_empty(), "{failures:#?}");
    let mut sequences: Vec<&str> = harness
        .fast_sequences()
        .iter()
        .map(|sequence| sequence.name())
        .collect();
    sequences.sort_unstable();
    sequences.dedup();
    let mut expected = FAST_SEQUENCES.to_vec();
    expected.sort_unstable();
    assert_eq!(
        sequences, expected,
        "the fast sequences the export records are the ones the no-execution record names"
    );

    let mut unwitnessed = Vec::new();
    let mut witnessed = 0usize;
    for claim in CLAIMS {
        if !required_phases(claim.site, host).contains(&claim.phase) {
            continue;
        }
        let Some(phase) = claim.hook_phase() else {
            continue;
        };
        let seen = records
            .iter()
            .find(|record| record.test == claim.test)
            .is_some_and(|record| record.observed(claim.site, phase));
        if seen {
            witnessed += 1;
        } else {
            unwitnessed.push(format!("{}/{} by {}", claim.site, claim.phase, claim.test));
        }
    }
    assert!(
        unwitnessed.is_empty(),
        "claims whose named test did not execute the coordinate in this export:\n{}",
        unwitnessed.join("\n")
    );
    assert!(
        records
            .iter()
            .find(|record| record.test == FAST_PATH_TEST)
            .is_some_and(|record| record.fast_sequences.iter().any(|s| s.name == "s0")),
        "the no-execution record's test recorded the `s0` fast sequence in this export"
    );

    let declarations = std::fs::read_to_string(repo_root().join("effects/residue-classes.json"))
        .expect("the declarations are tracked");
    let problems = check_frozen_n(registry.entries(), &declarations);
    assert!(problems.is_empty(), "{problems:#?}");

    if let Ok(path) = crate::util::test_ambient::env_var("UPSTROKE_ST07_SUMMARY") {
        let summary = serde_json::json!({
            "records": records.len(),
            "funnel_executions": executions.len(),
            "inventory": inventory.len(),
            "entries": registry.entries().len(),
            "host": host.name(),
            "failures": failures.len(),
            "witnessed_claims": witnessed,
            "fast_sequences": sequences,
        });
        crate::workspace_manager::fixture::write_file(
            Path::new(&path),
            format!(
                "{}\n",
                serde_json::to_string_pretty(&summary).expect("serializes")
            )
            .as_bytes(),
        );
    }
}
