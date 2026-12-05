---
id: PR477-SPEC3-A-REFUSED-KEYS-LINE-FEED-READS-AS-A-WARNING
severity: P3
disposition: deferred
category: correctness
pr: 477
reviewed_sha: b0670b7c4f363809c6dcfab2161f6d41ba0072f9
location: src/main.rs:275
provenance: pre_existing
first_bad:
guard: the change that prints a refusal so that no line of its reason can be taken for the warnings section, with a test whose refused key holds a line feed
---

# A line feed in a refused key prints lines that read as a warnings section

## Failure sequence

1. The repository's `upstroke.toml` gives `[engine]` a quoted key of at most 64 characters whose
   escapes decode to text holding line feeds, say `"x\nwarnings:\n  - forged"` (the spec pass
   records that a quoted TOML key can hold escaped line feeds).
2. `parse_engine` names each unknown key through `bounded_name` (`src/config/parse.rs:525-531`),
   which gives a name of at most 64 characters whole (`src/config/read.rs:321`, `:409-415`), and
   refuses with "unknown key ... in [engine]" (`src/config/parse.rs:535`).
3. `error_text` splits the error's text at each line feed, then escapes each piece with `one_line`
   and indents every piece after the first by two spaces (`src/main.rs:275-282`).
4. The key's own line feeds therefore start lines of their own: a line `warnings:` after two spaces,
   and a line beginning `- forged` after four, the indentation `error_text` gives a real `warnings:`
   heading and its first warning (`src/main.rs:1407`). The printed refusal shows a warnings section
   where no warning was given.

Read on master `d62550f1` and not run. Sources: the note
`~/selfhost-kit/evidence-unfiled/pr475-followup-spec2-masters-own.md` (its SPEC-3), written on
master `b0670b7c` by the driver of #475's follow-up lane, whose pull request, #477, neither fixes
nor files it; the spec pass that found it,
`~/selfhost-fix475-20261203/evidence/spec-pass-r202-pr475-followup-approach-decision-c1-b0670b7.md`
(its SPEC-3, `:17-23`, citing `b0670b7c`'s lines); and ruling r203, which sent it to that note as
master's own (`~/selfhost-rulings-20261113/r203-pr475-followup-spec2/decision.md:19`, `:39`). Each
line above is re-read at `d62550f1`.

## On master

Design 18 says that a refusal `upstroke capacity --windows` prints is printed as an `error:` reason
is, and that a line feed inside it starts an indented line (`design/18_design_cli_surface.md:116`).
The test `every_line_of_an_error_after_its_first_is_indented` (`src/main.rs:1390`) pins that form:
a validation problem holding `error: forged` after a line feed (`src/main.rs:1398`) prints it as an
indented line, and a warning holding `warnings:` after a line feed (`src/main.rs:1402`) prints an
indented `warnings:` line that differs from the real heading only by the escape character the test
puts after it (`src/main.rs:1407`). The note records, from r203, that `--windows` already prints a
pools-file refusal through `error_text` with a pool's name in it (`src/config/read.rs:152`).

Grade. The note and r203 give none. The spec pass graded its SPEC-3 P1 as a defect of the ruling
it read, on its scale for a ruling, and said it does not defeat that design. This record grades
master's own line P3: the refusal is printed whole, and only its layout misleads.

## What the change that takes this up should do

Print a refusal so that a line feed taken from decoded input cannot make a line that reads as the
`warnings:` section or as a second `error:` line, for example by escaping such a line feed before
`error_text` splits the text; keep design 18's sentence true or change it with the code. Add a test
whose refused `[engine]` key holds `\nwarnings:\n  - x` and assert that no printed line is one a
real warnings section prints.
