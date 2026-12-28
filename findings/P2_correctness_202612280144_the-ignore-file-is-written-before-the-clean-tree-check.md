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
file, `.upstroke/.gitignore`, when it is missing or empty (`make_missing_run_exclusion` in
`src/engine/run_exclusion.rs`). Only then does it ask whether the checkout is clean. In a repository
that tracks this file, that order goes wrong in two ways.

- The tracked file is exactly `*` and a newline. The user deletes it and does not stage that.
  `upstroke run` writes the same bytes again. The checkout reads as clean, the run starts, and the
  user's deletion is gone without a message.
- The tracked file is empty. In a clean checkout `upstroke run` writes `*` into it and then refuses
  to start, because its own write made the checkout dirty. The refusal says to commit or stash
  first. After a stash the file is empty again and the next run stops in the same way.

## What the change that takes this up should do

Ask whether the checkout is clean before upstroke writes there, or tell upstroke's own write from a
change of the user's. Swapping the two calls is not enough: without the ignore file, upstroke's own
folder makes the checkout dirty. Tests: both sequences above through `upstroke run`, each with the
file as the user left it afterwards, and a first run in a repository that has no such folder.
