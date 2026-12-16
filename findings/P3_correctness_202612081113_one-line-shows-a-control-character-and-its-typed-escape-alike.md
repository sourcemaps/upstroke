---
id: PR488-ONE-LINE-TYPED-ESCAPE-COLLISION
severity: P3
disposition: deferred
category: correctness
pr: 488
reviewed_sha: 2e9980feeb7b9fca0805a24c4fc11a56dccb76dd
location: src/util/terminal.rs:19
provenance: pre_existing
first_bad: bfc7d65f5b849f13758e0bbab0805d0c07d00142
guard: a change to util::terminal that gives a typed escape one spelling at every site of one_line, with a_control_character_and_its_escape_typed_out_read_differently as its regression test
---

# `one_line` shows a control character and its typed escape as one string

## Failure sequence

1. One value printed through `util::terminal::one_line` holds `A`, U+001F (the unit separator), `B`;
   another holds the typed text `A\u{1f}B` (lines of `src/util/terminal.rs` at `2e9980fe`, the same
   at `b87a43ac`).
2. `one_line` returns text that holds no control character as it is (`src/util/terminal.rs:12-13`),
   so the typed text stays `A\u{1f}B`.
3. In the first value it shows each control character other than a tab, line feed or carriage return
   as its escape, `c.escape_default()` (`:19`), so U+001F becomes `\u{1f}` and the line reads
   `A\u{1f}B`.
4. The two values read as one string, and the line does not tell its reader which one was printed.

## The witness

The test is lane C's driver's `a_control_character_and_its_escape_typed_out_read_differently`, an
integration test in a file `tests/pr488_escape_scheme.rs`, which asserts with `assert_ne!` that
`one_line` gives the two values different strings. The file is not in the repository: there is no
`tests` directory at `2e9980fe` or at `b87a43ac`. No `SHA256SUMS` in the lane's kit lists it; the
kit holds it only as the text `S` in `~/selfhost-fix-notifier-20261207/work/build-triage-r2.py`
(lines 72-81; that script's SHA-256 is
`9eee35989d3addec309eb44cb2304c205098d60802b55156f2f7bc5eec33cfa6`), which wrote it into the triage
run's scratch worktrees. A copy of that text, read from the script without running it, is
`~/selfhost-findings8-20261208/evidence/a-escape-witness/pr488_escape_scheme.rs` (SHA-256
`f0f13a674a8a850e1b53740633a056db629bea849e9d647c0996094121f361a8`), listed in that directory's
`SHA256SUMS` with `source.txt`, which says how it was read.

| revision | result | record |
|---|---|---|
| `486a43f5`, master when #488 was reviewed | rc 101; panic at `tests/pr488_escape_scheme.rs:8:5`, the `assert_ne!` | `~/selfhost-fix-notifier-20261207/evidence/triage-r2b/master-s.log` lines 5 and 7-10 (SHA-256 `72d936cac994d45906a2ea319b614fdaafd4cc077eba458519ff1f1b453574c5`); `summary.txt` line 6 there |
| `2e9980fe`, #488's reviewed head | rc 101; the same panic | `~/selfhost-fix-notifier-20261207/evidence/triage-r2b/head-s.log` lines 5 and 7-10 (SHA-256 `49058476a4bf9aade4c90541fc268fd0b9497b1bd2b19652aa703a551ffdd0d3`); `summary.txt` line 18 there |

Both logs print `control -> "A\\u{1f}B"; typed -> "A\\u{1f}B"` (line 5), then
``assertion `left != right` failed: one_line shows both as one string`` (line 8), with left and
right both `"A\\u{1f}B"` (lines 9-10).
`~/selfhost-fix-notifier-20261207/evidence/triage-r2b/SHA256SUMS` lists both logs and their `.rc`
files, each `101`; `~/selfhost-fix-notifier-20261207/work/triage-r2.sh` made the runs from 17:30:29Z
to 17:31:36Z on 2026-12-07 (`summary.txt` lines 1 and 26). `src/util/terminal.rs` is the same at
`486a43f5`, `2e9980fe` and `b87a43ac`, so the result holds for master's `one_line` by that equality;
the test was not run at `b87a43ac`.

## Where `one_line` prints at master

At `b87a43ac`, by `git grep -n -w one_line`, its calls outside test code are these:

