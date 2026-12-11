# `src/main.rs`

Extended notes for [`src/main.rs`](../../src/main.rs).

The code is the authority for what it does; this file is the whole of its prose, moved out of
the source verbatim. Each section is headed by the line of code the comment sat above, spelled
as it is in the source, so the heading is the grep string that finds the code.

Command and argument descriptions also remain in explicit Clap attributes in the source:
they generate the installed CLI's short and long help. The notes preserve the longer prose.

## `#![forbid(non_local_definitions)]`

The binary crate's copy of the library root's line (see
[`lib.md`](lib.md)): this file is the root of its own crate, and a lint
level stated in `src/lib.rs` does not reach it. Added on 2026-09-26 (PR
#325) and pinned by
`effects::tests::every_crate_root_forbids_non_local_definitions`, which
reads every target root `cargo metadata` reports.

## `#![allow(`

upstroke — headless orchestration engine for AI coding agents.
Copyright 2026 Cameron Lambert
SPDX-License-Identifier: Apache-2.0
Licensed under the Apache License, Version 2.0; see LICENSE and NOTICE, or
<http://www.apache.org/licenses/LICENSE-2.0>.
LEGACY-EFFECT: this module is in the **frozen legacy section** of
`effects/allowlist.toml`, which carries its justification and the condition
under which the section shrinks. `decisions.effect_site_inventory.mechanism` (2).

## `const EXIT_PARKED: u8 = 2;`

§12: a run that ends with tasks parked on unanswered questions completed
neither cleanly nor in error. CI has to be able to tell the difference, so
it gets its own status.

## `const EXIT_BUDGET: u8 = 3;`

§13: a run stopped by its own budget completed neither cleanly, in error,
nor waiting on a human. CI has to tell "your ceiling stopped it" from "a task
failed" without parsing prose — and `upstroke resume --budget` is what it does
about it, which is different from what it does about either of the others.

## `enum Command` › `Connect {`

Discover installed agent CLIs and write ~/.upstroke/pools.toml

## `enum Command` › `force: bool,`

Replace an existing pools file that differs from what this would
write. Without it, connect prints the difference and refuses.

## `enum Command` › `pools: Option<PathBuf>,`

Pools file path (default: ~/.upstroke/pools.toml)

## `enum Command` › `Capacity {`

Show every pool: remaining estimate, resets, and what each strategy would do

## `enum Command` › `config: Option<PathBuf>,`

Repo config path (default: ./upstroke.toml, optional)

## `enum Command` › `pools: Option<PathBuf>,`

Pools file path (default: ~/.upstroke/pools.toml)

## `enum Command` › `refresh: bool,`

First ask each pool's usage_provider over HTTPS (through curl) and store what
it reports. Its requests are the only network requests upstroke makes of its
own; a request made under --windows is made by the Claude Code or Codex it
starts, as an agent's requests in a run are the agent's

This is the capacity tracker (DESIGN.md §13), and the arm below is its one
caller: `upstroke::tracker::refresh` is on the effect denylist, this file's
allowance of `disallowed_methods` is what admits the call, and
`tracker::tests::only_the_cli_reaches_the_tracker` fails if any other
production file names the module. The arm supplies the two things the tracker
is deliberately not given the means to reach for itself: a host Runner to
start `curl` through, and the one read of the process environment, for the
variable a pool names in `usage_token_env`.

## `enum Command` › `windows: bool,`

Ask each Claude Code and Codex subscription pool's own CLI for its usage
windows and print them as JSON in place of the report. No prompt is sent and
upstroke stores nothing. A pool that is not asked carries the reason, and
under a container runner none is asked. A pool's reading is of the login its
credential directory held when the answer was made. Claude Code's answer
carries one time for all its figures (as_of); Codex's carries none, and its
as_of is null

## `enum Command` › `scope: Option<Scope>,`

Which runs feed the estimates, overriding [capacity] scope: every run on this
machine, or this repository's alone

## `enum Scope {`

The flag's two values. A type of this file rather than `capacity::Scope`
with a `ValueEnum` derive, so that the library's vocabulary does not depend
on the argument parser; `chosen` maps one to the other. It is a private
method and not a `From` impl because `effects/wrappers.toml` classifies this
file's callables by bare name, and a second `from` beside `Interaction`'s
would be a name two callables bear.

## `enum Command` › `Validate {`

Parse a plan, resolve routing, and print the task table (no execution)

## `enum Command` › `plan: PathBuf,`

Path to the plan file (annotated or bare markdown)

## `enum Command` › `emit_json: bool,`

Write plan.normalized.json (the IR) to the current directory

## `enum Command` › `config: Option<PathBuf>,`

Repo config path (default: ./upstroke.toml, optional)

## `enum Command` › `Run {`

Execute a plan sequentially: run branch, agent per task, commit per task

## `enum Command` › `plan: PathBuf,`

Path to the plan file (annotated or bare markdown)

## `enum Command` › `dry_run: bool,`

Everything except agents: parse, route, and print the preview at
zero spend

## `enum Command` › `config: Option<PathBuf>,`

Repo config path (default: ./upstroke.toml, optional)

## `enum Command` › `interaction: Option<Interaction>,`

Override [interaction] mode; `never` is the CI setting — questions
park their tasks and the run reports them instead of waiting

## `enum Command` › `budget: Option<f64>,`

Ceiling on api-equivalent dollars, overriding [budgets] run_usd.
The run stops (exit 3) before the attempt that would cross it

## `enum Command` › `Resume {`

Continue a run that was interrupted, parked, or stopped at its budget

## `enum Command` › `run_id: String,`

Run id, or any unambiguous prefix of one

## `enum Command` › `config: Option<PathBuf>,`

Repo config path (default: the one the run recorded)

## `enum Command` › `budget: Option<f64>,`

Raise the ceiling and continue. Budgets are re-derived at resume
rather than inherited from the stopped run

## `enum Command` › `amend: Option<PathBuf>,`

Edit file to apply before anything is dispatched: one section per task
in the plan's markdown grammar, each naming its task with id=. If the
run's fold refuses it, the resume ends with nothing dispatched

## `enum Command` › `basis: Option<String>,`

Why the plan is amended, recorded with the amendment (needs --amend).
The same basis and edits are applied to a run once; under another
basis they are a new amendment, admitted only if every edit changes
its task's text as it then stands

The flag is accepted only with `--amend`, and without it the record's
basis is empty.

## `enum Command` › `Status {`

Show a run: what happened, what it cost, and what it is waiting for

## `enum Command` › `run_id: Option<String>,`

Run id or prefix; omit for the most recent run

## `enum Command` › `follow: bool,`

Stream events as they are appended, ending when the run finishes

## `enum Command` › `ExportDecisions {`

Export one settled run's local routing decisions to stdout

## `enum Command` › `run_id: String,`

Run id, or any unambiguous prefix of one

## `enum Command` › `format: ExportFormat,`

Output encoding (default: jsonl)

## `enum Command` › `Answer {`

Answer a question a run is parked on (§12)

## `enum Command` › `question_id: String,`

Question id, or any unambiguous prefix of one

## `enum Command` › `option: Option<usize>,`

Pick one of the question's numbered options

## `enum Command` › `text: Option<String>,`

Answer in your own words

## `enum Command` › `decline: bool,`

Give up on the task; its dependents will be blocked

## `enum Command` › `Amend {`

Ask whether a run would admit an edit to its tasks' text; resume --amend applies one

## `enum Command` › `run_id: String,`

Run id, or any unambiguous prefix of one

## `enum Command` › `file: PathBuf,`

Edit file: one section per task in the plan's markdown grammar, each
naming its task with id=

## `enum Command` › `dry_run: bool,`

Read the run and the file, print the answer, and append or write nothing

## `enum Command` › `Plan {`

Draft a plan from a prompt with a read-only agent (only --dry-run is built)

## `enum Command` › `prompt: Option<String>,`

What to plan, in your own words (or give --brief)

Exactly one of the prompt and `--brief` is given, and clap refuses a command
line that gives both or neither.

The prompt is a `String`, so clap also refuses a prompt argument that is not
UTF-8. A command line clap refuses ends there, with clap's error and exit
status 2, before the `plan` arm runs and so before any of `prepare`'s
checks: such a prompt is refused even when `--out` exists. The bytes of a
`--brief` file are no argument. They reach `prepare`, which reads them only
after `--out` has passed, and a file that is not UTF-8 is refused there as
`the brief is not UTF-8 text`, through `main`'s `error:` line, with exit
status 1.

## `enum Command` › `brief: Option<PathBuf>,`

A UTF-8 file that holds the prompt instead; at most 64 KiB

## `enum Command` › `out: PathBuf,`

Where the accepted plan is written; the file must not exist, is never
replaced, and may not be under a .upstroke directory

## `enum Command` › `dry_run: bool,`

Check the prompt, the output path and the configuration, print what would be
asked, and ask, write and spend nothing

## `enum Command` › `config: Option<PathBuf>,`

Repo config path (default: ./upstroke.toml, optional)

## `enum Interaction {`

CLI spelling of [`InteractionMode`], so CI does not have to edit
`upstroke.toml` to stop a run waiting on a human.

## `enum CommandClass {`

Whether a command may reach a workspace effect, and therefore whether it
has to establish containment before it starts.

**Which commands are write commands is decided by the packet, not by this
file.** `decisions.sequential_substrate.startup_census`: the census is

> performed by every topology write command **(run, resume)** after taking
> the worktree lock and before any run-id use for creation, run-lock
> acquisition for a fresh run, slot or reservation initialization,
> admission, credential-volume use, or probe

and `crash_reconstruction` anchors the ambient job at the same coordinate:
"at process start **every write command** creates one non-inheritable
ambient Job Object … if the ambient job cannot be created or joined the
write command refuses at startup with a diagnostic **before any workspace
effect** (no degraded mode; deferred)". The parenthesis in the census is the
enumeration: a write command is `run` or `resume`.

For today's binary that is `Command::Run` and `Command::Resume`, and the
classification is by **dispatch arm**, so `run --dry-run` is a write command
too. That is deliberately one notch wider than "makes a workspace effect":
the packet's coordinate is *process start*, which precedes flag
interpretation, and a preview that shares an arm with the command that
spends should not be the one place containment is skipped. It is asserted
rather than left implicit (`the_dry_run_preview_is_classified_with_its_arm`).

`answer` writes a file into a run directory and `connect` writes the pools
file, but neither is a topology write command: neither drives a run, and the
census the packet anchors here is a *run's* census. `connect` and `capacity`
do spawn agent CLIs to discover them — two commands, counted and asserted in
`the_commands_that_spawn_outside_a_run_are_named_and_counted` — and those
children are outside INV-18's "the **coordinator's** ambient … Job Object",
because neither command is a coordinator of a run.

## `enum CommandClass` › `Write,`

A topology write command: it drives a run and must contain its children.

## `enum CommandClass` › `ReadOnly,`

Everything else.

## `const fn command_class(command: &Command) -> CommandClass {`

The class of one parsed command.

Exhaustive with no wildcard arm: a `Command` variant added later fails to
compile here, so no command can join the dispatch without being classified.

## `mod containment {`

INV-18's host portion, as a capability rather than a call order.

> ambient job joined at write-command startup (refusal otherwise)

[`Contained`] has a private field, so nothing outside this module can build
one, and [`execute`] cannot be called without one. The contract's
`side_effect_vs_event_ordering` is "no events; ambient job before any
spawn", and that ordering is therefore a compile error to transpose rather
than a convention a later edit can quietly reverse.

## `mod containment` › `pub struct Contained(());`

Proof that this process performed its write-command containment
startup. Unit-like with a private field: only [`establish`] can make
one.

## `mod containment` › `pub fn establish(`

Establish containment for `command`, or refuse it.

On Unix the join is a no-op that returns `Ok`: containment there is the
per-invocation reaper and the isolated process group.

## `fn error_text(error: &anyhow::Error) -> String {`

Builds what `main` prints on stderr when a command stops on an error:
the error's chain as `{error:#}` joins it, split at each line feed. The
first line follows `error: ` and each later line follows two spaces, and
every line passes through `util::terminal::one_line`, so a carriage
return or tab becomes a space and any other control character its
`\u{..}` escape. A line feed inside a message still breaks the line, but
the line it starts is indented, so no text inside an error can start a
line of its own.

## `fn print_offer(out: &mut dyn std::io::Write, text: &str) -> anyhow::Result<()> {`

One of the file's three writes that return their error; the others are
the `Plan` arm's write of its report and
`print_windows`. A standard stream reports a descriptor it cannot write
(`EBADF`) as success, so this write, like every print here, says nothing
of an offer such a stdout lost. The file's other prints are unchanged.

## `fn validate_options(plan: PathBuf, config: Option<PathBuf>) -> anyhow::Result<ValidateOptions> {`

One construction point so `validate` and `run --dry-run` can never drift
into previewing different things.

## `fn validate_options(plan: PathBuf, config: Option<PathBuf>) -> anyhow::Result<ValidateOptions> {` › `engine_limits: upstroke::config::EngineLimits::Fresh,`

Both callers are previewing a run that does not exist yet, so both
want the reading a fresh run gets — including its refusals.

## `fn run() -> anyhow::Result<ExitCode>` › `run_wired(Cli::parse().command, &mut upstroke::agent::proc::NoHooks)`

`NoHooks` is what production passes the process funnel, and the ambient
join is threaded the same way: the observer is there so the step has a
failure path a test can drive on the platform where it is real
(`upstroke::runner::host::contain_write_command`), and production arms
nothing.

## `fn run_wired(`

The CLI's own composition of containment and dispatch — the two statements
`run` would otherwise hold, with the observer as a parameter.

It exists because `run` cannot be driven. `Cli::parse` reads this process's
real argv and exits on a parse error, so a test cannot call `run` with a
command of its choosing, and `run` was therefore the one link in
`expected_failures_refusals[1]`'s chain that nothing exercised.
`dispatch` is driven with an injected failure and
`runner::host::start_write_command` is driven with one on Windows, in
`test-windows-hosted`'s ten `windows-latest` legs — but
the **wiring between them** was a closure no test ever called, so

```text
|| { let _ = upstroke::runner::host::start_write_command(&mut upstroke::agent::proc::NoHooks); Ok(()) }
```

left `upstroke run … --dry-run` succeeding on a Windows host whose ambient job
could not be established, against the slice `scope`'s "refusal with
diagnostic if it cannot", with the whole suite green.

Threading the **observer** rather than the join closure is what makes the
difference: `start_write_command` is then inside the function under test
instead of inside its caller, and the arm `a_cli_write_command_refuses_when_
the_real_containment_step_refuses` drives it with a hook that refuses at
`Spawn.AmbientJobJoined`. What is left above it — `run`'s single delegating
expression — constructs no `Result` of its own, which is what
`the_cli_wires_the_real_containment_step_into_dispatch` reads the source to
assert.

## `fn dispatch(`

Establish containment, then execute. The ambient join is a parameter so a
test can drive a failure that no machine here can produce, and so the
ordering between the two is testable rather than merely written down.

## `fn execute(command: Command, _contained: Contained) -> anyhow::Result<ExitCode> {` › `if report.refused() {`

A refusal to clobber is not something a retry fixes, and a script
that cannot tell it from success would go on to run against a
pools file that says something else entirely.

## `fn execute(command: Command, _contained: Contained) -> anyhow::Result<ExitCode> {` › `if windows {`

With `--windows` the arm calls `tracker::read_windows` with the two
paths, one snapshot of the process environment and
`tracker::windows::host_runner` to build its runner, hands what it read
to `print_windows`, and returns success: no report is printed. The flag
conflicts with `--refresh` and `--scope`, and the block returns before
the refresh and the report.

`print_windows` writes, in order: each warning the configuration gave,
as the line `warning: <warning>` through `one_line`, to standard error;
the document's `render_json` text to standard output; then a flush of
standard output. Each write is a `write_all` and each failure an error
with its context, so a warning that standard error refuses stops it
before the document. The warnings come escaped from `read_windows`.

The command exits 0 when every write of the document and the flush
reported success, whatever each pool's state. It exits 1, through
`main`'s `error:` line, when the configuration cannot be read, when a
CLI the reader started could not be shown to have ended (the reader then
gives back no document), or when a write of the document or the flush
reports an error; standard output may then hold nothing, a part of the
document or all of it but its last byte, and none of it is to be used.
Exit 0 does not show that a document was delivered: a standard output
that is closed, or open for reading only, reports no error (as for
`print_offer`, Rust's standard output takes a bad descriptor, `EBADF`,
as written; seen on Linux), and the command then exits 0 having written
nothing.

`print_windows_writes_the_warnings_then_the_whole_document_and_fails_when_a_write_or_the_flush_fails`
holds the printing: through writers that take one byte a call, standard
error gets exactly the two warnings' lines and standard output exactly
the document, and the call fails when the document's write or flush
fails and when a warning's write fails, the last with nothing on
standard output.

`the_capacity_arm_reads_windows_only_under_the_windows_flag` holds the
arm, read from the production code: its text from `Command::Capacity {`
through `if windows {` is the five bindings in order, `} => {`, the
`repo_root` line and `if windows {`; one `if windows {` holds before its
`return Ok(ExitCode::SUCCESS);` the one `tracker::read_windows(` and the
one `print_windows(…)?`, with neither the flag rebound nor the
printing's result dropped; and that block's closing brace is followed
directly by `if refresh {`, before the arm's one `tracker::refresh(`. It
refuses each of seven planted faults.
`capacity_takes_windows_and_it_goes_with_neither_refresh_nor_scope` and
`no_command_but_capacity_takes_windows` hold the flag's parse: the
conflicts, and no other command takes it.

## `fn execute(command: Command, _contained: Contained) -> anyhow::Result<ExitCode> {` › `if let Some(file) = edit_file {`

With an edit file, the arm asks `amend::offer` for an offer, writes it
to stdout through `print_offer`, and lets `apply_to` decide. If the
write or its flush returns an error, the arm ends in that error,
`printing the offer`, before `apply_to`, and nothing is appended or
dispatched. If the file has problems, the offer has listed them, and
the arm exits 1 before the resume is called; otherwise `apply_to`
hands the resume the record, the `run_started` it was composed under,
the registry entries the offer read for the tasks it edits and the
run's full id. The resume refuses the record itself, appending and
dispatching nothing, when it was composed from another log or when a
task it edits is not, in the log it holds, the task the offer read;
otherwise it offers the record to the run's fold under its lock. The
binary never names the record's type: the offer is the only way it
reaches the resume.

The offer reads the file before the run, so an edit file it cannot read
fails on that file and names no run.
`resume_with_an_unreadable_amend_file_fails_on_that_file` holds the
order.

## `fn execute(command: Command, _contained: Contained) -> anyhow::Result<ExitCode> {` › `status::follow(`

History first, then live events: dropping a reader into the
middle of a run tells them less than showing how it got here.

## `fn execute(command: Command, _contained: Contained) -> anyhow::Result<ExitCode> {` › `let settled = status::load(&repo_root, Some(&followed))?;`

Re-read: the run has moved since the summary would have been
computed, and the closing summary is the useful one.

## `fn execute(command: Command, _contained: Contained) -> anyhow::Result<ExitCode> {` › `(None, None, false) => Reply::Text(prompt_for_answer(&repo_root, &question_id)?),`

Nothing given: show the question and read one line, so the
common case is `upstroke answer <id>` and then just type.

## `fn execute(command: Command, _contained: Contained) -> anyhow::Result<ExitCode> {` › `if !dry_run {`

`amend` itself applies nothing, so without `--dry-run` it refuses, and its
refusal points to `upstroke resume <RUN_ID> --amend <FILE>`, still naming no
run and no file. It refuses first, before the arm reads the current
directory, the edit file or the run, so the refusal can say truthfully that
nothing was read or written — and it names the flag that is built rather
than the run or the file, which it never looked at.
`amend_without_dry_run_refuses_before_it_reads` holds the order.

## `fn execute(command: Command, _contained: Contained) -> anyhow::Result<ExitCode> {` › `Command::Plan {`

Drafting is not built, so without `--dry-run` the arm refuses first, before
it reads the current directory, the brief or the configuration, and its
refusal says that nothing was read, asked or written. With `--dry-run` it
hands the brief (the `--brief` file, else the prompt), `--out`, `--config`
and the current directory to the planner's `prepare`, with no pools file, so
that the configuration finds the machine's own, and prints `render_dry_run`:
a `warning:` line for each warning the configuration gave, then five lines.
It probes no adapter and starts no process, which
`plan_dry_run_resolves_no_program` holds.
`plan_without_dry_run_refuses_before_it_reads` holds the order.

The arm runs only once clap has parsed the command line: a command line clap
refuses, such as one whose prompt is not UTF-8 (see
`prompt: Option<String>,` above), ends with exit status 2 before the arm
runs. With `--dry-run`, the arm first looks up the directory it was started
in, `std::env::current_dir`; when that fails, the command ends with that
error, `error: resolving current directory: <cause>`, and exit status 1, and
makes no check. The checks that follow, their order and each
refusal's text are `prepare`'s, as [its notes](planner/prepare.md) set out:
`--out` first, then the brief, the configuration and the reviewer's adapter.
An `--out` that ends in a separator, or whose last component is `.` or `..`,
names a directory and no file: it is refused as written, before anything on
disk is looked at, so the dry run never reports a file `--out` did not name.
A refusal of `prepare`'s ends the command through `main`'s `error:` line,
with exit status 1.

`prepare` takes a relative name from the directory the arm looked up: it
joins a relative `--out`, `--brief` file or `--config` onto it, and
`Path::join` keeps an absolute one as given. So a relative `--config` that
does not exist is refused naming the joined path, and the arm gives no pools
file to join. Each path that `prepare`'s own refusals and the dry run's
`out:` line print is written by `shown`: its valid text as
`planner::visible` writes it, and each byte that is not UTF-8 as a mark of
its own, `<0x`, its value in two upper-case hexadecimal digits and `>`, such
as `<0xFF>`. clap takes `--out`, `--brief` and `--config` as paths, which
need not be UTF-8, and an `--out` whose name holds the byte 0xFF prints
apart from one whose name holds U+FFFD. A path the configuration loader's
error names is written with `display()`, where such a byte reads as U+FFFD.

The arm writes the report with `write_all` on `std::io::stdout()`, then
calls `flush`, and returns an error from either through `?` with the context
`printing the plan report`. A write or a flush that fails ends the command
through `main`'s `error:` line, `error: printing the plan report: <cause>`,
with exit status 1, where `print!` would panic; a part of the report may
have been written by then. Exit 0 does not show that the report was
delivered: as for `print_offer`, Rust's standard output takes a bad
descriptor, `EBADF`, as written, so a standard output that is closed, or
open for reading only, reports no error, and the command then exits 0 having
written nothing.

`the_plan_arm_writes_its_report_returning_the_write_and_flush_errors` reads
the arm from this file's source and holds it to one `write_all` of the
report and one `flush`, each with that context and `?`, and to no `print!`
or `println!`. It refuses each of five planted faults: the report printed
with `print!`, the write's or the flush's error dropped, and a second print
of the report through `print!` or `println!`.

## `const IDLE_POLLS_BEFORE_GIVING_UP: u32 = 240;`

How long a follower keeps watching a run that nothing is driving any more:
roughly two minutes. A live run holds its lock and `follow` waits on that
for as long as an agent turn takes, so this budget is not a limit on
silence — it starts only once the lock is gone, and exists so a terminal
attached to a dead engine does not hang.

## `fn finish(report: &engine::RunReport) -> anyhow::Result<ExitCode> {` › `RunOutcome::Parked => Ok(ExitCode::from(EXIT_PARKED)),`

§12: parked is neither clean nor broken. Distinguishable so CI can
gate on it without parsing prose.

## `fn finish(report: &engine::RunReport) -> anyhow::Result<ExitCode> {` › `RunOutcome::BudgetExceeded => Ok(ExitCode::from(EXIT_BUDGET)),`

§13: nor is a budget stop. It is not an error — the run did exactly
what the ceiling asked — so it does not `bail`, and the report above
already printed the resume command that continues it.

## `fn prompt_for_answer(repo_root: &std::path::Path, question_id: &str) -> anyhow::Result<String> {`

Show the question, then take the operator's answer.

## `fn prompt_for_answer(repo_root: &std::path::Path, question_id: &str) -> anyhow::Result<String> {` › `eprint!("answer (a number picks an option, empty aborts): ");`

Enter submits — what the legend promises, and the only thing a
person typing at a prompt will try. Reading to end here would wait
for EOF instead (Ctrl+D, or Ctrl+Z then Enter on Windows), so
pressing Enter would leave the command sitting there saying nothing.

## `fn prompt_for_answer(repo_root: &std::path::Path, question_id: &str) -> anyhow::Result<String> {` › `stdin`

Piped: read to end so an answer can span lines. The interpreter
trims and treats the whole thing as the operator's words.

## `mod tests` › `const DISPATCH: &[(&str, &[&str], CommandClass)] = &[`

Every subcommand this binary dispatches, with an invocation that parses
as that subcommand, and the class the packet gives it.

Written here by hand from `decisions.sequential_substrate.startup_census`
("every topology write command (run, resume)"), so it is an oracle
independent of [`command_class`]. A command added to the enum without
being added here fails
[`every_dispatch_arm_is_classified_by_the_packets_rule`] — the list that
rots is replaced by a list that is checked.

## `mod tests` › `const ABSENT_PLAN: &str = "/upstroke-pr4-no-such-plan-33f1a9/plan.md";`

A plan path that exists on no machine, so the dispatch arm that reads it
fails in a way nothing else produces.

## `mod tests` › `fn every_dispatch_arm_is_classified_by_the_packets_rule() {`

The whole point of the table: a new subcommand cannot reach the dispatch
without a classification, and cannot be classified in production without
being classified here too.

Each row is held to its label too. Its invocation is parsed, and the
name of the subcommand clap selected, `subcommand_name`, must be the
row's label before the row's class is compared: the name comes from
clap's parse, not from a second list of names or a position in the
invocation. A row whose invocation parses as another command, such as a
`status` invocation in the row labelled `plan`, fails on its name.
Without that check the labels could still be the ten subcommands while
every test that reads the rows' invocations runs `status` twice and
`plan` not at all. The counts held here are ten subcommands and ten
rows, the write commands `run` and `resume`, and eight read-only ones.

## `mod tests` › `fn the_dry_run_preview_is_classified_with_its_arm() {`

The classification is by dispatch arm, so the preview shares the class
of the command it previews. Stated in `command_class`, asserted here, so
the widening cannot become invisible.

## `mod tests` › `fn the_commands_that_spawn_outside_a_run_are_named_and_counted() {`

The two commands that spawn a host child outside a run, counted so the
boundary cannot grow in silence. `connect` and `capacity` both probe the
installed agent CLIs through the adapter probes in `connect::run_with` and
`capacity::report`; neither
drives a run, so neither is the "coordinator" whose ambient job INV-18
names. Since 2026-11-23 `capacity --refresh` also starts `curl`, once per
pool that names a usage provider, through the same host Runner, and since
2026-12 `capacity --windows` starts Claude Code or Codex, at most once per
account their subscription pools use, through a host Runner too: it is the
same command, so the count stands at two. upstroke's own network requests
are the ones `curl` makes under `--refresh`; a request made under
`--windows` is made by the Claude Code or Codex it starts, as an agent's
requests in a run are the agent's. `plan` is not on that list, because its
dry run starts no process.

## `mod tests` › `fn a_write_command_refuses_before_any_effect_when_containment_fails() {`

A refused ambient join stops the write command **before** its arm runs.

The oracle is that the two outcomes are different errors from different
places: the refusal names the ambient job, and the arm — reached only
when the join succeeds — names the plan it could not read. If
containment ran after the arm, or not at all, the first call would carry
the plan's error instead.

## `mod tests` › `fn every_write_command_establishes_containment_and_no_read_only_one_does() {`

**Every** write command joins, and every read-only command does not.

`crash_reconstruction`: "at process start **every write command**
creates one non-inheritable ambient Job Object"; the contract's
`side_effect_vs_event_ordering` is "no events; ambient job before any
spawn". The two tests below drive `dispatch` with one command each —
`run --dry-run` and two read-only arms — so a containment step
conditioned on *which* write command it is (a wet `run`, a `resume`)
would keep every one of their assertions true while the two commands
that actually spend went unprotected: killed between `CreateProcess`
and private-job assignment, they leave a suspended stub with no owner,
and a real ambient failure could not produce the required startup
refusal.

So this crosses `establish` — the classification's one consumer — with
every row of [`DISPATCH`] plus the dry-run preview, and asserts the
**count** of joins on each side. `establish` rather than `dispatch`
because it is the mutation site and because running the wet arms would
execute a run.

## `fn every_write_command_establishes_containment_and_no_read_only_one_does() {` › `argvs.push((`

The preview shares its arm's class, and the arm is what joins.

## `fn every_write_command_establishes_containment_and_no_read_only_one_does() {` › `let command = Cli::try_parse_from(argv).expect("parse").command;`

And the refusal is per command, not per class: a write command
whose join fails refuses, a read-only one cannot fail because it
never calls it.

## `mod tests` › `fn the_cli_write_path_runs_the_real_containment_step() {`

The CLI's own wiring: `run_wired` composes the **real** containment step
with `dispatch`, on every platform.

`a_write_command_refuses_before_any_effect_when_containment_fails` drives
`dispatch` with a join of the test's choosing, so it says nothing about
which join the CLI passes it; `runner::host`'s own tests drive
`start_write_command` directly, so they say nothing about who calls it.
This is the composition, and the oracle is production's own count:
`containment_establishments()` is incremented by `Contained::new`, which
only `contain_write_command` reaches and only after
`proc::join_ambient_job` returned `Ok`. So a `run_wired` that passed
`|| Ok(())` instead of the real step — or that never established
containment at all — cannot move it.

## `fn the_cli_write_path_runs_the_real_containment_step()` › `let reached = format!("{reached:#}");`

And it established it *before* the arm ran, which is what the count
alone cannot say: the error the caller receives is the plan's.

## `fn the_cli_write_path_runs_the_real_containment_step()` › `let mark = containment_establishments();`

The other side of the classification, through the same wiring.

## `mod tests` › `fn a_cli_write_command_refuses_when_the_real_containment_step_refuses() {`

And the refusal reaches the caller through that same wiring, on the
platform where the join can fail.

This is the arm that kills the finding's mutation. `run_wired` threading
the **observer** is what makes it possible: with a hook armed to refuse
at `Spawn.AmbientJobJoined`, a body that discarded
`start_write_command`'s error and answered `Ok(())` would let the
dry-run preview reach its arm and fail on the *plan* instead of refusing
with the ambient job's diagnostic — which is
`expected_failures_refusals[1]` not holding for the CLI.

Windows-only because the step it drives is: `proc::join_ambient_job` is
a no-op on Unix that never consults the observer, deliberately, so a
Linux cell cannot claim this coverage — the same boundary
`PR4-CONF-005` records for `contain_write_command`.

## `fn a_cli_write_command_refuses_when_the_real_containment_step_refuses() {` › `for fragment in ["ambient", "INV-18", "No process was spawned"] {`

The same three fragments `runner::host::tests::the_production_
containment_mint_propagates_a_join_refusal_and_mints_nothing` reads,
and for its reason: what the operator has to be told is that it is
the ambient job, which invariant it enforces, and that nothing ran.
Named fragments rather than the whole sentence, and rather than the
`SubEffectPoint` token — the refusal the CLI hands back is
production's own diagnostic (`proc::AMBIENT_REFUSAL_PREFIX` +
`AMBIENT_REFUSAL_SIMULATED`), not the funnel's internal coordinate.

