---
id: UNKNOWN-KEY-FIX-VALUES-AND-NAMES-PRINTED-WHOLE
severity: P3
disposition: deferred
category: security-trust
pr: 478
reviewed_sha: b70ebb328740a67d09abe73b2e15feecb0de4a0e
location: src/config/read.rs:261
provenance: pre_existing
first_bad:
guard: the change that applies decisions 1 and 2 of ruling r226's continuation 1 (the last section); made alone, as a security-trust fix
---

# Config values and pool or gate names are printed whole at any length

## Failure sequence

1. A value or a name the operator wrote in the settings or the pools file holds a long secret
   pasted by mistake: a pool's name or its `agent`, a gate's `name`, `[engine] shell` or
   `[routing.strategy] mode`.
2. The loader formats each whole into a warning; the capacity listing also echoes a pool's name and
   agent and the strategy mode, on purpose.
3. `upstroke capacity` exits 0 and prints the value whole on standard output. Nothing redacts it.

Run by #478's lane on `b70ebb32` at 2026-12-04T06:38:39Z, with
`upstroke capacity --config repo.toml --pools pools.toml` and the repository's fake 65-character
credential as the value: every case exits 0 and prints it whole
(`~/selfhost-fix-unknown-key-20261204/evidence/names-master/`, with `SHA256SUMS`). Noted in
`~/selfhost-kit/evidence-unfiled/unknown-key-fix-values-and-names-printed-whole.md` as a
different flaw from `UNKNOWN-POOL-KEY-NAMED-WHOLE`, which #478 fixed: that one is an unknown key
named whole, this one a value or a name. It is not a row of #478's ledger; #478 bounds keys only.

## On master

The sites, re-read at `486a43f5` (the note cites `b70ebb32`'s lines):

| Case | Where | What prints it |
|---|---|---|
| a pool's `agent` | `src/config/read.rs:263` | the no-adapter warning, and the listing's agent lines |
| a gate's `name` | `src/config/parse.rs:400`; lines 416, 432 and 444 read, not run | the `[[gates]]` entry's warning |
| `[engine] shell` | `src/config/parse.rs:545` | the unknown-shell warning |
| `[routing.strategy] mode` | `src/config.rs:939` | the unknown-mode warning, and the `strategy:` line |

A pool's name is no longer a row. #485 (merged as `486a43f5`) names a pool past 64 characters by its
length, as `[pools.<redacted: N characters>]`, in every refusal and warning `parse_pool` writes
that names the pool (`src/config/read.rs:135`), and so fixed `PR478-POOL-REFUSAL-PRINTS-TABLE-NAME`.
A name of 65 spaces gets the blank-name refusal instead, which prints no name
(`src/config/read.rs:129-133`); ruling r226's continuation 1 accepted that case
(`~/selfhost-rulings-20261113/r226-pool-refusal-approach/decision-c1.md:77`). After load, the
capacity report and `capacity --windows` print the name whole. That is decision 3 below
(`design/17_design_configuration_reference.md:36`), not this finding.

Read, not run, by the lane: a pool's `kind` text (`src/config/read.rs:153`), a window's text (line
165) and a `sources` entry (line 175), and a pin's `agent` (`src/config.rs:957`), are formatted
whole the same way. `docs/internals/config/read.md:444`: a value, and a gate's name, are not keys
`bounded_name` names.

The note grades it P3 at most: unlike a key, each is a value or a name the operator chose, and the
listing echoes several on purpose; a credential lands there only by a paste into a value, which the
warnings and the listing above do not bound (`LONGEST_QUOTED_VALUE`, `src/config/read.rs:324`, is
for a refusal's quoted value).

## What the change that takes this up should do

Ruling r226's continuation 1 decided the design question for both this file and
`PR478-POOL-REFUSAL-PRINTS-TABLE-NAME` (2026-12-07, its "The names decision, for both files"):

1. A name the operator chose is held to 64 characters in the loader's own refusals and warnings, and
   past that shown as `<redacted: N characters>`. A pool's name was #485's change. A gate's `name`
   (`src/config/parse.rs:400-444`) is this change.
2. A value the loader's own refusal or warning quotes because it is none of the setting's words is
   held to 16 in that message, as an unknown variant is
   (`design/17_design_configuration_reference.md:271`). This change.
3. After load a pool's name is its identity. The capacity report, `--windows`, pre-flight, `status`
   and the tracker print what master prints today, and neither pull request changes them.

Decision 2's sites, read and not run (lines at `486a43f5`):

- in the pools file: a pool's `kind` (`src/config/read.rs:153`), its `window` (`:165`), a `sources`
  entry (`:175`), its `usage_provider` (`src/capacity.rs:197`, reached at `src/config/read.rs:250`),
  and an `agent` with no adapter (`src/config/read.rs:263`);
- a pin's `agent` (`src/config.rs:957`, `src/error.rs:119`);
- in the settings: `[engine] shell` (`src/config/parse.rs:545`), `[engine] on_task_failure`
  (`src/config/parse.rs:559`), `[capacity] scope` (`src/config/parse.rs:291`), and
  `[routing.strategy] mode` (`src/config.rs:939`).

The report is not in decision 2. An agent with no adapter stays as the capacity listing prints it
(`src/capacity.rs:963`, `:1030`). The rule for the report is "what master prints", not "as written":
master already trims and case-folds a pool's `kind` (`src/capacity.rs:42`, `:55`) and escapes
non-ASCII characters in `--windows`' JSON (`src/tracker/windows.rs:197`).
