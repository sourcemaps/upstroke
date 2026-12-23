---
id: PR800-WINDOWS-PERCENT-ROUNDTRIP
severity: P2
disposition: deferred
category: compatibility
pr: 800
reviewed_sha: 9b69f23c5b757772acc66e627d072d78ce4c6897
location: src/tracker/windows/claude.rs:221
provenance: pre_existing
first_bad: 3bf433da9ff34406c41c9b13f1c3f3d37c5d11e7
guard: the next change to the writer of `upstroke capacity --windows` or to its reader
---

## Failure sequence

`upstroke capacity --windows` can write a percentage that Upstroke's own reader refuses.

    the Claude CLI's answer gives a window a `utilization` of 0.00000001, or of -0.0
    -> `judge_window` (src/tracker/windows/claude.rs:221) takes it, because it lies in 0 to 100, and
       keeps the number as it is
    -> the document holds `1e-8`, or `-0.0`
    -> `parse_percent_to_bp` (src/capacity/calibrate.rs:2553) takes digits and one decimal point
       only, so it refuses the exponent and the sign
    -> `decode_cli_windows_json` refuses the whole document as malformed, with every other window
       and every other pool in it

The reader means to refuse both: its tests list a signed zero and an exponent
(src/capacity/calibrate.rs:6072).

**The case is narrow.** The CLI answers kept in the writer's tests hold neither value.

**No command is hit yet.** Nothing outside the tests reads such a document back until a command
calls the overview.

Two tests, added at the end of the tests in `src/tracker/windows/claude.rs`, fail:

```rust
/// Saves an answer whose five-hour window has this utilization, as `capacity --windows` prints it,
/// and reads the text back with the capacity engine's own reader.
fn read_back_with_utilization(utilization: &str) -> bool {
    let window = format!(r#"{{"utilization":{utilization},"resets_at":null}}"#);
    // The time `judged_with` gives the answer.
    let received_at = 1_796_214_048;
    let judged = judged_with("five_hour", &window);
    let reading = crate::tracker::windows::Reading {
        received_at,
        as_of: Some(judged.as_of),
        windows: judged.windows,
        model_windows: judged.model_windows,
    };
    let document = crate::tracker::windows::Document {
        asked_at: received_at,
        pools: vec![crate::tracker::windows::PoolReading {
            pool: "home".to_owned(),
            agent: "claude-code".to_owned(),
            account: Some(crate::tracker::windows::Account::Default),
            state: crate::tracker::windows::PoolState::Read(reading),
        }],
    };
    let text = document.render_json().expect("the document renders");
    crate::capacity::calibrate::decode_cli_windows_json(text.as_bytes()).is_ok()
}

#[test]
fn a_saved_answer_with_a_very_small_share_is_read_back() {
    assert!(read_back_with_utilization("12.5"));
    assert!(read_back_with_utilization("0.00000001"));
}

#[test]
fn a_saved_answer_with_a_share_of_negative_zero_is_read_back() {
    assert!(read_back_with_utilization("12.5"));
    assert!(read_back_with_utilization("-0.0"));
}
```

## What the change that takes this up should do

- Make a document that `upstroke capacity --windows` writes one that its reader accepts, whatever
  share between 0 and 100 the CLI's answer gives. Both tests above pass then.
- Keep the reader's refusal of a sign and of an exponent.
- One way is to write a share that rounds to 0.00% as 0.
