# `src/amend.rs`

Extended notes for [`src/amend.rs`](../../src/amend.rs).
[Source on GitHub](https://github.com/sourcemaps/upstroke/blob/master/src/amend.rs).
The relative link works in a checkout or on GitHub; the GitHub link also works from the published site.

The code is the authority for what it does. The explanatory prose is preserved below.
Each backticked part of a section heading is an exact source excerpt. Search for the final
excerpt within the preceding item when a heading names both an item and a line inside it.

## Module

The library side of `upstroke amend <RUN_ID> <FILE> --dry-run` (Fable ruling r149). It answers
one question: would the run's fold admit an edit to its tasks' text, given as the next record
of its log? The edit is a markdown file with one section per task to edit, each naming its
task with `id=`, read by `plan::markdown::parse_edit_file`. The record asked about is one
`plan_amended` holding one `edit_spec` op per section, in file order. Its other fields are
fixed: amendment `dry-run`, author `human` via `dry-run`, and an empty basis. The author and the
basis are not judged, but the id is, as every amendment's is: if the run's log already holds an
applied amendment named `dry-run`, the fold refuses the record as `AlreadyApplied` before it
reads an op.

**It asks the fold and adds no rule of its own.** The fold's `plan_transition` is what decides
at append time whether a `plan_amended` record is admitted (`EmptyId`, `KeyTwice`, `Unchanged`,
`WrongState`, `OpenGeneration` and the rest of `AmendmentRefusal`). A second copy of those
rules here could drift from the fold, and then this command would answer one thing while the
append did another. So the command reports problems with the file itself, and for everything
else it prints what the fold answers, in the fold's own words (`Observed::would_admit`). The
file problems are only about whether the file describes an edit at all:

- the reader's warnings;
- a file with no section;
- a section whose `id=` is missing or empty, or whose id this run's registry does not have;
- a section that writes `kind`, `tier`, `min`, `depends`, `needs` or `out` with a value other
  than the run's, because an edit changes only title, body, acceptance and path hints.

A differing list is printed as a list of quoted names, so a name that holds a comma does not
read as two.

An attribute that is not written is not compared. The composer does not merge, reorder or
drop sections: two sections naming one task are two ops. The fold checks the ops in file order,
each in full before the next, and answers with the first refusal it meets. So the second op for
a task is refused as `KeyTwice` only if the fold refused nothing before it: if the task's first
section changes nothing, the fold answers `Unchanged` on reaching it and stops there.

**A stopped run is not checked.** Once a log records `run_finished`, the fold admits no record
but `run_resumed` (`FoldError::RunIsOver`). A run that stopped parked on unanswered questions,
or at its budget, is not over: it is resumed, and the resume appends records of its own
before anything else can be. Asking the fold about this log as it stands would only report
`RunIsOver`. That says nothing about the edit. The useful answer is what the fold would say
after the resume, and giving it means folding what the resume would append first. That needs
the fold's help, which is not built. So the command says the run is not checked and gives the
command that resumes it. For a run stopped at its budget, that is the command the run-end
report gives, `upstroke resume <id> --budget <usd>`, written by the report's own
`RunReport::budget_resume_command`, so the two cannot drift; a parked run is given
`upstroke resume <id>`. A run that finished complete or halted is terminal. The fold is asked
about it, and its `RunIsOver` refusal is the true answer.

**Nothing is written.** The module reads through `rundir::resolve_run_id`, the observer's
`observe` and `std::fs::read`, and through nothing else. It appends no record and
writes no file. It takes no lock of its own, but the observer's liveness probe
(`rundir::is_running`) takes one on Unix: before and after each attempt at a stable read of the
log, when the run's lock exists and no process holds it, the probe takes the exclusive side of
the run's cleanup lock without waiting and releases it at once. The observer's read is the
stable reread `upstroke status` uses (`engine::topology::observe`), and a run another process
holds is reported as live, because
its log may have grown since. The module's `#![forbid]` of `clippy::disallowed_methods`,
`clippy::disallowed_types` and `clippy::disallowed_macros` is why this holds at compile time
and does not depend on review. A write primitive, a process start or a print in this file
fails the lint gate, and no `allow` beneath a `forbid` can lower it. The module also names no
`TopologyFold`: the fold it asks is the observer's.

**Every line goes through `util::terminal::TerminalLines`.** A section title, an id or a reader
warning comes from the file, and a display id or the fold's text from the log. None of them
can insert a line break or a terminal control into the report.

## `pub struct DryRun {`

The answer, held with what its report needs: the resolved run id, the committed line count and
the log the observer read, whether another process holds the run, the edits in file order, and
which of four answers it is. These are: the fold would admit the record, the fold would refuse
it, the file is not an edit this run can be asked about, or the run is stopped and was not
checked. The fields are private. A caller reads the answer through `admitted` and `render`.

## `pub fn dry_run(repo_root: &Path, run: &str, file: &Path) -> Result<DryRun, UpstrokeError> {`

In order:

1. Resolve the typed id with `rundir::resolve_run_id`, the resolver `status` and `resume` use.
   Its unknown and ambiguous errors are returned as they are.
2. Observe the run. A log that is not schema 4 is refused: `upstroke amend` reads schema-4
   runs only.
3. Read the file to its end with `std::fs::read`, the read `config::snapshot_file` makes of the
   plan `validate` reads. It is not bounded by the length the file's metadata reports, so an
   edit file piped to the command is read in full; as for a plan, nothing bounds a source that
   never ends. A read error is `UpstrokeError::Io`, and bytes that are not UTF-8 are a refusal
   naming the file. Neither is a file problem, because there is no edit to judge.
4. Compose the edits against the observer's registry.

Then the answer. Any file problem is the answer, and the fold is not asked. Otherwise a run
whose recorded outcome is `Parked` or `BudgetExceeded` is not checked. The match on the
outcome has no wildcard arm, so a new outcome cannot be passed over without a decision. Every
other run is asked about the one record (`Observed::would_admit`), and the answer is the
fold's: admitted, or refused with the refusal's own text.

`Err` is for a run or a file that could not be read. Every answer about the edit, the refusals
included, is an `Ok`.

## `impl DryRun` › `pub fn admitted(&self) -> bool {`

True only when the fold would admit the record. A refusal, a file problem and a stopped run
are all false: in none of them did the fold admit anything.

## `impl DryRun` › `pub fn render(&self) -> String {`

The report, one line at a time. First the run, its committed line count and its log, and a
warning when the run is live. Then the answer:

- **Admit:** each edit with its task's display id and key, and which of title, body,
  acceptance and path hints it changes.
- **Refuse:** the fold's own text, then each edit.
- **File problems:** each problem.
- **Stopped:** why the run was not checked, and the command that resumes it: for a budget stop,
  the run-end report's, from `RunReport::budget_resume_command`.

Last, always, `nothing was appended or written`.
