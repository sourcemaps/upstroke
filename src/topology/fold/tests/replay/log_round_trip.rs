use super::*;

pub(super) fn run_a_committed_line_that_is_not_an_event_is_a_rewritten_log() {
    let first = serde_json::to_string(&run_started_event()).expect("serialize");
    let second = serde_json::to_string(&raised("q-park-Ünicode", ZETA)).expect("serialize");

    let whole = format!("{first}\n{second}\n");
    assert_eq!(
        TopologyFold::parse_log(whole.as_bytes())
            .expect("a whole log parses")
            .len(),
        2
    );

    let torn = format!("{first}\n{second}");
    let parsed = TopologyFold::parse_log(torn.as_bytes()).expect("a torn tail is not an error");
    assert_eq!(parsed.len(), 1, "an uncommitted line is not an event");

    for position in 0..3 {
        let mut lines = [first.clone(), second.clone(), second.clone()];
        lines[position] = "{\"event\":\"not_a_kind\"}".to_owned();
        let log = lines.join("\n") + "\n";
        let error = TopologyFold::parse_log(log.as_bytes())
            .expect_err("a committed invalid line is refused");
        let FoldError::RewrittenLog { line, .. } = error else {
            panic!("a rewritten log must be refused as one");
        };
        assert_eq!(line, position + 1, "the refusal names the line it refused");
    }

    let mut bytes = format!("{first}\n").into_bytes();
    bytes.extend_from_slice(&[0xff, 0xfe, b'\n']);
    assert!(matches!(
        TopologyFold::parse_log(&bytes),
        Err(FoldError::RewrittenLog { line: 2, .. })
    ));

    for (label, blank) in [
        ("empty", ""),
        ("spaces", "   "),
        ("tab", "\t"),
        ("unicode space", "\u{00a0}"),
    ] {
        for position in 0..3 {
            let mut lines = [first.clone(), second.clone(), second.clone()];
            lines[position] = blank.to_owned();
            let log = lines.join("\n") + "\n";
            let Err(error) = TopologyFold::parse_log(log.as_bytes()) else {
                panic!("a committed {label} line at {position} was skipped");
            };
            let FoldError::RewrittenLog { line, .. } = error else {
                panic!("a committed {label} line at {position} was not a rewritten log");
            };
            assert_eq!(
                line,
                position + 1,
                "the refusal names the {label} line it refused"
            );
        }
    }
}

pub(super) fn run_live_and_replay_reach_the_same_state_over_a_long_trace() {
    for trace in [long_trace(), settled_trace(), finished_trace()] {
        let mut live = TopologyFold::new(inputs());
        for event in &trace {
            apply(&mut live, event);
        }
        let parsed = TopologyFold::parse_log(&wire(&trace)).expect("the log parses");
        assert_eq!(parsed, trace, "every event survives the round trip");
        let replayed = TopologyFold::replay(inputs(), &parsed).expect("the log replays");

        assert_eq!(
            live.state(),
            replayed.state(),
            "a live fold and a replay of what it appended have to be one state"
        );
        assert_eq!(live.derived_outcome(), replayed.derived_outcome());
    }
}
