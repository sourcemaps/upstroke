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
applied amendment named `dry-run` and the run is unfinished, the fold refuses the record as
`AlreadyApplied` before it reads an op. The fold rejects a finished run first as `RunIsOver`.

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
  than the run's, because an edit changes only title, body, acceptance and path hints. A `needs`
  or `out` written empty is a written value, so written over a task that has names there it is a
  problem.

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
resume that takes an edit file, which asks the fold itself after its recovery and before it
dispatches anything: the command that resumes the run, with `--amend <file>` after it. `<file>` is
printed as written and no path is put into the command: a path is not shell text, and an edit read
from a pipe cannot be read again. `resume_hint` words the command from the run's id, its
outcome and the stop's recorded kind (`Observed::budget_stop`), and is handed nothing else. For a
run stopped at its budget, that is the command the run-end report gives for the same stop,
written by the report's own `RunReport::budget_stop_resume_command`, so the two cannot drift:
`upstroke resume <id> --budget <usd>` for a stop at the run ceiling, and `upstroke resume <id>`,
with no `--budget`, for a stop at a task ceiling or one whose kind is not recorded. A stop whose
kind is not recorded is only that function's fallback for `None`, and the dry run never reaches
it: it reads schema-4 runs only, whose fold ends a run at its budget only while a stop record of
the current epoch stands. The fold admits `run_finished` only at the outcome it derives
(`check_run_finished`), it derives `BudgetExceeded` only while that record stands
(`budget_stop_is_current`), and a resume clears the stop and the finish together, so a run whose
recorded outcome is `BudgetExceeded` always has a stop, and the stop records its kind. For a stop
at a task ceiling, the note line follows the command, from the report's own
`RunReport::budget_stop_resume_note`, as the run-end report prints it under the same command: a
run ceiling given on an earlier command line and a config given to an earlier resume are not kept
by this resume, and giving them again on the command keeps them. The dry run always prints it for
a task-ceiling stop, since it reads schema-4 runs only, the only runs the run-end report prints it
for. A parked run is given
`upstroke resume <id>`, and no note. A run that finished complete or halted is terminal. The fold
is asked about it, and its `RunIsOver` refusal is the true answer.

**Nothing is written.** The module reads through `rundir::resolve_run_id`, the observer's
`observe` and `std::fs::read`, and through nothing else. It appends no record and
writes no file. It takes no lock of its own. The observer probes liveness (`rundir::is_running`)
before each stable-read attempt and again only if both reads succeed. Either read error ends the
attempt immediately. On Unix, if the probe finds the run's lock unheld, it checks the cleanup
lock. If the cleanup lock file opens for reading and writing, the probe tries to acquire the lock
exclusively without waiting. If it acquires the lock, it releases it immediately and reports no
live run. A missing cleanup lock file also means no live run. Any other open error or failed
acquisition, including contention from a shared holder, makes the probe report the run as live.
The observer's read is the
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
- **Stopped:** why the run was not checked, and the resume that takes an edit file, which asks the
  fold itself after its recovery and before it dispatches anything: the command that resumes the
  run, for a budget stop the run-end report's for the same stop, from
  `RunReport::budget_stop_resume_command` (`--budget <usd>` for the run ceiling, none for a task
  ceiling), with `--amend <file>` after it, printed as written. For a task-ceiling stop the note
  line always follows it, on a line of its own and not indented, from the report's own
  `RunReport::budget_stop_resume_note`: the note the run-end report prints under the same command.
  A run-ceiling stop and a parked run get no note.

Last, always, `nothing was appended or written`.

## `pub struct Offer {`

The library side of `upstroke resume <RUN_ID> --amend <FILE>` (Fable ruling r158): an edit
composed for a resume, held until the resume takes it. It holds the resolved run id, the committed
line count and the log the observer read, that log's `run_started` record, the file, the edits in
file order, and either the ops composed from them or the file's problems. The record is copied out
of the observation once, because the offer outlives it. It also holds, for each task it edits, that
task's registry entry as read: one per task however many sections name it, in order of first
mention, cloned once because the offer outlives its observation. It holds no answer of the fold's,
because the offer
never asks the fold. The fields are private. A caller reads the offer through `render` and hands
it to a resume through `apply_to`.

## `pub fn offer(repo_root: &Path, run: &str, file: &Path) -> Result<Offer, UpstrokeError> {`

It reads the file first, with the read `dry_run` makes, then the run, through the resolver and
the observer `dry_run` uses, and then composes the edits against the observer's registry exactly
as the dry run does. All of it comes before the resume takes its locks. It takes no lock of its
own; what the observer's liveness probe does is said under **Nothing is written** above. It never
asks the fold and does not look at the run's outcome: a run parked or stopped
at its budget is offered as any other is, because the resume it feeds is what continues it.
`an_offer_reads_a_stopped_run_and_changes_nothing_on_disk` holds that, and that it writes nothing.