## `mod tests` › `fn the_cli_wires_the_real_containment_step_into_dispatch() {`

`run` itself cannot fabricate a success, because it constructs no value.

The runtime tests above hold everything from `run_wired` down. `run` is
the one link above them that no test can call — `Cli::parse` reads this
process's real argv — so it is held the way this project already holds
claims of exactly this shape: by reading the source
(`runner::contract::tests::every_production_process_start_is_classified`,
`every_production_runner_request_is_built_by_its_roles_builder`).

The oracle is narrow on purpose. Both functions are pure delegations,
so neither has any reason to write an `Ok`; a body that swallowed the
call below it — `let _ = run_wired(…); Ok(ExitCode::SUCCESS)` — has to
construct one. And `start_write_command` must be named exactly once in
the file, inside `run_wired`, so the step cannot be called somewhere
that discards it and called again where a test can see it.

## `fn the_cli_wires_the_real_containment_step_into_dispatch()` › `let source = source.replace("\r\n", "\n");`

Line endings are the checkout's, not the repository's: a Windows
checkout can land this file with CRLF, as the guest's did, and a census
that split on
`"\n#[cfg(test)]\n"` found nothing there and read the test module as
production. Normalised first, so the oracle is the source and not the
platform that happens to be reading it — the same class as
`PR4-CI-ENVIRONMENT-ASSUMPTIONS`, and caught by the same guest.

