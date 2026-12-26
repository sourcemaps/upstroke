#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

/// Every site of the three groups this module funnels, from the frozen
/// inventory's own `ALL` slices.
pub(super) fn sites_this_module_owns() -> Vec<String> {
    let mut names: Vec<String> = RunDirSite::ALL
        .iter()
        .map(|site| EffectSiteId::RunDir(*site).to_string())
        .chain(
            AnswerSite::ALL
                .iter()
                .map(|site| EffectSiteId::Answer(*site).to_string()),
        )
        .chain(
            LockSite::ALL
                .iter()
                .map(|site| EffectSiteId::Lock(*site).to_string()),
        )
        .chain(
            crate::topology::effects::ReportSite::ALL
                .iter()
                .map(|site| EffectSiteId::Report(*site).to_string()),
        )
        .collect();
    names.sort_unstable();
    names
}
/// Every atomic publication's **durability sequence**, read out of the
/// funnel's own ledger (`PR5-RUNDIR-057`).
///
/// `run_creation` spells each of the three the same way — "write
/// `<name>.tmp`, **fsync**, rename, **fsync the directory**" — and until
/// this lane had a ledger, two of those four steps were not observables at
/// all. Deleting `stage_json`'s `file.sync_all()`, which is the staging
/// half of the marker, the owner record *and* the commit record, left the
/// entire suite green: every consumer checks the *outcome* of a publication
/// (the staged name is gone, the published name holds the right JSON, the
/// census parses it) and an unsynced file is byte-for-byte a synced one on
/// a machine that does not lose power.
///
/// The ledger's length is the filesystem's own answer rather than a number
/// the funnel carried along, so a sync that reported a length while the
/// file held something else would fail here rather than agree with itself.
#[test]
fn every_atomic_publication_syncs_the_staged_file_then_renames_then_syncs_its_directory() {
    let tree = scratch("durability");
    let root = tree.path();
    let public = root.join("public");
    let private = root.join("private");
    create_dir(&public).expect("public");
    create_dir(&private).expect("private");
    let policy = crate::runner::policy::host_policy();
    let marker = CreatingMarker {
        run_id: "01LEDGER".to_owned(),
        repo_key: "0123456789abcdef".to_owned(),
        private_dir: private.to_string_lossy().into_owned(),
        incarnation: "01INC".to_owned(),
        pid: std::process::id(),
        runner_policy_sha256: runner_policy_sha256(&policy),
    };
    let owner = OwnerRecord {
        run_id: "01LEDGER".to_owned(),
        repo_key: "0123456789abcdef".to_owned(),
        public_dir: public.to_string_lossy().into_owned(),
        incarnation: "01INC".to_owned(),
        runner: policy,
    };
    let commit = CommitRecord {
        run_id: "01LEDGER".to_owned(),
        repo_key: "0123456789abcdef".to_owned(),
        public_dir: public.to_string_lossy().into_owned(),
        incarnation: "01INC".to_owned(),
        run_started_sha256: run_started_sha256(b"{}\n"),
    };

    let mut hooks = HarnessHooks::default().recording_durability();
    let ledger = hooks.ledger();
    // The ledger is written *beside* the syscall by the same function, so on
    // its own it certifies itself (`PR5-CONF-012`): with `sync_all` replaced
    // by `Ok(())`, every assertion below still passed. `barriers_performed`
    // counts entries into `util::fsync_file`/`fsync_dir`, so the ledger's
    // claim can be checked against something that is not the ledger.
    //
    // The two axes are the *record* and the *call*. Every assertion below
    // holds the call constant — it is assumed to have happened — and reads
    // the record; this reads the call and holds the record constant. The
    // counter is process-wide and the suite is threaded, so the assertion is
    // a **lower bound on the delta**, which is the strongest thing a shared
    // counter can support and is still zero if the barrier is never entered.
    let barriers_before = util::barriers_performed();
    let publications: Vec<(&str, PathBuf, &str, &str)> = vec![
        ("marker", public.clone(), MARKER_STAGED, MARKER),
        (
            "owner record",
            private.clone(),
            OWNER_RECORD_STAGED,
            OWNER_RECORD,
        ),
        (
            "commit record",
            private.clone(),
            COMMIT_RECORD_STAGED,
            COMMIT_RECORD,
        ),
        // The report joined the atomic publications in PR10's round 3 and
        // this sequence in round 4 (the crash lens, P1): the two witnesses
        // that read the barriers across `write_report` count them and check
        // the staged name is gone, which a writer that never stages —
        // `report.json` created, synced and its directory synced, no rename —
        // satisfies. The staged-path and step-sequence assertions below do
        // not.
        ("report", public.clone(), "", REPORT),
    ];
    for (which, dir, staged_name, published_name) in publications {
        ledger.clear();
        match which {
            "marker" => {
                stage_marker(&public, &marker, &mut hooks).expect("P1a");
                publish_marker(&public, &mut hooks).expect("P1b");
            }
            "owner record" => {
                stage_owner_record(&private, &owner, &mut hooks).expect("P3a");
                publish_owner_record(&private, &mut hooks).expect("P3b");
            }
            "commit record" => {
                stage_commit_record(&private, &commit, &mut hooks).expect("P5a");
                publish_commit_record(&private, &mut hooks).expect("P5b");
            }
            _ => {
                let report = serde_json::json!({"run_id": "01LEDGER", "outcome": "complete"});
                write_report(&public, &private, &report, &mut hooks).expect("the report");
            }
        }

        let records = ledger.records();
        // The report is staged inside a directory the write makes for itself
        // under a name unique to the write, recorded in the private half
        // before the directory exists (PR10's round 10; a fixed directory in
        // round 9, a name unique to the write in round 8): the staged path
        // is read from the ledger's own record of the directory's creation,
        // which carries the record observed standing in the statement before
        // `create_dir`; the three run-creation records keep their fixed
        // names.
        let staged_path = if which == "report" {
            let made = records
                .iter()
                .find(|record| record.step == DurableStep::DirectoryCreated)
                .expect("the staging directory's creation is recorded");
            assert!(
                made.path.parent() == Some(dir.as_path())
                    && made
                        .path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with(REPORT_STAGING_PREFIX)),
                "{which}: the staging directory is made under the report's own directory, under \
                 the write's own name: {}",
                made.path.display()
            );
            assert_eq!(
                made.entry
                    .as_ref()
                    .map(|entry| (entry.path.clone(), entry.present)),
                Some((report_staging_record(&private), true)),
                "{which}: and its record in the private half stood at the instant before \
                 `create_dir`"
            );
            made.path.join(REPORT)
        } else {
            dir.join(staged_name)
        };
        // One expectation for every platform (`PR5-CONF-013`). This used to
        // fork on `cfg!(unix)` because `sync_dir` was a documented no-op on
        // Windows; `run_creation`'s "fsync the directory" carries no
        // platform exception, and now neither does this. The `Staged` entry
        // is the staged file's creation, taken before its first byte (PR10's
        // round 5): the mode it carries is what the mode test below reads.
        let publication: Vec<DurableStep> = vec![
            DurableStep::Staged,
            DurableStep::SyncedFile,
            DurableStep::Renamed,
            DurableStep::SyncedDirectory,
        ];
        // The report's sequence is the record's publication — the same four
        // steps, in the private half — then the directory's creation, then
        // its own publication; the record's steps are held to the private
        // half here and the report's own are read below as the other three
        // records' are.
        let (expected, records): (Vec<DurableStep>, Vec<util::DurableRecord>) = if which == "report"
        {
            let mut expected = publication.clone();
            expected.push(DurableStep::DirectoryCreated);
            expected.extend(publication.iter().copied());
            let record = report_staging_record(&private);
            assert_eq!(
                (
                    records[0].path.as_path(),
                    records[1].path.as_path(),
                    records[2].path.as_path(),
                    records[3].path.as_path()
                ),
                (
                    private.join(REPORT_STAGING_RECORD_STAGED).as_path(),
                    private.join(REPORT_STAGING_RECORD_STAGED).as_path(),
                    record.as_path(),
                    private.as_path()
                ),
                "{which}: the record is staged, synced, renamed and its directory synced — in \
                 the private half, before the staging directory exists"
            );
            (expected, records[5..].to_vec())
        } else {
            (publication, records)
        };
        assert_eq!(
            ledger.steps(),
            expected,
            "{which}: the durability sequence run_creation names, in order"
        );
        assert_eq!(
            (records[0].path.as_path(), records[0].len),
            (staged_path.as_path(), 0),
            "{which}: the staged file is recorded at its creation, empty"
        );
        assert_eq!(
            records[1].path, staged_path,
            "{which}: the sync is of the STAGED file, before it has its published name"
        );
        let published_len = fs::metadata(dir.join(published_name))
            .expect("the published record")
            .len();
        assert!(published_len > 0, "{which}: the record has bytes at all");
        assert_eq!(
            records[1].len, published_len,
            "{which}: the whole staged file was synced, not a prefix of it"
        );
        assert_eq!(
            records[2].path,
            dir.join(published_name),
            "{which}: the rename lands on the published name"
        );
        assert_eq!(
            records[3].path, dir,
            "{which}: the directory sync is of the directory the rename changed"
        );
    }

    // Four publications, each recording one file sync and one directory
    // sync (and one creation, which is no barrier), and the report's staging
    // record published the same way before it: ten ledger entries that each
    // claim a barrier was performed.
    let claimed = 10;
    let performed = util::barriers_performed().saturating_sub(barriers_before);
    assert!(
        performed >= claimed,
        "the ledger recorded {claimed} durability barriers and only {performed} \
             were entered; a ledger that certifies the function it is written by \
             cannot tell the two apart (PR5-CONF-012)"
    );
}
/// `let _ = stage_json(...)` in `write_report` — the staged file's sync
/// failing and the failure discarded — survived every test until PR10's
/// round 4 (the fix-check lens): nothing made a sync fail. This does: the
/// file half of the barrier is refused for every file within the public run
/// directory (`util::fail_file_barriers_within`) — the staged report's alone,
/// inside the directory this write makes for itself under a name the test
/// cannot know in advance; the staging record's own barrier is in the
/// private half and holds — the publication stops there, no rename, no
/// report under its name, and says so; what it leaves is exactly a dead
/// writer's shape, the record, the directory it names and the staged file
/// inside, and with the barrier holding again the same call reclaims them
/// by the record and publishes.
#[test]
fn a_report_whose_staged_file_will_not_sync_is_not_published() {
    let tree = scratch("report-stage-sync-fault");
    let root = tree.path();
    let public = root.join("public");
    create_dir(&public).expect("public");
    let private = root.join("private");
    create_dir(&private).expect("private");
    let payload = serde_json::json!({"run_id": "01FAULT", "outcome": "complete"});
    {
        let _fault = util::fail_file_barriers_within(&public);
        let error = write_report(&public, &private, &payload, &mut NoHooks)
            .expect_err("a staged report whose barrier fails is not published");
        assert!(
            error.to_string().contains("injected barrier fault"),
            "the failure is the barrier's, by name: {error}"
        );
        assert!(
            !public.join(REPORT).exists(),
            "no report under its name: the rename never ran"
        );
        let left = report_staging_leftovers(&public, &private).expect("listed");
        let recorded = recorded_report_staging(&public, &private)
            .expect("the record reads")
            .expect("the record stands: it was published before the directory was made");
        assert_eq!(
            left,
            vec![
                report_staging_record(&private),
                recorded.clone(),
                recorded.join(REPORT)
            ],
            "what the failed write leaves is a dead writer's shape: the record, the directory it \
             names, the staged file inside"
        );
    }
    write_report(&public, &private, &payload, &mut NoHooks)
        .expect("with the barrier holding, published");
    assert!(
        public.join(REPORT).is_file()
            && report_staging_leftovers(&public, &private)
                .expect("listed")
                .is_empty()
            && unrecorded_report_staging(&public, &private)
                .expect("listed")
                .is_empty(),
        "the leftover reclaimed by its record and this write's own directory and record gone \
         with the rename"
    );
}
/// Every field the packet names for each record, written by hand.
pub(super) fn marker_json() -> serde_json::Value {
    serde_json::json!({
        "run_id": "01RUN",
        "repo_key": "0123456789abcdef",
        "private_dir": "/private/runs/01RUN",
        "incarnation": "01INC",
        "pid": 4242,
        "runner_policy_sha256": "sha256:aa"
    })
}
pub(super) fn owner_json() -> serde_json::Value {
    serde_json::json!({
        "run_id": "01RUN",
        "repo_key": "0123456789abcdef",
        "public_dir": "/repo/.upstroke/runs/01RUN",
        "incarnation": "01INC",
        "runner": {
            "kind": "host",
            "policy": "host-v1",
            "image": null,
            "credential_volumes": null
        }
    })
}
pub(super) fn commit_json() -> serde_json::Value {
    serde_json::json!({
        "run_id": "01RUN",
        "repo_key": "0123456789abcdef",
        "public_dir": "/repo/.upstroke/runs/01RUN",
        "incarnation": "01INC",
        "run_started_sha256": "sha256:bb"
    })
}
#[test]
fn each_record_carries_exactly_the_fields_the_packet_names() {
    // Mutation witnessing cannot detect a field that was never written, so
    // this is a transcription check rather than a round trip: the payloads
    // are written out of `run_creation` and `resource_accounting` by hand,
    // every named field is asserted required, and an unknown one is
    // refused because a marker is what a census decides a deletion from.
    for (what, payload, fields) in [
        (
            "marker",
            marker_json(),
            vec![
                "run_id",
                "repo_key",
                "private_dir",
                "incarnation",
                "pid",
                "runner_policy_sha256",
            ],
        ),
        (
            "owner record",
            owner_json(),
            vec!["run_id", "repo_key", "public_dir", "incarnation", "runner"],
        ),
        (
            "commit record",
            commit_json(),
            vec![
                "run_id",
                "repo_key",
                "public_dir",
                "incarnation",
                "run_started_sha256",
            ],
        ),
    ] {
        let parses = match what {
            "marker" => serde_json::from_value::<CreatingMarker>(payload.clone()).is_ok(),
            "owner record" => serde_json::from_value::<OwnerRecord>(payload.clone()).is_ok(),
            _ => serde_json::from_value::<CommitRecord>(payload.clone()).is_ok(),
        };
        assert!(parses, "{what}: the packet's own payload must parse");

        assert_eq!(
            payload.as_object().expect("object").len(),
            fields.len(),
            "{what}: the packet names {} fields",
            fields.len()
        );

        for missing in &fields {
            let mut short = payload.clone();
            short.as_object_mut().expect("object").remove(*missing);
            let refused = match what {
                "marker" => serde_json::from_value::<CreatingMarker>(short).is_err(),
                "owner record" => serde_json::from_value::<OwnerRecord>(short).is_err(),
                _ => serde_json::from_value::<CommitRecord>(short).is_err(),
            };
            assert!(refused, "{what}: `{missing}` must be required");
        }

        let mut extra = payload.clone();
        extra
            .as_object_mut()
            .expect("object")
            .insert("unknown".to_owned(), serde_json::json!(1));
        let refused = match what {
            "marker" => serde_json::from_value::<CreatingMarker>(extra).is_err(),
            "owner record" => serde_json::from_value::<OwnerRecord>(extra).is_err(),
            _ => serde_json::from_value::<CommitRecord>(extra).is_err(),
        };
        assert!(refused, "{what}: an unknown field is refused");
    }
}
/// `run_started_sha256` and `events::log::first_line_digest` are two spellings
/// of one number, and recovery compares a value produced by each.
///
/// `create.rs` writes `committed.json`'s `run_started_sha256` from
/// `first_line_digest` at P5b; recovery step (a) recomputes it with
/// `rundir::run_started_sha256` over the line it replayed and refuses the run if
/// the two disagree. Each once carried its own `format!`, and every test on
/// either side computes its oracle with the same function it is testing -- so
/// either could change alone and every schema-4 recovery would start refusing
/// with two digests that each looked correct where they were computed.
///
/// Since `SWEEP-CLASSIFY-011` the spelling has one definition,
/// `run_started_sha256`, and `first_line_digest` delegates to it. This test
/// checks only that the two functions agree on the same bytes: a change to which
/// bytes `first_line_digest` hands over fails here, and so does a `format!` on
/// either side that spells the digest differently. It does not detect the
/// delegation being replaced by an independent spelling of the same format; a
/// byte-identical `format!("sha256:{:x}", ...)` keeps it green.
///
/// The newline is the whole of the difference between the two signatures:
/// `first_line_digest` is given a log and finds the line, `run_started_sha256`
/// is given the line. This asserts the pairing production actually makes.
#[test]
fn the_two_spellings_of_the_first_line_digest_agree() {
    let line = committed_line("01DIGEST", 4);
    let mut log = line.clone().into_bytes();
    log.push(b'\n');
    // A second event after it, so a digest over the whole file and a digest over
    // the first line are different numbers.
    log.extend_from_slice(b"{\"ts\":\"2026-08-20T00:00:01Z\",\"event\":\"noise\"}\n");
    assert_eq!(
        crate::events::log::first_line_digest(&log),
        Some(run_started_sha256(line.as_bytes())),
        "the digest the commit record is written from and the one recovery recomputes are one \
         number"
    );
    assert_ne!(
        crate::events::log::first_line_digest(&log),
        Some(run_started_sha256(&log)),
        "a digest over the whole log would satisfy the assertion above for the wrong reason"
    );
}
/// `is_run_started_sha256` recognises the one spelling and nothing else
/// (`SWEEP-CLASSIFY-011`).
///
/// The accepted values are produced by the definition rather than typed out, so
/// the predicate and the producer cannot drift apart with this test still
/// passing. Each refused value is one a bare `String` field would have carried
/// into a digest comparison without complaint.
#[test]
fn the_first_line_digest_predicate_accepts_the_one_spelling_only() {
    let line = committed_line("01DIGEST", 4);
    let digest = run_started_sha256(line.as_bytes());
    assert!(
        is_run_started_sha256(&digest),
        "the one definition's output is a digest: {digest}"
    );
    let mut log = line.into_bytes();
    log.push(b'\n');
    let delegated = crate::events::log::first_line_digest(&log).expect("a committed first line");
    assert!(
        is_run_started_sha256(&delegated),
        "the delegating spelling's output is a digest: {delegated}"
    );
    assert!(is_run_started_sha256(&run_started_sha256(b"")));

    let hex = digest
        .strip_prefix("sha256:")
        .expect("the spelling's prefix");
    for (refused, why) in [
        (String::new(), "an empty value"),
        ("sha256:".to_owned(), "the prefix alone"),
        (digest[..digest.len() - 1].to_owned(), "a truncated digest"),
        (format!("{digest}0"), "a digest one digit too long"),
        (
            format!("sha256:{}", hex.to_ascii_uppercase()),
            "an uppercase digest",
        ),
        (
            format!("SHA256:{hex}"),
            "the prefix in another case, which this spelling never writes",
        ),
        (hex.to_owned(), "bare hex without the prefix"),
        (
            format!("sha256:{}", "g".repeat(64)),
            "64 characters, none of them hex",
        ),
        (format!(" {digest}"), "a digest with a leading space"),
        ("refs/heads/master".to_owned(), "a ref name"),
    ] {
        assert!(
            !is_run_started_sha256(&refused),
            "{why} is not a digest: {refused:?}"
        );
    }
}
#[test]
fn the_commit_records_digest_is_over_the_exact_line_bytes() {
    // `run_creation`: "run_started_sha256 = the digest of the exact
    // run_started line bytes about to be appended". Pinned against a
    // digest computed outside this program.
    assert_eq!(
        run_started_sha256(b"abc"),
        "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        "the FIPS-180-2 example digest of `abc`"
    );
    // The newline is part of the line and therefore part of the digest.
    assert_ne!(run_started_sha256(b"abc"), run_started_sha256(b"abc\n"));

    // **A real `run_started` line, spelled noncanonically**
    // (`PR5-RUNDIR-053`). Neither input above is JSON at all, so a digest
    // computed over a *reserialized* event value falls straight back to the
    // exact bytes for both and every assertion above still holds. The only
    // input that separates the two rules is a valid line whose whitespace
    // and key order are not what a serializer would emit, and the digest it
    // must have is computed outside this program:
    //
    //   python3 -c "import hashlib,sys;
    //     print(hashlib.sha256(open(sys.argv[1],'rb').read()).hexdigest())"
    // Built by concatenation rather than as one wrapped literal: a `\` line
    // continuation eats the indentation that follows it and rustfmt then joins
    // the line, so the bytes such a literal produces are not the bytes it looks
    // like — and which exact bytes are digested is the whole of this fixture.
    let mut noncanonical: Vec<u8> = Vec::new();
    noncanonical
        .extend_from_slice(b"{\"ts\":\"2026-08-20T00:00:00Z\" ,  \"event\":\"run_started\",");
    noncanonical.extend_from_slice(b" \"data\" : {\"run_id\":\"01NONCANON\", \"schema\":3}}\n");
    let noncanonical: &[u8] = &noncanonical;
    assert_eq!(
        serde_json::from_slice::<RunStartedHeader>(&noncanonical[..noncanonical.len() - 1])
            .expect("the fixture really is a parseable run_started")
            .event,
        "run_started",
        "a fixture a reserializing digest could not be applied to would prove nothing"
    );
    assert_eq!(
        run_started_sha256(noncanonical),
        "sha256:e0d7e8c55c48fb6c62fd452e4fa95b0a2ceebd60d0375120d35dde1fcd1fb8d9",
        "the digest of these exact bytes, including the terminating newline"
    );
    // And the two rules really do differ here, so the assertion above is
    // not passing for want of a distinction: the canonical reserialization
    // of the same value has a different digest.
    let canonical = serde_json::to_vec(
        &serde_json::from_slice::<serde_json::Value>(&noncanonical[..noncanonical.len() - 1])
            .expect("valid json"),
    )
    .expect("reserialize");
    assert_ne!(
        run_started_sha256(&canonical),
        run_started_sha256(noncanonical),
        "the fixture does not separate exact-bytes from reserialized"
    );
}
/// A `.partial` is writer-owned staging residue that **no reader ingests**
/// and no ingestion consumes (`PR5-RUNDIR-060`, `PR5-RUNDIR-061`).
///
/// `transaction_fault_matrix[17].resume_action` says both halves: "a
/// `.partial` file is writer-owned staging residue: **ignored by every
/// reader** and never pruned by the coordinator", and "the file itself is
/// **persistent run-directory content (R21) in every case**". Neither had a
/// fixture. The only driver of `ingest_answer` staged, published and
/// ingested back to back, so the shape this test builds — a valid partial
/// and *no* published answer — never existed, and nothing ever read a
/// published answer twice or looked for it afterwards. A reader that fell
/// back to the partial, and a reader that consumed its input, both looked
/// exactly like a correct one.
#[test]
fn a_staged_partial_is_never_ingested_and_a_published_answer_survives_ingestion() {
    let tree = scratch("answer-residue");
    let root = tree.path();
    let answers = root.join("answers");
    create_dir(&answers).expect("answers");

    // (a) A valid partial, and nothing published.
    let staged = stage_answer(
        &answers,
        "q-1",
        &serde_json::json!({"text": "staged"}),
        &mut NoHooks,
    )
    .expect("stage");
    let partial = staged.path().to_path_buf();
    let staged_bytes = fs::read(&partial).expect("the partial exists");
    assert!(
        serde_json::from_slice::<serde_json::Value>(&staged_bytes).is_ok(),
        "the partial is valid JSON, so a fallback reader would happily return it"
    );
    assert!(
        !answers.join("q-1.json").exists(),
        "and nothing is published, which is the state the entry is about"
    );

    assert_eq!(
        ingest_answer(&answers, "q-1", &mut NoHooks).expect("ingest"),
        None,
        "a reader that fell back to the partial would answer with staging residue"
    );
    assert_eq!(
        fs::read(&partial).expect("the partial"),
        staged_bytes,
        "and the read-only ingestion left the partial byte-identical"
    );

    // (b) Published, ingested — and still there afterwards.
    assert_eq!(
        publish_answer(staged, &mut NoHooks).expect("publish"),
        crate::interaction::AnswerPublication::Published
    );
    let published = answers.join("q-1.json");
    let published_bytes = fs::read(&published).expect("the published answer");
    let first = ingest_answer(&answers, "q-1", &mut NoHooks).expect("ingest");
    assert!(
        first.is_some(),
        "the published answer is what a reader gets"
    );
    assert!(
        published.is_file(),
        "R21 is persistent run-directory content: ingestion is a read, not a take"
    );
    assert_eq!(
        fs::read(&published).expect("the published answer"),
        published_bytes,
        "with its original bytes"
    );
    assert_eq!(
        ingest_answer(&answers, "q-1", &mut NoHooks).expect("ingest again"),
        first,
        "so a second reader gets the same answer as the first"
    );
}
/// Two publishers of one answer publish exactly one
/// (`PR381-ANSWER-PUBLISH-RACE`).
///
/// The race, interleaved deterministically through the two funnels: A
/// stages, B stages, A publishes, B publishes. Each publisher stages a file
/// of its own, so B's staging cannot overwrite A's; publication is
/// create-once, so B's cannot replace A's. Exactly one is told `Published`,
/// the other `AlreadyAnswered`, the retained `<qid>.json` holds the bytes of
/// the one told it published, and no staged file is left behind. A shared
/// staging name fails at the second stage or leaves the wrong bytes; a
/// replacing publication tells both they published and keeps B's bytes. The
/// same race between two threads is `two_concurrent_answers_publish_exactly_one`
/// in `src/interaction.rs`.
#[test]
fn two_publishers_of_one_answer_publish_exactly_one() {
    use crate::interaction::AnswerPublication;

    let tree = scratch("answer-publish-race");
    let answers = tree.path().join("answers");
    create_dir(&answers).expect("answers");

    let a = stage_answer(
        &answers,
        "q-1",
        &serde_json::json!({"text": "from publisher A"}),
        &mut NoHooks,
    )
    .expect("A stages");
    let b = stage_answer(
        &answers,
        "q-1",
        &serde_json::json!({"text": "from publisher B"}),
        &mut NoHooks,
    )
    .expect("B stages");
    assert_ne!(
        a.path(),
        b.path(),
        "each publisher stages a file of its own"
    );
    let a_bytes = fs::read(a.path()).expect("A's staged answer");
    let b_bytes = fs::read(b.path()).expect("B's staged answer");
    assert_ne!(
        a_bytes, b_bytes,
        "the two answers must be told apart by their bytes"
    );

    let a_outcome = publish_answer(a, &mut NoHooks).expect("A publishes");
    let b_outcome = publish_answer(b, &mut NoHooks).expect("B publishes");
    let outcomes = [(a_outcome, &a_bytes), (b_outcome, &b_bytes)];
    let published: Vec<&Vec<u8>> = outcomes
        .iter()
        .filter(|(outcome, _)| *outcome == AnswerPublication::Published)
        .map(|(_, bytes)| *bytes)
        .collect();
    assert_eq!(
        published.len(),
        1,
        "exactly one is told it published: {a_outcome:?}, {b_outcome:?}"
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|(outcome, _)| *outcome == AnswerPublication::AlreadyAnswered)
            .count(),
        1,
        "and the other is told already answered: {a_outcome:?}, {b_outcome:?}"
    );
    assert_eq!(
        (a_outcome, b_outcome),
        (
            AnswerPublication::Published,
            AnswerPublication::AlreadyAnswered
        ),
        "create-once: the first to publish is the one published"
    );
    assert_eq!(
        &fs::read(answers.join("q-1.json")).expect("the retained answer"),
        published[0],
        "the retained answer holds the bytes of the one told it published"
    );
    assert_eq!(
        read_dir_names(&answers).expect("the answers directory lists"),
        vec![OsString::from("q-1.json")],
        "no staged file is left behind"
    );
}
/// A published answer stays published when its staged name cannot be removed
/// (`PR385-CLEANUP-MASKS-PUBLICATION`).
///
/// The link to `<qid>.json` succeeds, so the answer takes effect; only the
/// removal of the staged name afterwards fails, because the staging directory
/// is read-only. That removal is cleanup, not publication: `publish_answer`
/// must still say `Published`, and the staged name stays as `.partial`
/// residue. Reporting the removal failure as the outcome told the caller the
/// answer failed (the CLI exited 1) while the engine was reading it.
#[cfg(unix)]
#[test]
fn a_published_answer_stays_published_when_its_staged_name_cannot_be_removed() {
    use crate::interaction::AnswerPublication;

    let tree = scratch("answer-publish-sealed-stage");
    let answers = tree.path().join("answers");
    create_dir(&answers).expect("answers");
    // Unsealed on drop, before the tree is reclaimed.
    let Some((staged, staged_bytes, _unseal)) = stage_where_the_staged_name_cannot_be_removed(
        tree.path(),
        &answers,
        &serde_json::json!({"text": "published"}),
    ) else {
        return;
    };
    let residue = staged.path().to_path_buf();

    let outcome = publish_answer(staged, &mut NoHooks);
    assert!(
        matches!(outcome, Ok(AnswerPublication::Published)),
        "the link succeeded, so the answer is published whatever the cleanup did: {outcome:?}"
    );
    assert_eq!(
        fs::read(answers.join("q-1.json")).expect("the published answer"),
        staged_bytes,
        "<qid>.json holds the staged bytes"
    );
    assert!(
        residue.is_file(),
        "the staged name that could not be removed stays as `.partial` residue"
    );
}
/// A link that fails for any reason but `AlreadyExists` removes its staged
/// file (`PR385-LINK-ERROR-LEAKS-STAGING`).
///
/// The staged file is this publisher's alone and no coordinator prunes it, so
/// a publisher that returned on a failed link without removing it left one
/// more `.partial` per failed retry. Here `<qid>.json` lies in a directory
/// that does not exist, so the link fails with `NotFound`: the error is the
/// link's, naming `<qid>.json`, and the staged file is gone.
#[test]
fn a_failed_link_removes_its_staged_file() {
    let tree = scratch("answer-link-fails");
    let answers = tree.path().join("answers");
    create_dir(&answers).expect("answers");
    let StagedAnswer { staged, .. } = stage_answer(
        &answers,
        "q-1",
        &serde_json::json!({"text": "unpublishable"}),
        &mut NoHooks,
    )
    .expect("stage");
    let unpublishable = tree.path().join("missing").join("q-1.json");

    let outcome = publish_answer(
        StagedAnswer {
            staged: staged.clone(),
            published: unpublishable.clone(),
        },
        &mut NoHooks,
    );
    match outcome {
        Err(UpstrokeError::Io { path, source }) => {
            assert_eq!(path, unpublishable, "the error is the link's");
            assert_ne!(
                source.kind(),
                io::ErrorKind::AlreadyExists,
                "the link failed for a reason other than an existing answer"
            );
        }
        other => panic!("a failed link is an I/O error: {other:?}"),
    }
    assert!(
        !staged.exists(),
        "the staged file is removed when the link fails: {}",
        staged.display()
    );
    assert_eq!(
        read_dir_names(&answers).expect("the answers directory lists"),
        Vec::<OsString>::new(),
        "no `.partial` is left behind"
    );
}
/// Rule 1 for the record: the staging directory's name is recorded durably
/// in the private half **before** the directory is made, and the ledger's
/// entry for the creation carries the record observed standing in the
/// statement immediately before `create_dir` — so the recipe
/// `staging-created-before-its-record` (the creation moved ahead of the
/// record's publication) shows on the record as `present: false` and in the
/// sequence as the creation before the record's rename. The record's own
/// publication is the four steps every atomic publication takes, in the
/// private half, and its directory barrier precedes the creation.
#[test]
fn a_report_staging_directory_is_recorded_before_it_is_made() {
    let tree = scratch("report-staging-recorded-first");
    let root = tree.path();
    let public = root.join("public");
    create_dir(&public).expect("public");
    let private = root.join("private");
    create_dir(&private).expect("private");
    let payload = serde_json::json!({"run_id": "01RECORD", "outcome": "parked"});
    let mut hooks = HarnessHooks::default().recording_durability();
    let ledger = hooks.ledger();
    write_report(&public, &private, &payload, &mut hooks).expect("the report");
    let records = ledger.records();
    let record = report_staging_record(&private);
    let made = records
        .iter()
        .position(|entry| entry.step == DurableStep::DirectoryCreated)
        .expect("the staging directory's creation is recorded");
    assert_eq!(
        records[made]
            .entry
            .as_ref()
            .map(|entry| (entry.path.clone(), entry.present)),
        Some((record.clone(), true)),
        "at the instant before `create_dir`, read by `symlink_metadata` in the statement \
         immediately before it, the record of the directory's name stood in the private half"
    );
    let record_published = records
        .iter()
        .position(|entry| entry.step == DurableStep::Renamed && entry.path == record)
        .expect("the record was renamed onto its name");
    let private_synced = records
        .iter()
        .position(|entry| entry.step == DurableStep::SyncedDirectory && entry.path == private)
        .expect("the private directory was synced");
    assert!(
        record_published < private_synced && private_synced < made,
        "the record is renamed onto its name and its directory synced before the staging \
         directory is made: {:?}",
        ledger.steps()
    );
    assert!(
        is_staged_report(&records[made].path.join(REPORT), &public),
        "and the directory made is this write's own, under the public run directory: {}",
        records[made].path.display()
    );
    assert!(
        report_staging_leftovers(&public, &private)
            .expect("listed")
            .is_empty()
            && !record.exists()
            && public.join(REPORT).is_file(),
        "after the rename the record and the directory are gone and the report stands"
    );
}
/// Rule 2 for the record's two barriers in the private half, which
/// `a_report_staging_directory_is_recorded_before_it_is_made` reads only when
/// they hold: the staged record's file barrier
/// (`util::fail_file_barriers_within`) and the private directory's barrier
/// after the rename (`util::fail_barriers_at`), each refused on its own across
/// two attempts, stop the write with the barrier's diagnostic before the
/// staging directory is made — no `DirectoryCreated` entry in the ledger and
/// nothing under the public run directory, no staging directory and no report
/// — and with the barrier holding again the next write publishes and reclaims
/// what the refused attempts left. A discarded error at either barrier, the
/// recipes `r11-staging-record-stage-swallowed` and
/// `r11-staging-record-publish-swallowed`, publishes a report through a
/// directory whose record was never made durable, and survived the ordering
/// test (`PR10-PRIVATE-RECORD-BARRIERS-UNWITNESSED`).
#[test]
fn a_report_staging_record_failure_stops_before_directory_creation() {
    let payload = serde_json::json!({"run_id": "01RECORDFAULT", "outcome": "parked"});
    for (tag, which) in [
        ("file", "the staged record's file barrier"),
        ("directory", "the private directory's barrier"),
    ] {
        let tree = scratch(&format!("report-staging-record-{tag}-fault"));
        let root = tree.path();
        let public = root.join("public");
        create_dir(&public).expect("public");
        let private = root.join("private");
        create_dir(&private).expect("private");
        let mut hooks = HarnessHooks::default().recording_durability();
        let ledger = hooks.ledger();
        {
            let _fault = if tag == "file" {
                util::fail_file_barriers_within(&private)
            } else {
                util::fail_barriers_at(&private)
            };
            for attempt in 1..=2 {
                let error = write_report(&public, &private, &payload, &mut hooks)
                    .expect_err("a record whose barrier is refused stops the write");
                assert!(
                    error.to_string().contains("injected barrier fault"),
                    "{which}, attempt {attempt}: the failure is the barrier's, by name: {error}"
                );
            }
        }
        assert!(
            ledger
                .records()
                .iter()
                .all(|entry| entry.step != DurableStep::DirectoryCreated),
            "{which}: no staging directory was made: {:?}",
            ledger.steps()
        );
        assert_eq!(
            fs::read_dir(&public).expect("listed").count(),
            0,
            "{which}: nothing under the public run directory, no staging directory and no report"
        );
        write_report(&public, &private, &payload, &mut NoHooks)
            .expect("with the barrier holding, published");
        assert!(
            public.join(REPORT).is_file()
                && report_staging_leftovers(&public, &private)
                    .expect("listed")
                    .is_empty()
                && unrecorded_report_staging(&public, &private)
                    .expect("listed")
                    .is_empty(),
            "{which}: published, and what the refused attempts left reclaimed"
        );
    }
}
/// `RunDir.WriteQuestionPayload` checks the name where the file is written,
/// not only where `interaction::write_question` makes it
/// (`PR7-STD-QUESTION-PAYLOAD-COMPONENT`). Each name here is one
/// `util::filename_component` would change: it climbs out of the questions
/// directory, descends into a directory inside it, is absolute, is only dots,
/// is empty, holds a character outside the set, or is too long. Each is
/// refused as `Refused`, quoting the name, before the funnel reaches its site,
/// and nothing appears anywhere in the scratch tree.
///
/// Every outcome is collected before any is asserted, so a name that is
/// accepted cannot hide another that is accepted too.
#[test]
fn a_question_payload_name_that_is_not_one_plain_component_is_refused_and_writes_nothing() {
    let tree = scratch("question-payload-refused-names");
    let root = tree.path();
    let questions = root.join("questions");
    create_dir(&questions.join("nested")).expect("the questions directory and its subdirectory");
    let names = [
        "../escaped".to_owned(),
        "nested/inside".to_owned(),
        root.join("absolute").to_string_lossy().into_owned(),
        "..".to_owned(),
        ".".to_owned(),
        String::new(),
        "a b".to_owned(),
        "a".repeat(65),
    ];
    let before = relative_paths_under(root);
    let outcomes: Vec<_> = names
        .iter()
        .map(|name| {
            let mut hooks = HarnessHooks::default();
            let payload = serde_json::json!({ "name": name });
            let result = write_question_payload(&questions, name, &payload, &mut hooks);
            let seen = {
                let harness = hooks
                    .harness()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                (harness.coverage().to_vec(), harness.reached().to_vec())
            };
            (name, result, seen)
        })
        .collect();
    let accepted: Vec<&String> = outcomes
        .iter()
        .filter(|(_, result, _)| result.is_ok())
        .map(|(name, _, _)| *name)
        .collect();
    assert_eq!(
        accepted,
        Vec::<&String>::new(),
        "no name that is not one plain component is accepted for a question payload"
    );
    for (name, result, (observed, reached)) in &outcomes {
        let quoted = format!("{name:?}");
        match result {
            Err(UpstrokeError::Refused { message }) => assert!(
                message.contains(&quoted),
                "{quoted}: the refusal quotes the name it refused: {message}"
            ),
            other => panic!("{quoted}: refused with `UpstrokeError::Refused`, not {other:?}"),
        }
        assert!(
            observed.is_empty() && reached.is_empty(),
            "{quoted}: refused before the funnel reached any site: {observed:?} {reached:?}"
        );
    }
    assert_eq!(
        relative_paths_under(root),
        before,
        "no file or directory appeared anywhere in the tree for any of {names:?}"
    );
}
/// The other side of the refusal: every name `util::filename_component`
/// makes is still accepted, and the file lands at `{name}.json` under the
/// questions directory holding the payload written. Two of these raw ids
/// make the same name, so each write carries its own payload, and a file
/// an earlier name left cannot answer for a later one.
#[test]
fn every_name_filename_component_makes_is_accepted_for_a_question_payload() {
    let tree = scratch("question-payload-accepted-names");
    let root = tree.path();
    let questions = root.join("questions");
    create_dir(&questions).expect("the questions directory");
    let long = "b".repeat(80);
    for raw in ["q-1", "lint fast", "..", "", long.as_str(), "a/b"] {
        let name = util::filename_component(raw);
        let payload = serde_json::json!({ "raw": raw, "name": name });
        let mut hooks = HarnessHooks::default();
        write_question_payload(&questions, &name, &payload, &mut hooks).unwrap_or_else(|error| {
            panic!("{raw:?} made {name:?}, which is accepted for a question payload: {error}")
        });
        let site = EffectSiteId::RunDir(RunDirSite::WriteQuestionPayload);
        assert!(
            {
                let harness = hooks
                    .harness()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                harness.observed(site, HookPhase::Before)
                    && harness.observed(site, HookPhase::After)
            },
            "{raw:?} made {name:?}: the write went through `{site}`"
        );
        let path = questions.join(format!("{name}.json"));
        let text = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{raw:?} made {name:?}: {}: {error}", path.display()));
        let read: serde_json::Value = serde_json::from_str(&text)
            .unwrap_or_else(|error| panic!("{raw:?} made {name:?}: parsed: {error}"));
        assert_eq!(
            read,
            payload,
            "{raw:?} made {name:?}: {} holds the payload written for it",
            path.display()
        );
    }
}
/// Every file and directory below `root`, as paths relative to it, sorted.
/// A directory is listed as well as descended into, so a directory that
/// appears is a difference, not only a file.
fn relative_paths_under(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let entries =
            fs::read_dir(&dir).unwrap_or_else(|error| panic!("listing {}: {error}", dir.display()));
        for entry in entries {
            let entry =
                entry.unwrap_or_else(|error| panic!("an entry of {}: {error}", dir.display()));
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                pending.push(path.clone());
            }
            out.push(path.strip_prefix(root).unwrap_or(&path).to_path_buf());
        }
    }
    out.sort();
    out
}
/// Whether `path` is a staged report of this protocol's: `report.json`
/// inside a staging directory of this round's shape directly under `public`.
pub(super) fn is_staged_report(path: &Path, public: &Path) -> bool {
    path.file_name().and_then(|name| name.to_str()) == Some(REPORT)
        && path.parent().is_some_and(|staging| {
            staging.parent() == Some(public)
                && staging
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(REPORT_STAGING_PREFIX))
        })
}
