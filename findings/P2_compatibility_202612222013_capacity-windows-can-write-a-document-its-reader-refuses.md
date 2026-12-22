---
id: PR800-WINDOWS-ROUNDTRIP
severity: P2
disposition: deferred
category: compatibility
pr: 800
reviewed_sha: 6411838bb357935545ac2b49bec9716c8a68b131
location: src/tracker/windows/claude.rs:190
provenance: pre_existing
first_bad: 3bf433da9ff34406c41c9b13f1c3f3d37c5d11e7
guard: the next change to the writer of `upstroke capacity --windows` or to its reader
---

## Failure sequence

`upstroke capacity --windows` can write a document that Upstroke's own reader refuses.

    the Claude CLI's answer lists two model windows whose names are the same known model, for
    example "Opus" and "Claude Opus", or "Opus" twice
    -> the writer copies the listed windows one by one (src/tracker/windows/claude.rs:190), and
       `model_named` (:248) turns both names into `opus`, so the pool's entry holds two week
       windows for `opus`
    -> `decode_cli_windows_json` reads the document (src/capacity/calibrate.rs:2587), and
       `validate_windows_snapshot` refuses a second window with the same period and scope (:2786)
    -> the whole document is refused as malformed, with every other window and every other pool in
       it

The writer's own test `sixteen_model_windows_are_listed_and_a_seventeenth_marks_the_list_truncated`
expects sixteen `fable` windows in one list, so the writer means to keep repeated names. The reader
means to refuse them.

**The case is narrow.** Of repeated names, only a known one is refused. `model_named` knows four bare
names (Opus, Sonnet, Haiku and Fable), with or without "Claude " in front. Every other name,
"Opus 4" and "Opus 5" among them, is written as `unknown`, and the reader skips each `unknown`
window (src/capacity/calibrate.rs:2698) before it looks for repeated ones. The CLI answers kept in
the writer's tests list no known name twice.

**No command is hit yet.** At `39675bf3` nothing outside the tests calls `decode_cli_windows_json`.
#800 adds the first caller, `read_windows_file` in `src/overview/allowance.rs`, and no command calls
that yet. When one does, such a document ends it with "the saved windows file isn't a document this
version can use". Design section 29 says so.

Three tests, added at the end of the tests in `src/tracker/windows/claude.rs`, take the cases one by
one. The first two pass and the third fails:

```rust
/// Saves an answer that lists these two model windows, as `capacity --windows` prints it, and
/// reads the text back with the capacity engine's own reader.
fn read_back_with_models(names: [&str; 2]) -> bool {
    let rows = names.map(|name| {
        format!(r#"{{"display_name":"{name}","utilization":12,"resets_at":null}}"#)
    });
    // The time `judged_with` gives the answer.
    let received_at = 1_796_214_048;
    let judged = judged_with("model_scoped", &format!("[{}]", rows.join(",")));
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
fn a_saved_answer_with_two_models_it_does_not_know_is_read_back() {
    assert!(read_back_with_models(["Mystery 8", "Mystery 9"]));
}

#[test]
fn a_saved_answer_with_two_versions_of_one_model_is_read_back() {
    assert!(read_back_with_models(["Opus 4", "Opus 5"]));
}

#[test]
fn a_saved_answer_with_one_known_model_name_twice_is_read_back() {
    assert!(read_back_with_models(["Opus", "Claude Opus"]));
}
```

## What the change that takes this up should do

- Make a document that `upstroke capacity --windows` writes one that its reader accepts, whatever
  names the CLI's answer lists. The third test above passes then, and the first two still pass.
- Keep the reader's refusal of a repeated window, and keep the `unknown` windows in the document.
- One way is to write one window for each known name: if any of its windows is unreadable, the
  unreadable one, and otherwise the whole window with the higher use. The writer's test that expects
  sixteen `fable` windows changes with it.
