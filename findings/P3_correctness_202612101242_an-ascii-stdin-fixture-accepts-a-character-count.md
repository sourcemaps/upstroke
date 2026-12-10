---
id: PR499-STDIN-BYTE-COUNT-ASCII-ONLY
severity: P3
disposition: deferred
category: correctness
pr: 499
reviewed_sha: ea21fe698959e1cf54b364b3ac086e5860c19a2d
location: src/runner/contract.rs:633
provenance: fix_regression
first_bad: b1ad8de6fa49748965847a8732428aab85523f0d
guard: the change that sets the second command fixture's stdin in runner::contract::tests::command_payload_debug_shows_counts_in_both_layouts to the single euro sign, its complete literal keeping a stdin byte count of 3, so that the character-count mutation fails that test
---

# An ASCII stdin fixture accepts a character count

## Failure sequence

1. The test `runner::contract::tests::command_payload_debug_shows_counts_in_both_layouts` checks a
   command's `Debug` output in its compact and pretty layouts. Its second command fixture takes the
   ASCII stdin `abc` (`src/runner/contract.rs:633`), and that fixture's complete literal expects
   `stdin_bytes: 3`.
2. Every stdin the test supplies is ASCII, where a byte count and a character count agree. A
   formatter that reports Unicode characters as bytes, the character-count mutation, prints the same
   literals, and the test passes under it.
3. A separate two-byte observer distinguishes the original formatter from that mutation in both
   layouts. The test's ASCII fixtures do not.

## What the change that takes this up should do

Change the second stdin fixture to the single euro sign `€` (U+20AC, three bytes in UTF-8, one
character) while its complete literal keeps `stdin_bytes: 3`. The character-count mutation must then
fail `command_payload_debug_shows_counts_in_both_layouts`.
