# `src/tracker/windows.rs`

Extended notes for [`src/tracker/windows.rs`](../../../src/tracker/windows.rs).

[Source on GitHub](https://github.com/sourcemaps/upstroke/blob/master/src/tracker/windows.rs).

The code defines current behavior. These notes preserve contracts and implementation
history. Search each backticked heading fragment separately in the source.

## Module

The window reader's document: one JSON document of every pool's reading of its usage windows. This
module holds the document's types, its printed text and the reasons a pool is not read, and nothing
that prints. It also holds the reader that fills the document, `read`, which asks each Claude Code
and each Codex subscription pool's own CLI, Claude Code's or Codex's, started through a runner, and
`host_runner`, which builds the command's runner. The command, `upstroke capacity --windows`, calls
the reader through `read_windows` in `src/tracker.rs` and prints the document.

The private child modules `claude` and `codex`, declared here, are the judges of Claude Code's usage
answer and of Codex's rate-limits answer. The file forbids Clippy's three governed lints,
`disallowed_methods`, `disallowed_types` and `disallowed_macros`, at file level, so no method, type
or macro the repository's Clippy configuration disallows can appear in it.

The document's times and figures, and how a reader uses them:

- `as_of` is the one time a Claude Code answer carries. It dates the answer as a whole: no window
  has a time of its own. `age_seconds` is `received_at` less `as_of`, never below 0: the answer's
  age when upstroke received it, not when the document is printed or read. An age above a few
  seconds most often means the answer was one the CLI or its provider had kept, but a slow first
  delivery ages an answer too, and the age alone does not tell the two apart. The age is upstroke's
  clock at receipt less the answer's own time, so it is only as true as the two clocks agree. A
  Codex answer carries no time, so a Codex reading's `as_of` and `age_seconds` print `null`.
- A percentage is the number read, printed in serde_json's form (`25.2500` prints `25.25`). It is
  never rounded, clamped or scaled.
- A reader of the document uses a window only when its pool and the window are both `read`, and
  judges a figure's age from `as_of` against its own clock.

The missing-profile test
(`a_profile_that_is_relative_missing_not_a_directory_or_unreadable_is_not_asked`) names its missing
profile inside a scratch tree it makes. A pool's profile is text, so the tree's parent must have a
Unicode path: the test takes the temporary directory, or its nearest ancestor whose path is Unicode
when the temporary directory's is not, and the checkout's directory when no tree can be made there;
the checkout comes second because it may be read-only. When no tree can be made under either place,
the test fails naming both places and both refusals.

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
do not tie a reason to a state: either variant holds any of the twenty.

## `pub struct Reading {`

A read pool's `Reading` holds `received_at` (when upstroke received the CLI's output), `as_of`
(the time in a Claude Code answer, `None` for Codex), `windows` (the account's two windows), and
`model_windows` (the state of the model windows and any model windows the judge kept).

`Windows` has both of its windows, always: `five_hour`, then `week`, each a `WindowState`. So a
read pool always has the five-hour window, then the week, each with its state, then `model_windows`.
For Claude Code, the `ModelWindows` variants describe the model-window list.

- `Read(Vec<Window>)`: the list the answer gave, which may be empty;
- `Truncated(Vec<Window>)`: the first windows of a list longer than the judge keeps (16);
- `Absent`: the answer gave no list, or gave it as null;
- `Unreadable`: the answer gave a non-null, non-list value.

For Codex, [rule (g)](windows/codex.md) determines `ModelWindows` from `result.rateLimitsByLimitId`.
It supplies only the state, either `Absent` or `Unreadable`.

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

Why a pool was not read. `Reason::ALL` lists the twenty in the order declared, and `Reason::code`
gives each its printed code; no two codes are alike. The code prints as the pool's `reason`, which
is null for a read pool.

The reader, `read`, gives the first fifteen:

- `not-a-subscription-pool`: the pool is not a subscription-window pool, so it has no windows.
- `no-window-reader-for-agent`: the pool's agent is neither Claude Code nor Codex, so it has no
  window reader.
- `runner-is-container`: the configuration names the container runner, whose workers are given a
  credential volume or an empty login location, not a directory the reader can ask on this host; no
  Claude Code or Codex subscription pool is asked, whatever its profile or the environment.
- `profile-not-supported-for-agent`: a Codex pool names a `profile`; Codex is asked only under the
  inherited `CODEX_HOME`, or under its default when there is none.
- `override-variable-set`: a variable named for the pool's agent is present in upstroke's
  environment, whatever its value, so none of that agent's pools is asked. Claude Code's names are
  `CLAUDE_CODE_OAUTH_TOKEN`, `ANTHROPIC_API_KEY` and `CLAUDE_SECURESTORAGE_CONFIG_DIR`, and Codex's
  are `CODEX_API_KEY`, `OPENAI_API_KEY` and `CODEX_ACCESS_TOKEN`; each agent's three stop only its
  own agent's pools.
- `profile-not-absolute`: the pool's `profile` is not an absolute path, or a pool with no profile
  inherits a `CLAUDE_CONFIG_DIR` (Claude Code) or a `CODEX_HOME` (Codex) that is not absolute, an
  empty one included.
- `profile-missing`: the pool's `profile` is not found.
- `profile-not-a-directory`: the pool's `profile` is not a directory.
- `profile-unreadable`: inspecting the pool's `profile` failed for another reason.
- `too-many-accounts`: the pool's Claude Code account comes after the sixteenth; at most 16 Claude
  Code accounts are asked. Codex has one account.
- `cli-not-started`: the runner did not start the CLI, or the CLI's command could not be built.
- `cli-timed-out`: the CLI did not end within its time limit.
- `cli-failed`: the CLI ended with an exit status other than 0.
- `cli-output-too-large`: the runner limited the CLI's output, or the output is larger than the
  reader accepts.
- `cli-output-lost`: the CLI was started and is gone, but the runner returned no output for it.

The judges give the last five, and keep no figure with any of them. Claude Code's judge, `judge` in
the child module `claude`, gives all five:

- `cli-answer-unrecognised`: the output is not one answer the judge can read whole: it holds U+FFFD
  or does not end in a line feed; a line is not one JSON object, read strictly; no line, or more
  than one, answers this request; the answer is not a success; or its payload,
  `rate_limits_available` or `rate_limits` is not of the form required.
- `cli-reports-windows-unavailable`: the answer's `rate_limits_available` is `false`.
- `cli-answer-undated`: the answer has no readable `as_of`, a time from 2020 to before 2100.
- `cli-answer-stale`: `as_of` is more than 120 seconds (`MAX_ANSWER_AGE`) before the receipt.
- `cli-answer-dated-ahead`: `as_of` is more than 300 seconds (`MAX_ANSWER_LEAD`) after the receipt.

Codex's judge, `codex::judge` in the child module `codex`, gives two of them,
`cli-answer-unrecognised` and `cli-reports-windows-unavailable` (an `error` answer); it reads no
time, so it never gives the last three (`docs/internals/tracker/windows/codex.md`).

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

## `fn escape_warning(text: &str) -> String {`

The text a warning prints as. Each backslash is doubled, and each character below U+0020 becomes a
backslash, `u` and four lowercase hexadecimal digits; then `escape_above_ascii` escapes U+007F and
above. The result holds U+0020 to U+007E only, so `crate::util::terminal::one_line` returns it
unchanged. It is one-to-one: reading the result from its start, each backslash begins either a
doubled backslash or `u` and four digits (a character above U+FFFF takes two such escapes, one for
each UTF-16 unit), so two different warnings never print as the same line. Two pools can still give
the same warning: the loader writes a pool's name and its agent's name into one text, and different
names can make the same text. It is not the document's spelling of a name: the document writes `"`
as `\"` and a line feed as `\n`.

## `pub(crate) fn read<R: Runner>(`

The reader. For each account the Claude Code and Codex subscription pools use, it starts that
agent's CLI once, as an agent probe through one runner, writes it the agent's own usage request, and
gives the answer to the agent's judge. Its arguments are the pools; `runner`, the kind of runner the
configuration names (`RunnerKind`); one snapshot of the environment, as name and value pairs;
`case`, how names are matched (the command passes `KeyCase::current()`: exactly, or on Windows with
ASCII case ignored, as the host runner matches them); `start`, which builds the runner; and `now`,
the clock. It does this, in this order:

1. `asked_at` is `now()`, called first.
2. One snapshot gives each agent's override and inherited directory (`Ambient::of`, held in
   `Snapshot`), and the stripped environment. A whole name is matched by `case.same_key`, and a
   prefix on the name's first bytes (`OsStr::as_encoded_bytes`), compared exactly, or with ASCII
   case ignored under `KeyCase::Insensitive`. An agent's override: a name of its three is present,
   whatever its value: for Claude Code `CLAUDE_CODE_OAUTH_TOKEN`,
   `ANTHROPIC_API_KEY` or `CLAUDE_SECURESTORAGE_CONFIG_DIR`, and for Codex `CODEX_API_KEY`,
   `OPENAI_API_KEY` or `CODEX_ACCESS_TOKEN`. An agent's inherited directory: the value of the first
   entry named `CLAUDE_CONFIG_DIR` for Claude Code, or `CODEX_HOME` for Codex, as a `PathBuf`, if
   there is one. The stripped environment: the snapshot less every entry whose name begins
   `CLAUDE`, `ANTHROPIC`, `CODEX` or `OPENAI` (`stripped_name`), in its order. No other environment
   is read.
