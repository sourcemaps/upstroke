# `src/tracker/windows.rs`

Extended notes for [`src/tracker/windows.rs`](../../../src/tracker/windows.rs).

[Source on GitHub](https://github.com/sourcemaps/upstroke/blob/master/src/tracker/windows.rs).

The code defines current behavior. These notes preserve contracts and implementation
history. Search each backticked heading fragment separately in the source.

## Module

The window reader's document: one JSON document of every pool's reading of its usage windows. This
module holds the document's types, its printed text and the reasons a pool is not read, and nothing
that asks a CLI or prints. Pull request 2 adds the command, `upstroke capacity --windows`, and the
reader that fills the document.

The private child module `claude`, declared here, is the judge of Claude Code's usage answer. The
file forbids Clippy's three governed lints, `disallowed_methods`, `disallowed_types` and
`disallowed_macros`, at file level, so no method, type or macro the repository's Clippy
configuration disallows can appear in it.

The document's times and figures, and how a reader uses them:

- `as_of` is the one time the CLI's answer carries. It dates the answer as a whole: no window has a
  time of its own. `age_seconds` is `received_at` less `as_of`, never below 0: the answer's age when
  upstroke received it, not when the document is printed or read. An age above a few seconds most
  often means the answer was one the CLI or its provider had kept, but a slow first delivery ages an
  answer too, and the age alone does not tell the two apart. The age is upstroke's clock at receipt
  less the answer's own time, so it is only as true as the two clocks agree.
- A percentage is the number read, printed in serde_json's form (`25.2500` prints `25.25`). It is
  never rounded, clamped or scaled.
- A reader of the document uses a window only when its pool and the window are both `read`, and
  judges a figure's age from `as_of` against its own clock.

## `pub struct Document {`

A `Document` is the time it was asked for, `asked_at`, and one `PoolReading` per pool, `pools`. It
prints the pools in the order it holds them and sorts nothing. A `PoolReading` holds the pool's
name, `pool`, and its agent's, `agent`, each as given; its account, `account`: `Account::Profile`
(the pool's own profile), `Account::Default` (the default account) or `None`; and its `state`.
Every time the types hold is Unix seconds, and the printed text writes it as RFC 3339 UTC to the
second (`YYYY-MM-DDTHH:MM:SSZ`), through `crate::util::rfc3339_utc`.

## `pub enum PoolState {`

A pool is in one of three states, and only a read pool carries a reading:

- `PoolState::Read(Reading)`: read, printed `"read"`, with no reason;
- `PoolState::Unavailable(Reason)`: unavailable, printed `"unavailable"`, with the reason;
- `PoolState::NotAsked(Reason)`: not asked, printed `"not-asked"`, with the reason.

A pool that is unavailable or not asked carries its reason and nothing else: its `received_at`,
`as_of`, `age_seconds` and `model_windows` print null and its `windows` an empty array. The types
do not tie a reason to a state: either variant holds any of the eighteen.

## `pub struct Reading {`

A read pool's `Reading` holds `received_at`, when upstroke received the CLI's output; `as_of`, the
one time the answer carries; `windows`, the account's two windows; and `model_windows`, the model
windows the answer listed, with the list's own state.

`Windows` has both of its windows, always: `five_hour`, then `week`, each a `WindowState`. So a
read pool always has the five-hour window, then the week, each with its state, then the model
windows the answer listed. `ModelWindows` is that list and its state:

- `Read(Vec<Window>)`: the list the answer gave, which may be empty;
- `Truncated(Vec<Window>)`: the first windows of a list longer than the judge keeps (16);
- `Absent`: the answer gave no list, or gave it as null;
- `Unreadable`: the answer gave something other than a list.

A `Window` is a `Model` and its `WindowState`.

## `pub enum WindowState {`

A window is in one of three states:

- `WindowState::Read { used_percent, resets_at }`: read, printed `"read"`. `used_percent` is the
  percentage used, out of 100: the `serde_json::Number` the answer held, unchanged. `resets_at` is
  the window's reset, `None` when the answer gave none.
- `WindowState::Unreadable`: the answer held the window and it could not be read; printed
  `"unreadable"`, with no percentage and no reset.
- `WindowState::Absent`: the answer did not hold the window, or held it as null; printed
  `"absent"`, with no percentage and no reset. An absent window is never made 0.

## `pub enum Model {`

A model window's model is `Opus`, `Sonnet`, `Haiku`, `Fable` or `Unknown`, and `Model::name` gives
the name it prints as: `"opus"`, `"sonnet"`, `"haiku"`, `"fable"` or `"unknown"`. The type holds no
text, so a model name outside the four does not reach the document.

## `pub enum Reason {`

Why a pool was not read. `Reason::ALL` lists the eighteen in the order declared, and `Reason::code`
gives each its printed code; no two codes are alike. The code prints as the pool's `reason`, which
is null for a read pool.

The reader of pull request 2 will give the first thirteen:

- `not-a-subscription-pool`: the pool is not a subscription-window pool, so it has no windows.
- `no-window-reader-for-agent`: the pool's agent has no window reader; pull request 2 reads Claude
  Code pools only.
- `override-variable-set`: a variable named `CLAUDE_CODE_OAUTH_TOKEN` or `ANTHROPIC_API_KEY` is
  present in upstroke's environment, whatever its value, so no pool is asked.
- `profile-not-absolute`: the pool's `profile` is not an absolute path.
- `profile-missing`: the pool's `profile` is not found.
- `profile-not-a-directory`: the pool's `profile` is not a directory.
- `profile-unreadable`: inspecting the pool's `profile` failed for another reason.
- `too-many-accounts`: the pool's account comes after the sixteenth; at most 16 accounts are asked.
- `cli-not-started`: the runner did not start the CLI, or the CLI's command could not be built.
- `cli-timed-out`: the CLI did not end within its time limit.
- `cli-failed`: the CLI ended with an exit status other than 0.
- `cli-output-too-large`: the runner limited the CLI's output, or the output is larger than the
  reader accepts.
- `cli-output-lost`: the CLI was started and is gone, but the runner returned no output for it.

The judge, `judge` in the child module `claude`, gives the last five, and keeps no figure with any
of them:

- `cli-answer-unrecognised`: the output is not one answer the judge can read whole: it holds U+FFFD
  or does not end in a line feed; a line is not one JSON object, read strictly; no line, or more
  than one, answers this request; the answer is not a success; or its payload,
  `rate_limits_available` or `rate_limits` is not of the form required.
- `cli-reports-windows-unavailable`: the answer's `rate_limits_available` is `false`.
- `cli-answer-undated`: the answer has no readable `as_of`, a time from 2020 to before 2100.
- `cli-answer-stale`: `as_of` is more than 120 seconds (`MAX_ANSWER_AGE`) before the receipt.
- `cli-answer-dated-ahead`: `as_of` is more than 300 seconds (`MAX_ANSWER_LEAD`) after the receipt.

## `impl Document` › `pub fn render_json(&self) -> Result<String, serde_json::Error> {`

The document's text. It builds the printed form, `PrintedDocument`, writes it with
`serde_json::to_string_pretty`, passes that text through `escape_above_ascii`, and appends one
line feed. A serialising error is returned, never unwrapped.

The text rule: pretty JSON; every character at or above U+007F written as a `\uXXXX` escape per
UTF-16 unit, so a character above U+FFFF is written as a pair; serde_json's own escapes kept as it
writes them, such as `\n` and `\u001b`; and one final line feed. So the text is printable ASCII
and line feeds only.

Why: a pool name is the operator's text and may hold control or direction-changing characters,
such as ESC (U+001B), a line feed, U+202E or U+2028. In the printed text each is an escape, and
any JSON reader still gets the exact name back, a character above U+FFFF included. The agent's name
is printed the same way.

## `struct PrintedDocument<'a> {`

The printed form is three private structs that derive `Serialize`, `PrintedDocument`, `PrintedPool`
and `PrintedWindow`, which borrow from the document. Their members print in the order their fields
are declared:

- the document: `schema` (`SCHEMA`, 1), `asked_at` (a time) and `pools` (one per pool, in order);
- a pool: `pool`; `agent`; `account` (`"profile"`, `"default"` or null); `state` (`"read"`,
  `"unavailable"` or `"not-asked"`); `reason` (the reason's code, null for a read pool);
  `received_at` and `as_of` (times); `age_seconds` (whole seconds); `model_windows` (`"read"`,
  `"truncated"`, `"absent"` or `"unreadable"`); `windows`. The members from `received_at` to
  `model_windows` are null unless the pool is read, and `windows` is empty unless it is read;
- a window: `window` (`"five_hour"` or `"week"`); `model` (null for the account's two windows, else
  the model's name); `state` (`"read"`, `"unreadable"` or `"absent"`); `used_percent` (the number
  held, null unless the window is read); `resets_at` (a time, or null).

Every member is printed every time; one with no value prints null. A read pool's `windows` are its
`five_hour` row, then its `week` row, then, when `model_windows` is `read` or `truncated`, one
`week` row per listed window, in the list's order, with its model's name. When the list is `absent`
or `unreadable`, no model row is printed, and `model_windows` says which. Every window is printed
with its state: none is left out, and none is made 0.

The order comes from structs that derive `Serialize`, not from a map. serde_json prints a struct's
members in the order its fields are declared, but without its order-keeping feature
(`preserve_order`) it sorts a map's members by name: a `serde_json::Map`, or `json!`, would print
the document's members as `asked_at`, `pools`, `schema`. `Cargo.toml` asks for serde_json with no
optional feature.

## `fn escape_above_ascii(text: &str) -> String {`

Every character whose code point is U+007F or above becomes, for each of its UTF-16 code units
(`char::encode_utf16`), a backslash, `u` and four lowercase hexadecimal digits: U+00E9 becomes
`\u00e9`, and U+1F600 becomes `\ud83d\ude00`, high surrogate first. Every other character is kept
as it is. DEL (U+007F), which serde_json writes unescaped, is escaped here. serde_json writes the
document's structure in ASCII, so in its text such characters occur only inside strings, where an
escape means the same character: the escaped text reads back as the same JSON.
