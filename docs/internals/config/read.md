# `src/config/read.rs`

Extended notes for [`src/config/read.rs`](../../../src/config/read.rs).

The code is the authority for what it does; this file is the whole of its prose, moved out of
the source verbatim. Each section is headed by the line of code the comment sat above, spelled
as it is in the source, so the heading is the grep string that finds the code.

## Module

Turning captured bytes into raw and typed shapes.

Every function here that reads a file's contents takes a [`FileSnapshot`]
and never a path. That is the whole of what makes a pre-lock validation
worth its ordering: the bytes that were validated and the bytes that are
parsed are the same object, so there is no second read for the file to
change between. A reader here that reached for the path instead would
reintroduce exactly the window the capture exists to close.

`parse_pool` is the exception to the shape and not to the rule: it takes a
`&Path` and never reads through it. The path is what it names in the error
it returns and in one diagnostic string, nothing more. A later change that
wants a file's contents here reaches for the snapshot, never for that path.

`[pools]` keeps the temperament the rest of the configuration surface has:
anything that would silently change what the estimator does is an error,
anything that only degrades what it can say is a warning that names the key.
Pool order is file order, and file order is preference — the span each entry
carries is what preserves it through a map.

**A configuration error never repeats the file's text.** Every refusal a
TOML parser or serde gives here, and every one `super::parse` and the parent
receive from a section's `try_into`, becomes words in one place,
[`toml_error_message`]: the line, the column and what is wrong, with any long
value the message quotes withheld.

## `#![forbid(`

