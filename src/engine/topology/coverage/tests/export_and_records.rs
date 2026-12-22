#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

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
pub(super) fn sequential_histogram_path(observations: Option<&std::ffi::OsStr>) -> PathBuf {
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
pub(super) fn the_export_loader_passes_over_the_histogram_the_sampler_writes_beside_the_records() {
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
pub(super) fn a_cut_short_export_leaves_the_earlier_record_whole() {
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
pub(super) fn overlapping_exports_of_one_test_take_turns_and_keep_every_observation() {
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
pub(super) fn the_sequential_histogram_lives_beside_the_export_or_under_the_build_never_under_effects()
 {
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

pub(super) fn an_observation_record_merges_by_the_larger_count_and_round_trips() {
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
