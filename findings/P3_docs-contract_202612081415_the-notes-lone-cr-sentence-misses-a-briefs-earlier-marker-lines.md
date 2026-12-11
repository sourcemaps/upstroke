---
id: PR473-BRIEF-EARLIER-MARKERS
severity: P3
disposition: deferred
category: docs-contract
pr: 473
reviewed_sha: 26f4534c30162970a557cc4afe27a6e27a6f0614
location: docs/internals/planner.md:43
provenance: introduced_by_feature
first_bad: d42b2fca6ff7b09151f29ddf6d931731535c0582
guard: "None yet: r246 defers it to the eighth findings pull request; the fix says that last line is no marker line read alone"
---

# The planner notes say a brief ending in a marker and a lone carriage return holds no marker line, though an earlier line can be one

## Failure sequence

#473 merged at master `f646d720` on 2026-12-08 at 13:49:10Z
(`~/selfhost-plan-prompt-20261201/pr1/evidence/r246-enqueue.txt:18`), with this row deferred under
ruling r246 (its exceptions 1 and 2,
`~/selfhost-rulings-20261113/r246-pr473-merge-decision/decision.md:8`). Every line cited below
without another commit is at #473's head `26f4534c`, the commit the review read. `src/planner.rs`,
`src/planner/`, `docs/internals/planner.md`, `docs/internals/planner/` and `MAINTAINING.md` are the
same at `f646d720` as at `26f4534c` (`git diff --quiet`), so each such line is master's too.

1. In its account of why each marker is a whole line, `docs/internals/planner.md:43-46` says: "A
   brief whose last line is a marker line with a lone `\r` after it and no line feed holds no marker
   line read alone, but in its fence a line feed follows that `\r`, so the line is a marker line
   there."
2. Take the brief `OPEN\nOPEN\r`: an opening marker line, then the opening marker and a lone
   carriage return with no line feed as its last line. It meets the sentence's condition, yet read
   alone its first line is already an opening marker line, so it does hold a marker line read alone.
3. In the prompt, the brief stands in its fence, where a line feed follows the `\r` and makes the
   last line a second opening marker line, and the prompt's own example gives a third: the prompt
   holds three.
4. Ruling r246 reads the next sentence, `:46-48` ("A brief that holds a marker line is shown whole
   in its fence, so the prompt then holds that line more than once and is no accepted reply."), as
   giving the right result for that brief: "The clause at `docs/internals/planner.md:43-46` is wrong
   only for a brief that also holds an earlier marker line, and `:46-48` gives the right result for
   that brief." (`~/selfhost-rulings-20261113/r246-pr473-merge-decision/decision.md:22`).

## Witness

The pass's witness is the test `terminal_cr_preserves_earlier_marker_lines` in
`~/selfhost-plan-prompt-20261201/pr1/evidence/review-26f4534/regression/witness/PR473-BRIEF-EARLIER-MARKERS/files/tests/pr473_brief_markers.rs`,
a scratch file in the lane's kit, not in the repository (SHA-256 of it and of every kit file cited
here: `~/selfhost-findings8-20261208/evidence/e-pr473-pass/witness-files.txt`). It builds the brief
as `format!("{OPEN}\n{OPEN}\r")` (`pr473_brief_markers.rs:5`). It asserts that `judge` of the brief
alone gives one problem, "the reply holds no line that is exactly" the closing marker
(`pr473_brief_markers.rs:6-8`), where a count of two
or more opening lines would give a problem of its own (`src/planner/reply.rs:110-116`); and that
`judge` of `prompt(&brief)` gives one problem, "the reply holds 3 lines that are exactly" the
opening marker "; one is accepted" (`pr473_brief_markers.rs:9-11`). The test asserts the fault, so a
pass reproduces it.

