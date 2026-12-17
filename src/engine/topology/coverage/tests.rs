use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::*;
use crate::observations::OBSERVATIONS_ENV;
use crate::topology::effects::{
    ClassHistogram, EventSite, InjectionMode, ObjectResidue, ProcessSite, ResidueClass, RunDirSite,
    SamplingRecord, SnapshotSite, SubEffectPoint, SyntheticRecord, WorktreeSite, check_bijection,
};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Direct-hook adapter unit tests across the three excluded modules that record
/// into `HookHarness` without executing a production containment funnel.
const REQUIRED_EXCLUDED_ADAPTER_TESTS: &[&str] = &[
    "harness_hooks_consult_every_mode_a_point_declares",
    "every_family_of_the_harness_bundle_records_into_the_same_harness",
    "a_point_consults_every_mode_and_applies_the_refusal_at_the_mode_that_answered",
    "a_poisoned_harness_refuses_rather_than_recording_into_it",
    "a_harness_poisoned_mid_funnel_proceeds_at_a_kill_only_point_and_refuses_where_it_may",
    "a_forwarding_observer_reports_the_inner_poison_as_poison",
    "clearing_the_poison_does_not_reopen_recording",
    "a_clone_shares_the_harness_and_the_ledger_and_the_harness_outlives_every_observer",
];

/// Valid `<qualified::name>: test` entries from libtest's `--list --format=terse`.
fn listed_tests(listing: &str) -> Vec<&str> {
    listing
        .lines()
        .filter_map(|line| line.strip_suffix(": test"))
        .filter(|name| {
            !name.is_empty()
                && name
                    .split("::")
                    .all(|segment| !segment.is_empty() && !segment.contains(char::is_whitespace))
        })
        .collect()
}

/// Libtest's terse listing emits one `<qualified name>: test` record per test.
/// The trailing module separator prevents a similarly named sibling matching.
fn lists_test_under(listing: &str, prefix: &str) -> bool {
    !prefix.is_empty()
        && prefix.ends_with("::")
        && listed_tests(listing)
            .into_iter()
            .any(|name| name.starts_with(prefix))
}