- `TerminalLines::push` (`src/util/terminal.rs:32-33`), the line builder of the `status` report
  (`src/status/render.rs:22`) and of the other `TerminalLines` at `src/amend.rs:163` and `:268`,
  `src/engine/report.rs:904`, `:1110` and `:1209`, `src/engine/topology/observe.rs:245` and `:252`,
  `src/engine/topology/report.rs:394`, and `render_question`'s at `src/interaction.rs:220`;
- `src/status/render.rs:237`, `one_line(format!("{at}{zone}  {body}"))`, and
  `src/engine/topology/observe.rs:378`;
- `src/main.rs:277`, `:280` and `:298`, the `error:` and `warning:` lines;
- `src/events/mod.rs:1281`, in `ensure_supported_schema`;
- `waiting_shown` (`src/interaction.rs:264` and `:266`) and the detached wait's question id (`:420`
  and `:434`).

`render_ledger` (`src/engine/report.rs:1109`) also passes it by path:
`.map(util::terminal::one_line)` (`:1141`) converts each cell of a ledger row before the row goes to
`TerminalLines::push` (`:1110`, `:1166`).
`src/tracker/transport.rs:226` defines its own private `one_line(text: &str, max: usize)`, a
different function. The note read the sites at `486a43f5`
(`~/selfhost-kit/evidence-unfiled/pr488-one-line-typed-escape-collision.md`); its list also names
`src/tracker.rs:2578` and `src/tracker/windows.rs:2321`, which at `b87a43ac` are calls inside those
files' `mod tests` (from `:382` and `:651`), so this record leaves them out. `src/util/terminal.rs`,
`src/status/render.rs`, `src/engine/topology/observe.rs`, `src/main.rs`, `src/events/mod.rs`,
`src/tracker.rs`, `src/tracker/windows.rs` and `src/tracker/transport.rs` are the same at both
commits.

## What #488 changed

#488 fixed the collision where a question is shown, under
`PR488-OPPOSITE-CRITERIA-RENDER-IDENTICALLY` (P2, `correctness`; fixed in its ledger,
`~/selfhost-findings8-20261208/scratch/pr488-body.md:71`). At `b87a43ac`, `render_question` spells a
typed `\u{` as `\u{5c}u{` when the question's text holds a control character other than a tab, line
feed or carriage return (`src/interaction.rs:214-219`), and `waiting_shown` does the same for the
waiting line and the line announcing a question (`:262-267`, `:277`). The other sites above keep
`one_line`'s behaviour, so, in ruling r231's words, "Questions spell a typed `\u{` differently from
`status`" (`~/selfhost-rulings-20261113/r231-pr488-merge-decision/decision.md:47`).

Ruling r231 continuation 1 found one residue inside what r231 accepted
(`~/selfhost-rulings-20261113/r231-pr488-merge-decision/decision-c1.md:21`):

> the shown text does not say whether its question held a control character, so two different
> questions can show alike (a typed `\u{5c}u{` with none; a typed `\u{` beside one). Within one
> question two inputs still show apart, which is the finding's property, and master is no better.

That residue is in the question's display, which #488 changed. It is recorded here because r231
continuation 1 orders the two-questions case added to this note (step 8 point 6, `:36` there).

## Severity

P3 here, though #488's ledger graded `PR488-OPPOSITE-CRITERIA-RENDER-IDENTICALLY` P2: that row was
the question an operator answers, and these sites are report, event and error lines.

## History

`git log -S 'c.escape_default()'` at `2e9980fe` gives two commits of 2026-09-05: `bfc7d65f`, which
added a private `one_line` with this escape to `src/status/render.rs` (`:378` and `:386` at that
commit), and `a564a711` ("fix(status): preserve recorded outcomes and sanitize terminal reports"),
which moved it to `src/util/terminal.rs` (`:7` and `:15` at that commit). first_bad is the earlier,
`bfc7d65f`.

## What the change that takes this up should do

A change to `util::terminal` that decides one spelling for a typed escape at every site of
`one_line`, the question's display included, so that a control character and the typed text of its
escape read apart on any line. It takes
`a_control_character_and_its_escape_typed_out_read_differently`
(`~/selfhost-findings8-20261208/evidence/a-escape-witness/pr488_escape_scheme.rs`) as its regression
test, and keeps what #488's
`engine::tests::opposite_acceptance_criteria_stay_distinguishable_in_the_prompt` and
`interaction::tests::a_typed_escape_reads_apart_from_the_control_it_spells` assert.