## `fn the_cli_wires_the_real_containment_step_into_dispatch()` › `let code: String = production`

Comments are not code, and this census would otherwise be the exact
hazard `48f2af7a:reviews/FINDINGS.md` records as `PR4-CENSUS-COMMENT-ORACLE`:
`run_wired`'s doc comment quotes the mutation it exists to kill, and
a source count that read it would make the doc and the code
indistinguishable. The rule is deliberately simple — everything from
a `//` that is not part of a `://` — and it is checked, below,
against a line this file is known to carry.

## `mod tests` › `fn a_read_only_command_does_not_join_the_ambient_job() {`

A read-only command never joins. The oracle is a join that cannot be
called without failing the test.

## `mod tests` › `const AMBIENT_LATCH_RECORD: &str = "UPSTROKE_PR4_CLI_LATCH_RECORD";`

Where the ambient-latch helper writes what it observed.

## `mod tests` › `fn cli_ambient_latch_helper() {`

The child half of
[`a_write_command_establishes_the_ambient_job_and_a_read_only_command_does_not`]:
it drives the CLI's real wiring and records the process-wide latch at
three points, leaving the judgement to its parent.

It records rather than asserts because the parent's output is where a
developer reads a failure — this child's streams are closed — and
because the record is also the evidence that the child ran at all. Each
observation is flushed as it is taken, so a panic still leaves what was
seen up to it.

