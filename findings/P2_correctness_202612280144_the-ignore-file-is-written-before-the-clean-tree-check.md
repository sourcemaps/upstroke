---
id: PR819-TRACKED-IGNORE-DIRTY-CHECK
severity: P2
disposition: deferred
category: correctness
pr: 819
reviewed_sha: e1f7fd677251fd5e0f102d1852f115a777164ca5
location: src/engine/coordinator.rs:76
provenance: pre_existing
first_bad: 372f0c02c3b6af3eb19503e9f16872206dd4906e
guard: a small pull request of its own that settles the order of the clean-tree check and the write of the ignore file
---

## Failure sequence

Read in the code at the reviewed commit, not run. `refuse_dirty_tree` first makes upstroke's ignore
file, `.upstroke/.gitignore`, when it is missing or empty, or when a look finds it and the read that
follows answers that it isn't there (`make_missing_run_exclusion` in `src/engine/run_exclusion.rs`).
Only then does it ask whether the checkout is clean. In a repository that tracks this file, that
order goes wrong in three ways.

- The tracked file is exactly `*` and a newline. The user deletes it and does not stage that.
  `upstroke run` writes it again, and the deletion is gone without a message.
- The tracked file is exactly `*` and a newline. The user empties it and does not stage that.
  `upstroke run` writes the same line into it, and the user's change is gone without a message.
- The tracked file is empty, or it holds rules without a `*` and that read misses it. `upstroke run`
  writes `*` into it and can then refuse to start because of its own write.

## What the change that takes this up should do

Ask whether the checkout is clean before upstroke writes there, or tell upstroke's own write from a
change of the user's. Swapping the two calls is not enough: without the ignore file, upstroke's own
files can make the checkout dirty. Tests: all three sequences above through `upstroke run`, each
with the file as the user left it afterwards, and a first run in a repository that has no such
folder.