3. Each pool, in order, gives one `PoolReading`: `pool` and `agent` as the pool names them, and an
   account and a state by the first check that holds (`placed`). A pool whose kind is not
   `PoolKind::SubscriptionWindow` has no account and is not asked, `not-a-subscription-pool`; else
   one whose agent is neither `claude-code` (`crate::agent::claude::ADAPTER_ID`) nor `codex`
   (`crate::agent::codex::ADAPTER_ID`) has no account and is not asked,
   `no-window-reader-for-agent`. Every other pool's account is `Account::Profile` when it names a
   `profile` and `Account::Default` when not. Under the container runner (`runner` is
   `RunnerKind::Container`) it is not asked, `runner-is-container`, profile or not, whatever the
   environment holds. Else a Codex pool is checked in this order: one that names a profile is not
   asked, `profile-not-supported-for-agent`, whatever the environment holds; else Codex's override
   makes it not asked, `override-variable-set`; else an inherited `CODEX_HOME` that is not absolute,
   an empty one included, makes it not asked, `profile-not-absolute`. A Claude Code pool: Claude
   Code's override makes it not asked, `override-variable-set`, profile or not. Then a profile is
   checked: `PathBuf::from` it is not absolute, `profile-not-absolute`; `std::fs::metadata` of it
   fails with `ErrorKind::NotFound`, `profile-missing`, or fails otherwise, `profile-unreadable`; it
   is not a directory, `profile-not-a-directory`. `metadata` follows a link, so a link to a
   directory passes. A pool with no profile whose inherited `CLAUDE_CONFIG_DIR` is not absolute, an
   empty one included, is not asked, `profile-not-absolute`.
