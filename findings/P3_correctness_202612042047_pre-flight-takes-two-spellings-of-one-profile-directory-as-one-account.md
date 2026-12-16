---
id: MASTER-PREFLIGHT-ACCOUNT-OF-AGENT-TWO-SPELLINGS
severity: P3
disposition: deferred
category: correctness
pr: 475
reviewed_sha: d62550f1f7779ac683594f003b1b9d931f1d82bc
location: src/engine/topology/preflight.rs:72
provenance: pre_existing
first_bad:
guard: a pre-flight test where two pools name two spellings of one profile directory, asserting that both are listed and each spelling's sign-in is discovered, or that the merge into one account is stated and limited to platforms where it holds
---

# Pre-flight takes two spellings of one profile directory as one account

## Failure sequence

1. Two pools of one agent name one profile directory in two spellings, such as `/p/a` and `/p/a/`.
2. `Account::of_agent` (`src/engine/topology/preflight.rs:68-92`) takes each pool's profile text as
   a `Path` (`:71`) and skips a pool when an account already listed has an equal profile (`:72`);
   the account keeps the first pool's spelling (`:78-82`).
3. For Claude Code, the only agent in `SIGN_IN_CHECKED` (`:39`, `:355`), `refuse_signed_out`
   (`:348`) runs the agent's sign-in discovery once per listed account (`:358`,
   `:367`), under that account's profile through `UnderPool` (`:447`), which hands it on with
   `with_credential_profile` (`:457`; `src/runner/contract.rs:159-164`). The skipped pool has no
   discovery of its own.
4. A Claude Code worker started for a pool gets its own pool's profile text as `CLAUDE_CONFIG_DIR`,
   byte for byte (`src/runner/host/environment.rs:398-405`, `profile.as_os_str()`; the variable
   name, `src/runner/host.rs:45-46`; called from `child_environment`,
   `src/runner/host.rs:286-295`).
5. *Inferred, not established:* on macOS the second spelling can be a second keychain entry, signed
   out or under another login, and pre-flight passes a run whose second pool's worker runs so.

## What the code does

- `Path` equality compares components, not text. By the standard library's documented
  `Path::components` normalisation (not run here), a trailing separator, repeated separators and a
  `.` that is not the first component are dropped, so `/p/a`, `/p/a/`, `/p//a` and `/p/./a` are one
  account at `:72`; `..` is not resolved, so `/p/b/../a` stays a second account.
- The account cap counts listed accounts only (`MAX_ACCOUNTS_PER_AGENT`, `:41`; checked at
  `:75-77`).
- The same list is used at a run's creation (`src/engine/topology/create.rs:694-696`) and at a
  resume's pre-flight (`:222-231`).
- `refuse_unusable_profiles` (`:244`) checks that each profile is absolute (`:272`) and an existing
  directory (`:283`); it does not canonicalise or compare spellings.

## Where it was seen

Ruling r198, on #475's first round, ordered this note
(`~/selfhost-rulings-20261113/r198-pr475-round1/decision.md:91-93`, point 7, its second bullet);
the note was written on master `a8f97aab`, and every line cited here is the same at `d62550f1`.
Nothing was run. On Linux the merge is right: each spelling reaches one directory and so one
credentials file. On macOS it is *inferred, not established* to be wrong: the note records that
#475's vendor reading shows Claude Code naming its keychain entry from a hash of the raw
`CLAUDE_CONFIG_DIR` text, normalised to NFC only, in 2.1.334 and 2.1.335
(`~/selfhost-capacity-windows-20261202/pr2/work/triage-vendor/qqe-2.1.334.txt`, as cited in
`~/selfhost-capacity-windows-20261202/pr2/evidence/findings-table-r2.md`, row T2).

- Not established: the macOS case. No macOS host, keychain, CLI or test was used. These readings
  are not exhaustive.
- The same question in #475's capacity reader was `CW-02`, which r198 graded P2 and #475 repaired:
  the reader on master tells accounts apart by the directory's text and says so, ending
  "Pre-flight compares paths" (`docs/internals/tracker/windows.md:339-342`). This record is the
  pre-flight half.
- Graded P3 here. r198 gives pre-flight's case no grade and the note leaves it to the findings pull
  request; the wrong case is inferred only, on one platform.

## What the change that takes this up should do

Decide first whether pre-flight tells accounts apart by text, as the capacity reader does (each
spelling then asked and counted against the cap), or keeps comparing paths and says in its notes
that two spellings are one account only where the CLI keeps one credential file per directory; then
a pre-flight test where two pools name two spellings of one directory, asserting the chosen
behaviour.