It passed at `26f4534c` as the integration test `pr473_brief_markers`
(`~/selfhost-plan-prompt-20261201/pr1/logs/witness-repro-pass3-20261208T125524Z/tests.log:2-7`:
"test terminal_cr_preserves_earlier_marker_lines ... ok", one passed), in the lane driver's
reproduction at the head (`~/selfhost-plan-prompt-20261201/pr1/evidence/triage-pass3.md:6-7`) on
2026-12-08 from 12:55:24Z to 12:57:07Z, the directory's `SHA256SUMS` checked on 2026-12-08. That
run's rc 101 (`tests.rc`) comes from another of the pass's witnesses, `pr473_summary_cap`
(`tests.log:9-56`).

## Raised by

r242's one regression pass at `26f4534c`
(https://github.com/sourcemaps/upstroke/pull/473#issuecomment-7517567371; a read-only copy of the
comment, with `SHA256SUMS`, is in `~/selfhost-findings8-20261208/evidence/e-pr473-pass/`), finding
3, P3, "notes regression": "The new sentence says a brief ending in a marker followed by a lone `\r`
holds no marker line when read alone. With `OPEN\nOPEN\r`, the raw brief already has one opening
marker. Fencing completes the second, and the prompt’s example supplies a third."
(`~/selfhost-findings8-20261208/evidence/e-pr473-pass/comment-7517567371.body.md:10`; its
`FINDINGS:` line, `:27`, lists it P3). The lane's triage
(`~/selfhost-plan-prompt-20261201/pr1/evidence/triage-pass3.md:24`) grades it P3 `docs-contract` and
a regression in the notes' text: "the sentence is new and false for such a brief; `76c8b6f4`'s next
sentence ("A brief that holds a marker line ...") covered it and still stands". The triage and the
note (`~/selfhost-kit/evidence-unfiled/pr473-r242-pass-findings-20261208.md:21`) cite the sentence
as `docs/internals/planner.md:43-45`; it ends on `:46`.

Ruling r246 merged #473 with it deferred
(`~/selfhost-rulings-20261113/r246-pr473-merge-decision/decision.md:8`): exception (1) names it "one
notes clause"; exception (2) puts its file in this pull request; "Finding 3 is deferred, not
deleted." (`:22`). #473's merged body holds it as a deferred row whose prior id is
PR473-BRIEF-TRAILING-CR-MARKER (`~/selfhost-plan-prompt-20261201/pr1/pr-body-4.md:95`);
PR473-BRIEF-TRAILING-CR-MARKER's own row, `fixed`, adds that "the new sentence overstates for a
brief with an earlier marker line" (`:87`). The body, read again at 2026-12-08T14:19:45Z after the
merge, is that file but for a trailing newline
(`~/selfhost-findings8-20261208/evidence/e-pr473-pass/pr473-body-read.txt`; at 13:34:08Z,
`~/selfhost-plan-prompt-20261201/pr1/evidence/r246-scratch/step7/real/b07.out:1-2`).

first_bad is `d42b2fca` ("upstroke: c1-notes-root attempt 1"), the one commit
`git log -S "marker line read alone" 26f4534c -- docs/internals/planner.md` gives, and the newest
`git log -L 43,46:docs/internals/planner.md 26f4534c` gives. The sentence stands at
`docs/internals/planner.md:43-46` there; at `76c8b6f4` the same bullet has no such sentence
(`:37-43` there). The triage says r242's run added it "from the driver's plan text, word for word"
(`~/selfhost-plan-prompt-20261201/pr1/evidence/triage-pass3.md:24`).

## What the change that takes this up should do

r246's fix: the sentence "says that last line is no marker line read alone"
(`~/selfhost-rulings-20261113/r246-pr473-merge-decision/decision.md:42`), or the sentence is dropped
(the note, `~/selfhost-kit/evidence-unfiled/pr473-r242-pass-findings-20261208.md:21`; the triage,
`~/selfhost-plan-prompt-20261201/pr1/evidence/triage-pass3.md:24`: "a deletions-only push drops the
sentence").
