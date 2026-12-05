---
id: PR477-SPEC19-THE-STRICT-LOADER-DROPS-MACHINE-WARNINGS-ON-A-REFUSAL
severity: P3
disposition: deferred
category: correctness
pr: 477
reviewed_sha: b0670b7c4f363809c6dcfab2161f6d41ba0072f9
location: src/config.rs:622
provenance: pre_existing
first_bad:
guard: the change that gives a refusal of the machine-level or merged settings the warnings gathered before it, with a test that refuses machine-level settings after a warning
---

# A refusal of the machine-level settings drops the warnings they gave before it

## Failure sequence

1. The machine-level settings file gives `[engine]` an unknown `shell` and an `on_task_failure`
   that is neither `halt` nor `continue`.
2. `load_captured_with` reads the machine-level settings through `interpret` into a vector of its
   own, `machine_warnings` (`src/config.rs:615-621`).
3. `parse_engine` adds the unknown shell's warning to that vector (`src/config/parse.rs:544-545`),
   then refuses the `on_task_failure` value (`src/config/parse.rs:555-559`).
4. The `?` at `src/config.rs:622` returns the refusal. The vector reaches the caller's only at
   `src/config.rs:697`, after the merged settings are read, so the warning is dropped with it.
5. The run gives the refusal the caller's vector (`src/validate.rs:117`), which lacks the warning:
   the `error:` line is printed without the shell's warning.

The same two values in the repository's `upstroke.toml` keep the warning: with no machine-level
settings, `interpret` is given the caller's vector (`src/config.rs:613`), so the warning is in it
when the refusal returns. A refusal of the merged settings (`src/config.rs:643`) also returns
before `src/config.rs:697`, dropping `machine_warnings` and the merged settings' own vector
(`src/config.rs:635`). Read on master `d62550f1` and not run.

## On master

This is not CW-05. CW-05
(`findings/P3_correctness_202612030656_a-refused-configuration-drops-the-warnings-gathered-before-it.md`)
is recorded at `src/config.rs:551`, the report's fallback, and the spec pass records that resolving
it would leave this case intact. Sources: the note
`~/selfhost-kit/evidence-unfiled/pr475-followup-spec2-masters-own.md` (its SPEC-19), written on
master `b0670b7c` by the driver of #475's follow-up lane, whose pull request, #477, neither fixes
nor files it; and the spec pass that found it,
`~/selfhost-fix475-20261203/evidence/spec-pass-r202-pr475-followup-approach-decision-c1-b0670b7.md`
(its SPEC-19, `:145-152`). Both cite `b0670b7c`'s lines (`src/config.rs:615`, `:654`;
`src/config/parse.rs:526`, `:538`); each line above is re-read at `d62550f1`.

Grade. The note gives none. The spec pass graded its SPEC-19 P2 as a statement of the ruling it
read that is false of master, and said it does not defeat that design. This record grades master's
own line P3: the refusal is printed, without a warning the same values would show from the
repository's file.

## What the change that takes this up should do

Give a refusal of the machine-level or the merged settings the warnings gathered before it, as a
refusal of the repository's settings already has them, for instance by moving `machine_warnings`
into the caller's vector on the error path too. Add a test that refuses machine-level settings
after a warning and asserts the warning comes back with the refusal.
