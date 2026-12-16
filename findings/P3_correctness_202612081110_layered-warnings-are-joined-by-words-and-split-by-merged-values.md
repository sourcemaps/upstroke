---
id: S11-SPEC-PASS-PRE-EXISTING-COMPARISON-CLASSES
severity: P3
disposition: deferred
category: correctness
pr: 490
reviewed_sha: 491156249cf31514bd4cdcf031b22e2c8bbaf5d4
location: src/config.rs:654-676
provenance: pre_existing
first_bad: 52449ffcdb5692b75d701d2eb9653b583817ff19
guard: a change to the layered load's warning comparison that decides what makes two warnings the same, by the setting that raised each as well as by its words
---

# A layered load's warnings are joined by their words, not their settings, and split by a merged value

## Failure sequence

When a load lays the machine-level settings file beneath the repository's and both passes warn, the
comparison leaves out each warning of the merge that restates one the machine file raised alone
(`src/config.rs:654-676` at `49115624`). It compares the warnings' words. The note
(`~/selfhost-kit/evidence-unfiled/s11-spec-pass-pre-existing.md:22-37`) records two classes of input
where words and settings part; the inputs are its probe's (below).

1. The same words from different settings. The machine file holds a `[[gates]]` entry named `lint`
   and the repository's an entry named `deploy`, each with no `cmd` and the unknown key `foo`, under
   `EngineLimits::TopologyResume`. The missing-field warning names the entry by its index, not its
   name (`[[gates]] entry {n} is missing`, `src/config/parse.rs:364` at `b87a43ac`), so the two
   warnings have the same words and the repository's is left out: one warning, against the machine
   file. The note puts SPEC-2 (`timeout_secs` as two different 17-character strings, each shown as
   `<redacted: 17 characters>`) and SPEC-3 (the `mid` pin twice in the machine file and three times
   in the repository's) in this class: one warning each, the machine file's.
2. Words that change with a merged value (SPEC-4). The machine file holds `[engine]`
   `max_per_pool = 9`, the repository's only `max_parallel = 2`, under
   `EngineLimits::SequentialResume`
   (`~/selfhost-fix-s11-20261207/evidence/specfacts-20261207T2302Z/master-tree.diff:43`). The
   warning about `max_per_pool` quotes its default, which follows the configured parallelism
   (`src/config/parse.rs:677` and `:682-683` at `b87a43ac`): the machine pass says "(default 1)",
   the merge "(default 2)". The words differ, so both are given, the second naming the repository's
   file, which does not hold `max_per_pool`.

## The probe and the trees it ran on

The note records a scratch test, `config::tests::s11_probe_spec_pass_inputs`, "added to master
`49115624` and to S11's prototype (never committed), run once each at 2026-12-07 about 23:02Z"
(`~/selfhost-kit/evidence-unfiled/s11-spec-pass-pre-existing.md:41-44`). Its four files carry no
`SHA256SUMS`; their SHA-256, read on 2026-12-08, are in
`~/selfhost-findings8-20261208/evidence/c-s11-probe/probe-files.txt`: `master.log` `b2ec21bd`,
`head.log` `74ae4ed2`, `master-tree.diff` `81545432`, `head-tree.diff` `13a088fa`.

Both runs were on `49115624`'s tree. Each diff's `index` line starts `src/config.rs` from blob
`093598c7c`, and `head-tree.diff` starts `src/config/parse.rs` from `13c5749ad`: the blobs of those
files at `49115624` (`git rev-parse`). The master run was `49115624` with the probe added
(`src/config.rs` blob `173ddd0c4`); the head run was `49115624` with S11's uncommitted prototype and
the probe (blobs `14bcc4c37` and `a8957757f`). Both were rebuilt from the diffs to those blobs
(`~/selfhost-findings8-20261208/evidence/c-s11-probe/blobs.txt`, `rebuilt.txt` there).

Neither tree is master's. `git diff --stat 49115624 b87a43ac -- src/config.rs src/config/` gives 3
files changed, 635 insertions and 143 deletions: `src/config.rs` 539 lines, `src/config/parse.rs`
161 and `src/config/read.rs` 78 (#489's change to that file); #490's head `4d2d31e3` has the same
three blobs as `b87a43ac` (`~/selfhost-findings8-20261208/evidence/c-s11-probe/diffstat.txt`). The
rebuilt prototype also differs from `b87a43ac` in `src/config.rs` and `src/config/parse.rs`
(`proto-vs-b87-config.diff` and `parse-proto-vs-b87.diff` there): at `b87a43ac` the counting writer
`Measured` sits in `src/config/parse.rs`, `restates` orders its checks differently, and the tests
differ. So the results below are those two trees' only; `b87a43ac` was not probed.

| input | the master run (`master.log`) | the prototype run (`head.log`) |
|---|---|---|
| SPEC-1, the machine file's path as the unknown key | 2 warnings, one per file (`:5-7`) | 1, the machine file's (`:5-6`) |
| SPEC-1 with `foo` | 1, the machine file's (`:8-9`) | 1, the machine file's (`:7-8`) |
| SPEC-2 | 1, the machine file's (`:10-11`) | 1, the machine file's (`:9-10`) |
| SPEC-3 | 1, the machine file's (`:12-13`) | 1, the machine file's (`:11-12`) |
| SPEC-4 | 4: 2 naming the machine file, 3 the repository's (`:14-18`) | 4: 2 naming the machine file, 3 the repository's (`:13-17`) |
| SPEC-11, `typo = 1` against `typo = 2` | 1, the machine file's (`:19-20`) | 1, the machine file's (`:18-19`) |
| SPEC-9, no `cmd` and two key lists that join alike | 1, the machine file's (`:21-22`) | 2, one per file (`:20-22`) |

In SPEC-4 one warning names both files (`machine-level settings from <M> apply beneath <R>`), so the
counts naming each file add to more than 4. The SPEC-4 warnings about `max_per_pool` end
"(default 1)" against the machine file and "(default 2)" against the repository's in both runs
(`master.log:16`, `:18`; `head.log:15`, `:17`).

## On master

At `b87a43ac` the comparison is `src/config.rs:652-662`: when both passes warned,
`merged_warnings.retain` (`:657`) drops each of the merge's warnings that `restates` one of the
machine pass's (`:660`). `restates` (`:721-733`) asks for the same first key name (`:727`), the same
words before and after the file (`:728-729`), the same key names in order (`:730`) and each file's
own text at its place (`:731-732`). It reads key names, not values. The missing-field warning names
the entry by its index and carries the entry's unknown keys only (`Keys::Gate(g.unknown)`,
`src/config/parse.rs:383`); SPEC-3's duplicate-pin warning carries none (`Keys::None`,
`src/config.rs:1022-1027`). By that reading, not by a run, SPEC-1 with `foo`, SPEC-3 and SPEC-4
stand at `b87a43ac`; SPEC-2's warning was not traced there.