fn check_adapter_exclusions_cover_listing(listing: &str) -> Result<(), String> {
    if ADAPTER_UNIT_TEST_MODULES.is_empty() {
        return Err("ADAPTER_UNIT_TEST_MODULES is empty".to_owned());
    }
    for prefix in ADAPTER_UNIT_TEST_MODULES {
        if !lists_test_under(listing, prefix) {
            return Err(format!(
                "{prefix}: no registered test under this excluded module in the compiled suite"
            ));
        }
    }
    let registered = listed_tests(listing);
    for test_fn in REQUIRED_EXCLUDED_ADAPTER_TESTS {
        let matches: Vec<&str> = registered
            .iter()
            .copied()
            .filter(|name| name.rsplit("::").next() == Some(*test_fn))
            .collect();
        if matches.is_empty() {
            return Err(format!(
                "{test_fn}: named adapter unit test is missing from the compiled suite"
            ));
        }
        for full_name in matches {
            if is_funnel_execution(full_name) {
                return Err(format!(
                    "{full_name}: adapter unit test is no longer covered by ADAPTER_UNIT_TEST_MODULES"
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn registered_test_matching_accepts_direct_and_nested_tests() {
    for name in ["adapter::tests::direct", "adapter::tests::nested::test"] {
        assert!(
            lists_test_under(&format!("{name}: test\n"), "adapter::tests::"),
            "{name}: a registered test under the exact module is evidence"
        );
    }
}

#[test]
fn registered_test_matching_rejects_siblings_empty_modules_and_source_text() {
    for listing in [
        "",
        "0 tests, 0 benchmarks\n",
        "adapter::sibling::test: test\n",
        "adapter::tests_extra::test: test\n",
        "other::adapter::tests::test: test\n",
        "adapter::tests: test\n",
        "adapter::tests::: test\n",
        "adapter::tests::nested::: test\n",
        "adapter::tests::test: benchmark\n",
        "adapter::tests::test\n",
        "// adapter::tests::test: test\n",
        "adapter::tests::not a name: test\n",
        "mod tests {}\nmod sibling { #[test] fn test() {} }\n",
        "src/adapter/tests.rs: #[test] fn test() {}\n",
    ] {
        assert!(
            !lists_test_under(listing, "adapter::tests::"),
            "an empty module has no registered test of its own: {listing:?}"
        );
    }
    for prefix in ["", "adapter::tests", "adapter::test"] {
        assert!(
            !lists_test_under("adapter::tests::test: test\n", prefix),
            "{prefix:?}: a prefix must end at a module boundary"
        );
    }
}

#[test]
fn adapter_exclusion_guard_rejects_moved_adapter_test_even_when_old_prefix_has_unrelated_tests() {
    let listing = "\
workspace_manager::hooks::tests::a_point_consults_every_mode_and_applies_the_refusal_at_the_mode_that_answered: test
workspace_manager::hooks::tests::a_poisoned_harness_refuses_rather_than_recording_into_it: test
workspace_manager::hooks::tests::a_harness_poisoned_mid_funnel_proceeds_at_a_kill_only_point_and_refuses_where_it_may: test
workspace_manager::hooks::tests::a_forwarding_observer_reports_the_inner_poison_as_poison: test
workspace_manager::hooks::tests::clearing_the_poison_does_not_reopen_recording: test
workspace_manager::hooks::tests::a_clone_shares_the_harness_and_the_ledger_and_the_harness_outlives_every_observer: test
engine::topology::seams::tests::every_family_of_the_harness_bundle_records_into_the_same_harness: test
runner::contract::tests::unrelated_contract_test: test
runner::contract::other_tests::harness_hooks_consult_every_mode_a_point_declares: test
";
    let err = check_adapter_exclusions_cover_listing(listing)
        .expect_err("moving the named adapter test out of the excluded prefix must fail");
    assert!(
        err.contains(
            "runner::contract::other_tests::harness_hooks_consult_every_mode_a_point_declares"
        ),
        "unexpected error: {err}"
    );
}

#[test]
fn every_adapter_exclusion_names_a_module_that_holds_a_test_and_covers_adapter_unit_tests() {
    let output = crate::workspace_manager::fixture::list_current_tests();
    assert!(
        output.status.success(),
        "libtest listing must exit 0: status={:?} stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let listing = String::from_utf8(output.stdout).expect("libtest listing is UTF-8");
    check_adapter_exclusions_cover_listing(&listing).unwrap_or_else(|err| panic!("{err}"));
}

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

/// Line comments blanked, so a test named in prose is not a definition.
fn without_line_comments(source: &str) -> String {
    source
        .lines()
        .map(|line| {
            if line.trim_start().starts_with("//") {
                ""
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Every file under `src/` that defines `fn <name>(` with `#[test]` in the
/// four hundred bytes before it, relative to the repository root.
fn defining_files(name: &str) -> Vec<String> {
    let root = repo_root();
    let mut files = Vec::new();
    rust_sources(&root.join("src"), &mut files);
    let needle = format!("fn {name}(");
    let mut found = Vec::new();
    for path in files {
        let source = std::fs::read_to_string(&path).expect("a source file reads");
        let code = without_line_comments(&source);
        let mut from = 0;
        while let Some(index) = code[from..].find(&needle) {
            let at = from + index;
            let preceding = &code[at.saturating_sub(400)..at];
            if preceding.contains("#[test]") {
                found.push(
                    path.strip_prefix(&root)
                        .expect("under the manifest")
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
                break;
            }
            from = at + needle.len();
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
                std::env::var_os(OBSERVATIONS_ENV).as_deref(),
            )),
        ],
    )
    .expect("the three evidence files parse and name sites the enums generate")
}

/// Where the sequential sampler writes its histogram and the merge check
/// reads it: beside the observation export when `UPSTROKE_HOOK_OBSERVATIONS`
/// names one, and otherwise under the profile directory this test binary
/// runs from — its own build's, never the source tree's `effects/`.
///
/// Until PR10's round 7 the sampler wrote
/// `effects/residue-histogram-sequential.json` under the manifest directory
/// with a truncating write, which two builds of one checkout on separate
/// target directories shared: a suite in one slot truncated the file while
/// the merge check in another read it (the round-7 regression lens, P3, the
/// class the box records as "concurrent suites share an unset key"). The
/// export directory is the run's own, and a build's profile directory is
/// its slot's, so neither is shared by another build of the same checkout.
/// PR5's `effects/residue-histogram.json` is PR5's sampler's and keeps its
/// path.
fn sequential_histogram_path(observations: Option<&std::ffi::OsStr>) -> PathBuf {
    let dir = match observations {
        Some(dir) => PathBuf::from(dir),
        None => std::env::current_exe()
            .expect("the test binary knows its own path")
            .parent()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .expect("the test binary lives under its build's profile directory"),
    };
    dir.join(crate::effects::SEQUENTIAL_RESIDUE_HISTOGRAM_JSON)
}

/// The export directory holds the records and, since round 7, the
/// sequential histogram beside them; the loader reads the records and
/// passes the histogram over by its name, rather than refusing the export
/// as "not an observation record" (which it did on this round's first,
/// unpushed code head: the first merge check over an export holding the
/// histogram refused the whole export).
#[test]
fn the_export_loader_passes_over_the_histogram_the_sampler_writes_beside_the_records() {
    let tree = crate::workspace_manager::fixture::scratch("export-with-histogram");
    let dir = tree.path();
    let record = ObservationRecord {
        test: "a::test".to_owned(),
        ..ObservationRecord::default()
    };
    crate::workspace_manager::fixture::write_file(
        &dir.join(ObservationRecord::file_name(&record.test)),
        &serde_json::to_vec(&record).expect("a record serializes"),
    );
    crate::workspace_manager::fixture::write_file(
        &sequential_histogram_path(Some(dir.as_os_str())),
        b"{\n  \"note\": \"not an observation record\",\n  \"sites\": []\n}\n",
    );
    let loaded = load_observations(dir).expect("the export loads with the histogram beside it");
    assert_eq!(
        loaded
            .iter()
            .map(|held| held.test.as_str())
            .collect::<Vec<_>>(),
        vec!["a::test"],
        "the records, and only the records"
    );
}

/// `G6-ST07-PARTIAL-OBSERVATION-EXPORT`: an export cut short after its file is
/// created and before its bytes are written leaves the export loadable and the
/// record as the last whole export left it, and the next export merges over
/// it. An exporter that writes the record in place leaves the record itself
/// empty at this cut, the state L-ST07-1 found, which the loader refuses with
/// "EOF while parsing a value at line 1 column 0".
#[test]
fn a_cut_short_export_leaves_the_earlier_record_whole() {
    use crate::workspace_manager::fixture::{self, WriteMoment};

    let tree = fixture::scratch("export-cut-short");
    let dir = tree.path();
    let site = EffectSiteId::Worktree(WorktreeSite::Remove);
    let earlier = shared_harness();
    earlier
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .hook(site, HookPhase::Before);
    crate::observations::export::export_into(dir, &earlier);
    let later = shared_harness();
    later
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .hook(site, HookPhase::After);

    let cut = {
        let _cut = fixture::at_next_write(
            WriteMoment::Created,
            Box::new(|_: &Path| {
                panic!("the export is cut short with its file created and empty");
            }),
        );
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            crate::observations::export::export_into(dir, &later);
        }))
    };
    assert!(cut.is_err(), "the act cut the export short");
    let records = load_observations(dir).expect("the export loads after the cut");
    let [record] = records.as_slice() else {
        panic!("one test's exports are one record: {records:?}");
    };
    assert!(
        record.observed(site, HookPhase::Before) && !record.observed(site, HookPhase::After),
        "the record is the earlier export's, whole: {record:?}"
    );
    let empty: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("the export directory lists")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| std::fs::metadata(path).is_ok_and(|meta| meta.len() == 0))
        .collect();
    let [part] = empty.as_slice() else {
        panic!("the cut left one empty file, its own: {empty:?}");
    };
    assert_ne!(
        part.extension(),
        Some(std::ffi::OsStr::new("json")),
        "the cut emptied a file of its own, under a name the loader passes over"
    );

    crate::observations::export::export_into(dir, &later);
    let records = load_observations(dir).expect("the export loads after the next export");
    let [record] = records.as_slice() else {
        panic!("one test's exports are one record: {records:?}");
    };
    assert!(
        record.observed(site, HookPhase::Before) && record.observed(site, HookPhase::After),
        "the next export merges over the earlier record: {record:?}"
    );
}

/// `G6-ST07-PARTIAL-OBSERVATION-EXPORT`: exports of one test in one process take
/// turns over its record, and the record keeps every export's observations.
/// The coordinator names its runtime's threads after the test that started
/// it, so a test's pipelines export to one record from several threads. Here
/// a second export starts while the first, paused in its write, holds its
/// turn: the second must wait for the turn, and the record must end with all
/// three exports' observations. Without the turns the second reads the record
/// the first is rewriting, and one export's publication drops the other's
/// observations. The one bound is a wedge's: a healthy second export reports
/// at once.
#[test]
fn overlapping_exports_of_one_test_take_turns_and_keep_every_observation() {
    use crate::workspace_manager::fixture::{self, WriteMoment};
    use std::sync::mpsc;

    let tree = fixture::scratch("export-overlapping");
    let dir = tree.path();
    let remove = EffectSiteId::Worktree(WorktreeSite::Remove);
    let coordinates = [
        (remove, HookPhase::Before),
        (remove, HookPhase::After),
        (EffectSiteId::Event(EventSite::Append), HookPhase::Before),
    ];
    let [earlier, first, second] = coordinates.map(|(site, phase)| {
        let harness = shared_harness();
        harness
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .hook(site, phase);
        harness
    });
    let name = "an::overlapping::export";
    let (queued, ended) = std::thread::scope(|scope| {
        let thread = || std::thread::Builder::new().name(name.to_owned());
        thread()
            .spawn_scoped(scope, || {
                crate::observations::export::export_into(dir, &earlier)
            })
            .expect("a thread starts")
            .join()
            .expect("the earlier export ends");
        let (paused, pausing) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let first_export = thread()
            .spawn_scoped(scope, || {
                let _pause = fixture::at_next_write(
                    WriteMoment::Created,
                    Box::new(move |_: &Path| {
                        let _ = paused.send(());
                        let _ = released.recv();
                    }),
                );
                crate::observations::export::export_into(dir, &first);
            })
            .expect("a thread starts");
        pausing
            .recv()
            .expect("the first export pauses in its write, holding its turn");
        let (seen, seeing) = mpsc::channel();
        let second_export = thread()
            .spawn_scoped(scope, move || {
                let waits = seen.clone();
                let _queue = fixture::at_next_write(
                    WriteMoment::Queued,
                    Box::new(move |_: &Path| {
                        let _ = waits.send("queued");
                    }),
                );
                crate::observations::export::export_into(dir, &second);
                let _ = seen.send("ended");
            })
            .expect("a thread starts");
        let queued = seeing.recv_timeout(std::time::Duration::from_secs(60)) == Ok("queued");
        drop(release);
        let ended = [first_export.join().is_ok(), second_export.join().is_ok()];
        (queued, ended)
    });
    assert!(
        queued,
        "the second export waited for the first's turn rather than read the record the first was \
         rewriting"
    );
    assert_eq!(ended, [true, true], "both exports ended");
    let records = load_observations(dir).expect("the export loads after overlapping exports");
    let [record] = records.as_slice() else {
        panic!("one test's exports are one record: {records:?}");
    };
    let unrecorded: Vec<&(EffectSiteId, HookPhase)> = coordinates
        .iter()
        .filter(|(site, phase)| !record.observed(*site, *phase))
        .collect();
    assert!(
        unrecorded.is_empty(),
        "every export's observations are in the record: {unrecorded:?}"
    );
}

/// The histogram's home is the export's or the build's, never `effects/`:
/// the path that made two build slots share one file.
#[test]
fn the_sequential_histogram_lives_beside_the_export_or_under_the_build_never_under_effects() {
    let exported = sequential_histogram_path(Some(std::ffi::OsStr::new("observations-of-a-run")));
    assert_eq!(
        exported,
        Path::new("observations-of-a-run").join("residue-histogram-sequential.json"),
        "with an export requested the histogram sits beside it"
    );
    let unexported = sequential_histogram_path(None);
    let exe = std::env::current_exe().expect("the test binary knows its own path");
    assert!(
        exe.starts_with(unexported.parent().expect("a directory")),
        "without one it sits under the profile directory this binary runs from: {} is not \
         above {}",
        unexported.display(),
        exe.display()
    );
    for path in [&exported, &unexported] {
        assert!(
            !path.starts_with(repo_root().join("effects")),
            "{}: never under the source tree's `effects/`, which every build of this checkout \
             shares",
            path.display()
        );
        assert_eq!(
            path.file_name().and_then(|name| name.to_str()),
            Some("residue-histogram-sequential.json")
        );
    }
}

/// The non-ignored half of the merge check: every required coordinate of
/// every site of the inventory, on both hosts, has exactly one claim; every
/// claim is inside the inventory and names a funnel execution; and the
/// document builds with one entry per claim, per residue class and per
/// fast-path site.
#[test]
fn the_inventory_is_claimed_at_every_required_phase_on_both_hosts() {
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

#[test]
fn every_claim_names_a_test_defined_exactly_once_under_src() {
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
        "the predicate finds an ignored test defined in this file"
    );
}

/// The pin: `effects/sequential-registry.json` is the document the
/// generator produces from the claims and the three evidence files, the
/// machine-varying histogram counts set aside; those are held to the files
/// by the merge check, and the pinned copy of them is well-formed.
#[test]
fn the_sequential_registry_is_pinned() {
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

#[test]
#[ignore = "rewrites effects/sequential-registry.json from the claims and the evidence files; run on purpose"]
fn write_the_sequential_registry() {
    let generated = registry_json(&exported_evidence()).expect("the document serializes");
    crate::workspace_manager::fixture::write_file(
        &repo_root().join(REGISTRY_JSON),
        generated.as_bytes(),
    );
}

/// SWEEP-BIJECTION-005: the frozen `N` comes from the declarations file, and
/// an entry citing another number is refused by the gate that reads both.
#[test]
fn a_recovery_proven_entrys_n_is_held_to_the_declarations() {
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

#[test]
fn an_observation_record_merges_by_the_larger_count_and_round_trips() {
    let mut harness = HookHarness::new();
    let site = EffectSiteId::Worktree(WorktreeSite::Remove);
    harness.hook(site, HookPhase::Before);
    harness.hook(site, HookPhase::Before);
    harness.hook(site, HookPhase::After);
    let mut record = ObservationRecord::of("a::test", &harness);
    assert!(record.observed(site, HookPhase::Before));
    assert!(!record.observed(
        site,
        HookPhase::Point {
            point: SubEffectPoint::Written,
            mode: InjectionMode::Kill
        }
    ));
    let mut later = HookHarness::new();
    later.hook(site, HookPhase::Before);
    later.hook(site, HookPhase::Before);
    later.hook(site, HookPhase::Before);
    let append = EffectSiteId::Event(EventSite::Append);
    later
        .arm(append, SubEffectPoint::Written, InjectionMode::Kill)
        .expect("armable");
    assert_eq!(
        later.hook(
            append,
            HookPhase::Point {
                point: SubEffectPoint::Written,
                mode: InjectionMode::Kill
            }
        ),
        crate::topology::effects::Injection::Kill
    );
    record.merge(ObservationRecord::of("a::test", &later));
    assert_eq!(
        record
            .observed
            .iter()
            .find(|seen| seen.site == site && seen.phase == HookPhase::Before)
            .map(|seen| seen.count),
        Some(3)
    );
    assert_eq!(
        record
            .observed
            .iter()
            .find(|seen| seen.site == site && seen.phase == HookPhase::After)
            .map(|seen| seen.count),
        Some(1)
    );
    let json = serde_json::to_string(&record).expect("serializes");
    let back: ObservationRecord = serde_json::from_str(&json).expect("parses");
    assert_eq!(back, record);
    assert_eq!(ObservationRecord::file_name("a::b::c"), "a__b__c.json");

    let replayed = harness_from(&[record]);
    assert!(replayed.observed(site, HookPhase::Before));
    assert!(replayed.observed(
        append,
        HookPhase::Point {
            point: SubEffectPoint::Written,
            mode: InjectionMode::Kill
        }
    ));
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
#[test]
#[ignore = "reads the observation export a full suite run wrote under UPSTROKE_HOOK_OBSERVATIONS"]
fn st07_the_sequential_range_is_a_bijection_over_the_exported_observations() {
    let dir = std::env::var(OBSERVATIONS_ENV)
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

    if let Ok(path) = std::env::var("UPSTROKE_ST07_SUMMARY") {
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

// ---------------------------------------------------------------------------
// PR10 ST-07 witnesses: the coordinates no other suite executes under the
// production adapters. Each test drives a production funnel through the
// adapter the sequential run uses (`rundir::HarnessHooks`,
// `events::log::HarnessEventHooks`, `runner::HarnessHooks`,
// `runner::container::HarnessHooks`), so its observation export is an
// execution of the site and not a call on the adapter.
// ---------------------------------------------------------------------------

fn shared_harness() -> Arc<Mutex<HookHarness>> {
    Arc::new(Mutex::new(HookHarness::new()))
}

fn saw(harness: &Arc<Mutex<HookHarness>>, site: EffectSiteId, phase: HookPhase) -> bool {
    harness
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .observed(site, phase)
}

fn assert_both_phases(harness: &Arc<Mutex<HookHarness>>, site: EffectSiteId) {
    assert!(saw(harness, site, HookPhase::Before), "`{site}` before");
    assert!(saw(harness, site, HookPhase::After), "`{site}` after");
}

/// `RunDir.WriteQuestionPayload`, `Answer.StageWrite`, `Answer.PublishRename`
/// and `Answer.Ingest`: the four funnels `src/rundir/publication.rs` and
/// `src/rundir/answers.rs` hook and every
/// production caller (`src/interaction.rs`) reaches with `NoHooks`, so no
/// run of the sequential topology records them. Executed here through the
/// production adapter.
#[test]
fn the_question_and_answer_funnels_execute_both_phases_under_the_production_adapter() {
    use crate::topology::effects::AnswerSite;
    use crate::workspace_manager::fixture;

    let tree = fixture::scratch("st07-question-answer-funnels");
    let root = tree.path();
    let questions = root.join("questions");
    let answers = root.join("answers");
    fixture::create_dir(&questions);
    fixture::create_dir(&answers);
    let harness = shared_harness();
    let mut hooks = crate::rundir::HarnessHooks::new(Arc::clone(&harness));

    crate::rundir::write_question_payload(
        &questions,
        "q-st07",
        &serde_json::json!({ "question": "which base?" }),
        &mut hooks,
    )
    .expect("the question payload is written");
    let staged = crate::rundir::stage_answer(
        &answers,
        "q-st07",
        &serde_json::json!({ "answer": "the exact one" }),
        &mut hooks,
    )
    .expect("the answer is staged");
    let staged_path = staged.path().to_path_buf();
    assert_eq!(
        crate::rundir::publish_answer(staged, &mut hooks).expect("the answer is published"),
        crate::interaction::AnswerPublication::Published,
        "nothing was published before, so this answer is"
    );
    let text = crate::rundir::ingest_answer(&answers, "q-st07", &mut hooks)
        .expect("the answer is read")
        .expect("the published answer is present");
    assert!(text.contains("the exact one"), "{text}");
    assert!(
        questions.join("q-st07.json").is_file() && answers.join("q-st07.json").is_file(),
        "both files exist after the four funnels"
    );
    assert!(!staged_path.exists(), "publication removed the staged file");

    for site in [
        EffectSiteId::RunDir(RunDirSite::WriteQuestionPayload),
        EffectSiteId::Answer(AnswerSite::StageWrite),
        EffectSiteId::Answer(AnswerSite::PublishRename),
        EffectSiteId::Answer(AnswerSite::Ingest),
    ] {
        assert_both_phases(&harness, site);
    }
}

/// The three schema-4 append sites and a line each accepts: `site_for`
/// files `run_started` under `AppendFirst`, a transaction under `Append`,
/// and an informational kind under `AppendInformational`.
fn append_line(site: EventSite) -> crate::events::log::TopologyLine {
    use crate::events::log::TopologyLine;
    use crate::events::{BudgetKind, PoolExhausted};
    use crate::topology::events::{BudgetExceeded4, Epoch, TopologyEvent, TopologyEventBody};

    let body = match site {
        EventSite::AppendFirst => TopologyEventBody::RunStarted {
            data: Box::new(witness_run_started()),
        },
        EventSite::Append => TopologyEventBody::BudgetExceeded {
            data: BudgetExceeded4 {
                epoch: Epoch(0),
                budget: BudgetKind::Run,
                limit_usd: 1.0,
                spent_usd: 1.5,
                key: None,
            },
        },
        EventSite::AppendInformational => TopologyEventBody::PoolExhausted {
            data: PoolExhausted {
                pool: "claude-code".to_owned(),
                agent: "claude-code".to_owned(),
                reset_at: None,
                detail: "usage limit reached".to_owned(),
            },
        },
        other => panic!("`Event.{}` is not an append site", other.name()),
    };
    let (line, _) = TopologyLine::round_trip(&TopologyEvent {
        ts: "2026-09-13T00:00:00Z".to_owned(),
        body,
    })
    .expect("the witness line survives its wire format");
    assert_eq!(line.site(), site);
    line
}

/// A `run_started` record the log funnel accepts. The log writes bytes; no
/// field is read back here, so the values are placeholders.
fn witness_run_started() -> crate::topology::events::RunStarted4 {
    use crate::events::{ChainSummary, GateSummary};
    use crate::gates::ShellKind;
    use crate::ir::{Effort, ResolvedEffortPolicy, Tier};
    use crate::review::ReviewPlan;
    use crate::topology::events::{
        CommitSha, GitRef, IncarnationId, RunStarted4, RunnerContract, RunnerKind, RunnerPolicy,
        TopologyLimits,
    };
    use crate::topology::paths::{PathGrammar, PathPolicy, PathPolicyVersion};
    use crate::topology::schema::TOPOLOGY_SCHEMA;

    RunStarted4 {
        schema: TOPOLOGY_SCHEMA,
        upstroke_version: "0.2.0".to_owned(),
        run_id: "01KZST07000000000000000000".to_owned(),
        incarnation: IncarnationId("01KZST07000000000000000001".to_owned()),
        runner: RunnerPolicy {
            kind: RunnerKind::Host,
            policy: RunnerContract::HostV1,
            image: None,
            credential_volumes: None,
            mounts: Vec::new(),
        },
        probed_agents: vec!["claude-code".to_owned()],
        shell: ShellKind::Sh,
        branch: "upstroke/run-st07".to_owned(),
        integration_ref: GitRef::from("refs/upstroke/integration"),
        base_sha: CommitSha::from("0f5c1c4"),
        execution_root: "/var/lib/upstroke/roots".to_owned(),
        private_dir: "/var/lib/upstroke/private".to_owned(),
        plan_path: "docs/plan.md".to_owned(),
        config_path: None,
        plan_hash: "sha256:plan".to_owned(),
        normalized_plan_digest: "sha256:normalized".to_owned(),
        registry_digest: "sha256:registry".to_owned(),
        path_policy: PathPolicy {
            version: PathPolicyVersion::V2,
            case_fold: false,
            grammar: PathGrammar::Globset,
        },
        limits: TopologyLimits {
            max_parallel: 1,
            max_defers: 2,
            max_merge_repairs: 1,
        },
        gates: vec!["fmt".to_owned()],
        gates_from_config: true,
        gate_cmds: vec![GateSummary {
            name: "fmt".to_owned(),
            cmd: "cargo fmt --check".to_owned(),
            timeout: std::time::Duration::from_secs(60),
            shell: ShellKind::Sh,
        }],
        interaction_mode: "never".to_owned(),
        chains: vec![ChainSummary {
            task: "aleph".to_owned(),
            tiers: vec![Tier::Small],
            attempts_per: 1,
            bindings: None,
        }],
        effort_policy: ResolvedEffortPolicy {
            small: Effort::Low,
            mid: Effort::Medium,
            frontier: Effort::High,
            review: Effort::XHigh,
        },
        reviews: ReviewPlan {
            enabled: Some(false),
            alternative_available: Some(false),
            pass_timeout_secs: None,
            primary: None,
            alternative: None,
            second_opinion: Vec::new(),
        },
    }
}

const EVENT_SITES: [EventSite; 4] = [
    EventSite::OpenLog,
    EventSite::AppendFirst,
    EventSite::Append,
    EventSite::AppendInformational,
];

/// Every `(site, point, mode)` the four schema-4 event sites expose.
fn event_points(mode: InjectionMode) -> Vec<(EventSite, SubEffectPoint)> {
    let mut points = Vec::new();
    for site in EVENT_SITES {
        for point in EffectSiteId::Event(site).sub_effects() {
            if point.supports(mode) {
                points.push((site, *point));
            }
        }
    }
    points
}

/// Drive the production log funnel to `point` of `site` with `harness`
/// armed however the caller armed it. Returns the funnel's answer at the
/// step that consults the point.
fn drive_event_funnel(
    site: EventSite,
    point: SubEffectPoint,
    dir: &Path,
    harness: &Arc<Mutex<HookHarness>>,
) -> Result<(), crate::error::UpstrokeError> {
    use crate::events::log::{EventLog, HarnessEventHooks};
    use crate::workspace_manager::fixture;

    let path = dir.join("events.jsonl");
    let mut hooks = HarnessEventHooks::new(Arc::clone(harness));
    let mut warnings = Vec::new();
    if site == EventSite::OpenLog {
        if point == SubEffectPoint::TruncateTornTail {
            fixture::write_file(&path, b"{\"ts\":\"t\",\"kind\":\"x\"}\n{\"torn");
        }
        return EventLog::open_hooked(EventSite::OpenLog, &path, &mut warnings, &mut hooks)
            .map(|_| ());
    }
    let mut log = EventLog::open_hooked(EventSite::OpenLog, &path, &mut warnings, &mut hooks)
        .expect("a fresh log opens with nothing armed at its open points");
    if site != EventSite::AppendFirst {
        log.append_topology_hooked(
            EventSite::AppendFirst,
            &append_line(EventSite::AppendFirst),
            &mut hooks,
        )
        .expect("the first line is appended with nothing armed at its points");
    }
    log.append_topology_hooked(site, &append_line(site), &mut hooks)
}

/// Every error-return point of the four schema-4 event sites, fired through
/// the production adapter: the funnel returns the injected error and the
/// harness records the point executed in that mode.
#[test]
fn every_error_return_point_of_the_event_funnels_fires_under_the_production_adapter() {
    use crate::workspace_manager::fixture;

    let points = event_points(InjectionMode::ErrorReturn);
    assert_eq!(points.len(), 12, "{points:?}");
    for (site, point) in points {
        let tree = fixture::scratch(&format!("st07-event-error-{}-{point}", site.name()));
        let dir = tree.path();
        let harness = shared_harness();
        harness
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .arm(EffectSiteId::Event(site), point, InjectionMode::ErrorReturn)
            .expect("the site exposes the point in this mode");
        let outcome = drive_event_funnel(site, point, dir, &harness);
        assert!(
            outcome.is_err(),
            "`Event.{}`/{point}: the injected error was not returned",
            site.name()
        );
        let phase = HookPhase::Point {
            point,
            mode: InjectionMode::ErrorReturn,
        };
        assert!(
            saw(&harness, EffectSiteId::Event(site), phase),
            "`Event.{}`/{point}: the error-return point was not observed",
            site.name()
        );
    }
}

const KILL_SITE_ENV: &str = "UPSTROKE_TEST_KILL_SITE";
const KILL_DIR_ENV: &str = "UPSTROKE_TEST_KILL_DIR";

fn kill_coordinate() -> (EffectSiteId, SubEffectPoint) {
    let spec = std::env::var(KILL_SITE_ENV).expect("the parent named the coordinate");
    let (site, point) = spec
        .split_once('/')
        .expect("the coordinate is `<site>/<point>`");
    let site = EffectSiteId::from_name(site).expect("a site of the inventory");
    let point = site
        .sub_effects()
        .iter()
        .copied()
        .find(|candidate| candidate.name() == point)
        .expect("a point the site exposes");
    (site, point)
}

/// The child of `every_kill_point_of_the_event_funnels_kills_the_child_under_the_production_adapter`:
/// arms one kill point on the production adapter and drives the funnel to
/// it. It dies there; the export written just before the kill is the
/// observation.
#[test]
#[ignore = "spawned as a subprocess by the event kill-point witness"]
fn event_kill_child() {
    let (site, point) = kill_coordinate();
    let EffectSiteId::Event(event_site) = site else {
        panic!("`{site}` is not an event site");
    };
    let dir = PathBuf::from(std::env::var(KILL_DIR_ENV).expect("the parent named the directory"));
    let harness = shared_harness();
    harness
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .arm(site, point, InjectionMode::Kill)
        .expect("the site exposes the point in kill mode");
    let outcome = drive_event_funnel(event_site, point, &dir, &harness);
    panic!("the kill at `{site}`/{point} did not take this process: {outcome:?}");
}

/// Every kill point of the four schema-4 event sites: a child process arms
/// the point on the production adapter, drives the funnel to it and dies
/// by abort there, which is what `Injection::Kill` is.
#[test]
fn every_kill_point_of_the_event_funnels_kills_the_child_under_the_production_adapter() {
    use crate::workspace_manager::fixture;

    let points = event_points(InjectionMode::Kill);
    assert_eq!(points.len(), 9, "{points:?}");
    for (site, point) in points {
        let tree = fixture::scratch(&format!("st07-event-kill-{}-{point}", site.name()));
        let dir = tree.path();
        let spec = format!("{}/{}", EffectSiteId::Event(site).name(), point.name());
        let status = fixture::run_kill_child(
            "engine::topology::coverage::tests::event_kill_child",
            &[
                (KILL_SITE_ENV, spec.as_ref()),
                (KILL_DIR_ENV, dir.as_os_str()),
            ],
        );
        assert!(
            fixture::died_by_abort(&status),
            "`Event.{}`/{point}: the child did not die by the kill: {status:?}",
            site.name()
        );
    }
}

/// A request the host runner can run to completion: this test binary,
/// asked for a test that does not exist, exits 0 at once.
fn trivial_request(workspace: &Path) -> crate::runner::RunnerRequest {
    let exe = std::env::current_exe().expect("this test binary");
    let mut command = crate::runner::CommandSpec::new(exe.to_string_lossy().into_owned());
    command.args = vec![
        "--exact".to_owned(),
        "a_test_this_tree_does_not_contain_and_never_will".to_owned(),
        "--ignored".to_owned(),
    ];
    crate::runner::gate_request(
        command,
        workspace.to_path_buf(),
        std::time::Duration::from_secs(60),
        crate::runner::InvocationId::attempt(
            crate::topology::registry::TaskKey(0),
            crate::topology::events::GenerationId(0),
            crate::topology::events::AttemptNumber(1),
            crate::runner::invocation::AttemptRole::Gate(1),
            0,
        ),
    )
}

/// The child `the_process_funnel_fires_both_hook_phases_of_spawn_and_terminate_under_the_production_adapter`
/// runs past its timeout: it sleeps until the funnel terminates it.
#[test]
#[ignore = "spawned as a subprocess by the process hook-phase witness"]
fn sleeps_until_terminated() {
    std::thread::sleep(std::time::Duration::from_secs(120));
}

/// `Process.Spawn` and `Process.Terminate` at their two hook phases, through
/// the production adapter: one command that ends on its own is spawned
/// through the host runner and observed at `Process.Spawn`'s `Before` and
/// `After`; one that outlives its timeout is terminated by the funnel and
/// observed at `Process.Terminate`'s `Before` and `After`.
#[test]
fn the_process_funnel_fires_both_hook_phases_of_spawn_and_terminate_under_the_production_adapter() {
    use crate::workspace_manager::fixture;

    let spawn = crate::runner::SPAWN_SITE;
    let terminate = EffectSiteId::Process(ProcessSite::Terminate);
    let harness = shared_harness();
    let hooks = crate::runner::HarnessHooks::new(Arc::clone(&harness));
    let runner = crate::runner::host::HostRunner::new().with_hooks(Box::new(hooks));

    let tree = fixture::scratch("st07-process-phases");
    let dir = tree.path().to_path_buf();
    let ended = crate::runner::Runner::run_blocking(&runner, &trivial_request(&dir))
        .expect("the trivial command runs");
    assert!(
        !ended.timed_out,
        "the trivial command ends on its own: {ended:?}"
    );
    {
        let seen = harness
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert!(seen.observed(spawn, HookPhase::Before));
        assert!(seen.observed(spawn, HookPhase::After));
        assert!(
            !seen.observed(terminate, HookPhase::Before)
                && !seen.observed(terminate, HookPhase::After),
            "a command that ended on its own was not terminated"
        );
    }

    let exe = std::env::current_exe().expect("this test binary");
    let mut command = crate::runner::CommandSpec::new(exe.to_string_lossy().into_owned());
    command.args = vec![
        "--exact".to_owned(),
        "engine::topology::coverage::tests::sleeps_until_terminated".to_owned(),
        "--ignored".to_owned(),
    ];
    let request = crate::runner::gate_request(
        command,
        dir.clone(),
        std::time::Duration::from_secs(1),
        crate::runner::InvocationId::attempt(
            crate::topology::registry::TaskKey(0),
            crate::topology::events::GenerationId(0),
            crate::topology::events::AttemptNumber(2),
            crate::runner::invocation::AttemptRole::Gate(1),
            0,
        ),
    );
    let terminated =
        crate::runner::Runner::run_blocking(&runner, &request).expect("the timeout terminates");
    assert!(
        terminated.timed_out,
        "the sleeping child outlives its timeout: {terminated:?}"
    );
    let seen = harness
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(seen.observed(terminate, HookPhase::Before));
    assert!(seen.observed(terminate, HookPhase::After));
    assert_eq!(seen.count(spawn, HookPhase::Before), 2);
    assert_eq!(seen.count(spawn, HookPhase::After), 2);
}

#[cfg(windows)]
const SPAWNED_GRANDCHILD_PID: &str = "spawned-grandchild.pid";

/// The production adapter's hooks, recording the grandchild the kill child
/// spawns in its kill directory as `"{pid} {creation_time}"`. Windows only:
/// the parent's gone-check reads it there.
#[cfg(windows)]
struct RecordsTheGrandchild {
    inner: crate::runner::HarnessHooks,
    pid_file: PathBuf,
}

#[cfg(windows)]
impl crate::agent::proc::SpawnHooks for RecordsTheGrandchild {
    fn point(&mut self, point: SubEffectPoint) -> crate::topology::effects::Injection {
        self.inner.point(point)
    }

    fn point_mode(
        &mut self,
        point: SubEffectPoint,
        mode: InjectionMode,
    ) -> crate::topology::effects::Injection {
        self.inner.point_mode(point, mode)
    }

    fn phase(
        &mut self,
        site: ProcessSite,
        phase: HookPhase,
    ) -> crate::topology::effects::Injection {
        self.inner.phase(site, phase)
    }

    /// A missing creation time panics here, so the kill child ends by a
    /// panic rather than the abort the parent asserts: it fails, closed.
    fn child_created(&mut self, pid: u32) {
        self.inner.child_created(pid);
        let creation_time = crate::agent::proc::process_creation_time(pid)
            .expect("the created grandchild's creation time");
        let record = format!("{pid} {creation_time}");
        crate::workspace_manager::fixture::write_file(&self.pid_file, record.as_bytes());
    }
}

/// The child of `every_kill_point_of_the_process_funnel_kills_the_child_on_this_host`:
/// arms one `Process.Spawn` point in kill mode on the production adapter and
/// runs one command through the host runner, which consults the point on the
/// parent side and dies there. The ambient-job point is consulted by the
/// containment step rather than the spawn, so that one is driven through
/// `contain_write_command`. On Windows the hooks also record the grandchild
/// the spawn creates, for the parent's gone-check; elsewhere nothing is
/// recorded.
#[test]
#[ignore = "spawned as a subprocess by the process kill-point witness"]
fn spawn_kill_child() {
    let (site, point) = kill_coordinate();
    assert_eq!(site, crate::runner::SPAWN_SITE);
    let dir = PathBuf::from(std::env::var(KILL_DIR_ENV).expect("the parent named the directory"));
    let harness = shared_harness();
    harness
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .arm(site, point, InjectionMode::Kill)
        .expect("the site exposes the point in kill mode");
    let mut hooks = crate::runner::HarnessHooks::new(Arc::clone(&harness));
    if point == SubEffectPoint::AmbientJobJoined {
        let outcome = crate::runner::host::contain_write_command(&mut hooks);
        panic!("the kill at `{site}`/{point} did not take this process: {outcome:?}");
    }
    crate::runner::host::contain_write_command(&mut crate::agent::proc::NoHooks)
        .expect("the kill child is contained, as every write command is before it spawns");
    #[cfg(windows)]
    let hooks = RecordsTheGrandchild {
        inner: hooks,
        pid_file: dir.join(SPAWNED_GRANDCHILD_PID),
    };
    let runner = crate::runner::host::HostRunner::new().with_hooks(Box::new(hooks));
    let outcome = crate::runner::Runner::run_blocking(&runner, &trivial_request(&dir));
    panic!("the kill at `{site}`/{point} did not take this process: {outcome:?}");
}

/// Every parent-side point of `Process.Spawn` this host requires, in kill
/// mode: a child arms it on the production adapter, spawns one command
/// through the host runner and dies by abort at the point. On Windows the
/// ambient-job kill, which comes before any spawn, recorded no grandchild,
/// and every other kill's recorded grandchild is gone within 20 s.
#[test]
fn every_kill_point_of_the_process_funnel_kills_the_child_on_this_host() {
    use crate::workspace_manager::fixture;

    let site = crate::runner::SPAWN_SITE;
    let points: Vec<SubEffectPoint> = required_phases(site, Host::current())
        .into_iter()
        .filter_map(|phase| match phase {
            EntryPhase::Point {
                point,
                mode: InjectionMode::Kill,
            } => Some(point),
            _ => None,
        })
        .collect();
    assert_eq!(points.len(), 4, "{points:?}");
    for point in points {
        let tree = fixture::scratch(&format!("st07-spawn-kill-{point}"));
        let dir = tree.path();
        let spec = format!("{}/{}", site.name(), point.name());
        let status = fixture::run_kill_child(
            "engine::topology::coverage::tests::spawn_kill_child",
            &[
                (KILL_SITE_ENV, spec.as_ref()),
                (KILL_DIR_ENV, dir.as_os_str()),
            ],
        );
        assert!(
            fixture::died_by_abort(&status),
            "`{site}`/{point}: the child did not die by the kill: {status:?}"
        );
        #[cfg(windows)]
        if point == SubEffectPoint::AmbientJobJoined {
            assert!(
                !dir.join(SPAWNED_GRANDCHILD_PID).exists(),
                "`{site}`/{point}: this kill comes in the containment step, before any spawn, \
                 yet a grandchild was recorded"
            );
        } else {
            let unrecorded = format!(
                "`{site}`/{point}: the kill comes after the grandchild is created, so the dead \
                 child recorded it"
            );
            let record =
                std::fs::read_to_string(dir.join(SPAWNED_GRANDCHILD_PID)).expect(&unrecorded);
            let mut fields = record.split_whitespace();
            let pid: u32 = fields
                .next()
                .and_then(|field| field.parse().ok())
                .expect("the recorded pid");
            let created: u64 = fields
                .next()
                .and_then(|field| field.parse().ok())
                .expect("the recorded creation time");
            assert_ne!(
                created, 0,
                "`{site}`/{point}: the grandchild's recorded creation time is 0, which no \
                 process has, so the gone-check below would pass without looking"
            );
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while crate::agent::proc::process_alive(pid, created) {
                assert!(
                    std::time::Instant::now() < deadline,
                    "`{site}`/{point}: the grandchild the dead child spawned is still \
                     alive (pid {pid})"
                );
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }
}

/// The containment `spawn_kill_child` must execute before it spawns: the
/// statement, `.expect(` included, so a mention of the call is not it.
const CONTAINED: &str =
    "crate::runner::host::contain_write_command(&mut crate::agent::proc::NoHooks).expect(";

/// `source` as code only, so a search over it finds what executes: `//`
/// comments and (nested) `/* … */` comments are removed, and every ordinary
/// string literal (`"…"`, honouring its `\"` and `\\` escapes) and char
/// literal (`'"'`, `'\''`) keeps its quotes and loses its contents. A `'`
/// that opens no char literal, a lifetime's or a label's, is code. Raw
/// strings (`r"…"`, `r#"…"#`) are not handled -- their `\` is no escape and
/// their `"#` no ordinary close -- and `spawn_kill_child` has none.
fn code_only(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let at = |index: usize| chars.get(index).copied();
    let mut code = String::with_capacity(source.len());
    let mut index = 0;
    while let Some(c) = at(index) {
        match (c, at(index + 1)) {
            ('/', Some('/')) => {
                while at(index).is_some_and(|c| c != '\n') {
                    index += 1;
                }
            }
            ('/', Some('*')) => {
                let mut depth = 0_usize;
                while let Some(c) = at(index) {
                    match (c, at(index + 1)) {
                        ('/', Some('*')) => {
                            depth += 1;
                            index += 2;
                        }
                        ('*', Some('/')) => {
                            depth -= 1;
                            index += 2;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => index += 1,
                    }
                }
                code.push(' ');
            }
            ('"', _) => {
                index += 1;
                while let Some(c) = at(index) {
                    index += if c == '\\' { 2 } else { 1 };
                    if c == '"' {
                        break;
                    }
                }
                code.push_str("\"\"");
            }
            ('\'', Some('\\')) => {
                index += 3;
                while at(index).is_some_and(|c| c != '\'') {
                    index += 1;
                }
                index += 1;
                code.push_str("''");
            }
            ('\'', Some(_)) if at(index + 2) == Some('\'') => {
                index += 3;
                code.push_str("''");
            }
            _ => {
                code.push(c);
                index += 1;
            }
        }
    }
    code
}

/// `text` without its whitespace, so a statement split across lines reads
/// as the one line it is.
fn without_whitespace(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// `code_only` finds a real call, and neither one commented out (the way a
/// reviewer's mutation comments it out) nor one inside a string.
#[test]
fn code_only_finds_a_real_call_and_not_a_commented_out_one_or_one_in_a_string() {
    let contained = without_whitespace(CONTAINED);
    let found = |source: &str| without_whitespace(&code_only(source)).contains(&contained);
    let real = r#"
    crate::runner::host::contain_write_command(&mut crate::agent::proc::NoHooks)
        .expect("contained");
"#;
    let line_commented = r#"
    // crate::runner::host::contain_write_command(&mut crate::agent::proc::NoHooks)
    //     .expect("contained");
"#;
    let block_commented = r#"
    /* crate::runner::host::contain_write_command(&mut crate::agent::proc::NoHooks)
        .expect("contained"); /* nested */ still the comment */
"#;
    let in_a_string = r#"
    let _ = "crate::runner::host::contain_write_command(&mut crate::agent::proc::NoHooks).expect(";
"#;
    let past_an_escaped_quote = r#"
    let _ = "\" crate::runner::host::contain_write_command(&mut crate::agent::proc::NoHooks).expect(";
"#;
    assert!(found(real), "the real call is found");
    assert!(!found(line_commented), "a line-commented call is not");
    assert!(!found(block_commented), "a block-commented call is not");
    assert!(!found(in_a_string), "a call inside a string is not");
    assert!(
        !found(past_an_escaped_quote),
        "a `\\\"` does not close the string the call is inside"
    );
    assert!(
        found(&format!(r#"let _ = "\\";{real}"#)),
        "a `\\\\` does not escape the quote that closes its string"
    );
    assert!(
        found(&format!(r#"let _ = '"';{real}"#)),
        "a `'\"'` opens no string"
    );
    assert_eq!(
        code_only(r#"f("a\"b", '"', '\'', 'x') /* c */ // d"#),
        r#"f("", '', '', '')   "#
    );
    assert_eq!(
        code_only("fn g<'a>(s: &'a str) -> &'a str { s }"),
        "fn g<'a>(s: &'a str) -> &'a str { s }"
    );
}

#[test]
fn the_spawn_kill_child_is_contained_before_it_spawns() {
    let body = include_str!("tests.rs")
        .lines()
        .skip_while(|line| *line != "fn spawn_kill_child() {")
        .take_while(|line| *line != "}")
        .collect::<Vec<_>>()
        .join("\n");
    let code = without_whitespace(&code_only(&body));
    let Some(at) = code.find(&without_whitespace(CONTAINED)) else {
        panic!(
            "`spawn_kill_child` must contain itself before it spawns, by executing \
             `{CONTAINED}…)` rather than naming it in a comment or a string: a kill at \
             `CreatedSuspended` otherwise strands a suspended grandchild on Windows"
        );
    };
    let ambient_if = without_whitespace("if point == SubEffectPoint::AmbientJobJoined {");
    let ambient = code
        .find(&ambient_if)
        .expect("`spawn_kill_child` drives the `AmbientJobJoined` point itself");
    let opened = ambient + ambient_if.len();
    let mut depth = 1_usize;
    let ambient_closed = opened
        + code[opened..]
            .find(|c: char| {
                match c {
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    _ => {}
                }
                depth == 0
            })
            .expect("the `AmbientJobJoined` block closes");
    let runner = code
        .find("HostRunner::new()")
        .expect("`spawn_kill_child` builds a host runner");
    assert!(
        at > ambient_closed,
        "`spawn_kill_child` must contain itself after the `AmbientJobJoined` block, which \
         dies in the containment step: a kill at `CreatedSuspended` otherwise strands a \
         suspended grandchild on Windows"
    );
    assert!(
        at < runner,
        "`spawn_kill_child` must contain itself before it builds the host runner: a kill at \
         `CreatedSuspended` otherwise strands a suspended grandchild on Windows"
    );
}

/// `Process.Spawn`'s one error-return point, `ambient_job_joined`, exists on
/// Windows only: the containment step refuses with the injected error before
/// anything is spawned, and the point is observed in that mode.
#[cfg(windows)]
#[test]
fn the_ambient_job_join_error_return_point_fires_under_the_process_funnel() {
    let site = crate::runner::SPAWN_SITE;
    let harness = shared_harness();
    harness
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .arm(
            site,
            SubEffectPoint::AmbientJobJoined,
            InjectionMode::ErrorReturn,
        )
        .expect("the site exposes the point in this mode");
    let mut hooks = crate::runner::HarnessHooks::new(Arc::clone(&harness));
    let outcome = crate::runner::host::contain_write_command(&mut hooks);
    assert!(outcome.is_err(), "the containment step did not refuse");
    assert!(saw(
        &harness,
        site,
        HookPhase::Point {
            point: SubEffectPoint::AmbientJobJoined,
            mode: InjectionMode::ErrorReturn,
        }
    ));
}

/// `Container.WriteIntent`, `Container.MountGitView`, `Container.Create` and
/// `Container.Start`: the launch half of the container funnels, driven
/// through the production adapter against the fake runtime. The sequential
/// topology's own suites reach only the stop-and-remove half under the
/// harness.
#[test]
fn the_container_launch_funnels_execute_both_phases_under_the_production_adapter() {
    use crate::runner::container::intent::{ContainerIntent, ContainerName};
    use crate::runner::container::runtime::{ContainerTrace, CreateSpec, Mount};
    use crate::runner::container::{
        DisposableDirView, FakeRuntime, GitViewRequest, HarnessHooks, LaunchPlan, launch,
    };
    use crate::topology::effects::ContainerSite;
    use crate::workspace_manager::fixture;

    const REPO_KEY: &str = "0123456789abcdef";
    const RUN: &str = "01KZST07000000000000000000";
    const INCARNATION: &str = "01KZST07000000000000000001";
    const IMAGE_ID: &str =
        "sha256:1111111111111111111111111111111111111111111111111111111111111111";

    let tree = fixture::scratch("st07-container-launch");
    let root = tree.path().to_path_buf();
    let trace = ContainerTrace::recording();
    let runtime = FakeRuntime::new(trace.clone());
    runtime.add_image(IMAGE_ID, None);
    let invocation = crate::runner::InvocationId::attempt(
        crate::topology::registry::TaskKey(0),
        crate::topology::events::GenerationId(0),
        crate::topology::events::AttemptNumber(1),
        crate::runner::invocation::AttemptRole::Gate(1),
        0,
    );
    let intent = ContainerIntent {
        run_id: RUN.to_owned(),
        run_dir: format!("/srv/public/{RUN}"),
        incarnation: INCARNATION.to_owned(),
        repo_key: REPO_KEY.to_owned(),
        invocation: invocation.render(),
        runner_policy_sha256:
            "sha256:4444444444444444444444444444444444444444444444444444444444444444".to_owned(),
    };
    let name = ContainerName::new(REPO_KEY, RUN, INCARNATION, &invocation).expect("a name");
    let spec = CreateSpec {
        name: name.as_str().to_owned(),
        image_id: IMAGE_ID.to_owned(),
        labels: intent.labels(&root),
        mounts: vec![Mount::Path {
            source: PathBuf::from("/srv/work/task"),
            target: "/work".to_owned(),
            read_only: false,
        }],
        env: vec![("HOME".to_owned(), "/home/upstroke".to_owned())],
        command: vec!["/bin/sh".to_owned(), "-c".to_owned(), "exit 0".to_owned()],
        workdir: Some("/work".to_owned()),
        read_only_root: true,
        user: None,
        open_stdin: false,
    };
    let plan = LaunchPlan {
        private_root: root.clone(),
        view: GitViewRequest {
            path: root.join("views").join(name.as_str()),
            workspace: PathBuf::from("/srv/work/task"),
            head: Some("0".repeat(40)),
        },
        name,
        invocation,
        intent,
        spec,
    };
    let harness = shared_harness();
    let mut hooks = HarnessHooks::new(Arc::clone(&harness));
    let view = DisposableDirView::new(trace);
    let launched = launch(&mut hooks, &runtime, &view, &plan).expect("the fake runtime launches");
    assert_eq!(launched.name, plan.name);
    assert!(launched.intent_path.is_file(), "the intent was written");
    for site in [
        ContainerSite::WriteIntent,
        ContainerSite::MountGitView,
        ContainerSite::Create,
        ContainerSite::Start,
    ] {
        assert_both_phases(&harness, EffectSiteId::Container(site));
    }
}

// ---------------------------------------------------------------------------
// PR10 ST-07: kill sampling of the five residue-classified sites PR5's
// sampler does not run — its contract names four commands, and
// `Worktree.AddStaging`, `Snapshot.Add`, `Object.SnapshotCommitTree`,
// `Object.CandidateCommitTree` and `Object.RepairMaterialize` are the sites
// whose residue class has synthetic evidence and no sampling record at the
// base of this branch. The registry's residue entries need both halves for
// every class, so this samples each site's own command, through the argv
// its funnel shares with it, and writes the machine-varying half to
// `residue-histogram-sequential.json` beside the observation export, or
// under the build's own profile directory when no export is requested
// (`sequential_histogram_path`), the way PR5's sampler writes
// `effects/residue-histogram.json` under the manifest directory — a path
// every build of one checkout shares, which is why this one does not.
// ---------------------------------------------------------------------------

const REMAINING_SAMPLING_N: u32 = 8;

fn remaining_residue_sites() -> Vec<EffectSiteId> {
    use crate::topology::effects::ObjectSite;
    vec![
        EffectSiteId::Worktree(WorktreeSite::AddStaging),
        EffectSiteId::Snapshot(SnapshotSite::Add),
        EffectSiteId::Object(ObjectSite::SnapshotCommitTree),
        EffectSiteId::Object(ObjectSite::CandidateCommitTree),
        EffectSiteId::Object(ObjectSite::RepairMaterialize),
    ]
}

struct RemainingSample {
    argv: Vec<String>,
    after: std::time::Duration,
    fired: Option<std::time::Duration>,
    killed: bool,
    failed: Option<Option<i32>>,
    class: Option<crate::topology::effects::ObjectResidue>,
    recovered: bool,
    /// What the classifier or the recovery refused, with the registration
    /// store as it stood, for the assertion that reads it.
    diagnosis: Option<String>,
}

/// The linked-worktree registrations of `base` as bytes, and the checkout
/// at `worktree`, rendered for a failing sample's diagnostic: which of the
/// files `git worktree add` writes one at a time is present, and what it
/// holds.
fn registration_snapshot(
    fixture: &crate::workspace_manager::fixture::Fixture,
    worktree: &Path,
) -> String {
    let mut out = Vec::new();
    let store = fixture.manager.common_git_dir().join("worktrees");
    match std::fs::read_dir(&store) {
        Ok(entries) => {
            for entry in entries.flatten() {
                let admin = entry.path();
                let mut line = format!("  {}:", entry.file_name().to_string_lossy());
                for name in ["locked", "gitdir", "commondir", "HEAD"] {
                    match std::fs::read(admin.join(name)) {
                        Ok(bytes) => line.push_str(&format!(
                            " {name}={:?}",
                            String::from_utf8_lossy(&bytes).trim_end()
                        )),
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                            line.push_str(&format!(" {name}=ABSENT"));
                        }
                        Err(error) => line.push_str(&format!(" {name}=ERR({error})")),
                    }
                }
                out.push(line);
            }
        }
        Err(error) => out.push(format!("  {}: {error}", store.display())),
    }
    let pointer = worktree.join(".git");
    let checkout = match std::fs::read(&pointer) {
        Ok(bytes) => format!(
            "checkout {} exists, .git={:?}",
            worktree.display(),
            String::from_utf8_lossy(&bytes).trim_end()
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => format!(
            "checkout {} {}, .git absent",
            worktree.display(),
            if worktree.exists() {
                "exists"
            } else {
                "absent"
            }
        ),
        Err(error) => format!("checkout {}: .git {error}", worktree.display()),
    };
    format!("{checkout}\n  registrations:\n{}", out.join("\n"))
}

fn remaining_slot(
    site: EffectSiteId,
    fixture: &crate::workspace_manager::fixture::Fixture,
    run: u32,
) -> crate::workspace_manager::Slot {
    use crate::workspace_manager::{Slot, SnapshotName};
    match site {
        EffectSiteId::Worktree(WorktreeSite::AddStaging) => Slot::Staging {
            sequence: 100 + u64::from(run),
        },
        EffectSiteId::Snapshot(SnapshotSite::Add) => Slot::Snapshot {
            name: SnapshotName::gates(0, run, 1),
        },
        _ => fixture.task("sample", run),
    }
}

/// The sampled command of one site at `slot`, prepared the way the funnel
/// finds it — the worktree added and populated where the command runs
/// inside one — and where it runs: `(argv, cwd, the residue target's
/// worktree)`.
fn prepare_remaining_sample(
    site: EffectSiteId,
    fixture: &crate::workspace_manager::fixture::Fixture,
    slot: &crate::workspace_manager::Slot,
) -> (Vec<String>, PathBuf, PathBuf) {
    use crate::topology::effects::ObjectSite;
    use crate::workspace_manager::fixture::{git, write_file};
    use crate::workspace_manager::{NoHooks, WorkspaceManager};

    fixture
        .manager
        .write_intent(&mut NoHooks, slot)
        .expect("the slot's intent");
    let path = fixture.manager.slot_path(slot);
    match site {
        EffectSiteId::Worktree(WorktreeSite::AddStaging)
        | EffectSiteId::Snapshot(SnapshotSite::Add) => {
            let mut argv: Vec<String> = WorkspaceManager::WORKTREE_ADD_ARGV
                .iter()
                .map(|arg| (*arg).to_owned())
                .collect();
            argv.push(path.to_string_lossy().into_owned());
            argv.push(fixture.head.clone());
            (argv, fixture.base.clone(), path)
        }
        EffectSiteId::Object(ObjectSite::SnapshotCommitTree | ObjectSite::CandidateCommitTree) => {
            fixture
                .manager
                .add_worktree(&mut NoHooks, slot, &fixture.head)
                .expect("the worktree the tree is written in");
            for directory in 0..40 {
                for index in 0..20 {
                    write_file(
                        &path.join(format!("bulk{directory}/f{index}.txt")),
                        format!("{directory}-{index}-{}", "x".repeat(1024)).as_bytes(),
                    );
                }
            }
            git(&path, &["add", "-A"]);
            let tree = git(&path, &["write-tree"]);
            let message = if site == EffectSiteId::Object(ObjectSite::SnapshotCommitTree) {
                "upstroke: ephemeral snapshot input"
            } else {
                "upstroke: sampled candidate"
            };
            let argv = vec![
                WorkspaceManager::COMMIT_TREE_ARGV[0].to_owned(),
                tree.trim().to_owned(),
                WorkspaceManager::COMMIT_TREE_PARENT_FLAG.to_owned(),
                fixture.head.clone(),
                WorkspaceManager::COMMIT_TREE_MESSAGE_FLAG.to_owned(),
                message.to_owned(),
            ];
            (argv, fixture.base.clone(), fixture.base.clone())
        }
        EffectSiteId::Object(ObjectSite::RepairMaterialize) => {
            fixture
                .manager
                .add_worktree(&mut NoHooks, slot, &fixture.head)
                .expect("the repair worktree");
            git(&path, &["read-tree", "--reset", "-u", "HEAD"]);
            let mut argv: Vec<String> = WorkspaceManager::REPAIR_CHERRY_PICK_ARGV
                .iter()
                .map(|arg| (*arg).to_owned())
                .collect();
            argv.push(fixture.side.clone());
            (argv, path.clone(), path)
        }
        other => panic!("`{other}` is not one of the five remaining residue sites"),
    }
}

fn remaining_recovered(
    fixture: &crate::workspace_manager::fixture::Fixture,
    slot: &crate::workspace_manager::Slot,
) -> Result<bool, crate::error::UpstrokeError> {
    use crate::workspace_manager::{NoHooks, WriterProof};
    fixture
        .manager
        .remove_worktree_proving(&mut NoHooks, slot, WriterProof::NoWriterAlive)?;
    fixture.manager.remove_intent(&mut NoHooks, slot)?;
    let path = fixture.manager.slot_path(slot);
    Ok(!path.exists()
        && !fixture
            .manager
            .worktree_records()?
            .iter()
            .any(|record| crate::util::same_path(record.path(), &path)))
}

fn sample_remaining_site(site: EffectSiteId) -> Vec<RemainingSample> {
    use crate::workspace_manager::fixture::{
        Fixture, KillBudget, KillableGitChild, died_by_kill, time_git,
    };
    use crate::workspace_manager::{ResidueTarget, classify_object_residue};

    let fixture = Fixture::created(&format!("st07-sample-{}", site.variant().to_lowercase()));
    let mut probes = Vec::new();
    for probe in 0..3 {
        let slot = remaining_slot(site, &fixture, 900 + probe);
        let (argv, cwd, _) = prepare_remaining_sample(site, &fixture, &slot);
        probes.push(time_git(&cwd, &argv));
        assert!(
            remaining_recovered(&fixture, &slot).expect("the probe's forced removal converges"),
            "the probe slot is removed"
        );
    }
    // One fixed timescale for the whole ladder, so the N rungs are N
    // distinct, increasing fractions of one uninterrupted run; a ladder
    // recalibrated from the samples' own completions can step backwards.
    let budget = KillBudget::probed(&probes).probe();

    let mut samples = Vec::new();
    for run in 0..REMAINING_SAMPLING_N {
        let slot = remaining_slot(site, &fixture, run);
        let (argv, cwd, worktree) = prepare_remaining_sample(site, &fixture, &slot);
        let after = budget.mul_f64(f64::from(run + 1) / f64::from(REMAINING_SAMPLING_N + 1));
        let mut child = KillableGitChild::spawn(&cwd, &argv);
        let _ran = child.run_until(after);
        let status = child.wait();
        let group_ended = child.group_ended().unwrap_or_default();
        let target = ResidueTarget::new(&fixture.base)
            .at(&worktree)
            .from_base(&fixture.head);
        let (class, mut diagnosis) = match classify_object_residue(site, &target) {
            Ok(class) => (Some(class), None),
            Err(error) => (
                None,
                Some(format!(
                    "run {run}: the classifier refused: {error}; {}",
                    registration_snapshot(&fixture, &worktree)
                )),
            ),
        };
        let recovered = match remaining_recovered(&fixture, &slot) {
            Ok(recovered) => recovered,
            Err(error) => panic!(
                "{site}: forced removal converges (run {run}): {error}; the killed group was \
                 gone {group_ended:?} after its leader's reap (the bound is {:?}); {}",
                crate::workspace_manager::fixture::GROUP_END_BOUND,
                registration_snapshot(&fixture, &worktree)
            ),
        };
        if !recovered && diagnosis.is_none() {
            diagnosis = Some(format!(
                "run {run}: not recovered; the killed group was gone {group_ended:?} after its \
                 leader's reap (the bound is {:?}); {}",
                crate::workspace_manager::fixture::GROUP_END_BOUND,
                registration_snapshot(&fixture, &worktree)
            ));
        }
        samples.push(RemainingSample {
            argv,
            after,
            fired: child.fired(),
            killed: died_by_kill(&status),
            failed: (!status.success() && !died_by_kill(&status)).then(|| status.code()),
            class,
            recovered,
            diagnosis,
        });
    }
    samples
}

/// `decisions.effect_site_inventory.outputs`: "every residue class has
/// synthetic and sampling evidence". The five sites PR5's four-command
/// sampler leaves without a sampling record are kill-sampled here, each
/// through its own funnel's argv, every residue classified into a legal
/// class and recovered by the tabled action; the histogram is written to
/// `residue-histogram-sequential.json` beside the observation export, or
/// under the build's profile directory (`sequential_histogram_path`), for
/// the registry to embed.
#[test]
fn sampled_git_child_kills_of_the_remaining_residue_sites_are_classified_and_recovered() {
    use crate::topology::effects::ObjectResidue;

    let mut per_site = Vec::new();
    for site in remaining_residue_sites() {
        let samples = sample_remaining_site(site);
        assert_eq!(samples.len(), REMAINING_SAMPLING_N as usize);
        let counted = |wanted: ObjectResidue| -> u32 {
            u32::try_from(
                samples
                    .iter()
                    .filter(|sample| sample.class == Some(wanted))
                    .count(),
            )
            .expect("a sample count fits in u32")
        };
        let histogram = ClassHistogram {
            none: counted(ObjectResidue::None),
            internal: counted(ObjectResidue::Internal),
            after: counted(ObjectResidue::After),
        };
        let unclassified = u32::try_from(
            samples
                .iter()
                .filter(|sample| sample.class.is_none())
                .count(),
        )
        .expect("a sample count fits in u32");
        assert_eq!(
            histogram.total() + u64::from(unclassified),
            u64::from(REMAINING_SAMPLING_N),
            "{site}: every sample is accounted for by exactly one class"
        );
        let diagnoses: Vec<&str> = samples
            .iter()
            .filter_map(|sample| sample.diagnosis.as_deref())
            .collect();
        assert_eq!(
            unclassified,
            0,
            "{site}: an unclassifiable residue is durable state no tabled action recovers: {}",
            diagnoses.join("\n")
        );
        assert!(
            samples.iter().all(|sample| sample.recovered),
            "{site}: every sample recovered by its classified action: {}",
            diagnoses.join("\n")
        );
        let failed: Vec<Option<i32>> = samples.iter().filter_map(|sample| sample.failed).collect();
        assert!(
            failed.is_empty(),
            "{site}: a sampled child neither died by the kill nor reached its own successful \
             exit (codes {failed:?}), so what the classifier saw is this fixture's failure"
        );
        let first = &samples[0].argv;
        assert!(
            samples.iter().all(|sample| sample.argv[0] == first[0]),
            "{site}: every sample ran the site's own command"
        );
        let delays: Vec<std::time::Duration> = samples.iter().map(|sample| sample.after).collect();
        assert!(
            delays.windows(2).all(|rungs| rungs[0] < rungs[1]) || delays.len() < 2,
            "{site}: the kills are aimed at increasing points through the command: {delays:?}"
        );
        for sample in &samples {
            if let Some(fired) = sample.fired {
                assert!(
                    fired >= sample.after,
                    "{site}: a kill fired {fired:?} after its child was spawned, sooner than \
                     the {:?} rung it was aimed at",
                    sample.after
                );
            }
        }
        let killed = samples.iter().filter(|sample| sample.killed).count();
        per_site.push((site, histogram, killed));
    }
    assert_eq!(per_site.len(), 5);
    let landed: usize = per_site.iter().map(|(_, _, killed)| *killed).sum();
    assert!(
        landed > 0,
        "not one of the {} sampled Git children died by the kill, so this sampled the residue \
         its commands left when they finished",
        5 * REMAINING_SAMPLING_N
    );

    let emitted = serde_json::to_string_pretty(&serde_json::json!({
        "note": "decisions.effect_site_inventory.outputs, the observed-class histogram half \
                 for the five residue-classified sites PR5's four-command sampler does not \
                 run: written by engine::topology::coverage::tests::\
                 sampled_git_child_kills_of_the_remaining_residue_sites_are_classified_and_recovered \
                 on every run. Machine-varying by construction -- which class a sample lands \
                 in is a race between the kill and Git -- so it is emitted here rather than \
                 pinned; effects/sequential-registry.json embeds the histogram this file \
                 held when it was regenerated, and the registry's pin compares everything \
                 but these counts.",
        "sampling_n": REMAINING_SAMPLING_N,
        "sites": per_site
            .iter()
            .map(|(site, histogram, killed)| serde_json::json!({
                "site": site.name(),
                "n": REMAINING_SAMPLING_N,
                "none": histogram.none,
                "internal": histogram.internal,
                "after": histogram.after,
                "unclassified": 0,
                "recovered": true,
                "killed": killed,
            }))
            .collect::<Vec<_>>(),
    }))
    .expect("the histogram serializes");
    crate::workspace_manager::fixture::write_file(
        &sequential_histogram_path(std::env::var_os(OBSERVATIONS_ENV).as_deref()),
        format!("{emitted}\n").as_bytes(),
    );
}
