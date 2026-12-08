---
id: PR477-SPEC2-WARNED-ERROR-SOURCE-AFTER-THE-LAST-WARNING
severity: P3
disposition: deferred
category: correctness
pr: 477
reviewed_sha: b0670b7c4f363809c6dcfab2161f6d41ba0072f9
location: src/error.rs:36
provenance: pre_existing
first_bad:
guard: the change that prints a warned refusal's source chain on the refusal's own lines, with a test of the printed text of a warned I/O refusal
---

# A warned refusal's source text is printed at the end of its last warning

## Failure sequence

1. The repository's `upstroke.toml` gives `[engine]` an unknown `shell`, `"bogus"`, and the pools
   file the configuration reads is not UTF-8 (the spec pass's case, below, names the pools file
   explicitly).
2. The repository's settings are read with the caller's own vector of warnings
   (`src/config.rs:613`), and `parse_engine` adds the unknown shell's warning to it
   (`src/config/parse.rs:544-545`).
3. The loader then reads the pools file (`src/config.rs:702`). Its text is asked for
   (`src/config/read.rs:84`), and text that is not UTF-8 is refused as `UpstrokeError::Io`, whose
   source is an I/O error reading "stream did not contain valid UTF-8" (`src/config.rs:1089-1098`).
   That refusal's own message already ends with its source's text (`src/error.rs:97`).
4. `src/validate.rs:117` gives the refusal the warnings gathered so far: `with_warnings` wraps it
   in `UpstrokeError::WithWarnings` (`src/error.rs:200-203`), a transparent variant
   (`src/error.rs:166-167`).
5. `WarnedError`'s Display writes the refusal, then `warnings:` and each warning
   (`src/error.rs:21-32`). Its `source()` gives the refusal's own source, the I/O error
   (`src/error.rs:34-38`).
6. `error_text` formats the error as `{error:#}` (`src/main.rs:275`), which writes each source's
   text after the Display text, after ": ". The last line printed is the shell's warning with
   ": stream did not contain valid UTF-8" at its end: a cause that belongs to the refusal, printed
   as part of a warning.

Read on master `d62550f1` and not run. Sources: the note
`~/selfhost-kit/evidence-unfiled/pr475-followup-spec2-masters-own.md` (its SPEC-2), written on
master `b0670b7c` by the driver of #475's follow-up lane, whose pull request, #477, neither fixes
nor files it; the spec pass that found it,
`~/selfhost-fix475-20261203/evidence/spec-pass-r202-pr475-followup-approach-decision-c1-b0670b7.md`
(its SPEC-2, `:9-15`, citing `b0670b7c`'s lines); and ruling r203, which sent it to that note as
master's own (`~/selfhost-rulings-20261113/r203-pr475-followup-spec2/decision.md:18`, `:39`). Each
line above is re-read at `d62550f1`.

## On master

The test `warnings_preserve_the_typed_refusal_and_its_original_source_chain` (`src/error.rs:213`)
asserts that a warned I/O refusal keeps its source (`src/error.rs:224-225`); the text it expects
(`src/error.rs:227-230`) is the Display alone, not what `error_text` prints. For an I/O refusal
with no warnings, `src/main.rs:1383-1386` expects the source's text twice on the one line, once
from the message and once from the chain. r203 records that giving the warned error no source
changes the first test's assertion for every command
(`~/selfhost-rulings-20261113/r203-pr475-followup-spec2/decision.md:18`).

Grade. The note and r203 give none. The spec pass graded its SPEC-2 P1 as a defect of the ruling
it read, on its scale for a ruling, and said it does not defeat that design. This record grades
master's own line P3: the refusal and each warning are printed, and one warning's line carries a
cause that is not its own.

## What the change that takes this up should do

Print a warned refusal's causes with the refusal, not after its last warning. Whether `WarnedError`
keeps a source is the change's choice; r203 records that dropping it changes `src/error.rs:213`'s
assertion for every command. Add a test of `error_text` with a warned I/O refusal that asserts the
last line printed is the warning alone.
