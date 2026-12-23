---
id: PR800-WINDOWS-EMPTY-AGENT
severity: P2
disposition: deferred
category: compatibility
pr: 800
reviewed_sha: 9b69f23c5b757772acc66e627d072d78ce4c6897
location: src/tracker/windows.rs:444
provenance: pre_existing
first_bad: 3bf433da9ff34406c41c9b13f1c3f3d37c5d11e7
guard: the next change to the writer of `upstroke capacity --windows` or to its reader
---

## Failure sequence

A pool whose `agent` is empty makes the whole document of `upstroke capacity --windows` unreadable.

    the pools file sets up a working subscription pool, and a credits pool with `agent = ""`
    -> the settings load, because only a missing `agent` is refused (src/config/read.rs:155); an
       agent this version does not know is a warning
    -> the writer lists every pool, and gives the credits pool a `not-asked` entry with the empty
       agent (src/tracker/windows.rs:444)
    -> `validate_windows_snapshot` refuses an empty agent (src/capacity/calibrate.rs:2759) before it
       looks at the entry's state
    -> the whole document is refused as malformed, and the working pool's readings are lost with it

**No command is hit yet.** Nothing outside the tests reads such a document back until a command
calls the overview.

This test fails when it is added at the end of the tests in `src/tracker/windows/claude.rs`:

```rust
#[test]
fn a_saved_document_with_a_pool_whose_agent_is_empty_is_read_back() {
    let tree = crate::workspace_manager::fixture::scratch("empty-agent");
    let path = tree.path().join("pools.toml");
    let text = "[pools.odd]\nkind = \"credits\"\nagent = \"\"\n";
    crate::workspace_manager::fixture::write_file(&path, text.as_bytes());
    let mut warnings = Vec::new();
    let settings =
        crate::config::load_for_report(None, tree.path(), Some(path.as_path()), &mut warnings);
    let settings = settings.expect("the settings load");
    let odd = &settings.pools[0];
    let document = crate::tracker::windows::Document {
        asked_at: 1_796_214_048,
        pools: vec![crate::tracker::windows::PoolReading {
            pool: odd.name.clone(),
            agent: odd.agent.clone(),
            account: None,
            state: crate::tracker::windows::PoolState::NotAsked(
                crate::tracker::windows::Reason::NotASubscriptionPool,
            ),
        }],
    };
    let text = document.render_json().expect("the document renders");
    assert!(crate::capacity::calibrate::decode_cli_windows_json(text.as_bytes()).is_ok());
}
```

## What the change that takes this up should do

- Make a document that `upstroke capacity --windows` writes one that its reader accepts, whatever
  pools file loads. If the change refuses an empty `agent` when it reads the pools file, the test
  above can no longer load its settings, and a test of that refusal takes its place.
- Keep the reader's refusal of an empty agent.
