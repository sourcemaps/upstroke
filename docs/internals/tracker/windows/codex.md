# `src/tracker/windows/codex.rs`

Extended notes for [`src/tracker/windows/codex.rs`](../../../../src/tracker/windows/codex.rs).

[Source on GitHub](https://github.com/sourcemaps/upstroke/blob/master/src/tracker/windows/codex.rs).

The code defines current behavior. These notes preserve contracts and implementation
history. Search each backticked heading fragment separately in the source.

## Module

The judge of the one answer Codex's app server gives to the window reader's request to read the
account's rate limits. It reads the two windows by their duration and keeps no time. The reader,
`read` in `src/tracker/windows.rs`, sends the request and, for a pool whose agent is `codex`
(`crate::agent::codex::ADAPTER_ID`), calls the judge through `ask` and `state_of`.

The file holds the request, `ARGUMENTS`, `REQUEST` and `MARKER`; the read's id, `READ_ID`, and the
two windows' durations in minutes, `FIVE_HOUR_MINUTES` and `WEEK_MINUTES`; and the judge of the
answer, `judge`, which returns a `Judged`, with its helpers `present`, `window_state` and
`model_windows`. `Judged`, its fields, `judge`, `ARGUMENTS`, `REQUEST` and `MARKER` are
`pub(crate)`; everything else is private. The judge reads the output's lines through the Claude
judge's `read_lines` and bounds a reset by that file's `TIMES_FROM` and `TIMES_BEFORE`. The file
forbids Clippy's three governed lints, `disallowed_methods`, `disallowed_types` and
`disallowed_macros`, at file level, as the Claude judge's file does, so no method, type or macro the
repository's Clippy configuration disallows can appear in it.

The judge's limits:

- The lines go through the Claude judge's `read_lines`, so one line that is not a JSON object, a
  repeated member, U+FFFD or a missing final line feed voids the read. The deferred findings on
  that reading, W474-02 (serde_json's `arbitrary_precision` feature) and W474-04 (the strict object
  scan's cost), hold here too.
- A percentage is read by its spelling: `25` reads and `25.0` is `unreadable`, where W474-01
  records that the Claude judge reads two spellings of one number differently.
- The answer is unique over the output the runner captured: the runner does not say whether the
  stream ended.
- The figures carry no time, so upstroke knows when it received them and not how old they are.

## `pub(crate) const ARGUMENTS: [&str; 1] = ["app-server"];`

The request, which `request_for` in `src/tracker/windows.rs` builds for a Codex account and `ask`
sends. `ARGUMENTS` starts `codex` (`crate::agent::codex::CLI`, through
`crate::agent::bin::Invocation::named`) as `codex app-server`, and `REQUEST` is the three lines
written to its standard input. The request is a probe of the agent `codex` with a limit of 20
seconds, the runner's deadline. When the account has a directory, the inherited `CODEX_HOME`, the
host runner gives it to the app server as `CODEX_HOME`. The request starts no thread, sends no
prompt and names no model: past the handshake, its one method reads the account's rate limits.

## `pub(crate) const REQUEST: &str = concat!(`

Three lines, each one JSON object ended by a line feed, written whole to the app server's standard
input:

1. the `initialize` request, id `upstroke-windows-hello`, whose `clientInfo` names `upstroke`, a
   null `title` and the crate's version (`env!("CARGO_PKG_VERSION")`), with null `capabilities`;
2. the `initialized` notification, which has no id;
3. the read, id `upstroke-windows-read` (`READ_ID`), method `account/rateLimits/read`, whose
   `params` set `excludeResetCreditDetails` to `true`.

`concat!` writes the read's line in two pieces, split inside its method name; it is one line.
Neither the hello id nor the read's id contains the other, so neither of the first two lines holds
`MARKER` or the read's id, and only the third holds `MARKER`
(`the_initialize_id_does_not_hold_the_reads_id`). Nothing in the three lines comes from a pool, a
path, a variable or an answer.

## `pub(crate) const MARKER: &[u8] = br#""id":"upstroke-windows-read""#;`

`MARKER` is 28 bytes, `"id":"upstroke-windows-read"`: the member name `id` in quotes, a colon, and
the read's id in quotes. `ask` runs a Codex request with
`RunnerCall::default().holding_input_until(MARKER)`, so the input is held open until a complete
line of standard output holds `MARKER`'s 28 bytes. The hold is the runner's: it also ends when the
app server ends, or at the 20-second limit. A Claude Code request carries no marker.

In a line that is JSON these bytes are a member whose name is `id`, or ends in a quote and `id`, and whose value is the read's id, at any depth. Such a member in another line closes input early, and an answer spelled otherwise leaves input open until the app server ends or the 20 seconds pass. The marker decides only when input closes, not which line is the answer: the figures come from the one line whose top-level `id` is the read's id and that has no `method` member, however it is spelled, so an answer the app server writes after an early close, or before it ends on its own with the marker missed, is read. An app server still running at the limit reads `cli-timed-out`, and one that ends with code 0 and no such line reads `cli-answer-unrecognised`.

The judge reads only a line's top-level `id` and passes over a line with a `method`, so a
notification or request that closes input early is not taken for the answer
(`a_notification_whose_params_hold_the_reads_id_is_not_the_answer`).

## `pub(crate) struct Judged {`

What the judge keeps from an answer it reads: `windows`, the account's two windows, and
`model_windows`, the model windows' state. Unlike the Claude judge's `Judged`, it has no time
field: the judge gives no time, so `state_of` builds a Codex `Reading` with `as_of` `None`, and the
document prints its `as_of` and `age_seconds` as null. The receipt, `received_at`, is the caller's,
and is not kept here.

## `pub(crate) fn judge(stdout: &str, received: u64) -> Result<Judged, Reason> {`

`received` is the Unix second at which the output was received, and is used only to judge a reset.
The judge reads the output's lines through `read_lines`, whose refusals are
`Reason::CliAnswerUnrecognised`, then applies rules (a) to (h) in this order. A refusal is an `Err`
with its `Reason`, and no figure is kept with it.

- **(a) The answer.** The answer is the one line whose `id` is the string `upstroke-windows-read`
  and which has no `method` member. No such line, or two, is `cli-answer-unrecognised`, whatever
  each of the two says. Every other line is passed over: the initialize answer, whose id is
  `upstroke-windows-hello`, whatever its result holds; a notification, which has no `id`, even when
  its `params` hold the read's id; and a line with the read's id and a `method`.
- **(b) Result or error.** A member that is absent or `null` is not there, for `result` and `error`
  alike. An object `result` with no `error` is read. An object `error` with no `result`, or beside
  a `null` one, is `cli-reports-windows-unavailable`, and no text of it is kept: `Reason` holds
  none. Anything else is `cli-answer-unrecognised`: both, neither, a `result` that is not an object,
  or an `error` that is not an object. With its provider unreachable, the app server (codex-cli
  0.172.0) answered an `error` object with a code and a message, no result, and exited 0; that
  reads `cli-reports-windows-unavailable`.
- **(c) `rateLimits`.** `result.rateLimits` must be an object, else the answer is
  `cli-answer-unrecognised`.
- **(d) The windows.** Its `primary` and `secondary` are windows named by `windowDurationMins`: 300
  (`FIVE_HOUR_MINUTES`) is `five_hour`, 10080 (`WEEK_MINUTES`) is `week`. Either member may hold
  either window.
  - A window absent or `null` is no window.
  - A window that is not an object voids the read. So does a window of another duration, or of no
    duration, or a second window of one duration: a present window with no duration still voids
    the read, and so does a duration that is not a JSON integer, such as `"300"`.
  - A kind that no window gives is `absent`.
- **(e) `usedPercent`.** It must be a JSON integer from 0 to 100, kept as read: the same
  `serde_json::Number`, never rounded, clamped or scaled. Otherwise the window is `unreadable`:
  101, -1, 25.5, `25.0`, `"25"`, `null` or absent. So is `-0`: `serde_json` reads it as the float
  -0.0, as it reads `-0.0`, and kept as read it would print as `-0.0`, which is no integer.
- **(f) `resetsAt`.** Absent or `null` is no reset. Otherwise it must be an integer of seconds from
  `TIMES_FROM` to before `TIMES_BEFORE` (2020-01-01T00:00:00Z to before 2100-01-01T00:00:00Z), and
  after `received`. Otherwise the window is `unreadable`: a reset at the receipt or before it, a
  float or a string included.
- **(g) The model windows.** `result.rateLimitsByLimitId` gives the model windows' state, and no
  model window.
  - They are `absent` when the member is absent, `null` or `{}`, or holds one object bucket whose
    `normalModelSlug` is absent or `null`.
  - They are `unreadable` otherwise: a member that is not an object, two or more buckets, one
    bucket whose slug is anything else, or a lone bucket that is not an object.
  - No bucket is printed, and no bucket is read as a window: the windows are always `rateLimits`'s
    own, so this judge never gives `ModelWindows::Read` or `ModelWindows::Truncated`. Only whether a
    bucket's `normalModelSlug` is absent or `null` is read, never its value.
- **(h) No time.** The judge gives no time: `Judged` has no time field, and `received` is used only
  to judge `resetsAt`. A Codex reading's `as_of` is null, and so is its `age_seconds`, whatever
  time-like members the answer holds, such as `asOf`, `emittedAtMs` or `updatedAt`.

Nothing else is read: not `accountId`, `planType`, `credits`, `ordinaryUsageAllowed`, the reset
credits (`rateLimitResetCredits`), the upsell (`rateLimitUpsell`), `limitId` or `limitName`, nor any
other member. Past `read_lines`, a member the judge does not read changes nothing, whatever its
value or place.

Each window is judged alone: an `unreadable` window costs its own figure, and the other window and
the model windows read as they would without it. An answer that passes every rule is `Ok` with a
`Judged` of the two windows and the model windows. The answer recorded from codex-cli 0.172.0, a
`primary` week window with an integer `resetsAt`, `secondary` null and one bucket whose
`normalModelSlug` is null, reads `five_hour` `absent`, the week read, and the model windows `absent`
(`the_shape_the_premise_check_recorded_reads_as_recorded`).
