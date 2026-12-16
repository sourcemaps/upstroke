---
id: PR473-CHECKBOX-WHITESPACE
severity: P3
disposition: deferred
category: correctness
pr: 473
reviewed_sha: 76c8b6f47f9a2d5cd964e463d14f670c516000b9
location: src/planner.rs:61
provenance: introduced_by_feature
first_bad: 0f25e80cf450c1087538af02f17348b2ac8cfa70
guard: sentence 4 names the reader's checkbox as the parser reads it (exactly one space, tab, vertical tab or form feed inside the brackets), or the judge's step follows sentence 4; one test each way
---

# Sentence 4 of the planner's prompt and its judge disagree on what a checklist item is

## Failure sequence

#473 merged on 2026-12-08 as `f646d720`, with this row deferred under rulings r242
(`~/selfhost-rulings-20261113/r242-owner-items-delegated-1208/decision.md:68`) and r246 (its
exceptions 1 and 2, `~/selfhost-rulings-20261113/r246-pr473-merge-decision/decision.md:8`).
`src/planner.rs`, `src/planner/reply.rs`, `src/planner/request.rs` and
`docs/internals/planner/request.md` were absent at master `b87a43ac` and at #473's base `4c58f99f`
(`git cat-file -e`, `~/selfhost-findings8-20261208/evidence/c-pr473-witnesses/commit-trace.txt`).
Every line cited below without another commit is #473's at `76c8b6f4`; master `f646d720` holds each
at the same line. `src/plan/markdown.rs` is on master, but the function cited in it below,
`checklist_lines`, is #473's.

1. Sentence 4 of the prompt (`Rule::Sections`, `src/planner.rs:61`) tells the agent to write "no
   checklist item (a list item that starts with [ ], [x] or [X]) in any list, acceptance lists
   included".
2. The judge's step for that rule refuses each line `checklist_lines` gives
   (`src/planner/reply.rs:213`). `checklist_lines` (`src/plan/markdown.rs:149`) gives the line of
   each `Event::TaskListMarker` the Markdown parser reports with task lists turned on (`:154`,
   `:215`).
3. A reply whose acceptance item is `- [x]suffix is shown` is accepted, though the item starts with
   `[x]`; one whose item is `- [\t] suffix is shown`, with a literal tab inside the brackets, is
   refused with `Rule::Sections`, though it starts with none of the three spellings sentence 4
   gives. The regression lens gives the reason: "The Markdown parser requires whitespace after the
   closing bracket and accepts a tab inside an empty box."
4. An agent that keeps to sentence 4's words can be refused for an item the sentence does not name.

## Witness

The regression lens's witness is the test
`the_checklist_spellings_in_sentence_four_describe_what_the_judge_refuses` in
`~/selfhost-plan-prompt-20261201/pr1/evidence/review-76c8b6f/regression/witness/PR473-CHECKBOX-WHITESPACE/files/tests/pr473_checklist_spelling.rs`
(SHA-256 `8e3f8f7b`, read 2026-12-08). It judges a one-task reply with each item and expects the
first refused with `Rule::Sections` and the second accepted, as sentence 4 reads. It failed at
`76c8b6f4` as the integration test `pr473_checklist_spelling`
(`~/selfhost-plan-prompt-20261201/pr1/logs/witness-repro-76c8b6f-20261202T164412Z/tests.log:6-11`:
`left: (None, Some(Sections))`, `right: (Some(Sections), None)`), run 2026-12-02 from 16:44:12Z to
16:45:49Z, its `SHA256SUMS` checked on 2026-12-08; and again, with the same lines, at the lane's
corrections head `26f4534c`
(`~/selfhost-plan-prompt-20261201/pr1/logs/witness-repro-26f4534-20261208T103723Z/tests.log:6-11`,
2026-12-08 from 10:37:23Z to 10:39:13Z), which the lane records as "unchanged by #476"
(`~/selfhost-plan-prompt-20261201/pr1/evidence/progress.md:147`). Hashes:
`~/selfhost-findings8-20261208/evidence/c-pr473-witnesses/witness-files.txt`.

