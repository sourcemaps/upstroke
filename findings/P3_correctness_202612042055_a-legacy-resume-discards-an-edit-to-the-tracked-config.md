---
id: LEGACY-RESUME-DISCARDS-A-TRACKED-CONFIG-EDIT
severity: P3
disposition: deferred
category: correctness
pr: 472
reviewed_sha: d24a9067c2bbd5160960e2ff9304d58f4f343e0e
location: src/engine/resume.rs:677
provenance: pre_existing
first_bad:
guard: an engine test that stops a legacy run at a ceiling, edits the tracked upstroke.toml, resumes, and asserts that the file still holds the edit or that the resume refuses, naming the file, before it discards it
---

# A legacy resume discards an operator's edit to the tracked config file

## Failure sequence

1. A legacy run stops at a ceiling. The note records that a legacy report still names
   `[budgets] task_usd` as the key to raise.
2. The operator raises the ceiling in the tracked `upstroke.toml` and resumes with the plain
   command.
3. The resume's interrupted-run cleanup counts the checkout's uncommitted paths, the edited file
   among them, warns `discarded {} uncommitted path(s) left by the interrupted run`, and, with no
   guard holding them, calls `workspace.discard_uncommitted()` (`src/engine/resume.rs:670-678`).
4. The resumed run completes, so the raised ceiling was read, but the file no longer holds the
   edit: the operator's change is gone from the checkout without a commit.

#472's second review pair's frontier lens raised it as `PR472-LEGACY-NOTE-DISCARDS-CONFIG`, P2
against #472, with a witness that extends
`engine::tests::a_task_budget_also_ends_the_run_and_says_which_ceiling_it_was`
(`src/engine/tests.rs:7813`): a legacy run with `--budget 1.0` stops at its task ceiling; the
witness edits the tracked `upstroke.toml` from `task_usd = 0.005` to `task_usd = 1.0` with
`run_usd = 1.0`, resumes with the plain command, and asserts that the run completes and that the
file still holds the edit
(`~/selfhost-fix465-20261202/evidence/review-d24a906/frontier/witness/PR472-LEGACY-NOTE-DISCARDS-CONFIG/`).

The #465 fix lane ran it: rc 101, panicking at the witness's last assertion,
`src/engine/tests.rs:7851:5` in the test as the witness extends it, on master `4c58f99f` and
on #472's head `d24a9067` (`~/selfhost-fix465-20261202/evidence/triage-2/master/results.txt:11`,
`~/selfhost-fix465-20261202/evidence/triage-2/head/results.txt:11`), and the same on #472's head
`9a8bf98a` (`~/selfhost-fix465-20261202/evidence/witness-6-9a8bf98a/`). The note
`~/selfhost-kit/evidence-unfiled/legacy-resume-discards-a-tracked-config-edit.md` records that the
file read `task_usd = 0.005` again.

#472 closed `PR472-LEGACY-NOTE-DISCARDS-CONFIG` as fixed by giving the report's note on editing the
config only on a schema-4 report, held by `a_task_ceiling_stop_is_noted_only_on_a_schema_4_report`
(`src/engine/report/tests.rs:276`). The discard itself is master's, and #472 did not touch it.

## On master

`src/engine/resume.rs` is in the frozen legacy section (`src/engine/resume.rs:3`). At `d62550f1`
the discard is `if guarded.is_none()` then `workspace.discard_uncommitted()?`
(`src/engine/resume.rs:676-677`). The legacy path also ignores `upstroke resume --budget`: that is
`PR472-LEGACY-RESUME-IGNORES-BUDGET-FLAG`, filed on master as
`findings/P2_correctness_202612021152_a-legacy-resume-ignores-its-budget-flag.md`.

## What the change that takes this up should do

Keep an operator's edit to the tracked configuration file across a legacy resume, or refuse, naming
the file, before discarding it. Hold it with an engine test that stops a legacy run at a ceiling,
edits the tracked `upstroke.toml`, resumes, and asserts that the file still holds the edit or that
the resume refused naming it.
