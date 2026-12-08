# `src/tracker/windows/claude.rs`

Extended notes for [`src/tracker/windows/claude.rs`](../../../../src/tracker/windows/claude.rs).

[Source on GitHub](https://github.com/sourcemaps/upstroke/blob/master/src/tracker/windows/claude.rs).

The code defines current behavior. These notes preserve contracts and implementation
history. Search each backticked heading fragment separately in the source.

## Module

The judge of the one answer Claude Code's CLI gives to its own usage request: the answer whose
`request_id` is `REQUEST_ID`, `"usage-only"`. The reader, `read` in `src/tracker/windows.rs`, sends
the request and calls the judge, through `ask` and `state_of`. The file carries no
`expect(dead_code)` attribute. It carried one while nothing outside its tests called the judge,
expecting the `dead_code` lint to fire in the file outside tests; the attribute was deleted when the
request, the call and the caller were added. Once the judge is called and nothing in the file is
dead, the expectation is unmet, and the warning that says so fails the build under the gates'
`-D warnings`.

The file holds the id of the answer it judges, `REQUEST_ID`; the request, `ARGUMENTS` and `REQUEST`;
the strict reader of the CLI's output, `StrictValue` and `read_lines`; and the judge of the answer,
`judge`, which returns a `Judged`, with its helpers `is_string`, `judge_window`, `model_of`,
`model_named` and `time_in_range`, and the constants `MAX_ANSWER_AGE`, `MAX_ANSWER_LEAD`,
`MAX_MODEL_WINDOWS`, `TIMES_FROM` and `TIMES_BEFORE`. `Judged`, its fields, `judge`, `ARGUMENTS`,
`REQUEST` and the six other constants are `pub(crate)`, `read_lines` is `pub(super)`, and everything
else is private.
The file forbids Clippy's three governed lints, `disallowed_methods`, `disallowed_types` and
`disallowed_macros`, at file level, so no method, type or macro the repository's Clippy
configuration disallows can appear in it.

The judge's limits:

- Claude Code only: the judge reads the answer of Claude Code's CLI, and of no other agent.
- It cannot tell whether the request reached the provider, only how old the answer says it is.
- An answer whose figures were of different ages would be read as of its one time.
- The answer names no account, and the judge reads none.
- The answer is unique only over the output the judge was handed; whether that output was all the
  CLI wrote is the caller's to say.
- One line that is not a JSON object, a repeated name, or a number no float holds voids the read.
- Times are compared in whole seconds, fractions dropped, so each comparison is exact to within a
  second, and a reset less than a second ahead can read as passed.
- A percentage is the number read, not its text.
- `100.00000000000000001` reads as 100.
- `limits` is not read.
- An account whose answer carries no `as_of` cannot be read.

## `pub(crate) const REQUEST_ID: &str = "usage-only";`

The answer's id and the judge's limits. `REQUEST_ID`, `"usage-only"`, is the `request_id` of the one
answer the judge reads. `MAX_ANSWER_AGE`, 120, is the most seconds an answer may be dated before its
receipt, and `MAX_ANSWER_LEAD`, 300, the most after. `MAX_MODEL_WINDOWS`, 16, is the most model
windows kept from one answer. A time the judge reads must be from `TIMES_FROM`,
2020-01-01T00:00:00Z, up to but not including `TIMES_BEFORE`, 2100-01-01T00:00:00Z, both in Unix
seconds. All six are `pub(crate)`.

## `pub(crate) const ARGUMENTS: [&str; 12] = [`

The request, which `read` in `src/tracker/windows.rs` sends. `ARGUMENTS` starts `claude` in print
mode (`-p`) with stream-JSON input and output, `--verbose`, no session persistence, a strict MCP
configuration naming none (`--strict-mcp-config` and no `--mcp-config`), no tools (`--tools` with an
empty value) and no setting sources (`--setting-sources` with an empty value); `REQUEST` is the one
line written to it, a `control_request` of subtype `get_usage` with `skip_behaviors` and the request
id `REQUEST_ID`, and no prompt is sent.

## `struct StrictValue(Value);`

A `serde_json::Value` read strictly. Its hand-written `Deserialize` calls `deserialize_any` with
`StrictVisitor`, which builds the value serde_json would build, with two refusals of its own: a
member name that occurs a second time in one object is an error, where serde_json's own `Value`
keeps the last; and so is a float that `Number::from_f64` refuses. Every nested value, in arrays and
objects alike, is read as a `StrictValue` too, so a repeat is refused at any depth. serde_json's own
refusals stand: a number out of a float's range, such as `1e400`, text after the value, and nesting
past its depth limit.

## `pub(super) fn read_lines(stdout: &str) -> Result<Vec<Map<String, Value>>, Reason> {`

The judge's rules 1 and 2. Output that holds U+FFFD anywhere, or does not end in a line feed, is
`Reason::CliAnswerUnrecognised`. Otherwise the output less its final line feed is split on line
feeds, and every line, an empty one included, must read through `StrictValue` as one JSON object;
one that does not makes the whole read `CliAnswerUnrecognised`. The lines' objects come back in
order. Nothing is skipped, and a refusal carries no text from the output: `Reason` holds none.

`read_lines` is `pub(super)`: the Codex judge, `judge` in `src/tracker/windows/codex.rs`, reads its
lines through it, so the same output voids a Codex read, as `CliAnswerUnrecognised`.

## `pub(crate) struct Judged {`

What the judge keeps from an answer it reads: `as_of`, the answer's one time, in Unix seconds;
`windows`, the account's two windows; and `model_windows`, the model windows the answer listed,
with the list's own state. The receipt, `received`, is the caller's, and is not kept here.

## `pub(crate) fn judge(stdout: &str, received: u64) -> Result<Judged, Reason> {`

`received` is the Unix second at which the output was received. The judge applies eight rules in
this order. A refusal is an `Err` with its `Reason`, which is `Reason::CliAnswerUnrecognised` where
no other is named, and no figure is kept with it.

1. The whole output. Output that holds U+FFFD, or does not end in a line feed, is refused. Why: the
   runner replaces bytes that are not UTF-8 with U+FFFD, and does not say whether the stream ended.
   So text that holds U+FFFD may not be what the CLI wrote, and output that does not end in a line
   feed may have been cut off.
2. Every line strict. Every line, an empty one included, must be one JSON object, read strictly by
   `StrictValue`: a member name repeated in one object at any depth, or a number no float holds,
   voids the read. Why: so nothing is read from text two JSON readers could read differently.
   One reader keeps a repeated name's first value and another its last, and readers differ on a
   number no float holds.
3. One answer, then a success. The answer is the line whose `type` is `"control_response"` and whose
   `response` is an object whose `request_id` is `REQUEST_ID`. A line that answers another request,
   or is not a control response, is passed over. There must be exactly one answer, whatever its
   `subtype`: none, or more than one, is refused. Then its `response.subtype` must be `"success"`.
   Why: the CLI's output is untrusted input, and an ambiguous or contradictory success is refused
   (`standards/09_standards_processes_and_external_tools.md`). Two responses to the one request are
   ambiguous whatever each says, so the judge takes neither rather than guess; and a response that
   is not a success is not an answer.
4. Availability. The answer's payload, `response.response`, must be an object, and its
   `rate_limits_available` a JSON boolean; anything else (the member absent, null, the string
   `"true"`, a number) is refused. `true` goes on; `false` is
   `Reason::CliReportsWindowsUnavailable`. Then `rate_limits` must be an object, else the answer is
   refused. Why: only an explicit `false` is the CLI saying its windows are unavailable. A value
   that is not a boolean says neither, so it is not taken for that report but refused as an answer
   the judge does not recognise.
5. Dating. The answer carries one time, `rate_limits.seven_day_breakdown.as_of`, and the judge dates
   the whole answer by it. A window's members are `utilization`, `utilization_precise`, `resets_at`,
   three dollar members and `locked_reason`, and a model entry's are `display_name`, `utilization`
   and `resets_at`. None is a time of the figure, so the judge cannot establish when each figure was
   metered and does not claim to. An answer with no readable `as_of` is undated; one more than 300
   seconds ahead of the receipt is refused; one more than 120 seconds older than the receipt is
   stale. In all three no figure is kept. The limit is applied when the output is received, not when
   a document is printed. The bound is between the answer's own time and upstroke's clock at
   receipt, so it says how old the answer is only as far as the two clocks agree. An answer is taken
   at a receipt R when its `as_of` lies from R − 120 to R + 300, with `age_seconds` 0 while it is
   dated ahead. The 300 seconds limits no clock: an answer made when the provider's clock ran L
   seconds ahead of upstroke's is refused at a receipt less than L − 300 seconds after it was made
   and taken at any later one up to L + 120, whatever L is. So after a sign-in at a profile's path
   changes, a reading can be the earlier login's for 120 seconds when the clocks agree and for 120 +
   L otherwise, and no figure in seconds bounds it. Why 120: on one machine on 2026-12-02, with
   Claude Code 2.1.334, the CLI answered with an earlier answer in the words of a fresh one. Each
   time, `as_of`, the figures and the resets were the earlier answer's, to the microsecond. The
   oldest such answer returned while the provider could be reached was 60.6 seconds old at receipt;
   whether the CLI's copy or the provider's supplied it was not observed. Behind a proxy that
   refuses every connection, copies came back 20, about 70 and 150 seconds old. 120 seconds is twice
   the oldest answer a working read returned. The vendor promises none of this.
6. The account's two windows. `five_hour` is judged from `rate_limits.five_hour` and `week` from
   `rate_limits.seven_day`, each by `judge_window` with `after`, the later of `received` and
   `as_of`. Each window is judged alone: one the judge cannot read is `WindowState::Unreadable`, and
   the other window, the model windows and the rest of the answer are read as they would be without
   it. Why: each window has its own state in the document, so a window the judge cannot read costs
   its own figure and no other.
7. The model list. `rate_limits.model_scoped` absent or null is `ModelWindows::Absent`, and present
   but not an array `ModelWindows::Unreadable`. Otherwise its first `MAX_MODEL_WINDOWS` (16)
   entries, in order, each become a `Window` of the entry's model, by `model_of`, and its state, by
   `judge_window` with `after`. The list is `ModelWindows::Truncated` when the array has more
   entries than that, else `ModelWindows::Read`, which may be empty. Why: the list's state says
   whether the list was there, so a missing list is not read as an empty one, and
   `MAX_MODEL_WINDOWS` bounds what one answer can add to the document.
8. Nothing else read. Not `limits`, not `utilization_precise`, not a window's dollar members or
   `locked_reason`, nor any other member of the answer. Past rule 2, a member the judge does not
   read changes nothing, whatever its value or place. Why: the request is the CLI's own and not one
   Anthropic documents for other programs, so a member added, dropped or moved that the judge does
   not read leaves the reading as it was.

Rules 1 and 2 are `read_lines`'s. In rule 5, `as_of` is read by `time_in_range`, and the checks run
in this order: no time is `Reason::CliAnswerUndated`; more than `MAX_ANSWER_LEAD` seconds after
`received` is `Reason::CliAnswerDatedAhead`; more than `MAX_ANSWER_AGE` seconds before it is
`Reason::CliAnswerStale`. Exactly 300 seconds after, or exactly 120 before, is in time, and the
arithmetic saturates. An answer that passes every rule is `Ok` with a `Judged` of `as_of`, the two
windows and the model windows.

## `fn judge_window(value: Option<&Value>, after: u64) -> WindowState {`

One window, the account's or a model entry, judged against `after`, the later of the receipt and
the answer's `as_of`:

- A window the answer does not hold, or holds as null, is `WindowState::Absent`, never 0: the answer
  gave no figure for it, and 0 would say the window was unused.
- A window that is not an object is `WindowState::Unreadable`.
- `utilization` must be a JSON number whose `as_f64()` is from 0 to 100 inclusive; anything else,
  absent included, makes the window `Unreadable`. The scale is out of 100, and the percentage is
  the `serde_json::Number` read, kept as it is: never rounded, clamped or scaled. 70 stays the
  integer 70, and 25.25 stays 25.25.
- `resets_at` absent or null is no reset. Any other value must be a time `time_in_range` reads,
  strictly after `after`, else the window is `Unreadable`. So a reset must be after both the receipt
  and the answer's `as_of`. Why: a reset at or before either time had passed when the answer was
  dated or received, so its figure is of a window that has already reset.
- Otherwise `WindowState::Read { used_percent, resets_at }`. So an idle window, `utilization` 0 and
  no reset, reads 0 with no reset, as one answer captured on 2026-12-02 gave its idle five-hour
  window.

Each window is judged alone: one window's state never changes another's.

## `fn model_of(entry: &Value) -> Model {`

An entry's model: `model_named` of its `display_name` when the entry is an object and that member a
JSON string, else `Model::Unknown`.

## `fn model_named(display_name: &str) -> Model {`

The name, lowercased in ASCII and less one leading `claude` and its space, names `Model::Opus`,
`Model::Sonnet`, `Model::Haiku` or `Model::Fable` when it is `opus`, `sonnet`, `haiku` or `fable`;
anything else is `Model::Unknown`, which prints `unknown`. So `Claude Opus`, `SONNET` and
`claude haiku` are named, and `ClaudeOpus` and `Opus 4` are unknown. A model is named only from the
four, and the name's text is kept nowhere: `Model` holds no text, so a name outside the four does
not reach the document. Why: the document prints no display name from the CLI's output, only one
of the five names upstroke writes.

## `fn time_in_range(value: &Value) -> Option<u64> {`

The time of a JSON string that `crate::capacity::usage::unix_from_rfc3339` reads, in Unix seconds,
when it is from `TIMES_FROM` up to but not including `TIMES_BEFORE`; `None` for anything else, a
JSON number included. `unix_from_rfc3339` reads an RFC 3339 time with `Z` or a numeric offset and
drops its fraction of a second, so every time the judge compares, `as_of` and each reset, is in
whole seconds.
