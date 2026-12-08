---
id: PR473-REASK-TRUNCATES-REASON
severity: P2
disposition: deferred
category: correctness
pr: 473
reviewed_sha: 76c8b6f47f9a2d5cd964e463d14f670c516000b9
location: src/planner/request.rs:116
provenance: introduced_by_feature
first_bad: 5f7734400e363cf1cc63449a62c386c51e73ca18
guard: cut the quoted id, not the line, so the reason always survives; a test with two long-id problems whose re-asks differ
---

# A long task id cuts the reason out of the planner's re-ask

## Failure sequence

#473 merged on 2026-12-08 as `f646d720`, with this row deferred under rulings r242
(`~/selfhost-rulings-20261113/r242-owner-items-delegated-1208/decision.md:68`) and r246 (its
exceptions 1 and 2, `~/selfhost-rulings-20261113/r246-pr473-merge-decision/decision.md:8`).
`src/planner.rs`, `src/planner/reply.rs`, `src/planner/request.rs` and
`docs/internals/planner/request.md` were absent at master `b87a43ac` and at #473's base `4c58f99f`
(`git cat-file -e`, `~/selfhost-findings8-20261208/evidence/c-pr473-witnesses/commit-trace.txt`).
Every line cited below without another commit is #473's at `76c8b6f4`; master `f646d720` holds each
at the same line, but those of `docs/internals/planner/request.md` two lines lower (its `:100-108`
at `76c8b6f4` are `:102-110` at `f646d720`).

1. A planner reply holds a task whose id is 200 bytes long, an id the frontier lens calls legal, and
   that task either depends on an unknown id or needs an artifact from a task it does not depend on.
2. The judge's graph step gives one `Rule::Graph` problem. Its text begins with the word `task`, a
   backtick and the id, and gives the reason after the id (`src/validate/graph.rs:30` and
   `:102-103`, the same lines at master `b87a43ac`). The judge makes the graph check's warnings
   problems too (`src/planner/reply.rs:418-427`).
3. `reask` (`src/planner/request.rs:113`) writes one line for each of the first 20 problems
   (`LISTED_PROBLEMS`, `:12`, `:115`), a dash and the problem's text cut by `cut` (`:116`), then,
   past 20, one line `- and {more} more` (`:118-120`); `cut` (`:136`) keeps the longest prefix of at
   most 200 bytes
   (`PROBLEM_BYTES`, `:13`).
4. The cut keeps `task`, a backtick and 194 characters of the id. The two problems give
   byte-identical re-asks, and neither gives its reason, while the notes say "the text says what was
   wrong" (`docs/internals/planner/request.md:104-106`, on the re-ask contract at `:100-106`).

## Witness

The frontier lens's witness is the test `reask_loses_the_graph_reason` in
`~/selfhost-plan-prompt-20261201/pr1/evidence/review-76c8b6f/frontier/witness/PR473-REASK-TRUNCATES-REASON/files/tests/pr473_reask_reason.rs`
(SHA-256 `a70dcc08`, read 2026-12-08). It judges two replies whose 200-byte id is all `a`, one with
`depends=missing` and one with `depends= needs=x` beside a task that makes `x`; it asserts one
`Rule::Graph` problem for each, holding "depends on unknown id" and "does not depend on it", then
that the two re-asks are equal and that the second line of each is a dash, a space, `task`, a
backtick and 194 `a` characters. The test asserts the fault, so a pass reproduces it.

It passed at `76c8b6f4` as the integration test `pr473_reask_reason`
(`~/selfhost-plan-prompt-20261201/pr1/logs/witness-repro-76c8b6f-20261202T164412Z/tests.log:67-72`,
run 2026-12-02 from 16:44:12Z to 16:45:49Z, its `SHA256SUMS` checked on 2026-12-08), and again at
the lane's corrections head `26f4534c`
(`~/selfhost-plan-prompt-20261201/pr1/logs/witness-repro-26f4534-20261208T103723Z/tests.log:67-72`,
2026-12-08 from 10:37:23Z to 10:39:13Z; the lane's record,
`~/selfhost-plan-prompt-20261201/pr1/evidence/progress.md:144` and `:147`). Hashes:
`~/selfhost-findings8-20261208/evidence/c-pr473-witnesses/witness-files.txt`.

## Raised by

The frontier lens of #473's second review pair at `76c8b6f4`, finding 2, P2
(https://github.com/sourcemaps/upstroke/pull/473#issuecomment-7352316311; its JSON,
https://github.com/sourcemaps/upstroke/pull/473#issuecomment-7352316870, gives location
`src/planner/request.rs:116` and the title "A long task ID erases the reason for the re-ask");
read-only copies with `SHA256SUMS` are in
`~/selfhost-findings8-20261208/evidence/c-pr473-comments/`. The lane's triage
(`~/selfhost-plan-prompt-20261201/pr1/evidence/triage-pair2.md:22`, row U2) reads it "short of its
aim" and says it "Needs a production line, so it may be deferred". Ruling r242
(`~/selfhost-rulings-20261113/r242-owner-items-delegated-1208/decision.md:68`) lets U2 ride #473's
corrections only if the driver's table shows it bars `upstroke plan` 3 or 4; the table
(`~/selfhost-plan-prompt-20261201/pr1/evidence/progress.md:134-139`) found that it bars neither, so
the note makes it a deferred row: P2 `correctness`, "the diff's, open and counted"
(`~/selfhost-kit/evidence-unfiled/pr473-r242-pair2-deferred-rows-20261208.md:21`).

first_bad is `5f773440` ("upstroke: p1-request attempt 1"), the first of #473's 26 commits from
`4c58f99f` to `76c8b6f4` whose `src/planner/request.rs` cuts each listed problem's text
(`src/planner/request.rs:130` at `5f773440`), found by reading that file at each commit
(`~/selfhost-findings8-20261208/evidence/c-pr473-witnesses/commit-trace.txt`). The judge first runs
the graph check, and so first gives the witness's problems, at `bd4fcaf8` ("upstroke:
p1-reply-readers attempt 1"; `src/planner/reply.rs:437` there).

## What the change that takes this up should do

The row's fix: "cut the quoted id, not the line, so the reason always survives; a test with two
long-id problems whose re-asks differ"
(`~/selfhost-kit/evidence-unfiled/pr473-r242-pair2-deferred-rows-20261208.md:21`). That is a change
to `reask` or `cut` in `src/planner/request.rs`, with the notes' account of `cut`
(`docs/internals/planner/request.md:108` on at `76c8b6f4`, `:110` on at `f646d720`) changed to
match.