## On master

At `b87a43ac`, `src/plan/markdown.rs:149` was `.windows(2)` inside `parser_source` (`:145`), and no
file under `src` named `checklist_lines` (`git grep`). Master then turned task lists on in
`md_options` (`src/plan/markdown.rs:139-143` at `b87a43ac`, `ENABLE_TASKLISTS` at `:141` of the same
revision), and its draft reader matched `Event::TaskListMarker` (`src/plan/markdown/drafts.rs:248`
at `b87a43ac`). Master had no planner judge at that revision, so neither spelling was judged there.

## Provenance and what stands

introduced_by_feature: sentence 4 and the judge's checklist step are both #473's (neither
`src/planner.rs` nor `checklist_lines` exists at its base `4c58f99f` or at `b87a43ac`, by
`git cat-file` and `git grep`; the triage,
`~/selfhost-plan-prompt-20261201/pr1/evidence/triage-pair2.md:17`, finds the same for both planner
files), so the disagreement is the diff's, and only the parser's reading of a box, which the step
relies on, is master's.

The triage (`~/selfhost-plan-prompt-20261201/pr1/evidence/triage-pair2.md:26`, row U6) finds that it
"stands in part": accepting `- [x]suffix` "departs only from sentence 4's "starts with", a word the
section lists, so that half is `rejected` (r187 step 6)", while refusing `- [\t] suffix`, "which
keeps sentence 4's words, stands". This record files the standing half; the row's fix below covers
both directions.

first_bad is `0f25e80c` ("upstroke: p1-reply-text attempt 1"), the first of #473's 26 commits from
`4c58f99f` to `76c8b6f4` where `src/planner.rs` holds sentence 4's three spellings and
`src/planner/reply.rs` calls `checklist_lines(plan)` (`src/planner.rs:74` and
`src/planner/reply.rs:196` at `0f25e80c`); the spellings are there from the first commit,
`eee5fb09`. It was found by reading both files at each commit
(`~/selfhost-findings8-20261208/evidence/c-pr473-witnesses/commit-trace.txt`).

## Raised by

The regression lens of #473's second review pair at `76c8b6f4`, P3
(https://github.com/sourcemaps/upstroke/pull/473#issuecomment-7352317490; its `FINDINGS:` line lists
it P3); a read-only copy with `SHA256SUMS` is in
`~/selfhost-findings8-20261208/evidence/c-pr473-comments/`. Ruling r242
(`~/selfhost-rulings-20261113/r242-owner-items-delegated-1208/decision.md:68`) lets U6 ride #473's
corrections only if the driver's table shows it bars `upstroke plan` 3 or 4; the table
(`~/selfhost-plan-prompt-20261201/pr1/evidence/progress.md:134-139`) found that it bars neither, so
the note makes it a deferred row: P3 `correctness`, "the diff's in part, open and counted"
(`~/selfhost-kit/evidence-unfiled/pr473-r242-pair2-deferred-rows-20261208.md:22`).

## What the change that takes this up should do

The row's fix: "sentence 4 names the reader's checkbox as the parser reads it (any white space
inside the brackets), or the judge's step follows sentence 4; one test each way"
(`~/selfhost-kit/evidence-unfiled/pr473-r242-pair2-deferred-rows-20261208.md:22`). That parenthesis
is wider than the parser: pulldown-cmark 0.13.4, the version `Cargo.lock` pins at `76c8b6f4`, reads
an unchecked box only with exactly one space, tab, vertical tab or form feed inside the brackets
(`scan_task_list_marker` and `is_ascii_whitespace_no_nl`, lines 386-403 and 429-430 of that crate's
`scanners.rs`), so two spaces or one U+00A0 give no task-list marker. The change is to
`src/planner.rs:61` or to the judge's step at `src/planner/reply.rs:213`; the
refusal's own words, `CHECKLIST_REFUSED` (`src/planner/reply.rs:35`), describe the box as "[ ] or
[x] at the start of a list item" and change with it.
