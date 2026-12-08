---
id: PR473-MARKER-TEST-MISSES-I32
severity: P3
disposition: deferred
category: correctness
pr: 473
reviewed_sha: 26f4534c30162970a557cc4afe27a6e27a6f0614
location: src/planner/reply.rs:727
provenance: introduced_by_feature
first_bad: 08888f1200789969ba9e51fac722a0acc5cb01d5
guard: "None yet: r246 defers it to the eighth findings pull request; the fix makes the count's type one a test can narrow"
---

# The planner's marker-count test passes with the first-bad i32 counter

## Failure sequence

#473 merged at master `f646d720` on 2026-12-08 at 13:49:10Z
(`~/selfhost-plan-prompt-20261201/pr1/evidence/r246-enqueue.txt:18`), with this row deferred under
ruling r246 (its exceptions 1 and 2,
`~/selfhost-rulings-20261113/r246-pr473-merge-decision/decision.md:8`). Every line cited below
without another commit is at #473's head `26f4534c`, the commit the review read. `src/planner.rs`,
`src/planner/`, `docs/internals/planner.md`, `docs/internals/planner/` and `MAINTAINING.md` are the
same at `f646d720` as at `26f4534c` (`git diff --quiet`), so each such line is master's too.

1. At `76c8b6f4` the judge's marker scan declares its two counters `(0, 0)`
   (`src/planner/reply.rs:91` there), which the pass and the lane's triage read as `i32`. #473's
   ledger row PR473-MARKER-COUNT-OVERFLOW records the fault: "A reply with 2^31 opening-marker lines
   -> both counters infer i32 and release keeps overflow checks -> the count panics inside judge
   before the reply is refused" (`~/selfhost-plan-prompt-20261201/pr1/pr-body-4.md:89`).
2. r242's corrections declare both counters `0_usize` (`src/planner/reply.rs:91`) and add the test
   `planner::reply::tests::a_marker_count_past_sixteen_bits_is_refused_with_its_count` (`:727-732`).
   It judges a reply of 65,537 opening marker lines, a good plan and a closing marker line
   (`:728-729`), and asserts, through the helper `refused` (`:595-601`), that `judge` returns one
   `Rule::Markers` problem, "the reply holds 65537 lines that are exactly" the opening marker "; one
   is accepted" (`:730-731`).
3. With `76c8b6f4`'s `(0, 0)` put back at `26f4534c`, that test passes: 65,537 is less than 2^31, so
   an `i32` counter does not overflow on it. The test catches a 16-bit counter and not the first-bad
   `i32`, while `MAINTAINING.md:388-389` asks that "Every code defect fixed in the pull request gets
   a regression test that fails on the first-bad shape."
4. A test that fails on `i32` needs 2^31 opening lines, "24 bytes each with the line feed: about
   51.5 GB of reply" (the triage, `~/selfhost-plan-prompt-20261201/pr1/evidence/triage-pass3.md:22`;
   the opening marker is 23 bytes, `src/planner.rs:12`, and 24 times 2^31 is 51,539,607,552).

## Witness

The pass's witness is a one-line patch,
`~/selfhost-plan-prompt-20261201/pr1/evidence/review-26f4534/regression/witness/PR473-MARKER-TEST-MISSES-I32/files/src/planner/reply.rs.diff`,
that puts back `let (mut opens, mut closes) = (0, 0);` for the `0_usize` line, with the command
`upstroke-build cargo test --locked --lib planner::`
(`~/selfhost-plan-prompt-20261201/pr1/evidence/review-26f4534/regression/witness/PR473-MARKER-TEST-MISSES-I32/command.txt`);
its `master.txt` reads "not run (0a4de9c0 has no planner module)". It is a scratch file in the
lane's kit, not in the repository. SHA-256 of it and of every kit file cited here:
`~/selfhost-findings8-20261208/evidence/e-pr473-pass/witness-files.txt`.

