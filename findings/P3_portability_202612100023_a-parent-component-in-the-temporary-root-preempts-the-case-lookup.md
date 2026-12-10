---
id: PR498-CONTROL-TMPDIR-CASE-LOOKUP
severity: P3
disposition: deferred
category: portability
pr: 498
reviewed_sha: 0b6dac9affe5fe0e8e3a6cf0bb55b40c392f8559
location: src/runner/host/environment.rs:643
provenance: pre_existing
first_bad:
guard: the change that makes the case-lookup fixture of runner::host::environment::tests::a_path_whose_directories_cannot_be_looked_up_in_another_case_is_refused independent of the process temporary-directory spelling, checked by running the full runner::host::environment::tests module under the historical setting TMPDIR=/tmp/../tmp
---

# A parent component in the temporary root preempts the case lookup

## Failure sequence

Test-only and pre-existing: no production line is involved, and the failure predates #498. The
`reviewed_sha` is the master control, not a reviewed head: master `0b6dac9a`, #498's merge base,
which the lane's fourth driver ran beside the reviewed head `15303505` under ruling r263's
continuation 1. #498 merged at master `83a04d8c` on 2026-12-09 at 23:55:50Z with this row deferred
under ruling r264's exception (2)
(`~/selfhost-rulings-20261113/r264-pr498-final-merge-decision/decision.md:6`), which leaves its file
to the next findings pull request. Source lines cited below are at master `83a04d8c`, where the test
is one line earlier than at `0b6dac9a`.

1. The test
   `runner::host::environment::tests::a_path_whose_directories_cannot_be_looked_up_in_another_case_is_refused`
   (`src/runner/host/environment.rs:612`) bases its synthetic repository on `std::env::temp_dir()`
   (`:613`) and joins `repo` and `.git` onto it for the repository path (`:616`, `:629`).
2. Its second lookup (`:628-641`) gives the matcher a callback that answers `Ok(false)` for every
   name but `refs` and fails at `refs` with `<parent>/refs is gone`. The assertion at `:642` (`:643`
   at `0b6dac9a`) expects the case-lookup refusal: its text must hold both
   `could not look the directories on that path up in another case` and `refs is gone`.
3. On Linux, `std::env::temp_dir()` returns `TMPDIR` as it is spelled. The control's setting is
   `TMPDIR=/tmp/../tmp`: the absolute `/tmp`, a parent component, then `tmp` again, a valid spelling
   of `/tmp`. The repository path becomes `/tmp/../tmp/repo/.git`, and the matcher refuses its
   parent component first, so the callback's `refs` failure never reaches the error. The refusal
   reads the same in both logs below:

   ```text
   upstroke cannot keep role processes on the objects the repository at /tmp/../tmp/repo/.git records without changing its configuration: its path holds a `.` or `..` component, which the path Git matches never does
   ```

4. That text holds neither expected part, so the assertion fails and the test panics. The first
   lookup's assertion (`:623`) held in both logs, whose panic is at the second assertion's line, and
   the third lookup's `..` refusal (`:647-655`) is never reached.
5. The failure predates #498: the test's body was identical on both revisions, and both refused with
   the same text (below). Ruling r263's continuation 1, outcome (a), assigned it to master, and r264
   deferred the row (`decision.md:6`, `:30`). `first_bad` is empty: the control ran only master and
   the head, so it dates the failure before #498 but names no commit that brought it in.

## Archived evidence

The lane's third driver first met the failure in the whole-module replay that r263 step 3 required
on the repaired head, and stopped (`~/selfhost-host-debug-20261209/evidence/progress.md:100`). The
fourth driver then ran the control under r263's continuation 1, on 2026-12-09 between 22:23:33Z and
22:25:04Z, in one detached checkout: at the head `1530350564be326aa20e62f36f08cd012e954520` first,
then at master `0b6dac9affe5fe0e8e3a6cf0bb55b40c392f8559`, refreshing source timestamps before each
build (`~/selfhost-host-debug-20261209/evidence/progress.md:107-111`). It ran every test in
`runner::host::environment::tests`, and the exact command is line 10 of the driver's note, kept
outside the repository at
`~/selfhost-kit/evidence-unfiled/pr498-master-tmpdir-case-lookup-20261209.md`:

```bash
upstroke-build cargo test --locked --offline --lib --profile review --config 'profile.review.inherits="test"' --config 'target.x86_64-unknown-linux-gnu.runner = ["env", "-i", "TMPDIR=/tmp/../tmp"]' runner::host::environment::tests::
```

The ledger row of #498 cites the same command as
`~/selfhost-host-debug-20261209/evidence/tmpdir-r4/frontier-module.command`. Its cargo runner,
`env -i TMPDIR=/tmp/../tmp`, gave each test process an empty environment plus `TMPDIR` set to
`/tmp/../tmp`. The logs are in `~/selfhost-host-debug-20261209/evidence/r4-driver4/`, whose
`control-logs.sha256` hashes them:

- Master `0b6dac9affe5fe0e8e3a6cf0bb55b40c392f8559`, `master-module.log` (SHA-256
  `a8ed6f26de250f088224869c63044318e74e51bd4229afcae84360521283fed4`): 1 passed and 1 failed, exit
  101, with the panic at `src/runner/host/environment.rs:643:9` (line 14).
- Head `1530350564be326aa20e62f36f08cd012e954520`, `head-module.log` (SHA-256
  `b810bc8d344249589d9125bf4193b9a6d7525670e96e35c389e48812ccdae5e7`): 3 passed and 1 failed, exit
  101, with the panic at `src/runner/host/environment.rs:642:9` (line 16).

In each log the one failure is the case-lookup test, with the refusal quoted above (master line 15,
head line 17); every other test in the module passed. The driver's `outcome-a.txt` there gives one
SHA-256 for the test's body on both revisions,
`408e92d2facc0a20e5e586713beeafe0c395abf916b103c36b39141fc1168018`. Pair 3's regression lens also
reproduced the same failure and refusal on both revisions
(`~/selfhost-host-debug-20261209/evidence/review-regression-1530350.md:5`).

## What the change that takes this up should do

In this one test, replace `std::env::temp_dir()` with a fixed root chosen for the platform, so that
the fixture no longer depends on how the process spells its temporary directory;
`runner_debug_counts_inherited_entries_without_names_or_values` already picks its synthetic paths
with `cfg!(windows)` (`:667`). Keep the refusal checks: the first lookup's case-lookup refusal, the
second's with `refs is gone`, and the third lookup's `..` refusal.

Then run the widened, whole-module command above with the same `TMPDIR=/tmp/../tmp`, and check that
every test in `runner::host::environment::tests` passes.