4. A pool that passes is on an account, whose key is its agent and its directory: for a Claude Code
   pool, its profile's `PathBuf`, or for one with no profile, the inherited `CLAUDE_CONFIG_DIR`; for
   a Codex pool, the inherited `CODEX_HOME`; or none when there is neither, which is one account
   too. So the two agents never share an account: Claude Code's default account and Codex's are
   two. Directories are compared by their text as the CLI is given it (`OsStr` equality), and
   nothing is resolved: no path is canonicalised, no link followed and no `..` taken out. Each
   agent's first 16 distinct keys, in the order their first pool comes, are asked, each once; a
   pool on its agent's seventeenth or later is not asked, `too-many-accounts`. Codex has one
   account.
5. When some key is to be asked, `start` is called once, with the stripped environment, and what it
   returns is the runner for every key of either agent; when none is, `start` is never called and
   no runner is built. The command's `start` is `host_runner`:
   `HostRunner::new().with_environment(HostEnvironment::with_base(base, KeyCase::current()))`, a
   host runner whose children's environment it composes from the stripped snapshot, not from
   upstroke's own.
6. Each key is asked in turn (`ask`): every Claude Code key first, in the order the keys were made,
   then Codex's, whatever the pools' order. A key's ordinal is its index among its own agent's
   keys, from 0, so each agent numbers its own. `request_for` builds the request. For Claude Code
   the command is `crate::agent::bin::Invocation::named(crate::agent::claude::CLI)`, the program
   `claude`, with `claude::ARGUMENTS` as its arguments and `claude::REQUEST` written to its standard
   input; for Codex it is `crate::agent::bin::Invocation::named(crate::agent::codex::CLI)`, the
   program `codex`, with `codex::ARGUMENTS` and `codex::REQUEST`. The request is
   `crate::agent::probe_request` of the key's agent, `claude-code` or `codex`, that command, the
   ordinal, which with the agent gives each key's request its own invocation identity, and a
   timeout of 20 seconds; when the key has a directory, `with_credential_profile` adds it, and the
   host runner gives it to the CLI as `CLAUDE_CONFIG_DIR` or `CODEX_HOME`. If the command, the
   ordinal (`u32::try_from`) or the request cannot be made, the key is `cli-not-started` and the
   next key goes on. Else `run_blocking_with` runs the request: a Claude Code request with
   `RunnerCall::default()`, and a Codex request with
   `RunnerCall::default().holding_input_until(codex::MARKER)`, which holds its standard input open
   until a line of its output holds the marker (`docs/internals/tracker/windows/codex.md`). `now()`,
   called as soon as the run returns, is the key's `received`.