The lane's driver reproduced it at `26f4534c`
(`~/selfhost-plan-prompt-20261201/pr1/evidence/triage-pass3.md:6-7`) on 2026-12-08, from 12:55:24Z
to 12:57:07Z
(`~/selfhost-plan-prompt-20261201/pr1/logs/witness-repro-pass3-20261208T125524Z/started.txt`,
`finished.txt` there; the directory's `SHA256SUMS` checked on 2026-12-08). With that patch applied
(`~/selfhost-plan-prompt-20261201/pr1/logs/witness-repro-pass3-20261208T125524Z/i32-patch.txt`,
which ends "reverted, src clean"), the library's `planner::` tests ran 41
(`~/selfhost-plan-prompt-20261201/pr1/logs/witness-repro-pass3-20261208T125524Z/i32-lib.log:4`),
`planner::reply::tests::a_marker_count_past_sixteen_bits_is_refused_with_its_count` among them, ok
(`:40`), and the run ended "test result: ok. 41 passed; 0 failed; 0 ignored; 0 measured; 4669
filtered out" (`:47`), rc 0 (`i32-lib.rc`).

## Raised by

r242's one regression pass at `26f4534c`
(https://github.com/sourcemaps/upstroke/pull/473#issuecomment-7517567371; a read-only copy of the
comment, with `SHA256SUMS`, is in `~/selfhost-findings8-20261208/evidence/e-pr473-pass/`), finding
1, P3, "new test gap, no runtime regression": "I restored the exact counter declaration from
`76c8b6f4` and ran all 41 planner tests. Every test passed, including the new overflow test. Its
65,537 opening lines catch the `u16` mutation, but fit in the original `i32`. The production `usize`
fix is correct."
(`~/selfhost-findings8-20261208/evidence/e-pr473-pass/comment-7517567371.body.md:8`; its `FINDINGS:`
line, `:27`, lists it P3). The lane's triage
(`~/selfhost-plan-prompt-20261201/pr1/evidence/triage-pass3.md:22`) grades it P3, test gap
(`correctness`), and no regression: "The production line is right: the head refuses with a count
where `76c8b6f4` would panic at 2^31 marker lines".

Ruling r246 merged #473 with it deferred
(`~/selfhost-rulings-20261113/r246-pr473-merge-decision/decision.md:8`). Exception (1) gives the
reason: "a test that fails on `i32` needs about 51.5 GB of reply, and the other repair is a
production change"; exception (2) puts its file in this pull request; exception (3) keeps
PR473-MARKER-COUNT-OVERFLOW `fixed` "on a test that fails on `u16` and not on the first-bad `i32`;
its guard is the declared `usize`". In r246's words, "The production line is right; mutation `m63`
shows the test catches a narrower counter." (`:23`). #473's merged body holds it as a deferred row
whose prior id is PR473-MARKER-COUNT-OVERFLOW
(`~/selfhost-plan-prompt-20261201/pr1/pr-body-4.md:96`); the body, read again at
2026-12-08T14:19:45Z after the merge, is that file but for a trailing newline
(`~/selfhost-findings8-20261208/evidence/e-pr473-pass/pr473-body-read.txt`; at 13:34:08Z,
`~/selfhost-plan-prompt-20261201/pr1/evidence/r246-scratch/step7/real/b07.out:1-2`).

first_bad is `08888f12` ("upstroke: c1-markers attempt 1"), the one commit
`git log -S a_marker_count_past_sixteen_bits_is_refused_with_its_count 26f4534c -- src/planner/reply.rs`
gives; `-S 65_537` and `-S "(0_usize, 0_usize)"` give the same commit. It adds the test
(`src/planner/reply.rs:727` at `08888f12`) with the `usize` counters (`:91` there), over `(0, 0)` at
its parent `b93b35f4`. The prior id is PR473-MARKER-COUNT-OVERFLOW.

## What the change that takes this up should do

r246's fix: a change that "makes the count's type one a test can narrow"
(`~/selfhost-rulings-20261113/r246-pr473-merge-decision/decision.md:43`), the note's "a production
change makes the counter's type testable"
(`~/selfhost-kit/evidence-unfiled/pr473-r242-pass-findings-20261208.md:19`). The note's other way, a
documented deterministic guard (the declared `usize`), is already PR473-MARKER-COUNT-OVERFLOW's
guard by r246's exception (3).