**This child states its own lint level and inherits nothing.** A Rust lint
level is scoped by the module tree rather than by the file, so an out-of-line
child of `src/config.rs` inherits that file's inner
`#![allow(clippy::disallowed_methods)]` unless it says otherwise --
`PR6-LANEF-004`, and the mistake two W1 pull requests then made
independently (#100 and #102). Nothing here reaches a governed primitive, so
all three governed lints are DENIED and this module takes no
`effects/allowlist.toml` row: a row records an allowance, and this module
takes none.

The three are not equally load-bearing, and which is which is worth stating.
`src/config.rs` allows `clippy::disallowed_methods` and that lint alone, so
the first line below is the one that restores a level the parent removed
outright: without it, a denied method here raises no diagnostic at all. The
other two raise this module from clippy's default `warn` to `deny`, so a
denied type or macro fails here on its own rather than only under CI's
`-D warnings`. All three are written out because what decides the first one
is a property of the parent's attribute rather than of this file, and a
parent's attribute can widen without this file changing.

## `pub(super) fn read_repo_config(`

An absent, explicit `--config` path is an error ("file not found"); an absent,
discovered one is the normal fresh case and returns [`RawRepoConfig::default`]
silently — the same explicit/discovered asymmetry [`read_pools`] states below
for `--pools`. Once bytes exist, `toml::from_str` decides the rest, and what it
says reaches the operator through [`toml_error_message`] — its line, column and
message, never the file's text — with nothing added: whatever `RawRepoConfig`
accepts or refuses at the wire, this function's own contract is only the two
file-absence branches above. What the wire refuses includes a misspelled top-level section
name — `[budgts]`, `[interation]`, `[runer]` — which `RawRepoConfig` used to
deserialize into nothing with no warning (`SWEEP-CONFIG-PARSE-007`, guarded to
whichever of this file or `src/config.rs` swept first): the struct now denies
unknown fields, the refusal names the typo and the accepted eight sections, and
the regression through `load_captured`, on a capture built in memory, lives in
the parent's suite beside the struct.

## `pub(super) fn read_machine_settings(`

The machine-level settings file (§17), parsed twice from one captured text:
as [`RawRepoConfig`], which is what refuses an unknown section with the
line and column of the typo, and as a plain table, which is what
`layers::merge` lays the repository's file over. An absent file is `None`,
never an error: the machine level is optional. A refusal says the file is
the machine-level one, since an operator who is told only a path under their
home directory may not remember why a run in some repository read it; the
sentence that says so follows [`toml_error_message`]'s rendering, so the line
and column still lead.

## `pub(super) fn settings_table(`

The repository's settings file as a plain table, for the merge. An absent
file is an empty table, so a repository with no file of its own takes the
machine's settings whole.

## `pub(super) fn read_pools(`

Read `~/.upstroke/pools.toml` into typed pools (§17).

Temperament matches the rest of this file: anything that would silently
change what the estimator does is an error, and anything that only degrades
what it can say is a warning.

- unknown `kind` → **error**; it decides which estimator rule runs.
- unknown `sources` entry → **error**; dropping `signals` by typo would
  discard §13's ground truth while the file still claims to have it.
- `safety_margin` / `reserve` outside `0.0..=1.0` → **error**; both are
  fractions, and a "150% margin" has no reading that is merely degraded.
- `agent` with no adapter in this build → **warn**, pool kept and marked
  unusable. §17's own example ships `[pools.local] agent = "aider"`, so
  erroring would brick anyone who copied the documented file.
- unknown keys → **warn**, by name; a name past 64 characters as `<redacted: N characters>` (see `bounded_name`).

An **explicit** `--pools` path that does not exist is an error, the way an
explicit `--config` is in [`read_repo_config`]: a path someone typed and
that is not there is a typo, and answering it with "no pools connected —
run `upstroke connect`" sends them to regenerate a file that was never the
problem. A *discovered* one that is absent is the normal fresh case and
stays silent.

## `let mut entries: Vec<(String, toml::Spanned<toml::Value>)> =`

Back into the order they were written in — see [`RawPools`].

## `if name.trim().is_empty() {`

A pool's name is its identity everywhere downstream — it is what an
attempt is attributed to and what the ledger prints. A blank one is
indistinguishable from "no pool" by the time it reaches the engine
(`pool_option` maps `""` to `None`), so the attribution would vanish
while the pool still matched for routing. Same reasoning as the
non-empty `[[gates]]` `name`.

## `let shown = bounded_name(name);`

The pool's name as this function's own messages give it: whole up to 64
characters and past that `<redacted: N characters>`, as `bounded_name` gives
any key. A pool's name is a key of `[pools]`, and N counts its characters as
`toml` decoded it, so a quoted name is counted without its quotes and a
multi-byte character counts once. Every refusal and warning below names the
pool through this binding, as `[pools.…]`, and none through `name`.
`Pool.name` is `name` itself: the pool keeps its name whole, as the identity
the section above describes. The binding is made after `toml` has parsed the
file, so a refusal the parser writes comes first, under the bounds
`subject_refusal` and `duplicate_key_refusal` give it.

## `let usage = UsageSource::from_keys(`

The three usage keys (§17), validated by the one function `connect` also
carries them through, so a file `connect` wrote is a file this reads. A
refusal is prefixed with the pool's table and is otherwise
`UsageKeyDefect`'s own text, which never repeats a `usage_token_env` that is
not a variable's name.

A pool that names a provider has `provider-endpoint` among its sources
whether or not the file lists it. The provider key is the opt-in; requiring
the source to be listed as well would be two switches for one decision, and
`connect`, which writes `sources`, would then have to write one of them.

## `fn converts_exactly(units: i64) -> bool {`

An `as` narrowing needs a nearby invariant that proves the range (§5), and
this one is *checked* rather than assumed. TOML hands `monthly_allowance` the
whole `i64` range, and an `f64` carries 53 significant bits, so not every
integer survives the cast: written `9223372036854775807`, an operator would
have got `9223372036854775808` back — a ceiling nobody set. So the integer
branch refuses, by name, any integer the cast would change, and what survives
is the number that was written.

What decides it is the span between the highest and the lowest set bit of the
magnitude: an integer converts exactly when that span fits in the mantissa,
whatever its size. `2^53 + 1` needs 54 bits and is refused; `2^53 + 2` and
`10^16` (the older writer's integer spelling `design/17` names, which is
`2^16 × 152587890625`) fit and are accepted unchanged. An earlier version of
this check was a blanket ceiling at `2^53`, which refused those two; and the
version before that argued the range instead of enforcing it, reasoning that a
hand-typed spend ceiling is never that large — a claim about operators, not
about accepted input. Both were wrong on the input the parser actually takes.
The predicate is integer arithmetic only, so the proof of the cast does not
itself lean on a cast; the sign is refused just below, where `i64::MIN`, exact
though it is, fails the same check every negative value fails.

The finiteness and sign check below applies uniformly to both the integer
and float branches; for the integer branch it can only ever pass, since a
cast from a finite `i64` is never `NaN` or infinite, and it is written once
for both rather than duplicated per branch. The float branch takes no
exactness check: a `toml` float is already an `f64`, so there is no conversion
to lose anything, and `is_finite` is the whole of what it needs.
[`connect::render::toml_number`] writes an allowance back out as an integer
only below `2^53` and as a float otherwise; that is the writer's choice of
spelling and is unaffected by what the reader accepts.

## `pub(super) fn toml_error_message(error: &toml::de::Error, text: Option<&str>) -> String {`

**A configuration error never repeats the file's text.** This is the one
place a `toml::de::Error` becomes words: the repository file, the
machine-level file, [`settings_table`] and the pools file here, each pool's
body in [`parse_pool`], every section `super::parse` reads, and in the parent
`[routing.effort]`, the routing entries and the merged settings
`load_captured_with` interprets (`PR409-USAGE-TOKEN-TOML-ERROR-LEAK`). The
error's `Display` quotes the offending source line under a caret, so a
credential pasted unquoted — `usage_token_env = github_pat_…`, which is not
TOML — reached the terminal, and any log that captured it, whole.
`UsageSource::from_keys` refuses a credential-shaped `usage_token_env`
without repeating it, but it never ran: the file did not parse.

What it says instead is `line L, column C: <message>`. L and C are 1-based
and counted from the start of `error.span()` against the file's text, and
`<message>` is `error.message()`, the parser's or serde's statement of what is
wrong, which never holds the source line. An error with no span, or with no
text to place it against, is the message alone. Every `try_into` of an
already-parsed `toml::Value` or table is that case, since the value has
dropped its spans; those callers pass `None`, because there is no file text
where they stand to pass. The key path `Display` adds to such an error
(``in `reserve` ``) is not carried either, because `toml` gives it only
through `Display`. The caller names the section, and within it the type the
message expected is what points at the key: a type error in `[pools.p]` reads
`invalid type: string "…", expected f64`, without saying that the key was
`reserve`.

The message is not the file's text, but it can quote a value from it: serde
names a string it could not use (`invalid type: string "…", expected f64`), a
variant it does not know and the key it refused, and the parser names a
repeated or dotted key and the table it is in. So it goes through [`redacted`]
before anything else sees it, with the file's text and the error's start when
the caller has both, since a repeated key is matched against the file there.

## `fn position(text: &str, offset: usize) -> (usize, usize) {`

The line and column of a byte offset, both 1-based: lines counted by `\n`,
columns by characters, so a multi-byte character before the error moves the
column by one. It walks the characters before the offset rather than slicing
at it, so no offset can panic: one past the end is the position after the
last character, and one inside a character counts that character as before
it. The parser's spans start on a character, so the second never happens on
an error it produced.

## `const LONGEST_QUOTED_VALUE: usize = 16;`

The operator's rule for what a message may quote, ruled on
`PR409-USAGE-TOKEN-TOML-ERROR-LEAK`: any run between double quotes, single
quotes or backticks that is longer than 16 characters is replaced by
`<redacted: N characters>`, N its character count, and the delimiters stay.
A short run is kept, so the message still says what is wrong: a type, a
short value, the parser's own `` `"` `` and `` `'` ``.

The rule is by length, not by shape. Nothing here asks whether a run looks
like a credential: `looks_like_a_credential` in `src/capacity.rs` stays
private to the usage keys, and a value that has to look like a token to be
withheld is a value a token of a new shape walks past.

## `const LONGEST_QUOTED_NAME: usize = 64;`

The bound for a name. A key or schema name is exempt from the 16-character
rule, because 16 also caught serde's name for a misspelled key:
`wait_on_block_sec` is 17 characters, and
`an_unknown_interaction_key_is_refused_and_named` in `super::parse` requires
the refusal to name it. So a name where [`slot`], [`subject_refusal`] or
[`duplicate_key_refusal`] recognises one stays whole up to 64 characters and
past that is redacted as a value is, because a credential pasted as a key —
`github_pat_…` is a valid bare key — must not be echoed either. 64 is well
above every name the schema has (the longest, `frontier_escalation_over_usd`,
is 28) and below a fine-grained GitHub token (93). A shorter secret written as
a key, such as a 40-character classic token, is repeated: that is the cost of
naming every key, and the ruling accepted it for keys only.

## `const NAME_FOLLOWS: [&str; 2] = ["missing field ", "duplicate field "];`

The leads after which a backtick run names a key in a message that
[`subject_refusal`] and [`duplicate_key_refusal`] do not read: serde's
`missing field` and `duplicate field`, each naming one field of the schema.
These two and no others; a run after any other lead is measured as a value. An
unknown field, an unknown variant, a dotted key and a repeated key are read
whole by those two functions instead, because a name there can hold a backtick
and only they know where it ends.

## `fn redacted(message: &str, at: Option<(&str, usize)>) -> String {`

What a message from the parser or serde becomes before the loader shows it.
[`subject_refusal`] reads it if it is one of the shapes that name a subject;
otherwise [`duplicate_key_refusal`] reads it if it reports a repeated key,
given `at`, the file's text and the error's start, when the caller has both;
otherwise [`redact_quoted`] measures each quoted run. The first two take
different leads, so no message is read by both, and each of the three holds a
name to the same bounds.

## `fn subject_refusal(message: &str) -> Option<String> {`

The messages that name one subject and end in words serde or the parser
writes: ``unknown field `S`, expected …`` and ``unknown field `S`, there are
no fields``, the same two for an unknown variant (`serde_core` 1.0.229,
`de/mod.rs:255-278`), and ``dotted key `S` attempted to extend non-table type
(T)`` (`toml_edit` 0.22.27, `parser/error.rs:75-81`), which may also follow
the parser's `invalid table header` line. It returns the message with the
subject measured, or `None` for any other message.

The subject is everything between the lead and the tail, so a backtick inside
it does not end it. The tail is `` `, there are no fields `` or `` `, there
are no variants `` when the message ends with exactly that; otherwise it
starts at the last `` `, expected `` (for a dotted key, the last `` `
attempted to extend non-table type ( ``) and runs to the end; failing those,
it is a closing backtick, and failing that, nothing. It is the last because a
subject can hold those words and what follows the true tail cannot: serde
lists the names the schema accepts, which are identifiers, and the parser
names one of TOML's value types.

A field, or a dotted key's path, is held to `LONGEST_QUOTED_NAME`; an unknown
variant to `LONGEST_QUOTED_VALUE`, since a variant is a value the operator
wrote. The lead and the tail are kept as written.

## `fn duplicate_key_refusal(message: &str, at: Option<(&str, usize)>) -> Option<String> {`

A repeated key, in the parser's three forms (`toml_edit` 0.22.27,
`parser/error.rs:63-74`): ``duplicate key `K` in document root``, ``duplicate
key `K` in table `P` `` and ``duplicate key `K` ``, the last where the parser
names no table. Each may follow the parser's `invalid table header` line,
which means the repeated thing is a table's header. It returns the message
with the names measured, or `None` for any other message.

The key is held to `LONGEST_QUOTED_NAME`. After `invalid table header` it is
the name of a table, held to `LONGEST_QUOTED_VALUE` as a table's path is, and
counted as the message shows it: the parser writes a header's key as it would
spell it in a file, quotes included (`parser/error.rs:22-43`), so a quoted
name counts its quotes.

In the document root the key is the whole run up to the exact `` ` in document
root `` ending, and no file is read. Otherwise [`duplicate_key_reading`] says
where the key ends and the path begins, and the key, under its bound, and the
path, under `LONGEST_QUOTED_VALUE`, are measured apart. With no reading the
whole run is `<redacted: N characters>`, N its character count, and none of
its text is shown.

## `fn duplicate_key_reading<'a>(`

Where the run of a repeated key ends: the key and the table's path, or the key
alone. The message cannot say, since a key or a path may hold a backtick and
the words `` ` in table ` ``, so the file is asked, at the error's start:

- A run with no backtick is the key. A message that names a table always holds
  one, so this is a form with no table.
- Otherwise there must be file text; without it there is no reading.
- A repeated header: the error starts at its `[` (`parser/table.rs:86`).
  [`spelled_keys`] reads the header's line alone, and the path is every key
  but the last, joined by dots as the parser joins them. The key is the run
  less `` ` in table ` `` and that path, and the reading holds only if the
  key, written as a key, spells that last key and nothing else.
- A key inside an inline table: the error starts just after the table's `{`
  whichever key is repeated (`parser/inline_table.rs:24`), and the parser
  names no table there, so the run is the key.
- A key and value: [`key_at`] gives the keys spelled where the error starts
  (`parser/document.rs:94`). The run is split when it begins with the last of
  them and `` ` in table ` ``, the rest being the path, and it is the key
  whole when it equals one of them, as where the parser names no table.
  Exactly one of the two must hold.

Anything else is no reading.

## `const LONGEST_KEY_SPELLING: usize = 1024;`

How far along its line [`key_at`] looks for the `=` that ends a key: at most
1,024 bytes from the error's start. A key whose `=` lies further is not read,
and a run that needed it is withheld. It bounds the reading of a repeated key:
[`key_line`] hands on at most the line's first 1,025 bytes, so neither the
search for the line's end nor the search for an `=` reads further however
long the line is, and at most the `=` signs in that stretch are tried, each
one parse of the text before it and `= 0`.

## `fn spelled_keys(written: &str, assigned: bool) -> Option<Vec<String>> {`

The keys a spelling names, read by the parser itself, so quotes, escapes and
dots mean what they mean in a file. `written` is parsed as a document that
must hold one key at each level, down a chain of tables, and the keys are
returned in order. A key and value (`assigned`) must end at the integer 0 its
caller wrote; a header must end at a table or an array of tables. Anything
else is `None`: no key or two keys at one level, any other value, text that
does not parse.

The check of the last value keeps one key from reading as another.
`toml::Value` takes a table whose first key is `$__toml_private_datetime` as a
datetime (`toml` 0.8.23, `src/value.rs:488-493`), so a spelling with that key
below its first component either does not read or reads as a date where a key
was. A date is neither 0 nor a table, so it is no spelling: a key, or a
header's path, holding that key below its first component is not read, and a
run that needed it is withheld.

## `fn key_at(text: &str, start: usize) -> Option<Vec<String>> {`

The keys of the key and value that starts at `start`. It takes the line from
there as [`key_line`] gives it and, for each `=` at most
`LONGEST_KEY_SPELLING` bytes along it in order, gives the text before it with
`= 0` after it to [`spelled_keys`]; the first that spells a key is the answer.
An `=` inside a quoted key leaves `= 0` inside an open string, which does not
parse, so the first `=` that parses is the assignment's.

## `fn key_line(text: &str, start: usize) -> Option<&str> {`

The line from `start`, cut to its first 1,025 bytes: an `=` at most
`LONGEST_KEY_SPELLING` bytes along lies within them, so [`key_at`] loses
nothing and no search reads past them. Where the cut would fall inside a
character it moves back to that character's start, at most three bytes, and
since an `=` is one byte no `=` within the bound is dropped. To see that the
cut falls at a character's start, `get` looks at the byte just past it, so at
most 1,026 bytes are looked at. The line is cut before its end is found. A line
ends at `\n` or `\r\n`, so a file with Windows line endings reads the same, but
where the cut falls between a `\r` and its `\n` the line keeps the `\r`: it is
the last of the 1,025 bytes, after every `=` within the bound, so no answer
changes. There is no line where `start` lies past the text's end or inside a
character, or nothing follows it.

## `fn redact_quoted(message: &str) -> String {`

One pass over each message that [`subject_refusal`] and
[`duplicate_key_refusal`] do not read. A quote opens a run that the same
character closes, and the other two quote characters inside it are text: the
parser's ``expected `"`, `'` `` keeps its `"` and `'`, and winnow's ``'`'``,
its spelling of an expected backtick, is a one-character run. Inside double
quotes a backslash carries the next character with it. serde writes a string
value with Rust's debug escaping, so a value that holds `"` shows it as `\"`,
and ending the run there would let the rest of the value out unquoted. A quote
that is never closed runs to the end of the message and is measured like any
other run; neither the parser nor serde writes one, and a run is not let
through for want of its closing quote. N counts what the message shows between
the delimiters, escapes included. Each run is measured by [`bounded`] under
the bound [`slot`] gives it.

## `fn slot(quote: char, plain: &str) -> usize {`

The longest a run may be where it stands. Only a backtick run can be a name:
serde and the parser quote names in backticks, and serde quotes a string value
in double quotes. A backtick run straight after a lead in [`NAME_FOLLOWS`] is
held to `LONGEST_QUOTED_NAME`, and every other run to `LONGEST_QUOTED_VALUE`.
So a run after an `expected` in a message the two readers do not take, such as
the parser's ``expected `.`, `]` ``, is measured as a value.

## `fn bounded(run: &str, longest: usize) -> String {`

A run whole when it is at most `longest` characters, and past that `<redacted:
N characters>`, N its character count. It counts characters, not bytes, so a
name in a script of multi-byte characters is held to the same bound as an
ASCII one.

## `pub(super) fn bounded_name(name: &str) -> String {`

The same bound for a key the loader names itself rather than through `toml`'s
message. A key is returned whole up to `LONGEST_QUOTED_NAME` characters and
past that as `<redacted: N characters>`, N its character count, the form
`redact_quoted` gives. Every message that names an unknown key takes the key
through it: the warning for an unknown key in a pool, the refusals of an
unknown key in `[runner]`, `[capacity]`, `[[gates]]` and `[engine]` in
`super::parse`, and the warning for an unknown `[routing]` kind in `super`. The
note naming the settings a machine-level file supplies (`super::layers`) takes
each path through it in two pieces: the section, and the keys after the
section joined by dots.
The refusal of a `[runner.credential_volumes]` entry names its agent id
through it as well. A refusal that `toml` or serde writes does not pass
through it: `subject_refusal` and `duplicate_key_refusal` measure the names in
the shapes they know under the same bounds, and `redact_quoted` measures the
quoted runs of every other message. A dotted spelling is several keys, and the
note measures the ones after the section joined, dots counted: past 64
characters it shows the section and `<redacted: N characters>`, N that joined
count, so keys that each fit the bound cannot spell a longer string between
them. A value, and a gate's name, are not keys this names. A pool's name is
a key of `[pools]`, and every message `parse_pool` writes names its pool
through this.

## `fn absent(tag: &str, required: bool) -> FileSnapshot {`

The absent-file tests need a snapshot whose capture found no file, and they
build one directly rather than pointing `snapshot_file` at a path that is
supposed not to exist. A path is only as absent as the filesystem says it is
at the moment of the read: a fixed name can be satisfied by a leftover, and a
per-process name can be satisfied by a leftover from an earlier process that
was issued the same id. `FileSnapshot`'s fields are private to `src/config.rs`
and visible here because this module is its child, and `Ok(None)` is exactly
what `snapshot_file` records for a file that is not there, so the fixture is
the captured state itself with no filesystem in the oracle. Reaching for `fs`
to manage a real directory would put a governed primitive in a module that
denies all three and takes no `effects/allowlist.toml` row.

## `fn holding(name: &str, text: &str) -> FileSnapshot {`

A snapshot that captured `text`, built directly for the reason [`absent`] is:
what is under test is a refusal of bytes, and `Ok(Some(bytes))` is what
`snapshot_file` records for a file it read.

## `fn refusal_of_pools_file(text: &str) -> String {`

The message of the refusal the pools file gets for `text`, for the rows that
compare a whole refusal: [`read_pools`] on a snapshot [`holding`] it, with
every agent taken to have an adapter. It panics unless the read is refused
with a configuration error, and neither panic holds the message.

## `fn an_integer_allowance_that_converts_exactly_is_accepted_unchanged() {`

The expected values are written out as float literals rather than spelled
`written as f64`, which is the very cast under test: the expected value has to
come from outside the code being proved. The refusal test's `i64::MAX` case is
the value that motivated the check — it casts to `9223372036854775808.0`, one
more than it is, and accepting it would silently store an allowance the
operator did not write.

## `fn unquoted_pasted_token_is_not_echoed_by_configuration_error() {`

The witness of `PR409-USAGE-TOKEN-TOML-ERROR-LEAK`, ported: a 93-character
`github_pat_` token pasted unquoted into the pools file and into the
repository file, each loaded through `load_captured` from a capture built in
memory, the path `config::load` takes once its capture exists. Neither
refusal may contain the token, and each must still name its file, the line
and column of the value, and what is wrong. The assertions compare and never
print: no failure message carries the refusal, because a refusal that repeats
the token is the very failure being caught. The type-error and long-key tests
below hold to the same rule wherever a token is involved.

## `fn a_quoted_run_is_measured_by_where_it_stands() {`

The generic pass alone, over messages written out: shapes that
[`subject_refusal`] and [`duplicate_key_refusal`] do not read, and two that
pin a rule — a backtick run after an `expected` is measured as a value, and a
quote that is never closed runs to the end of the message.
