---
id: PR499-OVERLAY-ONLY-SPEC-UNGUARDED
severity: P3
disposition: deferred
category: security-trust
pr: 499
reviewed_sha: ea21fe698959e1cf54b364b3ac086e5860c19a2d
location: src/runner/contract.rs:598
provenance: fix_regression
first_bad: b1ad8de6fa49748965847a8732428aab85523f0d
guard: the frontier mutation which displays the environment overlay only for empty stdin fails runner::contract::tests::command_payload_debug_shows_counts_in_both_layouts
---

## Failure sequence

Test-only gap: no production line is involved. The actual formatter, `CommandSpec`'s `Debug` at
`src/runner/contract.rs:540-550`, prints the environment overlay and stdin only as counts
(`env_entries`, `stdin_bytes`), so it protects both of an overlay's markers, its name and its value,
in all four renderings: the command's compact and pretty forms, and the same two forms of the
request that holds it.

1. The test `runner::contract::tests::command_payload_debug_shows_counts_in_both_layouts`
   (`src/runner/contract.rs:589`) builds its first command with two overlay entries and nonempty
   stdin, set at `:598`. Its second command (`:629-634`) sets stdin too (`:633`). No command in the
   test has an overlay and empty stdin.
2. The frontier reviewer's mutation changes the formatter so that it displays the environment
   overlay only when stdin is empty. Every command in the test has stdin, so the mutation never
   shows their overlays, and the test passes.
3. Both existing guards pass that mutation: this test and
   `tracker::transport::tests::command_payload_debug_hides_recorded_curl_input`.
4. An independent observer built from synthetic inputs, an overlay-only command with one environment
   entry and no stdin, detects both overlay markers under the same mutation: the name and the value
   appear in the compact and the pretty `Debug` output, on the standalone command and on the request
   that holds it.

So a formatter change that printed an overlay's name and value for every command without stdin would
pass both guards.

## What the change that takes this up should do

Inside the existing test `command_payload_debug_shows_counts_in_both_layouts`, after its present
assertions, add an overlay-only command: one environment entry set with `.env`, using fixed,
distinctive synthetic literals for its name and value, and no `.stdin` call, so its stdin is the
default empty one. Compare that command's standalone compact form for equality with a fixed literal
written in the test, and check that all four renderings, the command's compact and pretty forms and
those of the request that holds it, contain neither the name marker nor the value marker. The
frontier reviewer's mutation then fails the test, while the actual formatter passes it.