Two tests at `b87a43ac` were read for this record and not run.
`config::tests::a_gate_keys_value_is_not_compared` (`src/config.rs:4477`) loads `typo = 1` in the
machine file against `typo = 2` in the repository's under `EngineLimits::TopologyResume` and
`EngineLimits::SequentialResumeWithRecordedGates`, and asserts one warning holding "unknown key",
against the machine file (`:4499-4507`).
`config::tests::a_warning_whose_words_after_its_file_differ_is_kept` (`:3725`) loads SPEC-4's two
files and asserts a warning holding `max_per_pool = 9` that ends "(default 2)" (`:3733-3738`).
`design/17_design_configuration_reference.md:194-198` at `b87a43ac` says: "When the settings laid
together are read without a refusal and raise a warning the machine-level file raised alone, with
the same words either side of the file it names and the same keys, that warning is left out, so it
is given once and against the machine-level file; every other warning they raise is given, against
the repository's file." Both classes fit those words.

## Raised by

Ruling r236 continuation 1, on S11 (#490), pins "Two warnings with equal words and equal key names
are one warning, whichever entries raised them, as on master. SPEC-1 to SPEC-4 are not fixed here."
and asks for this note (`~/selfhost-rulings-20261113/r236-s11-approach/decision-c1.md:29-30`); its
design sentence is not to say "given once" without the condition, since "SPEC-4 breaks it" (`:42`).
S11's lane wrote the note on 2026-12-07; it leaves severity, filing and disposition to the findings
lane (`~/selfhost-kit/evidence-unfiled/s11-spec-pass-pre-existing.md:16-20`), and this record files
it P3 `correctness`, deferred. #490 merged as `b87a43ac` from head `4d2d31e3`; a copy of its body
lists SPEC-1 to SPEC-4 as out, `master`'s (`~/selfhost-findings8-20261208/scratch/pr490-body.md:9`),
with its own findings PR478-WARNING-PATH-REWRITES-KEY and PR478-GATE-KEY-LIST-COLLISION `fixed`
(`:61-62`) and PR490-SUFFIX-COMPARISON-UNGUARDED, SPEC-4's input, `fixed` with
`a_warning_whose_words_after_its_file_differ_is_kept` as its guard (`:70`).

first_bad is `52449ffc` (2026-11-23, "feat(capacity): track capacity for the machine, with a tracker
outside the engine"), the one commit `git log -S restated 49115624 -- src/config.rs` gives. There
the comparison first appears: each machine warning with the machine file's path rewritten to the
repository's (`src/config.rs:590-598` at `52449ffc`) and the merge's warnings filtered on whole-text
equality (`:603`), so warnings were joined by their words from that commit. The note gives no
first_bad.

## What the change that takes this up should do

Decide what makes two warnings of a layered load the same, by the setting that raised each as well
as by its words: a repository warning about its own entry or setting is not left out because a
different machine entry or setting raised the same words (SPEC-1 with `foo`, SPEC-2, SPEC-3), and a
machine-file setting whose warning's words follow a merged value is given once, against the file
that holds it (SPEC-4). Change `design/17_design_configuration_reference.md:194-198`'s sentence and
`a_warning_whose_words_after_its_file_differ_is_kept` with the decision, and keep the probe's seven
inputs as tests, each run on master first. `a_gate_keys_value_is_not_compared` is outside the note's
two classes: it is SPEC-11's test, which r236 continuation 1 asks for, with values never compared
and one warning, the machine file's
(`~/selfhost-rulings-20261113/r236-s11-approach/decision-c1.md:27`, `:30`, `:35`).