## `fn cli_ambient_latch_helper()` › `let read_only = Cli::try_parse_from(["upstroke", "validate", ABSENT_PLAN])`

`run_wired` rather than `dispatch` with a join of our own: it is the
composition `run` uses, so the child exercises the CLI's real path to
the join instead of a reassembly of it.

## `mod tests` › `fn a_write_command_establishes_the_ambient_job_and_a_read_only_command_does_not() {`

The real join, at the real coordinate, on the platform that has one.

In a subprocess because the ambient job is a process-wide singleton and
this binary's tests run in **threads**: "not yet established" is a fact
about a process, so a test that reads it in a shared one is reading its
siblings too. Held in-process, none of the three readings below was an
observation of this test's own commands:
`the_cli_write_path_runs_the_real_containment_step` drives a write
command through the same real step on another thread, and whichever
reading it lands between is the one that fails — before the first,
"nothing has run a write command in this process yet"; between the first
and the second, "a read-only command established the coordinator's
ambient job". Neither is what happened. Measured on the guest at one
failure in three full-suite runs when it was first seen and one in six
when it was diagnosed. The other tests here are immune for a reason that
does not extend to this one: they read `containment_establishments`, a
**thread-local** count, as a delta around their own call.

So the oracle is unchanged — the real process-wide latch, not a
thread-local proxy, because the property is that the *process* joins —
and what changes is who observes it: a child with its own latch, running
exactly one test (`--ignored` plus a filter naming one helper), which no
sibling thread can reach.

