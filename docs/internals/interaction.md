# `src/interaction.rs`

Extended notes for [`src/interaction.rs`](../../src/interaction.rs).

The code is the authority for what it does; this file is the whole of its prose, moved out of
the source verbatim. Each section is headed by the line of code the comment sat above, spelled
as it is in the source, so the heading is the grep string that finds the code.

## Module

Interaction model (DESIGN.md §12): questions are events, delivery is
pluggable, and answers arrive through a seam rather than a hard-coded
prompt.

Two traits keep §8's split honest. A [`Notifier`] only *delivers* — it can
fail, be missing, or be a phone, and the run survives either way. An
[`AnswerSource`] is where an answer comes *back* from; v0.1 ships the
attached terminal, and step 8 replaces it with an event-log reader backing
`upstroke answer <id>` without anything else moving.

Every question is also written to `questions/<id>.json` (§15) the moment it
is raised. That file — not the terminal output — is the contract a
notifier, a dashboard, or a future UI reads: the engine stays headless and
panes are thin clients over its record.

## `#![allow(clippy::disallowed_methods, clippy::disallowed_macros)]`

Allowlist placement: the **funnel section** of `effects/allowlist.toml`, which
carries this module's review clause -- effects only inside site-taking APIs,
no writable handle returned. `decisions.effect_site_inventory.mechanism` (2).

## `pub enum InteractionMode {`

`[interaction] mode` (§17).

## `pub enum InteractionMode` › `Never,`

CI: nothing may block on a human. Questions degrade to parked-task
reporting and the exit status says so (§12).

## `pub enum InteractionMode` › `OnBlock,`

Ask only once the runnable frontier is empty — the precise definition
of a hard block (§12).

## `impl InteractionMode` › `pub fn interactive(self) -> bool {`

Whether a human may be asked at all.

## `pub struct QuestionRecord {`

A question plus whatever came back. Serialized to `questions/<id>.json` at
raise time and rewritten when answered, so a reader that arrives late still
sees the whole exchange.

## `pub struct QuestionRecord` › `pub answer: Option<Answer>,`

`None` while open.

## `pub struct AnswerRecord {`

