#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_pooled_loader_checks_identity_generations_and_bounded_snapshot_fallbacks() {
    use crate::workspace_manager::fixture::write_file;

    let directory = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "pooled-loader")
        .expect("unique report directory");
    let path = directory.path();
    let windows_path = path.join(WINDOWS_SNAPSHOT_FILE);
    let calibration_path = path.join(CALIBRATION_FILE);
    let default = PoolSpec {
        agent: "codex".into(),
        reserve_bp: 0,
        ..test_pool("codex", None)
    };
    let profile = PoolSpec {
        agent: "codex".into(),
        reserve_bp: 0,
        ..test_pool("codex alt", Some("alt"))
    };
    let mut windows = pooled_snapshot(vec![
        window_report(&default, POOLED_NOW, 0, 1_000),
        window_report(&profile, POOLED_NOW, 0, 9_000),
    ]);
    let mut bucket = test_calibration_bucket("codex", POOLED_NOW - 1);
    bucket.key.period = BucketPeriod::Week;
    bucket
        .sampler
        .readings
        .push_back(test_history_reading(POOLED_NOW - 1, BP_SCALE));
    // A pre-Astra-6.3 history still supplies the shared Codex weight.
    let mut sample = make_sample(
        POOLED_NOW - 201,
        POOLED_NOW - 1,
        1_000,
        90_000_000,
        90_000_000,
        90_000_000,
        false,
    );
    sample.calc_version = 1;
    bucket.sampler.samples.push_back(sample);
    bucket.published_weight_micros = Some(MIN_CAPACITY_MICROS);
    let pools = [default, profile];
    let mut history = CalibrationDocument::new(&pools);
    history.calc_version = 1;
    history.buckets.push(bucket);
    history.snapshot_gen = Some(8);
    windows.snapshot_gen = Some(9);
    windows.pools_sha256 = Some(history.pools_fingerprint_sha256.clone());
    let windows_bytes = encode_persisted_windows_json(&windows).expect("current windows");
    let load =
        |warnings: &mut Vec<String>| load_pooled_report(Some(path), &pools, POOLED_NOW, warnings);
    let left_bp = |report: &PooledReport| {
        model_row(report, "gpt-6.2-sol")
            .standing
            .budget
            .expect("Codex capacity")
            .left_bp
    };
    let mut warnings = Vec::new();
    assert!(load_pooled_report(None, &pools, POOLED_NOW, &mut warnings).is_none());
    assert!(load(&mut warnings).is_none());
    write_file(&windows_path, &windows_bytes);
    assert!(
        load(&mut warnings).is_none(),
        "absent calibration allows legacy fallback"
    );
    assert!(warnings.is_empty());

    write_file(
        &calibration_path,
        &encode_calibration_json(&history).expect("valid calibrated weight"),
    );
    let report = load(&mut warnings).expect("mismatched generations still use matching samples");
    assert!(warnings.is_empty());
    assert!(
        left_bp(&report) > 5_000,
        "current windows must use the calibrated whole capacity"
    );
    assert_eq!(
        model_row(&report, "gpt-6.3-astra").standing,
        model_row(&report, "gpt-6.2-sol").standing
    );
    assert!(!render_pooled_summary(&report, false).contains("generations differ"));
    assert!(render_pooled_summary(&report, true).contains("generations differ"));

    history.pools_fingerprint_sha256 = "0".repeat(64);
    write_file(
        &calibration_path,
        &encode_calibration_json(&history).expect("other configuration"),
    );
    let priors = load(&mut warnings).expect("foreign history falls back to priors");
    assert!(warnings.is_empty());
    assert_eq!(left_bp(&priors), 5_000);
    assert!(render_pooled_summary(&priors, true).contains("pool fingerprint differ"));

    let oversized = vec![b' '; MAX_SNAPSHOT_BYTES + 1];
    let mut invalid_history = history;
    invalid_history.calc_version += 1;
    let unsupported_history = compact_json(&invalid_history).expect("unsupported history fixture");
    for (bytes, reason) in [
        (b"secret calibration payload".as_slice(), "invalid snapshot"),
        (oversized.as_slice(), "exceeds the byte limit"),
        (
            unsupported_history.as_slice(),
            "unsupported snapshot version",
        ),
    ] {
        write_file(&calibration_path, bytes);
        let mut warnings = Vec::new();
        let report = load(&mut warnings).expect("eligible windows with priors");
        assert_eq!(left_bp(&report), 5_000);
        let [warning] = warnings.as_slice() else {
            panic!("one sanitized calibration warning");
        };
        assert!(warning.contains(CALIBRATION_FILE) && warning.contains(reason));
        assert!(!warning.contains("secret"));
    }
    write_file(
        &calibration_path,
        &encode_calibration_json(&CalibrationDocument::new(&pools)).expect("priors document"),
    );

    let mut at_limit = windows_bytes;
    at_limit.resize(MAX_SNAPSHOT_BYTES, b' ');
    write_file(&windows_path, &at_limit);
    assert_eq!(
        left_bp(&load(&mut warnings).expect("exact byte limit")),
        5_000
    );
    assert!(warnings.is_empty());
    windows.pools_sha256 = Some("0".repeat(64));
    let foreign_windows = encode_persisted_windows_json(&windows).expect("foreign snapshot");
    windows.schema += 1;
    let unsupported_windows = compact_json(&windows).expect("unsupported windows fixture");
    for (bytes, reason) in [
        (b"secret windows payload".as_slice(), "invalid snapshot"),
        (oversized.as_slice(), "exceeds the byte limit"),
        (
            unsupported_windows.as_slice(),
            "unsupported snapshot version",
        ),
        (foreign_windows.as_slice(), "pool fingerprint differs"),
    ] {
        write_file(&windows_path, bytes);
        let mut warnings = Vec::new();
        assert!(load(&mut warnings).is_none(), "{reason}");
        let [warning] = warnings.as_slice() else {
            panic!("one sanitized windows warning");
        };
        assert!(warning.contains(WINDOWS_SNAPSHOT_FILE) && warning.contains(reason));
        assert!(!warning.contains("secret"));
    }
}