The premise stays checked rather than assumed. `start 0` is asserted here
as loudly as the two observations that depend on it, because a child that
somehow began with the latch set would make them vacuous. And the record
file is the evidence the child ran: a libtest filter that matches nothing
exits 0, so a parent that read only the exit status would pass with no
child at all.

## `fn a_write_command_establishes_the_ambient_job_and_a_read_only_command_does_not()` › `let record = std::env::temp_dir().join(format!(`

Named with a ULID, not the pid: a later process under a recycled pid computed the old name
again, which the old code answered with a discarded `remove_file` before anything had a claim on
it (`PR64-CLEANUP-003-SCRATCH-PRECLEAN`). The test build's scratch-tree token is not reachable
from the binary's tests: the library they link is built without `cfg(test)`.

## `mod tests` › `fn plan_dry_run_helper() {`

The child half of `plan_dry_run_resolves_no_program`: it runs the wired
`plan --dry-run` in a process of its own, under the home its parent gave it,
and records what it saw.

It is ignored, so an ordinary test run skips it, and it returns at once
unless `UPSTROKE_PLAN_DRY_RUN_SCRATCH` names its parent's scratch directory.
Then it parses `upstroke plan` with `--out` as `plan.md` and `--config` as
`repo.toml` in that directory, `--dry-run` and the prompt `a brief`, runs
the command through `run_wired` with `NoHooks`, and asserts that it exits
with success, that `runner::host::program_resolutions` has not moved and
that `--out` is absent. The count is thread-local, and the command runs
on the helper's own thread. Its last statement writes the three values, the
exit code, the count and whether `--out` was not absent, on one line, to the
file `record` in the scratch directory.