What `answers/<question-id>.json` holds: the `Answer` (flattened, so the
file is the answer's own object) and the attribution a human ruled on the
question, in the two optional fields the `design_defect` record carries in
the same serde mold (`48f2af7a:reviews/2026-09-14-o3-attribution-record.md`, R5).
A record without a ruling serialises to exactly the bytes `write_answer`
wrote before the fields existed, and a file written before them reads as
`Unclassified`. The attribution sits on the record rather than inside the
`Answered` variant because a decline is ruled on too: the `design_defect`
record is written for declined answers, and the rule attributes every
question that reaches a person.

## `pub struct AnswerRecord` › `pub answer: Answer,`

The `Answer` itself, flattened, so that on disk the record is the answer's
own object with the two optional keys beside it.

## `pub struct AnswerRecord` › `pub attribution: Option<QuestionAttribution>,`

`None` is no ruling — what `upstroke answer` writes today — and is not a
discovery. The file does not apply the default; the topology writer that
will turn the file into a `design_defect` at ingest does, and it is not
built: today's schema-3 ingestion writes its record unclassified (`None,
None`, `engine/coordinator.rs`) and the reader reports `Unclassified`.

## `pub struct AnswerRecord` › `pub citation: Option<String>,`

A conviction's cited checklist item or precedent; `None` on discoveries, and
invalid to write beside `design_defect` — see `write_answer`.

## `impl AnswerRecord` › `pub fn unattributed(answer: Answer) -> Self {`

No ruling. The shape `upstroke answer` produces.

## `impl AnswerRecord` › `pub fn discovered(answer: Answer) -> Self {`

Ruled a hole design could not reasonably have foreseen: the default polarity
of the 2026-09-01 decision, stated rather than left to the reader.

## `impl AnswerRecord` › `pub fn convicted(answer: Answer, citation: String) -> Result<Self, UncitedConviction> {`

Ruled a design-phase defect, citing the checklist item or precedent that was
available and unapplied. A blank citation is refused through the `Result`:
no citation, no conviction. The rule is `events::cited`, shared with
`DesignDefect::convicted`.

## `impl AnswerRecord` › `pub fn effective_attribution(&self) -> EffectiveAttribution<'_> {`

What a reader treats the record as, derived by `EffectiveAttribution::derive`
and never re-decided: a `design_defect` whose citation is absent or blank
reads as a discovery.

## `pub fn write_question(dir: &Path, record: &QuestionRecord) -> Result<(), UpstrokeError> {`

§15: `questions/<question-id>.json`, the payload notifiers and UIs read.

Through `RunDir.WriteQuestionPayload`. Behaviour-neutral: the same bytes at
the same path, now named by the site the frozen inventory gives them.

## `pub fn answer_path(dir: &Path, id: &QuestionId) -> PathBuf {`

Where `upstroke answer` leaves an answer for a running or future engine.

Answers arrive as *files*, not as lines appended to `events.jsonl`. Keeping
the log single-writer is what makes it safe to reason about at all: two
processes appending concurrently is a portability question (and on Windows
a sharing question) that a directory of one-file-per-answer simply does not
raise. The engine ingests the file and emits the `question_answered` event
itself, so the log still records every answer — the file is transport, the
event is the record.

## `pub fn write_answer(`

The source retains the publication protocol required by §10.

The single writer of the answer file, and where the writer-side rule of the
2026-09-01 decision is enforced: an `AnswerRecord` carrying
`attribution: Some(DesignDefect)` with no citation, or a blank one, is
refused with `UpstrokeError::Refused` before anything is staged, so the
directory is left exactly as it was — no `.partial`, no file. Every other
shape is written as it is; the reader's rule (a citation-less conviction
reads as a discovery) covers a file something other than this writer
produced.

Write an answer atomically, and say what happened to it:
`Result<AnswerPublication, UpstrokeError>`.

A staged file of the publisher's own plus a create-once hard link, because
the engine may be reading this directory at any moment. The answer is staged
in `<qid>.json.<pid>-<ulid>.partial`, created exclusively, so no two
publishers share a staging file; then it is hard-linked to `<qid>.json`, and
the staged name removed. That atomicity is what lets [`read_answer`] be
strict: it refuses a file it cannot parse rather than skipping it, which is
only a safe policy because a half-written file can never be observed. A
corrupt one therefore means something outside upstroke wrote here, and
silently ignoring what might be an operator's answer is worse than stopping
to say so.
Through `Answer.StageWrite` then `Answer.PublishRename` — the two sites the
frozen inventory gives the answer command. Same two steps, same bytes.

The link fails if `<qid>.json` exists, and there is no fallback to a
replacing rename. So `AnswerPublication::Published` means this answer is the
published file, and `AnswerPublication::AlreadyAnswered` means another was
published first: it is untouched, this answer is not published, and this
answer's staged file is removed. A caller tells "already answered" from an
I/O error, and from the uncited-conviction refusal, by type. Whatever the
link did, the staged file is then removed if it can be. Once the link has
succeeded or found `<qid>.json` existing, the outcome is decided, and a
failure removing the staged name does not change it: that name stays as
`.partial` residue, which readers ignore, and the outcome is still returned.
An I/O error means the link failed for another reason and the answer was not
published; the staged file is removed then too. Staging can fail before
there is anything to link: an I/O error creating the staged file leaves
nothing, and one writing it (a full disk, a file-size limit) removes the
staged file `stage_answer` just created and returns the write's error, so
`publish_answer` is never reached and nothing is published. Every path
leaves at most the staged `.partial`, and only when its removal fails.

Atomic and create-once: each publisher stages its answer in a file of its
own, `<qid>.json.<pid>-<ulid>.partial`, created exclusively, and publishes it
by a hard link to `<qid>.json` that fails when `<qid>.json` exists. That
failure becomes `AnswerPublication::AlreadyAnswered`, which `upstroke answer`
refuses with the same "already answered" sentence as its check before the
write, naming the answer that was kept. This closes
`PR381-ANSWER-PUBLISH-RACE`.

## `pub fn read_answer_record(`

Read the whole record if one has been left — the answer and the ruling.
`None` simply means not yet. This is what a writer of the attributed
`design_defect` record reads, and the one reader that validates the two
attribution columns: a file whose `attribution` or `citation` is malformed
is `UpstrokeError::Parse` here, where `read_answer` tolerates it.

`Answer.Ingest` — a read-only observation, which is why it performs no
effect and is still a site: the inventory names it and a site nothing calls
cannot be shown to execute.

## `pub fn read_answer(dir: &Path, id: &QuestionId) -> Result<Option<Answer>, UpstrokeError> {`

The `Answer`, deserialised as `ir::Answer` exactly as the base did, so a
column the answer does not know — a foreign or malformed `attribution` or
`citation` included — is ignored as it always was; nothing of a ruling is
read here. The schema-3 engine's `EventLogAnswers` and
`coordinator::ingest_answer` read through this, so whatever a file carries,
a schema-3 `question_answered` event embeds the same `Answer` it always did,
the legacy `design_defect` record stays unclassified, and a resume that used
to park still parks: the ruling reaches no schema-3 record, which is the
contract's "its records read as unclassified" (R5). Round 1 of PR #290
returned this reader to the base's behaviour: reading through
`AnswerRecord` had made it refuse `{"answer":"unanswered","citation":7}`,
which the base accepted, and `Run::sweep_answers` propagated the refusal
before task selection.

## `fn read_answer_as<T: serde::de::DeserializeOwned>(`

The one read of the file, typed by its caller: `read_answer_record` asks for
the record, `read_answer` for the answer alone.

## `pub fn render_question(question: &Question) -> String {`

The human-facing form of a question, built a line at a time by
`util::terminal::TerminalLines`. The header, each line of the trimmed
`context` and each option pass through `one_line`, so a tab or carriage return
is shown as a space and any other control character as its `\u{..}` escape;
the context's line feeds are the only layout it supplies, and a line feed in
the header or an option is shown as a space. White space at the context's
edges is trimmed away first, as before. Whoever built the question still owns
quoting and labelling any agent-authored text inside it, exactly as
`review.rs` does with a diff. Nothing recorded is touched: the run's log, and
the question's file where a run writes one, keep the question as written, and
picking an option by number acts on its text as written. The detached wait
names the question's id twice more, in its answer command and in its line
saying that no answer arrived, and passes it through `one_line` each time. A
typed `\u{` would read as one of those escapes. So when the header, the
trimmed context or an option holds a control character other than a tab, line
feed or carriage return, every typed `\u{` in the question is shown as
`\u{5c}u{`; a question that holds none is shown as written.

## `pub trait Notifier {`

§8 `Notifier` — delivery only. Answers never come back through this trait,
which is what lets a run outlive its notifier.

## `pub trait Notifier` › `fn waiting(&self, _line: &str) {}`

Say that the run is waiting, in the one line the caller wrote: the schema-4
run's `back_off` passes [`reset_wait_line`] once, when it starts a wait
toward a usage-limit reset. Delivery only, like `ask`, and nothing comes
back. A notifier with nowhere sensible to put such a line keeps the default,
which says nothing.

The run reaches standard error through this method and not through a free
function here. A function of this module that printed would be an
`effectful` wrapper in `effects/wrappers.toml`, denied in `clippy.toml` to
the driver that must call it. A trait impl's method is `effectful_unnameable`,
and the driver already holds its notifiers for `ask`.

## `pub struct CliNotifier;`

Announces a question on stderr as soon as it is raised (§12: eagerly, at
detection). One line — the full text belongs in the prompt at the hard
block and in the question file, not repeated in the middle of a run.

Both its lines pass through `util::terminal::one_line` before they are
printed: the announcement, and the waiting line it is given, which names a
pool as the operator spelled it.

A line that holds such a character shows a typed `\u{` the same way
(`waiting_shown`, which `announcement` ends in). `ask` returns a failed write
to standard error as an error, and both engines record it as a run warning.

## `fn announcement(question: &Question) -> String {`

The line `ask` prints. The context's first line that is not blank is trimmed
of white space at both ends, then cut at 160 bytes as written, and the
assembled line then passes through `one_line`, as the run-end report cuts its
question line before the line builder cleans it. So the text shown can be
longer than the cut left it: each escape is longer than the character it
stands for.

## `pub fn notifiers_for(ids: &[String], warnings: &mut Vec<String>) -> Vec<&'static dyn Notifier> {`

Resolve `[interaction] notify = [...]` to delivery channels. An id that
resolves to nothing warns rather than silently dropping notifications —
believing you configured an alert you never get is worse than having none.

## `pub trait AnswerSource {`

Where an answer comes from. Step 8 adds an event-log implementation behind
`upstroke answer <id>`; the engine does not change when it does.

## `pub trait AnswerSource` › `fn resolve(&self, question: &Question) -> Result<Answer, UpstrokeError>;`

Called only at a hard block (§12), never mid-frontier.

## `pub trait AnswerSource` › `fn poll(&self, _question: &Question) -> Result<Answer, UpstrokeError> {`

The non-blocking half: what is already there, without waiting or
prompting. The schema-4 loop asks it before every step, so an answer left
while the engine was away is ingested ahead of any other branch. The
default answers `Unanswered`, which is right for a terminal (a prompt is a
block, not a poll) and for CI; `EventLogAnswers` reads its file.

## `pub struct UnattendedAnswers;`

CI and every other detached context: nobody is there. Note this returns
`Unanswered`, not `Declined` — the task parks rather than failing, and the
run's exit status reports it (§12).

## `pub struct TerminalAnswers;`

§12's attached-terminal channel. Degrades to `Unanswered` whenever stdin is
not a terminal, so a run piped from a file or a service manager parks
instead of hanging on a read that will never return.

## `fn resolve(&self, question: &Question) -> Result<Answer, UpstrokeError> {` › `Ok(0) => Ok(Answer::Unanswered),`

EOF: the terminal went away mid-run. Park, do not fail.

## `pub struct EventLogAnswers<'a> {`

§19's hard block, for a run nobody is sitting in front of.

A detached but interactive run — `nohup`, a service unit, `upstroke run &` —
has no terminal to prompt at, but it is not CI either: a human is expected,
just not right now. So it waits for `upstroke answer` to leave a file, which
is what "hard block (interactive)" means when the block cannot be a prompt.

The budget is shared across every question this run asks rather than per
question, because it exists to bound how long a forgotten run holds a
workspace and a branch hostage — a per-question budget would multiply by the
number of questions and defeat that.

## `pub struct EventLogAnswers<'a>` › `remaining: Cell<Duration>,`

Wait left across all questions. A `Cell` because `resolve` takes `&self`. It
needs no lock: the source holds a `&dyn Sleeper`, so it is neither `Send` nor
`Sync` and one thread holds it.

## `impl<'a> EventLogAnswers<'a>` › `pub const DEFAULT_POLL: Duration = Duration::from_secs(5);`

Poll often enough to feel responsive, rarely enough to be free.

## `impl<'a> EventLogAnswers<'a>` › `pub fn new(dir: PathBuf, budget: Duration, sleeper: &'a dyn Sleeper) -> Self {`

The waiting itself is injected, so a test can exercise a bounded wait
without spending it.

## `impl AnswerSource for EventLogAnswers<'_>` › `fn poll(&self, question: &Question) -> Result<Answer, UpstrokeError> {`

One read of the answer file and no wait: the file is either there or it
is not, and the budget is `resolve`'s to spend.

## `pub fn interpret(question: &Question, raw: &str) -> Answer {`

Interpret one typed line.

Empty deliberately means *parked*, not *declined*: a stray Enter must not
fail a task and block its dependents. Failing requires typing it.

## `pub(crate) fn answer_for_option(question: &Question, choice: usize) -> Option<Answer> {`

Resolve one rendered, 1-indexed option without losing the action encoded by
engine-authored terminal choices. `Question.options` predates typed option
records, so an option is a decline by what it says — one of
[`DECLINE_OPTIONS`] — and never by where it sits; treating a decline's label
as ordinary guidance would retry the task the operator explicitly chose to
give up on.

**It used to be positional.** Until PR #249's first repair round the last
option of every non-clarification list with two or more options was read as
the decline, which is where the legacy coordinator puts it. A schema-4
`HumanBinding` admission offers *agents* — `["claude-code", "copilot"]` —
and the conformance review picked `2` at the production parser: the second
agent became a durable `Declined`, and replay showed the root and its
repair `Failed` with the lineage lease released. An option list carries no
typed action, so the text the engine authors is the only thing that can say
which option declines.

## `pub(crate) const DECLINE_SPEND_OPTION: &str =`

The decline action of an `ApproveSpend` question, as the engine words it
for the operator.

## `pub(crate) const GIVE_UP_OPTION: &str =`

The give-up action of every other question that offers one, as the engine
words it for the operator, in both engines' lists.

## `pub(crate) const DECLINE_OPTIONS: [&str; 2] = [DECLINE_SPEND_OPTION, GIVE_UP_OPTION];`

Every option the engine authors as a decline. `coordinator::question_options`
and `coordinator::topology_question_options` build their lists from these
two constants, so the producer and [`is_decline_option`] cannot disagree
about which option declines; an option list from anywhere else — an
agent name, a legacy question file worded otherwise — declines nothing by
number, and `skip` typed at the prompt still does.

## `pub(crate) fn is_decline_option(option: &str) -> bool {`

Whether an option's text is one of the engine's decline actions.

## `pub fn answers_for<'a>(`

Pick the answer channel for a mode and the situation the run is actually in.

§12 lists two v0.1 channels, and which one applies is not a mode question
alone: `on_block` at an attached terminal means *prompt*, and the identical
config detached means *wait for `upstroke answer`*. Deciding it here rather
than in the engine keeps that distinction where the channels live.

A zero budget collapses the detached case back to parking immediately,
which is what an operator who does not want a run holding a workspace asks
for with `wait_on_block_secs = 0`.

## `pub trait Sleeper {`

Waiting, injectable so tests never actually sleep.

## `pub const DEFAULT_DEFER_BACKOFF: Duration = Duration::from_secs(60);`

First wait after a rate-limited attempt. Windows reset on the order of
hours (§13). The sequential engine now records a reset time on
`pool_exhausted` where Claude Code's message names one, but nothing waits
on it yet — the capacity engine ships read-only — so this backs off rather
than waiting for a time it often does not have.

## `pub const MAX_DEFER_BACKOFF: Duration = Duration::from_secs(600);`

Cap on the wait. Past this, waiting longer is worse than asking a human.

## `pub fn defer_backoff(base: Duration, round: u32) -> Duration {`

Doubling backoff, capped. `round` counts consecutive waits where deferred
tasks were the *only* runnable work.

## `pub const RESET_WAIT_BOUND: Duration = Duration::from_secs(5 * 60 * 60 + 15 * 60);`

The furthest reset a run waits for: 5 h 15 min, 18 900 s. A recorded reset further ahead than
this is not waited for. The value is the owner's ruling r6 (question 1); the test
`the_reset_wait_bound_and_margin_are_the_owners_ruling` pins it.

## `pub const RESET_WAIT_MARGIN: Duration = Duration::from_secs(120);`

How far past the reset the wait ends: 120 s, so a run resumes two minutes after the time the
usage-limit message named rather than at it. The value is the owner's ruling r6 (question 1),
and the same test pins it. `reset_wait_line` spells the margin out as "two minutes", so changing
this value fails that test and `the_reset_wait_line_names_the_pool_the_reset_and_the_wait`
until the wording follows.

## `pub fn reset_wait_until(now_unix: u64, resets_unix: impl IntoIterator<Item = u64>) -> Option<u64> {`

The reset-wait rule, as one pure function over Unix seconds: of the resets given, it takes the
earliest `r` with `now_unix < r` and `r - now_unix <= RESET_WAIT_BOUND`, and answers
`Some(r + RESET_WAIT_MARGIN)`, the Unix second the wait ends. A reset at or before `now_unix` has
already happened and one further ahead than the bound is too far to wait for; both are ignored,
not clamped, and when nothing is left the answer is `None`. "Earliest in range" is not "earliest":
a reset already past is earlier than every reset in range and never wins. The bound is inclusive
in whole seconds, so a reset exactly 18 900 s ahead is waited for and one 18 901 s ahead is not.
The function reads no clock and parses no timestamp; the caller supplies both, which is what lets
the tests pin every edge with plain numbers. The margin is added saturating, so a reset near
`u64::MAX` cannot overflow under the release profile's overflow checks.

## `pub fn reset_wait_line(pool: &str, reset_at: &str, wait: Duration) -> String {`

The one line a run prints when it starts a reset wait. It names the pool, the reset exactly as
recorded (`reset_at` is passed through, not reparsed), the margin in words, and the wait in hours
and minutes:

```text
waiting for pool claude-max's usage limit to reset at 2026-11-11T05:30:00Z: 2h 32m, to two minutes past it
```

Hours and minutes are formatted here because `capacity::render_duration` prints a single unit,
and 2 h 32 min would come out as `152m`. Both units are always printed, `0h 45m` included. A part
minute rounds up, so the line never promises the run back sooner than it will be.

## `fn picking_the_last_agent_offered_by_number_names_that_agent_and_declines_nothing() {`

PR #249's conformance review, finding 1, at the parser: a `HumanBinding`
question's options are agents, and `2` on `["claude-code", "copilot"]` is
`copilot`. Declining is `skip`, or an option that says so.

## `fn an_empty_line_parks_but_skip_declines()` › `assert_eq!(interpret(&question(), "\n"), Answer::Unanswered);`

A stray Enter must never fail a task and block its dependents.

## `fn a_number_picks_an_option_and_anything_else_is_free_text()` › `assert_eq!(`

Out of range is not silently clamped — it is the user's words.

## `fn the_answer_channel_follows_the_mode_and_the_situation()` › `assert_eq!(`

The test harness runs detached, so an interactive mode here resolves
to the waiting channel rather than a prompt nobody would see. That
is the §19 case a terminal-only implementation silently degraded to
CI behaviour.

## `fn the_answer_channel_follows_the_mode_and_the_situation()` › `let immediate = answers_for(InteractionMode::OnBlock, dir, Duration::ZERO, &idle);`

A zero budget is an explicit "do not hold the workspace": still not
a prompt, but it gives up immediately.

## `fn answers_survive_the_trip_through_a_file()` › `let leftovers: Vec<String> = std::fs::read_dir(&dir)`

Nothing partial is left behind for the engine to trip over.

## `fn two_concurrent_answers_publish_exactly_one() {`

`PR381-ANSWER-PUBLISH-RACE`: two publishers of one answer, here two `write_answer` calls with
distinct answers for one question in one answers directory, released together by a
`std::sync::Barrier`. Each round asserts that exactly one is told `Published` and the other
`AlreadyAnswered`, that the retained `<qid>.json` holds the bytes of the one told it published,
and that the directory holds nothing but that file: no `.partial` is left behind. The expected
bytes are taken from `write_answer` itself, each answer published alone into a directory of its
own, and the test asserts the two differ, so the byte check can tell the winner from the loser.

Which publisher wins is up to the scheduler, so the rounds repeat (256, each in a fresh
directory) to make the race likely to be hit both ways while staying well under a second. A
replacing publication fails here as two `Published` outcomes, or as a retained file that is the
loser's. The deterministic interleaving of the same race (A stages, B stages, A publishes, B
publishes) is `two_publishers_of_one_answer_publish_exactly_one` in `src/rundir/tests.rs`.

## `fn a_detached_run_waits_for_an_answer_file_then_gives_up()` › `let tree = scratch("answer-wait");`

§19's "hard block (interactive)" for a run with no terminal: it
waits for `upstroke answer` rather than degrading to CI behaviour.

## `fn a_detached_run_waits_for_an_answer_file_then_gives_up()` › `let counting = CountingSleeper::default();`

Nothing ever arrives: the budget bounds the wait rather than the
run holding its workspace forever.

## `fn a_detached_run_waits_for_an_answer_file_then_gives_up()` › `assert_eq!(`

The budget is shared across questions, not granted per question, so
a run with many open questions cannot multiply its own deadline.

## `fn a_detached_run_waits_for_an_answer_file_then_gives_up()` › `let arriving = ArrivingSleeper {`

An answer that lands during the wait is picked up.

## `mod tests` › `struct CountingSleeper(std::cell::Cell<usize>);`

Counts the sleeps `resolve` takes, so a test can read how long it waited. The count is a `Cell`:
each sleeper lives on its test's stack, `resolve` calls `sleep` synchronously through
`&dyn Sleeper`, and the same test reads `count()`, so the state has one owner and no lock guards
it. Nothing shares a count between two handles, so the sleeper is not `Clone`.

## `mod tests` › `struct ArrivingSleeper {`

Stands in for an operator running `upstroke answer` mid-wait.
Its countdown `after` is a `Cell`: the test's stack is its one owner and `resolve` calls `sleep`
synchronously, so no lock guards it. `sleep` publishes when the count reaches zero (zero on entry
means it already has) and `expect`s `write_answer`'s result, so a failed publication fails the
test as that error rather than later as an `Unanswered` answer.

The double publishes its `record` field, which each test names. A test can then publish the same
record somewhere else and take the bytes `write_answer` writes for it, rather than spelling them
out by hand, and a witness can run once per record shape.

## `mod tests` › `fn both_shapes(answer: Answer) -> [AnswerRecord; 2] {`

The two shapes a published answer file takes, both holding the same answer:
`AnswerRecord::unattributed`, which serializes to exactly a bare `Answer`'s bytes, and
`AnswerRecord::convicted` with `CITATION`, which carries `attribution` and `citation` beside the
answer. A witness that only publishes the first cannot tell a reader that leaves the file alone
from one that deserializes it as `Answer` and writes it back pretty, because both leave the same
bytes (`PR381-ATTRIBUTED-ANSWER-REWRITE-UNGUARDED`). The attributed shape loses its ruling under
that rewrite. The helper asserts that the attributed shape's pretty bytes differ from the bare
answer's, so a witness run over both shapes cannot lose that power without a test failing.

## `mod tests` › `fn assert_read_never_took(path: &Path, published: &[u8], read: &str) {`

The rule is the run layout's design: `design/15`, "An answer file is read, never taken". Ingestion
reads a published answer and never takes it, so an ingestion leaves the file exactly as it found
it; publication, which creates the file once and never replaces it, is outside the rule. The answer file belongs to the run-scoped
run-directory contents that the effects vocabulary's row R21 accounts for. After a read of a
published answer, the file is still present and `fs::read` of it equals the bytes taken before the
read; each assertion message names R21's read-never-take rule and the read under test.

`EventLogAnswers` reads a published answer in exactly three places, and all three go through
`read_answer`: `poll`; `resolve`'s immediate read, before it waits; and `resolve`'s read inside its
waiting loop, after each sleep. The three tests below witness one read each, and each runs once
per shape from `both_shapes`, unattributed and then convicted. A fourth witness covers the two
readers directly:
`an_attributed_answer_file_is_read_back_with_its_ruling` asserts that a convicted file is
byte-identical after `read_answer_record` and again after `read_answer`. The witnesses are:

- `polling_a_published_answer_reads_it_and_leaves_the_file_byte_identical`: `poll`, both shapes;
- `resolving_a_published_answer_reads_it_at_once_and_leaves_the_file_byte_identical`: `resolve`'s
  immediate read, both shapes;
- `an_answer_published_during_the_wait_is_read_by_the_loop_and_left_byte_identical`: `resolve`'s
  waiting read, both shapes;
- `an_attributed_answer_file_is_read_back_with_its_ruling`: `read_answer_record` and `read_answer`
  on a convicted record.

`poll` already had a
witness: since `af6cb53a`,
`an_answer_left_on_disk_under_a_budget_stop_is_ingested_once_by_the_resume_in_its_epoch_and_never_again`
in `src/engine/topology/recover/tests.rs` ingests through `poll` and then asserts the file is
retained byte for byte. The finding these tests close measured at `7e0110a1`, before that test
existed, that a reader removing the file passed every committed test; that a rewriting reader
would pass too was reasoned there, not measured. `resolve`'s two reads had no witness at all;
the tests below add the first for each of them, plus one for `poll` at this layer.

Measured when the three tests were added: removing the file after each of the three reads (in
`poll`, in `resolve`'s immediate branch, in its waiting branch) fails each read's own test on the
presence assertion, and `read_answer` rewriting the file as the answer's compact JSON fails all
three on the byte assertion.

Measured when the attributed shape was added: `read_answer` deserializing the file as `Answer`,
writing it back with `util::write_json` (the writer's own pretty serializer), and returning it
passes every witness on the unattributed shape. It fails all four witnesses on the byte assertion,
because the rewritten file has lost `attribution` and `citation`.

## `fn polling_a_published_answer_reads_it_and_leaves_the_file_byte_identical() {`

The first of `EventLogAnswers`' three reads: for each shape, `poll` returns the published answer
and leaves the file present and byte-identical (R21).

## `fn resolving_a_published_answer_reads_it_at_once_and_leaves_the_file_byte_identical() {`

The second: `resolve`'s immediate read, for each shape. The budget is not zero and the sleeper
counts, so a count of zero proves the immediate read returned the answer and the waiting loop
never ran; the file is then present and byte-identical (R21).

## `fn an_answer_published_during_the_wait_is_read_by_the_loop_and_left_byte_identical() {`

The third: the read inside `resolve`'s waiting loop, for each shape. Nothing is published when
`resolve` starts, so its immediate read finds nothing. `ArrivingSleeper` publishes the shape's
record at the first sleep, and the loop's read after that sleep returns it. The file under test
appears only inside `resolve`, so the published bytes are taken from `write_answer` itself: the
test publishes the same record into a second scratch directory and reads that file. After the
read, the file is present and equal to those bytes (R21).

## `fn unattended_parks_rather_than_declining()` › `let answer = UnattendedAnswers.resolve(&question()).expect("resolve");`

The distinction is the whole CI story: Declined fails the task,
Unanswered parks it and the exit status reports it (§12).
