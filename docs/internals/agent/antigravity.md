# `src/agent/antigravity.rs`

Extended notes for [`src/agent/antigravity.rs`](../../../src/agent/antigravity.rs).

[Source on GitHub](https://github.com/sourcemaps/upstroke/blob/master/src/agent/antigravity.rs).

The code defines current behavior. These notes preserve contracts and implementation
history. Search each backticked heading fragment separately in the source.

## Module

Antigravity CLI (`agy`) adapter for Gemini models (DESIGN.md §16). What these notes say the CLI
does was measured on `agy 1.5.30` on Linux in December 2026.

**The prompt goes on stdin, and there is no `--print` or `-p`.** Those flags take the prompt as
their value: `--print` placed before `--output-format` took that flag for the prompt and exited 2.
With neither, `--output-format stream-json --input-format text --disable-slash-commands` reads the
whole prompt from stdin, a leading `-` or `/` included, on a fresh and on a resumed conversation.
`build` leaves the command's stdin empty; the payload is the trait's default `stdin_payload`.

The permissions are one inline `--settings` object, so this module writes no file and can `forbid`
the three governed lints. `discover` starts no process: `agy models` fetches its list over the
network, so the auth state stays `Unknown` and no model is listed.

## `const REQUIRED_FLAGS: [&str; 7] = [`

Every flag `build_args` adds of its own. One that a release dropped refuses the run at pre-flight,
rather than failing attempts once the run is spending (§19).

A flag counts only where the help declares it: a line at the option column that has it as its first
word. The option column is the smallest indentation of the lines that start with `-`; `agy 1.5.30`
prints every option two spaces in, each on its own line. A mention in another option's description
does not count, not even one that wrapping puts at the start of a line: a release that renames a
flag can still name the old one there.

## `const REQUIRED_VALUES: [(&str, &str); 2] = [`

The option values those flags must still offer: a flag that is declared without the value this
adapter passes breaks an attempt just as a missing flag does. `--effort` is checked the same way
against every level of the shared enum. The shared `super::missing_effort_levels` is not used for
that: it starts at the first line that mentions `--effort`, which can be an earlier option's
description, and would take levels listed there for the option's own. The list in the help is the
CLI's, not a model's: `resolve_effort` holds what each model takes.

## `const MAX_INLINE_SETTINGS_BYTES: usize = 16_384;`

The longest settings text this adapter passes, in UTF-8 bytes. The text is one argument, and it
grows with the gate commands. Windows limits a whole command line to 32,767 UTF-16 units, and Linux
one argument to 128 KiB, so without a bound a long list of gates could keep an attempt's process
from starting. A longer text is `Refused` when the command is built, and the message gives its
length and the bound, which is the same on every system.

This bound alone does not keep the command line within the Windows limit. It is about half of that
limit, but the other arguments share the line, and quoting can double the text: a gate command that
is mostly `"` can give settings of 16,383 bytes and a line that is too long. So `build_args` also
measures the whole line (`MAX_WINDOWS_COMMAND_LINE_UTF16`).

## `const MAX_WINDOWS_COMMAND_LINE_UTF16: usize = 32_767;`

The longest command line this adapter builds, in UTF-16 code units with the NUL that ends it: the
limit `CreateProcessW` sets. `build_args` measures the line last, once the settings, the session and
the extra arguments are in it, and a longer one is `Refused` with its length and the limit. The
bound is the same on every system.

`windows_command_line_utf16_units` counts `agy` and its arguments as Windows quoting writes them, so
that `CommandLineToArgvW` reads the same arguments back. One space separates two words. A `"` is
written with a backslash before it, and a run of backslashes just before a `"` is doubled. An
argument that is empty or holds a space or a tab is put in quotes, and a run of backslashes at its
end is doubled. Other backslashes stay single. Every other character counts as the UTF-16 units it
takes: two for one outside the Basic Multilingual Plane, such as most emoji, and one for the rest.

The program is counted as `agy`, the name the command carries, and nothing a runner adds is counted.
The host runner starts the file that name resolves to, by its path, so the line Windows gets is
longer, and one just under the bound can still be too long. Neither bound allows for `cmd.exe`,
which takes about 8 KB (DESIGN.md §16), should the CLI be a `.cmd` file.

## `mod probe_ordinal {`

Which pre-flight process each identity is, named rather than counted, for the reason
[`super::probe_request`] gives: `VERSION` is 0 and `HELP` is 1, and no other process is started.
Copilot's adapter also keeps a `#[cfg(test)]` table of its ordinals here. This one has nothing
test-only above `mod tests`: `every_early_stop_is_at_a_module` lists the files whose first
`#[cfg(test)]` is on something other than a module, and this file stays off that list. So
`the_version_and_help_probes_carry_distinct_identities_in_order` compares the two constants itself.

## `fn checked_help(program: &str, help: &ProcessOutput) -> Result<String, UpstrokeError> {`

`agy --help` exits 0 with all of its usage text on stderr and 0 bytes on stdout. So stdout is read
when it holds text and stderr when stdout is blank, and both blank is a refusal. A help call that
hit the output limit, timed out or exited non-zero is refused before either is read.

## `fn option_advertises(help: &str, flag: &str, value: &str) -> bool {`

Looks for a value only in the block that declares the option: the line at the option column whose
first word is the flag, and the more deeply indented lines under it, up to one that starts with
`-`. The `--input-format` entry says it "requires --output-format stream-json", so a search of the
whole help would still find `stream-json` after `--output-format` itself had lost it. The column is
taken from all options and not from the lines that start with this flag, because after a rename
such a reference, wrapped onto a line of its own, can be the only one left.

`names_value` splits a line into words of ASCII letters, digits, `-` and `_`, and the value must be
one whole word. The underscore is part of a word so that help which lists only a renamed value, such
as `stream-json_v2`, does not count as offering `stream-json`.

## `fn resolve_effort(model: &str, effort: Option<Effort>) -> Result<Option<Effort>, UpstrokeError> {`

Refuses, before the attempt's process starts, an effort the model would reject. `agy --help` offers
one list of levels for every model, but the CLI exits 1 for `max` on `gemini-4-neon` and
`gemini-4-hydrogen`, and for `xhigh` and `max` on `gemini-4-carbon`. The refusal names the levels
the model has and sends the operator to `[routing.effort]` or `[[pins]]` to set one. It adds that
`[routing.effort]` wins when both set an effort, because a pin that names a supported level changes
nothing while `[routing.effort]` asks for another. Nothing is lowered in silence, so the effort a
run records for these models is the one it used.

`validate_effort` is this check without the resolved level. It is reached from
`validate::analyze_captured` for worker rungs, `review::plan_for` for reviewers, and `build_args`
for each command. The first two run in `upstroke validate` and in a fresh run, before any lease,
worktree, event or worker. `build_args` covers what they do not see: a schema-4 resume, which uses
the bindings the run recorded without checking them again, and an agent a person names for a merge
repair. Only in those cases may earlier attempts of the same run already have spent.

A name with the effort in it, such as `gemini-4-neon-high`, fixes that effort, and the CLI exits 1
when `--effort` disagrees. Such a pin is refused if the profile asks for another level, or if the
model lacks the pinned one, and the message recommends the unsuffixed base model. When the profile
asks for the same level or for none, the pin goes through without `--effort`.

A model this table does not know is passed on with `--effort` as given, and the CLI decides.

## `struct SessionSettings {`

The permission surface of one attempt (§20), passed inline and never saved by the CLI.
`toolPermission` is `request-review` in both modes; with nobody to ask, the CLI denies what it
would have asked about.

- `ReadOnly` denies `write_file(*)` and `command(*)`. Such rules stopped writes inside and outside
  the working directory and every command, while reading files still worked.
- `Edit` allows `command(<gate>)` for each gate command, and denies `command(curl)` and
  `command(wget)`. File edits need no rule. A command with no allow rule is denied anyway; the two
  deny rules name the network tools outright.

**Some gate commands are refused.** For an edit profile, a gate command that is blank or holds `*`,
`)`, a carriage return or a line feed gives `Refused`, naming it, when the attempt's command is
built. Such a text would change what `command(<gate>)` allows: a gate `*` would give `command(*)`,
which matches every command, a `)` or a line break could end the rule early, and a blank gate names
no command. So a gate command with a `*` glob cannot be used with this agent, though a script that
holds the glob can. A read-only profile writes no gate rule, so its gate commands are not checked.

This adapter never adds `--dangerously-skip-permissions`, `--mode plan` or `--mode auto`. The first
overrides `--settings`. Plan mode has no effect beside `--disable-slash-commands`: writes and
commands both ran. Auto mode fell back to the default mode on a host that restricts user
namespaces.

**Some extra arguments are refused too.** An entry of a profile's `extra_args` that names a flag in
`OWNED_FLAGS` gives `Refused`: the flags for permissions, mode, sandbox, model, effort, formats,
session and prompt, in their long and short names. The CLI reads one dash and two as the same flag,
and takes a value after `=`, so all of those forms are refused, and the message names the flag
without its value. Every other argument is passed on unchecked, though it counts toward the length
of the command line (`MAX_WINDOWS_COMMAND_LINE_UTF16`).

## What these settings do not do

- **Stop web searches.** The built-in `search_web` tool ran under `request-review`, and ran again
  with a `search_web(*)` deny rule. This adapter therefore writes no rule for it; assume that a run
  in either mode can send a query out.
- **Keep `Edit` writes in the working directory.** A write to an absolute path outside it
  succeeded. Confining an implementer is left to a boundary outside the CLI, such as the container
  runner.
- **Report every blocked action.** An action that an explicit deny rule stopped was missing from
  `denied_actions`, and the run still ended `SUCCESS`. So a reviewer that tries to write is
  stopped, but its attempt is not failed for trying.
- **Leave an audit file.** The other adapters write `settings/<task>-<attempt>.json` (§15). This
  one inherits the default `materialize_permissions`, which writes nothing and returns `None`.
  Writing the file through a `RunDir` funnel is deferred to a follow-up, which keeps this module
  under `#![forbid(` and out of `effects/allowlist.toml` and `CLASSIFIED_MODULES`.

## `enum Conversation {`

The session a later attempt may resume, read from the `conversation_id` of the `init` and `result`
events. A blank id is ignored: when the CLI refuses a call before its conversation starts (an
unknown model, or an effort the model lacks), the error result carries an empty one. The one error
measured after `init` kept its id. Two different ids are a conflict, and a conflict gives
`session_id: None`: a fresh start is safer than resuming a conversation that may be another one.

## `fn parse_output(out: &ProcessOutput) -> Outcome {`

Stdout is NDJSON: `init`, then `step_update` events, then a terminal `result`. The output limit
and the timeout are answered first, whatever the stream says. The CLI reports tokens and no price,
so `cost_usd` is `None`. On a resumed conversation its `usage` and `num_turns` were found to cover
the earlier turns too, and they are recorded as reported.

**An event that cannot be read fails the attempt.** That is a line that starts with `{` and is not a
JSON object, or a `result` event whose payload is not a JSON object (an absent or null one, or an
array) or has a malformed value in a field this adapter reads. It may be all that is left of a
denial or an error, so skipping it could let a success elsewhere in the stream answer for the run. A
line that does not start with `{` is diagnostic text and is skipped, and so is an object with no
`event`.

**The payload's fields are read one by one.** A null field counts as absent. A malformed one, such
as a number where text belongs or a negative count, is dropped and marks the stream unreadable, but
the others are still read. So a malformed `usage` or `num_turns` fails the attempt without hiding a
denied action, or an `error` that reports a quota limit. A `usage` with one malformed count is
dropped whole. An entry of `denied_actions` that cannot be read is still a denial: it is named by
the part that could be read, or as `an unnamed action`.

**An event after the last `result` fails the attempt.** Any event but a `result`, whatever its name,
means that a turn went on or another one began, and only a later `result` ends it. Without one, an
attempt that would otherwise be `Completed` fails with
``missing terminal result event in `agy` output``, so a turn that did not finish never answers with
the verdict of the one before it.

**Every `result` counts.** No measured run was seen to print more than one. If a run does, a success
in one does not undo a denial or an error in another, so all of them are kept and the attempt is
`Completed` only if each is a clean success. The response and the usage come from the last one whose
payload is an object.

## `fn classify(out: &ProcessOutput, stream: &Stream) -> (OutcomeStatus, Option<String>) {`

The first of these that holds is the answer: a denied action in any result, a non-zero exit, an
unreadable stream, a missing terminal `result` (there is none, or another event follows the last
one), a result that failed, and then `Completed`. A result has failed when its status is not
`SUCCESS`, or when it carries an `error` beside `SUCCESS`.

**A denied action fails the attempt.** When the CLI denies an action for want of approval it still
exits 0 with `status: "SUCCESS"`, and lists the action in `result.denied_actions`. That is
`AgentError`, naming the actions, and never `Completed`. It is looked for first, so a non-zero exit,
a malformed field or a quota error in the same run neither hides the denial nor marks the pool as
exhausted.

**A failure never carries the response, and its detail starts with the adapter's own words.**
`run_review` looks for a verdict in `detail` before it looks at the status, and it accepts a text
that is exactly one fenced JSON block. A failed reviewer whose response, `error` or stderr is such a
block would otherwise have judged the change. So `result.response` reaches `Outcome.detail` only
with `Completed`. A denial names its actions. Any other failure gives a sentence such as
`agy exited with Some(1)`, and any text from the CLI follows it on the same line: the first `error`
that is not blank, or else the last 2000 bytes of stderr. With neither, the sentence stands alone.

## `fn is_rate_limited(text: &str) -> bool {`

`looks_rate_limited`, plus `resource_exhausted`, the status name Google's APIs give an exhausted
quota. The name counts in any letter case, but only as a whole identifier: an ASCII letter or digit,
or a `_`, on either side makes it another name. So `"code": "RESOURCE_EXHAUSTED"` is a limit, and
`resource_exhausted_retry`, `my_resource_exhausted` and `resource_exhausted2` are not. Nor are the
same words with a space, because a local failure can use them, as in
`local file handle resource exhausted`. No limit was reached while measuring, so the added name is
expected wording, not observed.

It is asked about every result's `error` and about stderr, but only when the attempt failed, so a
successful task about rate limits does not read as an exhausted pool. A denial is never read as one.

`looks_rate_limited` is shared by every adapter and still matches a bare `429` anywhere in a
failure's text. So `authentication failed (request 14290)` reads as a rate limit as well.

No reset time is read: only Claude Code's messages have a reader for one, so a limited attempt is
deferred without a known reset.

## Credentials and runner scope

**Host runs use the ambient `HOME`.** The CLI looks for its sign-in in the system keyring first
and falls back to a file under `$HOME/.gemini/antigravity-cli`, and it has no variable of its own
for that directory, so `credential_location` gives `None` for this agent. The measured host had no
keyring service, so there another account meant starting upstroke with another `HOME`. A host with
a working keyring was not measured, and another `HOME` may not change the account there. On Unix,
another `HOME` also moves `util::user_upstroke_dir`: the default pools file, the machine's
`upstroke.toml` beside it and the default private root. Pooling accounts this way needs those paths
given explicitly. `connect` and `capacity` take `--pools`, and `--config` names the repository's
configuration, but `upstroke run` and `upstroke resume` have no flag for the pools file or the
private root; only `pools_path` and `private_root` in `RunOptions` and `ResumeOptions` set those.

A pool's `profile` does not help: pre-flight refuses one for any agent but Claude Code.

**The host runner is not an isolation boundary.** `HOST-ROLES-GET-EVERY-AMBIENT-CREDENTIAL` is an
open finding: every role of a host run inherits the credential values the operator exported. `HOME`
goes to every role as well, so a gate can read `.gemini` too.

**Containers are not signed in by a credential volume alone.** `.gemini` is in
`DEFAULT_CREDENTIAL_HOMES`, so a configured mount that would expose the host's copy is refused. A
credential volume for `antigravity` is mounted at `/upstroke/credentials/antigravity`, but the
runner sets no variable that points the CLI there. Unless the image itself maps `$HOME/.gemini` to
that path, this is unsupported.
