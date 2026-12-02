---
id: PR465-FIFO-WRITER-JOIN-ESCAPES-DEADLINE
severity: P2
disposition: deferred
category: liveness
pr: 465
reviewed_sha: afe16804d4f6620802082d36d1d2660aeca59677
location: src/amend.rs:1227
provenance: introduced_by_feature
first_bad: de97e008ecde81c11c581457fd3f98bff68a7415
guard: the test-only change that brings the writer's join under the test's deadline, failing at the deadline
---

# The fifo test joins its writer with no bound after its deadline loop

## Failure sequence

1. `an_edit_file_piped_through_a_fifo_is_read_to_its_end` starts a writer thread that writes both
   edits into a fifo, and waits for the dry run's answer in a loop bounded by 60 s.
2. The writer's close of the fifo returns late, after the kernel has released its descriptor; the
   dry run reads to end of file and sends its answer.
3. The test leaves its deadline loop and joins the writer with no bound.
4. Held 65 s in its close, the writer keeps the test running for 65.00 s, past its deadline, and the
   test passes; held for good, the test runs until an outside 100 s timeout ends it (exit 124).

Reproduced by #465's lane on its head `afe16804` with two close shims, `fifo-close-delay.c` and
`fifo-close-hold.c`: no shim, exit 0; the delayed close, exit 0 after 65.00 s; the held close, exit
124 at 100 s (`~/selfhost-amend-fixes-20261201/evidence/triage-2/join/`, with `SHA256SUMS`; its
`summary.txt` was written by the driver from the saved logs and exit codes). Raised by #465's second
review pair, `https://github.com/sourcemaps/upstroke/pull/465#issuecomment-7311301007` (frontier)
and `https://github.com/sourcemaps/upstroke/pull/465#issuecomment-7311301729` (regression lens). The
regression lens raised the same defect as `PR465-FIFO-WRITER-JOIN-UNBOUNDED-AFTER-EOF` (P3,
`src/amend.rs:1225`), which #465's ledger, merged with it as `5bd9f5dd`, carries as this finding's
alias; this file records both. The frontier graded it P2, which #465's ledger row keeps; ruling r174
adopted the regression lens's P3
(`~/selfhost-rulings-20261113/r174-pr465-merge-decision/decision.md:25`).

## On master

`src/amend.rs` is the same at `ee38957d` as at `afe16804`. The test starts at line 1166; the writer
is spawned at `:1176-1181`; the loop that waits for the answer checks its 60 s deadline
(`:1194-1215`) and joins the writer only once `is_finished()` says it has ended; after the answer,
`writer.join()` at `:1227` waits for a writer that has not ended, with no bound.

## What the change that takes this up should do

Bring the writer's join under the same deadline as the answer, failing at the deadline with a
message that names the writer; with no retry, skip or weaker assertion. It is test code only.
