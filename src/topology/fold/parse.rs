use super::*;
use crate::topology::events::strict;

impl TopologyFold {
    pub fn parse_log(bytes: &[u8]) -> Result<Vec<TopologyEvent>, FoldError> {
        let mut events = Vec::new();
        for (position, chunk) in bytes.split_inclusive(|byte| *byte == b'\n').enumerate() {
            let Some(committed) = chunk.strip_suffix(b"\n") else {
                break;
            };
            let line = position + 1;
            let text = std::str::from_utf8(committed).map_err(|error| FoldError::RewrittenLog {
                line,
                detail: error.to_string(),
            })?;
            let event = strict::line(text).map_err(|error| FoldError::RewrittenLog {
                line,
                detail: error.to_string(),
            })?;
            events.push(event);
        }
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::topology::events::DeferWaitElapsed4;

    fn event(round: u32) -> TopologyEvent {
        TopologyEvent {
            ts: "2026-09-06T00:00:00Z".to_owned(),
            body: TopologyEventBody::DeferWaitElapsed {
                data: DeferWaitElapsed4 {
                    waited_ms: 1,
                    round,
                },
            },
        }
    }

    fn committed(round: u32) -> Vec<u8> {
        let mut line = serde_json::to_string(&event(round)).expect("an event serializes");
        line.push('\n');
        line.into_bytes()
    }

    fn refused(bytes: &[u8]) -> usize {
        match TopologyFold::parse_log(bytes) {
            Err(FoldError::RewrittenLog { line, .. }) => line,
            other => panic!("a rewritten log must be refused as one, and this answered {other:?}"),
        }
    }

    #[test]
    fn a_write_interrupted_inside_a_character_is_a_torn_tail_and_not_a_rewritten_log() {
        let (lead, rest) = "é"
            .as_bytes()
            .split_first()
            .expect("a two-byte character has a lead byte");
        assert_eq!(rest.len(), 1, "the tail is half of one character");

        let mut log = committed(1);
        log.push(*lead);

        assert_eq!(
            TopologyFold::parse_log(&log),
            Ok(vec![event(1)]),
            "the committed line is the whole of the log, and the half character is dropped"
        );
    }

    #[test]
    fn a_log_that_has_not_reached_a_commit_marker_holds_no_committed_line() {
        assert_eq!(
            TopologyFold::parse_log(b""),
            Ok(Vec::new()),
            "an empty log holds no event"
        );

        let mut unterminated = committed(1);
        assert_eq!(
            unterminated.pop(),
            Some(b'\n'),
            "the fixture ends at a commit marker before the marker is removed"
        );
        assert_eq!(
            TopologyFold::parse_log(&unterminated),
            Ok(Vec::new()),
            "an interrupted first line is a torn tail, not an event"
        );
    }

    #[test]
    fn the_refusal_names_the_first_committed_line_that_is_not_an_event() {
        let not_an_event = b"{\"event\":\"not_a_kind\"}\n";
        let not_utf8 = [0xff, b'\n'];

        let mut json_first = Vec::new();
        json_first.extend_from_slice(not_an_event);
        json_first.extend_from_slice(&committed(2));
        json_first.extend_from_slice(&not_utf8);
        assert_eq!(
            refused(&json_first),
            1,
            "a line that is not an event is named ahead of a later line that is not UTF-8"
        );

        let mut utf8_first = Vec::new();
        utf8_first.extend_from_slice(&not_utf8);
        utf8_first.extend_from_slice(&committed(2));
        utf8_first.extend_from_slice(not_an_event);
        assert_eq!(
            refused(&utf8_first),
            1,
            "a line that is not UTF-8 is named ahead of a later line that is not an event"
        );

        let mut third = committed(1);
        third.extend_from_slice(&committed(2));
        third.extend_from_slice(&not_utf8);
        assert_eq!(
            refused(&third),
            3,
            "the line a refusal names is the line the bytes are on"
        );
    }

    #[test]
    fn the_refusal_of_a_rewritten_value_names_its_line_and_place_and_never_the_value() {
        const MARKER: &str = "UNIQUE_ZEBRA_VALUE_460";
        let review = |review: &str| {
            format!(
                concat!(
                    r#"{{"ts":"2026-09-06T00:00:00Z","event":"attempt_finished","data":{{"#,
                    r#""key":0,"generation":0,"attempt":1,"record":{{"attempt":1,"tier":"mid","#,
                    r#""model":"m","pool":null,"resumed":false,"duration_ms":1,"cost_usd":null,"#,
                    r#""reviews":[{}],"session_id":null,"usage":null,"failure":null}},"#,
                    r#""settlement":{{"settlement":"closed","transition":{{"transition":"retry"}},"#,
                    r#""lease":"predicted_released"}}}}}}"#,
                ),
                review
            )
        };
        let as_written = review(&format!(
            concat!(
                r#"{{"pass":"{}","agent":"a","model":"m","adapter":null,"#,
                r#""preflight_cli_version":null,"effort":null,"pool":null,"#,
                r#""cost_usd":null,"outcome":"passed"}}"#,
            ),
            MARKER
        ));
        let as_a_list = review(&format!(
            r#"["{MARKER}","a","m",null,null,null,null,null,"passed"]"#
        ));
        assert_eq!(
            serde_json::from_str::<TopologyEvent>(&as_a_list).expect("serde reads the list"),
            serde_json::from_str::<TopologyEvent>(&as_written).expect("serde reads the object"),
            "both texts are the same event to serde"
        );

        let mut log = committed(1);
        log.extend_from_slice(&committed(2));
        let prefix = log.clone();
        log.extend_from_slice(as_written.as_bytes());
        log.push(b'\n');
        assert_eq!(
            TopologyFold::parse_log(&log).map(|events| events.len()),
            Ok(3),
            "the line as the writer gives it reads"
        );

        let mut log = prefix;
        log.extend_from_slice(as_a_list.as_bytes());
        log.push(b'\n');
        assert_eq!(
            TopologyFold::parse_log(&log),
            Err(FoldError::RewrittenLog {
                line: 3,
                detail: "`data.record.reviews[0]` is not in the form this program writes"
                    .to_owned(),
            }),
            "the refusal gives the line and the place, and not {MARKER}"
        );
    }
}