Its refusals are errors, and no offer is built from one: a file that cannot be read
(`UpstrokeError::Io`, naming the file) or is not UTF-8, the resolver's unknown and ambiguous ids,
a log that records no task registry, and a log this binary does not read as schema 4. A log of
schema 1 to 3, or one whose header cannot be probed, is refused here, before the resume's own
router (`route_resume`) would refuse the amendment, because the observer reads schema-4 runs only:
the refusal names the run and `upstroke resume --amend`, and says nothing was locked, appended or
dispatched. A log of a newer schema is the observer's own refusal, which names the log's schema,
the schema this binary reads up to, and the log.

Composing before the lock is sound. Task keys never move, so the key an op names is still the
task its section named when the resume holds the run. The six attributes the composer compares,
`kind`, `tier`, `min`, `depends`, `needs` and `out`, are ones no text edit changes, so the run's
values they were compared with are still the run's under the lock. And the text is judged again:
the resume offers the record to the fold under its lock, and the fold answers as of the log it
holds then. Of what the offer itself compared and printed, one thing can stop being true by the
time the resume holds the run: that each task it named is the task it read, with the text its list
was compared with. So `apply_to` hands the resume each entry as read (`composed_over`), and
`TopologyRun::offer_amendment` refuses the record, under the lock, when the log it holds has
another entry at that key. What the fold judges (a task's state, its generation, the queue, a
finished run) can change too, and the fold or the resume's recovery answers for that as of the log
it holds.

## `impl Offer` › `pub fn render(&self) -> String {`

The report, one line at a time through `util::terminal::TerminalLines`, so nothing from the file
or the log can break a line or reach the terminal as a control. First the run, its committed line
count and its log. Then one of two endings:

- **File problems:** their count and the file, each problem as the dry run words it, and last
  `nothing was appended or dispatched`.
- **Edits:** how many and from which file, each edit with its task's display id and key and which
  of title, body, acceptance and path hints it changes, and last that the resume checks that each
  task is still as this offer read it, then offers the edits to the run's fold after its recovery
  and before it dispatches anything, and that a refusal ends it there.

No line says what the fold would answer: the offer never asked it.

## `impl Offer` › `pub fn apply_to(self, basis: String, opts: &mut ResumeOptions) -> Result<bool, UpstrokeError> {`

With file problems it sets nothing and returns `false`. Otherwise it sets `opts.run_id` to the
full id the offer resolved, so the resume acts on the run the offer read and not on the prefix
the operator typed, and sets `opts.amendment` to one `plan_amended` record: the id `amendment_id`
derives, author `human` via `resume --amend`, the basis as given, and the ops in file order. It
also sets `opts.composed_from` to the `run_started` record of the log the offer read, and
`opts.composed_over` to the registry entries the offer read. Then it returns `true`. It is an
`Err` only when the ops cannot be encoded for their id.

The `amendment`, `composed_from` and `composed_over` fields of `ResumeOptions` are `pub(crate)`,
so `apply_to` is the only way a caller outside the crate hands a resume a record, and it always
hands the three together. The resume offers the record only if `composed_from` is the `run_started`
of the log it holds and no entry in `composed_over` differs from that log's entry at its key
(`TopologyRun::offer_amendment`). So options aimed at another run after `apply_to` amend nothing,
and options aimed at a copy of the same run, in this repository or another, amend that copy when
its `run_started` and the entries the offer read are its own: the checks compare records and
entries, not where a log is.

## `fn amendment_id(basis: &str, ops: &[AmendOp]) -> Result<AmendmentId, UpstrokeError> {`

The id is `a-` and the first 32 hex digits, in lower case, of a SHA-256 over a fixed domain
(`AMENDMENT_DOMAIN`) and the JSON of the basis and the ops. The fold refuses a record whose id its
log already holds (`AlreadyApplied`), so the same basis and edits are applied to a run once.
`the_same_basis_and_edits_give_one_amendment_id_and_another_basis_another` holds the derivation.

An amendment's id is derived from its basis and its edits, so the same basis and edits are
applied to a run once. Offered again to a run that still resumes, they are refused, whatever was
amended in between: as already applied when the fold is reached, or first by the resume itself when
a task they edit is not as that offer read it; a run that has completed or halted refuses the resume
itself, as it refuses any. Under a different `--basis` the same edits are a new amendment, and the
fold judges it as any other: it is admitted only if every edit changes its task's text as it then
stands. A file with other text is a
new amendment and replaces the tasks' text whole, which is the operator's act. The dry run asks
under its own fixed id and does not report an amendment as already applied.

When the fold refuses the record, the resume ends with nothing dispatched. Two of its refusals
have a retry:

- `AlreadyApplied`: this amendment is in the log. Resume without `--amend`.
- `Unchanged`: nothing of this offer was applied. Remove or correct that task's section and offer
  again.