7. The key's state is the first of these that holds, and every pool on the key gets it. A runner's
   error whose fate is `ProcessFate::Unresolved` is the one failure, below; one whose fate is
   `NeverStarted` is `cli-not-started`, and `Gone` is `cli-output-lost`. Output that `timed_out` is
   `cli-timed-out`; output that is `output_limited`, or whose standard output is longer than
   `MAX_BODY_BYTES` (one MiB) in bytes, is `cli-output-too-large`; an exit `code` other than
   `Some(0)`, no code included, is `cli-failed` (`state_of`). Otherwise the key's agent's judge
   decides. For Claude Code, `claude::judge(&output.stdout, received)`: `PoolState::Read` with a
   `Reading` of `received` and the `Judged`'s `as_of`, `windows` and `model_windows`. For Codex,
   `codex::judge(&output.stdout, received)`: `PoolState::Read` with a `Reading` of `received`, no
   `as_of`, and the `Judged`'s `windows` and `model_windows`. Either way a refusal is
   `PoolState::Unavailable` with the judge's reason. One key's state never stops the next key's
   read, but for the one failure.
8. `read` returns `Ok` with the document: `asked_at` and every pool's reading, in the pools' order,
   whatever order the keys were asked in.

Nothing the CLI wrote to standard error, no error's text and nothing of its standard output but what
its judge keeps reaches the document.

The one failure ends the whole read. A runner's error whose fate is `Unresolved` says the runner
could not establish that the start's process group has ended. The host runner does not follow a
helper that leaves the group (`docs/internals/agent/proc.md`). `read` then returns at once, with no
document, and no later key is asked: `UpstrokeError::Refused` from `unresolved`, with this message,
`<cli>` being the CLI started, `Claude Code` or `Codex`, and `<name>` the name of the key's first
pool as the document prints it, its JSON string escaped above ASCII by `escape_above_ascii`:

```
the window reader started <cli> for pool <name> and could not establish that every process of that start has ended; one may still be running. No document was printed
```

`read_windows`, in `src/tracker.rs`, is the reader's entry. It loads the configuration with the
loader a fresh run uses (`crate::config::load`), not as the capacity report does: the report's
loader, when it would refuse the settings, reads them again keeping only `[capacity]` and
`[routing.strategy]` (with the pools file), which leaves `[runner]` out, and the runner decides
whether any pool is asked. It escapes each of the loader's warnings with `escape_warning`. When the
configuration cannot be loaded or is refused, it returns the loader's error alone: the warnings
gathered before the refusal are not given back (CW-05), a rule decided when the unknown-key warning
named the key whole, which it now does only up to 64 characters; the rule stands; it takes no
snapshot of the environment (it does not call `environment`) and builds no
runner; the loader may already have read `HOME`, to find the machine-level settings when `--pools`
is not given. Else it takes one snapshot of the environment, calling `environment` once, and calls
`read` with the configuration's pools, its runner's kind (`config.runner.kind`), the snapshot,
`KeyCase::current()`, `build` and the clock: `now`, or `crate::util::unix_seconds_now` when that is
`None`. It hands back `WindowsRead { document, warnings }`, and the error `read` returns carries the
same warnings. `upstroke capacity --windows` passes it `|| std::env::vars_os().collect()`,
`tracker::windows::host_runner` and `None`, and gives what it gets to `print_windows`.

The reader's limits:

- Claude Code and Codex only: a pool of another agent is listed, `no-window-reader-for-agent`, and
  not asked.
- Host runner only, for both: under the container runner no Claude Code or Codex subscription pool
  is asked (`runner-is-container`); asking inside the container is not built.
- The runner, for Codex as for Claude Code, is the one the files name now: a run's pre-flight checks
  are not made, beyond the profile's own (absolute, an existing directory); a resumed schema-4 run
  keeps the runner its log records; and `--pools` naming a file in another directory reads the
  machine-level settings beside that file.
