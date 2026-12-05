---
id: PR477-MISSING-PROFILE-FIXTURE-NON-UNICODE-TMPDIR
severity: P3
disposition: deferred
category: correctness
pr: 477
reviewed_sha: 1fcf9ba069293ba7f703619613d76fd7ded18c8e
location: src/tracker/windows.rs:1293
provenance: introduced_by_feature
first_bad: 1fcf9ba069293ba7f703619613d76fd7ded18c8e
guard: the next change to the test module of src/tracker/windows.rs, which reproduces each point first
---

# Where no scratch tree can be made, the missing-profile test panics with the checkout's refusal only

## Failure sequence

1. The test `a_profile_that_is_relative_missing_not_a_directory_or_unreadable_is_not_asked` takes
   the temporary directory and, as `nearest`, its first ancestor whose path is Unicode, the
   directory itself first (`src/tracker/windows.rs:1284-1289`).
2. It asks for a scratch tree under `nearest`, and on a refusal under the checkout
   (`CARGO_MANIFEST_DIR`, `src/tracker/windows.rs:1290-1293`). The `or_else` closure ignores the
   first refusal.
3. When neither place takes a tree, for example, as r204 gives it, a temporary directory whose
   path is not Unicode with no writable Unicode ancestor, and a read-only checkout, the test panics
   (`src/tracker/windows.rs:1294-1300`).
4. The panic message names both places, but the refusal it prints is the `or_else` call's, the
   checkout's; why the tree under `nearest` was refused is not printed.

When the temporary directory's path is not Unicode, the test asks for the tree beside it, under its
nearest Unicode ancestor, first, and under the checkout when that is refused
(`src/tracker/windows.rs:1292-1293`); `docs/internals/tracker/windows.md:37-42` states that order.
r204 gives this as its second point; the note asks whether it needs more than a sentence in those
notes.

Read on master `d62550f1` and not run. The source is ruling r204's continuation 1
(`~/selfhost-rulings-20261113/r204-pr477-merge-decision/decision-c1.md:24-27`), which read
`git diff 2ac749e3 1fcf9ba0` and marks all three points inferred, not run; the note
`~/selfhost-kit/evidence-unfiled/pr477-missing-profile-fixture-non-unicode-tmpdir.md` carries them
and asks that each be reproduced before it is filed. Nobody has reproduced them; this record files
them as read. #477's `c-test attempt 1`, `1fcf9ba0`, added `nearest` and the `or_else`; #477
merged as `b70ebb32`. The grade is the note's candidate, P3: test code only.

## What the change that takes this up should do

Reproduce the first and third points. Then make the test skip with a message, or fail naming both
refusals, when no writable Unicode place exists, keeping the first refusal instead of discarding it
in the `or_else`; and decide whether the second point needs more than
`docs/internals/tracker/windows.md:37-42` already says.