const CLI_WINDOWS: &str = r#"{"schema":1,"asked_at":"2026-12-17T00:00:00Z","pools":[{
        "pool":"claude","agent":"claude-code","account":"default","state":"read","reason":null,
        "received_at":"2026-12-17T00:00:01Z","as_of":null,"age_seconds":null,"model_windows":"read",
        "windows":[{"window":"five_hour","model":null,"state":"read","used_percent":12.004999999999999999,
        "resets_at":null},{"window":"week","model":"unknown","state":"read","used_percent":1.25,"resets_at":null}]}]}"#;

pub(super) fn run_prop_22_strict_codecs_reject_arrays_duplicates_bad_versions_and_enforce_lru_1mib_bound()
 {
    strict_window_codec_cases();
    strict_calibration_codec_cases();
    calibration_lru_size_boundaries();
    poll_filters_aliases_and_keeps_only_accepted_readings();
    poll_t3_pairs_are_unsaturated_and_nonoverlapping();
    poll_standings_keep_readings_of_evicted_buckets();
}

fn strict_window_codec_cases() {
    let snapshot = decode_cli_windows_json(CLI_WINDOWS.as_bytes()).expect("valid CLI reply");
    assert_eq!(
        snapshot.pools[0].windows.len(),
        1,
        "validated unknown model is skipped"
    );
    assert_eq!(snapshot.pools[0].windows[0].used_bp, Some(1_200));
    let escaped_key = CLI_WINDOWS.replace("\"used_percent\"", r#""used_percen\u0074""#);
    assert_eq!(
        decode_cli_windows_json(escaped_key.as_bytes()),
        Ok(snapshot.clone())
    );
    let persisted = encode_persisted_windows_json(&snapshot).expect("valid snapshot");
    assert_eq!(
        decode_persisted_windows_json(&persisted),
        Ok(snapshot.clone())
    );
    for (text, bp) in [
        ("0", Some(0)),
        ("0.0049999", Some(0)),
        ("0.005", Some(1)),
        ("1.505", Some(151)),
        ("99.995", Some(BP_SCALE)),
        ("100.000", Some(BP_SCALE)),
        ("100.0001", None),
        ("101", None),
        ("-0", None),
        (".1", None),
        ("1.", None),
        ("1e0", None),
        ("1E0", None),
        ("+1", None),
        (" 1", None),
        ("1.2.3", None),
    ] {
        assert_eq!(parse_percent_to_bp(text), bp, "{text}");
    }
    let array = r#"[1,"2026-12-17T00:00:00Z",[]]"#;
    for text in [
        array.to_owned(),
        CLI_WINDOWS.replace("\"schema\":1", "\"schema\":2"),
        CLI_WINDOWS.replace("\"schema\":1", "\"schema\":1,\"schema\":1"),
        CLI_WINDOWS.replace("\"schema\":1", "\"schema\":1,\"extra\":null"),
        CLI_WINDOWS.replace("\"age_seconds\":null,", ""),
        CLI_WINDOWS.replace("\"pool\":\"claude\"", "\"pool\":\"\""),
        CLI_WINDOWS.replace("\"agent\":\"claude-code\"", "\"agent\":\"\""),
        CLI_WINDOWS.replace("\"model\":\"unknown\",\"state\":\"read\"", "\"model\":\"unknown\",\"state\":\"bad\""),
        CLI_WINDOWS.replace("\"model\":\"unknown\",\"state\":\"read\"", "\"model\":\"unknown\",\"state\":\"absent\""),
        CLI_WINDOWS.replace("1.25", "null"),
        CLI_WINDOWS.replace("1.25", "-0"),
        CLI_WINDOWS.replace("1.25", "1e0"),
        CLI_WINDOWS.replace("1.25", "01"),
        CLI_WINDOWS.replace("1.25", "101"),
        CLI_WINDOWS.replace("1.25", "\"1.25\""),
        CLI_WINDOWS.replace("1.25,\"resets_at\":null", "1.25,\"resets_at\":\"bad-date\""),
        CLI_WINDOWS.replace("1.25", r#"1.25,"used_percen\u0074":1"#),
        CLI_WINDOWS.replace(
            r#"{"window":"week","model":"unknown","state":"read","used_percent":1.25,"resets_at":null}"#,
            r#"["week","unknown","read",1,null]"#,
        ),
        CLI_WINDOWS.replace("\"window\":\"week\",\"model\":\"unknown\"", "\"window\":\"five_hour\",\"model\":null"),
    ] {
        assert!(decode_cli_windows_json(text.as_bytes()).is_err(), "{text}");
    }
    let mut duplicate = snapshot.clone();
    let windows = &mut duplicate.pools[0].windows;
    windows.push(windows[0].clone());
    assert_eq!(
        encode_persisted_windows_json(&duplicate),
        Err(SnapshotDefect::Malformed)
    );
    assert_eq!(
        decode_persisted_windows_json(&compact_json(&duplicate).expect("serialize fixture")),
        Err(SnapshotDefect::Malformed)
    );
    let text = std::str::from_utf8(&persisted).expect("serialized UTF-8");
    for text in [
        "[1,0,[]]".to_owned(),
        text.replace("\"schema\":1", "\"schema\":8"),
        text.replace("\"schema\":1", "\"schema\":1,\"schema\":1"),
        text.replace("\"resets_at\":null", "\"resets_at\":null,\"extra\":0"),
        text.replace(",\"resets_at\":null", ""),
        text.replace("\"used_bp\":1200", "\"used_bp\":1200,\"used_bp\":1200"),
        text.replace(r#"{"period":"five_hour","scope":"all","state":"read","used_bp":1200,"resets_at":null}"#,
            r#"["five_hour","all","read",1200,null]"#),
    ] {
        assert!(decode_persisted_windows_json(text.as_bytes()).is_err(), "{text}");
    }
    let mut exact = persisted;
    exact.resize(MAX_SNAPSHOT_BYTES, b' ');
    assert_eq!(decode_persisted_windows_json(&exact), Ok(snapshot));
    assert_eq!(
        decode_cli_windows_json(CLI_WINDOWS.as_bytes()),
        decode_cli_windows_json(&{
            let mut bytes = CLI_WINDOWS.as_bytes().to_vec();
            bytes.resize(MAX_SNAPSHOT_BYTES, b' ');
            bytes
        })
    );
    exact.push(b' ');
    assert_eq!(
        decode_persisted_windows_json(&exact),
        Err(SnapshotDefect::TooLarge)
    );
    assert_eq!(
        decode_cli_windows_json(&exact),
        Err(SnapshotDefect::TooLarge)
    );
}

fn test_calibration_bucket(agent: &str, touched: u64) -> CalibrationBucket {
    CalibrationBucket {
        key: BucketKey {
            slot: AccountSlot::default_for_agent(agent),
            period: BucketPeriod::FiveHour,
            scope: BucketScope::All,
        },
        last_touched_at: touched,
        sampler: BucketSampler::new(),
        shadow: ShadowTelemetry::new(),
        published_weight_micros: None,
    }
}

fn test_history_reading(obs_time: u64, used_bp: u32) -> BucketReading {
    BucketReading {
        obs_time,
        received_at: obs_time,
        as_of_present: false,
        used_bp,
        resets_at: Some(50_000),
        epoch: 0,
    }
}

fn test_ratio(from: u64, to: u64) -> RatioPair {
    RatioPair {
        from,
        to,
        moved_5h_bp: 2_000,
        moved_week_bp: 100,
        ratio_millis: 20_000,
    }
}

fn assert_bad_calibration(document: &CalibrationDocument, defect: SnapshotDefect) {
    assert_eq!(encode_calibration_json(document), Err(defect));
    let forced = compact_json(document).expect("serialize unchecked history for decoder");
    assert_eq!(decode_calibration_json(&forced), Err(defect));
}

fn strict_calibration_codec_cases() {
    let mut valid = CalibrationDocument::default();
    let mut bucket = test_calibration_bucket("claude-code", 400);
    let anchor = test_history_reading(300, 4_000);
    bucket.sampler.anchor = Some(anchor);
    bucket.sampler.readings = [anchor, test_history_reading(400, 4_100)].into();
    valid.buckets.push(bucket);
    valid.ratio_pairs.push(AccountRatioPairs {
        slot: AccountSlot::default_for_agent("claude-code"),
        pairs: [test_ratio(100, 200), test_ratio(200, 250)].into(),
    });
    let bytes = encode_calibration_json(&valid).expect("valid calibration history");
    assert_eq!(decode_calibration_json(&bytes), Ok(valid.clone()));
    let text = std::str::from_utf8(&bytes).expect("serialized UTF-8");
    for bad in [
        format!(r#"[1,1,"{}",[],[],0]"#, valid.pools_fingerprint_sha256),
        text.replace(
            "\"omitted_buckets\":0",
            "\"omitted_buckets\":0,\"omitted_buckets\":0",
        ),
        text.replace(",\"published_weight_micros\":null", ""),
        text.replace(
            "\"account_key_sha256\":null",
            "\"account_key_sha256\":null,\"extra\":0",
        ),
        text.replace(
            "\"slot\":{\"agent\":\"claude-code\",\"account_key_sha256\":null}",
            "\"slot\":[\"claude-code\",null]",
        ),
        text.replace(
            r#"{"from":100,"to":200,"moved_5h_bp":2000,"moved_week_bp":100,"ratio_millis":20000}"#,
            "[100,200,2000,100,20000]",
        ),
        text.replace("\"anchor\":{", "\"anchor\":{\"used_bp\":4000,"),
        text.replace("\"used_bp\":4100,\"resets_at\":50000", "\"used_bp\":4100"),
    ] {
        assert!(decode_calibration_json(bad.as_bytes()).is_err(), "{bad}");
    }

    let mut bad = valid.clone();
    bad.schema = 2;
    assert_bad_calibration(&bad, SnapshotDefect::UnsupportedSchema { found: 2 });
    bad.schema = SNAPSHOT_SCHEMA;
    bad.calc_version = 2;
    assert_bad_calibration(&bad, SnapshotDefect::UnsupportedCalculation { found: 2 });

    let mut bad = valid.clone();
    bad.buckets[0].sampler.readings[1].used_bp = 1_000;
    assert_bad_calibration(&bad, SnapshotDefect::Malformed);
    // Check the reading-ring invariant independently of anchor validation.
    bad.buckets[0].sampler.anchor = None;
    assert_bad_calibration(&bad, SnapshotDefect::Malformed);

    let mut bad = valid.clone();
    bad.ratio_pairs[0].pairs[1].from = 150;
    assert_bad_calibration(&bad, SnapshotDefect::Malformed);
    bad.ratio_pairs[0].pairs[1].from = 200;
    bad.ratio_pairs[0].pairs[1].ratio_millis = 19_999;
    assert_bad_calibration(&bad, SnapshotDefect::Malformed);
    let mut bad = valid.clone();
    bad.ratio_pairs.push(valid.ratio_pairs[0].clone());
    assert_bad_calibration(&bad, SnapshotDefect::Malformed);
    let mut bad = valid.clone();
    bad.buckets.push(valid.buckets[0].clone());
    assert_bad_calibration(&bad, SnapshotDefect::Malformed);
    bad.buckets.pop();
    bad.buckets[0].key.period = BucketPeriod::Month;
    bad.buckets[0].key.scope = BucketScope::Budget;
    assert_bad_calibration(&bad, SnapshotDefect::Malformed);

    let mut bad = valid.clone();
    for i in 1..MAX_CALIBRATION_ACCOUNTS {
        bad.ratio_pairs.push(AccountRatioPairs {
            slot: AccountSlot::default_for_agent(&format!("extra-{i}")),
            pairs: [test_ratio(100, 200)].into(),
        });
    }
    let encoded = encode_calibration_json(&bad).expect("64 accounts fit");
    assert_eq!(
        decode_calibration_json(&encoded)
            .expect("read 64 accounts")
            .ratio_pairs
            .len(),
        MAX_CALIBRATION_ACCOUNTS
    );
    bad.buckets.push(test_calibration_bucket("codex", 400));
    assert_bad_calibration(&bad, SnapshotDefect::TooManyAccounts);

    let mut a = test_pool("a", None);
    let b = test_pool("b", Some("/profile"));
    let first = pools_fingerprint_sha256(&[a.clone(), b.clone()]);
    assert!(is_sha256(&first));
    assert_eq!(pools_fingerprint_sha256(&[b.clone(), a.clone()]), first);
    a.monthly_spent_micros = Some(0);
    assert_ne!(pools_fingerprint_sha256(&[a, b]), first);
    let mut left = test_pool("a", None);
    left.agent = "bc".to_owned();
    let mut right = test_pool("ab", None);
    right.agent = "c".to_owned();
    assert_ne!(
        pools_fingerprint_sha256(&[left]),
        pools_fingerprint_sha256(&[right])
    );
}

fn calibration_lru_size_boundaries() {
    let mut crowded = CalibrationDocument::default();
    for i in 0..52_u64 {
        for (period, scope) in five_test_window_keys() {
            let mut bucket =
                test_calibration_bucket(if i % 2 == 0 { "claude-code" } else { "codex" }, i % 3);
            bucket.key.slot.account_key_sha256 = Some(format!("{i:064x}"));
            bucket.key.period = period;
            bucket.key.scope = scope;
            crowded.buckets.push(bucket);
        }
    }
    assert_eq!(
        decode_calibration_json(&compact_json(&crowded).expect("unchecked JSON")),
        Err(SnapshotDefect::TooManyBuckets)
    );
    let encoded = encode_calibration_json(&crowded).expect("writer evicts to 256 buckets");
    crowded.buckets.reverse();
    assert_eq!(encode_calibration_json(&crowded), Ok(encoded.clone()));
    let retained = decode_calibration_json(&encoded).expect("bounded history");
    assert_eq!(retained.buckets.len(), MAX_CALIBRATION_BUCKETS);
    assert_eq!(retained.omitted_buckets, 4);
    assert!(retained.buckets.windows(2).all(|pair| {
        pair[0].last_touched_at > pair[1].last_touched_at
            || (pair[0].last_touched_at == pair[1].last_touched_at && pair[0].key < pair[1].key)
    }));
    assert_eq!(retained.buckets[0].last_touched_at, 2);
    assert!(
        crowded
            .buckets
            .iter()
            .filter(|bucket| !retained.buckets.contains(bucket))
            .all(|bucket| {
                let coldest = retained
                    .buckets
                    .last()
                    .expect("at least one retained bucket");
                bucket.last_touched_at < coldest.last_touched_at
                    || (bucket.last_touched_at == coldest.last_touched_at
                        && bucket.key > coldest.key)
            })
    );

    let mut exact = CalibrationDocument {
        omitted_buckets: 1,
        ..CalibrationDocument::default()
    };
    exact.buckets.push(test_calibration_bucket("hot", 20));
    pad_calibration_to_exact_byte_limit(&mut exact);
    let mut over = exact.clone();
    over.omitted_buckets = 0;
    let cold = test_calibration_bucket("cold", 10);
    let cold_len = compact_json(&cold).expect("serialize cold bucket").len();
    over.buckets.insert(0, cold);
    assert_eq!(
        compact_json(&over).expect("oversize JSON").len(),
        MAX_SNAPSHOT_BYTES + cold_len + 1
    );
    let bounded =
        encode_calibration_json(&over).expect("evict exactly one bucket including its comma");
    assert_eq!(bounded.len(), MAX_SNAPSHOT_BYTES);
    assert_eq!(decode_calibration_json(&bounded), Ok(exact));

    for anchor_in_ring in [true, false] {
        let mut exact = CalibrationDocument::default();
        let mut bucket = test_calibration_bucket("hot", 400);
        let anchor = BucketReading {
            epoch: 7,
            ..test_history_reading(300, 4_000)
        };
        bucket.sampler.anchor = Some(anchor);
        if anchor_in_ring {
            bucket.sampler.readings.push_back(anchor);
        }
        exact.buckets.push(bucket);
        pad_calibration_to_exact_byte_limit(&mut exact);
        let mut over = exact.clone();
        over.buckets[0].sampler.readings.push_back(BucketReading {
            epoch: anchor.epoch,
            ..test_history_reading(400, 4_100)
        });
        let unbounded = compact_json(&over).expect("oversize reading history");
        assert_eq!(
            decode_calibration_json(&unbounded),
            Err(SnapshotDefect::TooLarge)
        );
        let bounded = encode_calibration_json(&over).expect("trim the newest non-anchor reading");
        assert_eq!(bounded.len(), MAX_SNAPSHOT_BYTES);
        let mut restored = decode_calibration_json(&bounded).expect("trimmed sampler is valid");
        assert_eq!(restored, exact);

        let bucket = &mut restored.buckets[0];
        bucket.sampler.ingest_reading(
            &bucket.key,
            ReadingInput {
                obs_time: 500,
                received_at: 500,
                as_of_present: false,
                used_bp: 4_200,
                resets_at: anchor.resets_at,
            },
            &LedgerView::default(),
            500,
        );
        assert_eq!(
            bucket.sampler.readings.back().map(|r| r.epoch),
            Some(anchor.epoch)
        );
    }
}

fn pad_calibration_to_exact_byte_limit(document: &mut CalibrationDocument) {
    let len = compact_json(document)
        .expect("measure compact fixture")
        .len();
    let agent = &mut document.buckets[0].key.slot.agent;
    // Include escaped and multibyte data in the exact byte measurement.
    agent.push_str("é\n");
    agent.push_str(&"x".repeat(MAX_SNAPSHOT_BYTES - len - "é\\n".len()));
    assert_eq!(
        compact_json(document).expect("exact-size fixture").len(),
        MAX_SNAPSHOT_BYTES
    );
}

fn poll_filters_aliases_and_keeps_only_accepted_readings() {
    let now = 1_000;
    let pools = [
        test_pool("fresh", None),
        test_pool("alias", None),
        test_pool("other", Some("/other")),
    ];
    let unknown = test_pool("unconfigured", None);
    let keys = |used| [(BucketPeriod::FiveHour, BucketScope::All, used)];
    let reply = poll_reply(&pools[0], now - 10, &keys(4_000));
    let mut future = poll_reply(&pools[1], now + 301, &keys(8_000));
    future.received_at = Some(now);
    let unknown = poll_reply(&unknown, now, &keys(9_000));
    let mut wrong_account = poll_reply(&pools[2], now, &keys(7_000));
    wrong_account.account = Some(AccountKind::Default);
    let capture = capture_at(
        now,
        vec![future.clone(), unknown, reply.clone(), wrong_account],
    );
    let ledger = LedgerView::default();
    let mut calibrator = Calibrator::new();
    let outcome = calibrator.ingest_poll(&capture, &ledger, &pools, now);
    assert_eq!(outcome.calibration.buckets.len(), 1);
    assert_eq!(outcome.calibration.buckets[0].last_touched_at, now);
    assert_eq!(
        outcome.standings[0].buckets[0].reading.map(|r| r.used_bp),
        Some(4_000)
    );
    assert_eq!(outcome.standings[1].buckets, outcome.standings[0].buckets);
    assert_eq!(outcome.standings[2].buckets[0].reading, None);
    assert_ne!(outcome.standings[2].slot, outcome.standings[0].slot);

    // The rejected alias also loses when received_at makes its date valid
    // against receipt but still too far ahead of the poll time.
    future.received_at = Some(now + 1);
    let reversed = capture_at(now, vec![reply, future]);
    let replay = Calibrator::new().ingest_poll(&reversed, &ledger, &pools, now);
    assert_eq!(replay.standings, outcome.standings);

    let next = now + 20;
    let mut receipt_only = poll_reply(&pools[0], now - 10, &keys(6_000));
    receipt_only.received_at = Some(next);
    let repeat =
        calibrator.ingest_poll(&capture_at(next, vec![receipt_only]), &ledger, &pools, next);
    assert_eq!(repeat.standings, outcome.standings);
    assert_eq!(repeat.calibration, outcome.calibration);

    // A newer reading reaches the sampler, but its falling meter would
    // overflow the persisted epoch. Neither reading nor LRU touch advances.
    let mut restored = outcome.calibration;
    let sampler = &mut restored.buckets[0].sampler;
    sampler.readings[0].epoch = u64::MAX;
    sampler.anchor = sampler.readings.back().copied();
    let mut calibrator = Calibrator::from_document(restored.clone()).expect("valid maximal epoch");
    let newer = poll_reply(&pools[0], next, &keys(1_000));
    let rejected = calibrator.ingest_poll(&capture_at(next, vec![newer]), &ledger, &pools, next);
    assert_eq!(rejected.calibration, restored);
    assert_eq!(
        rejected.standings[0].buckets[0].reading.map(|r| r.used_bp),
        Some(4_000)
    );
}

fn poll_t3_pairs_are_unsaturated_and_nonoverlapping() {
    let pool = test_pool("one", None);
    let pools = std::slice::from_ref(&pool);
    let ledger = LedgerView::default();
    let reply = |at, five, week| {
        capture_at(
            at,
            vec![poll_reply(
                &pool,
                at,
                &[
                    (BucketPeriod::FiveHour, BucketScope::All, five),
                    (BucketPeriod::Week, BucketScope::All, week),
                ],
            )],
        )
    };
    let mut calibrator = Calibrator::new();
    calibrator.ingest_poll(&reply(100, 3_000, 9_000), &ledger, pools, 100);
    let saturated = calibrator.ingest_poll(&reply(200, 4_000, BP_SCALE), &ledger, pools, 200);
    assert!(saturated.calibration.ratio_pairs.is_empty());
    assert_eq!(
        saturated.standings[0].buckets[1].reading.map(|r| r.used_bp),
        Some(BP_SCALE)
    );

    let mut calibrator = Calibrator::new();
    calibrator.ingest_poll(&reply(150, 2_000, 1_000), &ledger, pools, 150);
    let control = calibrator.ingest_poll(&reply(250, 4_000, 1_100), &ledger, pools, 250);
    assert_eq!(
        control.calibration.ratio_pairs[0].pairs,
        [test_ratio(150, 250)]
    );
    let mut old = CalibrationDocument::new(pools);
    old.ratio_pairs.push(AccountRatioPairs {
        slot: pool.account_slot(),
        pairs: [test_ratio(100, 200)].into(),
    });
    let mut calibrator = Calibrator::from_document(old).expect("valid previous pair");
    calibrator.ingest_poll(&reply(150, 2_000, 1_000), &ledger, pools, 150);
    let overlap = calibrator.ingest_poll(&reply(250, 4_000, 1_100), &ledger, pools, 250);
    assert_eq!(
        overlap.calibration.ratio_pairs[0].pairs,
        [test_ratio(100, 200)]
    );
    let disjoint = calibrator.ingest_poll(&reply(350, 6_000, 1_200), &ledger, pools, 350);
    assert_eq!(
        disjoint.calibration.ratio_pairs[0].pairs,
        [test_ratio(100, 200), test_ratio(250, 350)]
    );
    let abutting = calibrator.ingest_poll(&reply(450, 8_000, 1_300), &ledger, pools, 450);
    assert_eq!(
        abutting.calibration.ratio_pairs[0].pairs.back(),
        Some(&test_ratio(350, 450))
    );
}

fn five_test_window_keys() -> [(BucketPeriod, BucketScope); 5] {
    [
        (BucketPeriod::FiveHour, BucketScope::All),
        (BucketPeriod::Week, BucketScope::All),
        (BucketPeriod::Week, BucketScope::Model(ModelScope::Opus)),
        (BucketPeriod::Week, BucketScope::Model(ModelScope::Sonnet)),
        (BucketPeriod::Week, BucketScope::Model(ModelScope::Fable)),
    ]
}

fn poll_standings_keep_readings_of_evicted_buckets() {
    let pools: Vec<_> = (0..52)
        .map(|i| test_pool(&format!("p-{i}"), Some(&format!("/profile-{i}"))))
        .collect();
    let replies: Vec<_> = pools
        .iter()
        .zip(100..)
        .map(|(pool, used_bp)| {
            let windows = five_test_window_keys().map(|(period, scope)| (period, scope, used_bp));
            poll_reply(pool, 1_000, &windows)
        })
        .collect();
    let outcome = Calibrator::new().ingest_poll(
        &capture_at(1_000, replies),
        &LedgerView::default(),
        &pools,
        1_000,
    );
    assert_eq!(outcome.calibration.buckets.len(), MAX_CALIBRATION_BUCKETS);
    assert_eq!(outcome.calibration.omitted_buckets, 4);
    assert_eq!(outcome.standings.len(), pools.len());
    for ((pool, standing), used_bp) in pools.iter().zip(&outcome.standings).zip(100..) {
        assert_eq!(&standing.pool, pool);
        assert_eq!(standing.buckets.len(), 5);
        for bucket in &standing.buckets {
            assert_eq!(
                bucket.reading.map(|r| r.used_bp),
                Some(used_bp),
                "{} {:?} {:?}",
                pool.name,
                bucket.period,
                bucket.scope
            );
        }
    }
    let encoded =
        encode_calibration_json(&outcome.calibration).expect("persist bounded poll state");
    assert_eq!(decode_calibration_json(&encoded), Ok(outcome.calibration));
}