- A directory is taken as it is written. A pool with no profile and no inherited directory is
  asked. Claude Code looks for its login under `HOME`; Codex looks for its login under
  `CODEX_HOME`, or under `HOME` when it is unset; and `HOME` is not checked: a relative `HOME` names
  one directory for the reader and another for a worker, which starts in its task's own directory
  (`PR477-RELATIVE-HOME-DEFAULT-LOGIN`). An absolute profile or inherited directory that reaches its
  directory through a link whose target depends on the process that follows it, such as one through
  the link Linux keeps to each process's own working directory, passes the checks, and the reader
  can find another login there than a worker does (`PR477-PROCESS-RELATIVE-PROFILE`).
- An `error:` line is not escaped as a warning is: it goes through `one_line` as every command's
  does, so a character above ASCII that is not a control character (Unicode's Cc), U+202E included,
  prints as it is; a refusal of settings is now such a line where the report's loader gave a warning
  when the settings it reads alone (`[routing.strategy]` and `[capacity]`, with the pools file) are
  accepted; when they are refused too, the report stops with the same line.
- `Reason` and the length of `Reason::ALL` are public and unreleased; a new reason changes both.
- Only each agent's three names stop a read, each only of its own agent's pools. Claude Code lists
  further variables as credentials or as choosing one, and others choose a provider (design 13
  names them); none of them stops a read, and under one a reading can be of another login than a
  worker's (`PR475-OVERRIDE-CHECK-NAMES-THREE`).
- A Codex worker's provider is not checked: a Codex home whose configuration selects a provider
  with its own key is read for its stored login, which that worker may not use; upstroke does not
  read Codex's configuration.
- Whether a Codex session hands any of the three to its children was not observed.
- The reader cannot tell whether its request reached the provider, only how old the answer says it
  is: its figures carry no time of their own.
- The answer is unique over the output the runner captured, for Codex as for Claude Code: the
  runner does not say whether the stream ended, and a process that outlives the CLI is cut off
  after the runner's grace.
- One line that is not a JSON object, a repeated name, or a number no float holds voids the read.
- `100.00000000000000001` reads as 100 for Claude Code. Codex requires a JSON integer from 0 to 100,
  so this value makes the window `unreadable` under [rule (e)](windows/codex.md).
- `limits` is not read.
- `ordinaryUsageAllowed` is not read.
- The 20 seconds is the runner's deadline, counted from just before the process is created (on
  Windows the time to place it in its job comes out of it). It is not a bound on the call: a CLI
  that ends just after the deadline, before the runner's next check, reads as ended and is judged,
  and preparing the pipes before the start and collecting the streams after it add time.
- When no line of a Codex request's output holds the marker, its input stays open until the app
  server ends or the 20 seconds pass, and an app server still running then reads `cli-timed-out`.
  Claude Code is asked first, so that wait ages no Claude Code answer at its receipt, where its
age is judged. At printing, the answer is older by the time elapsed since receipt, including time
spent in any later reader calls. A reset it gives may already have passed.
- The profile checks are checks, not guards: what a directory changed after them reads as is
  whatever the CLI then does.
- Accounts are told apart by the directory's text, so two spellings of one directory are asked
  twice. On macOS Claude Code names its keychain entry from that text (2.1.334, 2.1.335; not run
  here), so two spellings can hold two logins. Pre-flight compares paths
  (`src/engine/topology/preflight.rs:71-72`).
- At most 16 Claude Code accounts are asked; Codex has one account.
- A Claude Code account whose answer carries no `as_of` is `cli-answer-undated`; a Codex answer
  carries no time, and its reading's `as_of` is null.
- Claude Code's CLI, as on any start, rewrites its own settings file in the profile and keeps a
  backup, refreshes a model list, and writes a telemetry file when it cannot reach its provider; no
  credentials file was seen to change (2.1.334, 2026-12-02), and whether such a start renews a login
  was not observed (`design/13_design_capacity_engine.md`).
- Across one Codex start recorded here (codex-cli 0.172.0), with three other Codex app servers
  running on the box, files under its plugins cache were added and removed, and `logs_2.sqlite`
  and its companions, `models_cache.json` and `tmp/arg0-linux` changed; that the start made these
  changes is inferred, not shown. `auth.json` kept its size, modification time and mode; its
  content was not compared, and whether a start renews a login was not observed.
- Each agent's override and inherited directory, and the CLIs' environment, come from one snapshot.
  `HostRunner::new()` also reads the process environment itself, and that copy is replaced
  (`host.rs:172`).