`--out` is absent only when `std::fs::symlink_metadata` on it fails with the
kind `NotFound`, the one answer that says nothing has the name, as for
`prepare`'s own look at `--out`. An entry there, a link that points nowhere
included, fails the assertion, and so does a look that fails in any other
way, such as a permission refused, since it does not show that nothing is
there; the assertion's message quotes the look's result. `Path::exists`
follows a link and answers `false` for any error, so it would take a link to
nothing, or a look that failed, for absence.

## `mod tests` › `fn plan_dry_run_resolves_no_program() {`

The wired `plan --dry-run` succeeds, resolves no program and writes no plan,
and the machine's own configuration plays no part: the command runs in
`plan_dry_run_helper`, in a child of the test executable whose home is a
fresh empty directory.

The arm gives `prepare` no pools file, so the pools file, and the machine's
configuration beside it, are looked for in `.upstroke` under `HOME` or
`USERPROFILE`. Run in the test's own process, the command would read the
developer's own files there, and a valid machine configuration that names a
container runner and its image makes the dry run refuse before anything is
counted: the loader refuses the repository's `kind = "host"` together with
the machine's `image`. No variable of the test's own process is set, since
its other tests run beside it on other threads; the child alone is given a
home, through `Command::env`.

It makes one scratch directory in the temporary directory, named with a
ULID, holding `repo.toml` and an empty directory `home`. `repo.toml` states
every setting the dry run reads: the runner kind `host`, a frontier pin of
`codex` with `gpt-6.2-astra`, the review tier `frontier` and the review
effort `max`. The child is the test executable run with
`tests::plan_dry_run_helper --ignored --exact`, given `HOME` and
`USERPROFILE` as `home` and `UPSTROKE_PLAN_DRY_RUN_SCRATCH` as the scratch
directory; its stdin is null, and its stdout and stderr go to one log file
there.

It collects the child with `try_wait` alone, every 20 ms, under one bound of
300 seconds. A child not collected by then is killed and polled for ten
seconds more, and the test fails, naming the log and quoting it. Once the
child is collected, it reads the record and the log, removes the scratch
directory, and asserts, each message quoting the log: that the child exited
0; that the record exists, since a libtest filter that matches no test exits
0 too; that it reads the success code's `Debug` text, `0` and `false`; and
that the scratch directory was removed.
