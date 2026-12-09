# `src/capacity/protocol.rs`

Extended notes for [`src/capacity/protocol.rs`](../../../src/capacity/protocol.rs).

[Source on GitHub](https://github.com/sourcemaps/upstroke/blob/master/src/capacity/protocol.rs).

The code defines current behavior. These notes preserve contracts and implementation
history. Search each backticked heading fragment separately in the source.

## Module

This module holds the capacity handler's protocol (DESIGN.md §27): its value
kinds, its messages, their writer and their reader, as pure functions over one
line of text.

These are the protocol's wire types, and nothing calls them yet. The handler
(§13), its command `upstroke capacity serve` (§18) and Upstroke's own client of
it are not built, and no run asks for capacity. Every function here takes
values, or one line, and gives back a value: the module opens no file, socket or
process, reads no clock and no environment variable, and keeps no state from one
call to the next.

§27 is the design, and these notes do not restate it: they say how the code
meets it, and why it is built as it is.

Its public items, in source order:

- six constants, `VERSION` and the five bounds `MAX_LINE_BYTES`,
  `MAX_TOKEN_BYTES`, `MAX_NAME_TEXT_BYTES`, `MAX_PROFILE_BYTES` and
  `MAX_USD_MICROS`;
- five value kinds, `Token`, `Name`, `Profile`, `UsdMicros` and `Time`;
- the messages: `Request`; `Grant` (with its `Binding`), `Wait` and `Deny`,
  the answers to a request, gathered in `Answer`; `Close` (with its `Outcome`);
  and `Closed` and `CloseDeny`, the answers to a close, gathered in
  `CloseAnswer`;
- `render` on `Request`, `Answer`, `Close` and `CloseAnswer`, which writes a
  message's line;
- four readers, `parse_request`, `parse_answer`, `parse_close` and
  `parse_close_answer`, one for each kind of line an exchange sends;
- `Refusal`, what a reader answers for a line it does not read, and
  `Refusal::reason`, its code as a reason token.

Everything else is private: the last second a `Time` may hold (`LAST_SECOND`),
a name's two forms (`NameForm`), the writer (`Line`, `push_string`,
`deny_line`), and the readers' steps, their one-member reads (`read_member`,
its visitor `Member`, and `Word`, which reads a name or a type) and the raw
structs they read into.

### Limits

Every bound of version 1:

- a line: at most 1,048,576 bytes (`MAX_LINE_BYTES`), its LF not counted;
- the version: a whole number from 0 to 4,294,967,295 (a `u32`); the writer
  writes only `VERSION`, 1, and a reader refuses any other;
- a token: 1 to 128 bytes (`MAX_TOKEN_BYTES`);
- a name's text: at most 1,024 bytes of UTF-8 (`MAX_NAME_TEXT_BYTES`); past
  that, the name is sent as its SHA-256;
- a profile: 1 to 98,301 bytes (`MAX_PROFILE_BYTES`);
- dollars: 0 to 10^12 millionths (`MAX_USD_MICROS`), that is $0 to $1,000,000;
- a time: 1970-01-01T00:00:00Z to 9999-12-31T23:59:59Z, in whole seconds.

What version 1 cannot say, or leaves out:

- A name sent by its digest cannot be shown as text (`Name::text` is `None`).
- When a pool is granted with no profile, the answerer's readings are of its own
  default login, and nothing shows that the caller's is the same.
- A null `as_of` does not say which of its two cases holds: no reading, or a
  reading with no time.
- A cost above $1,000,000 cannot be written, and a reset the caller cannot read
  as a time is sent as null.
- An answerer that no longer holds a grant's record answers `unknown-grant`.
- Not in version 1: how a dead holder's grant ends, renewal, a handshake,
  effort, pool units, and the reading itself.
- No command exists, so no help text states any of this.

### What the module does not hold

§27's exchanges safe to repeat are the handler's rules and not this module's:
one open grant for a `work`; a repeated request answered with the same grant,
or with `work-open`; a repeated close answered with the same `closed`, or with
`closed-otherwise`; and `unknown-grant` for a close of a grant with no record.
Each needs what an answerer remembers between lines, and this module keeps no
state. Their three reason codes are not here either: a reason is a `Token`,
and any token reads as one, so a handler's codes need no change to the reader
(`an_unknown_reason_code_is_kept_as_given`).

### Printing a name or a profile

A name's text, whether a pool's, a model's or a session's, and a profile path
may hold any character, control characters included: `Name::of` and
`Profile::new` look only at lengths. The writer escapes such a character on the
wire, but `Name::text` and `Profile::as_str` give the text back as it is.
Whatever later prints one must make its control characters visible, as the
question printers do: `render_question` (`src/interaction.rs`) writes each line
through `src/util/terminal.rs`, which shows each control character as its
escape, or a tab, line feed or carriage return as a space. This module prints
nothing.

## `pub const VERSION: u32 = 1;`

The six constants. `VERSION` is the number `Line::open` writes as `protocol` in
every line, and the only one `frame` accepts, so no other version can be
written, and a line of any other is refused. The other five are the bounds of
version 1, each named once: `frame` refuses a line longer than `MAX_LINE_BYTES`,
`Name::of` takes the digest past `MAX_NAME_TEXT_BYTES`, and `Token::new`,
`Profile::new` and `UsdMicros::new` refuse a value past theirs. The reader
checks each value through the constructor that builds it, so the two sides
cannot disagree about a bound.

`MAX_PROFILE_BYTES` is 98,301, three UTF-8 bytes for each of the 32,767 UTF-16
units of the longest path Windows opens, so that any path a supported platform
can open fits, as long as its text is valid UTF-8. A path that is not valid
UTF-8 has no exact text and so is not a profile, whatever its length. A profile
is the path of a credential profile's directory (§13).

## The value kinds

`Token`, `Name`, `Profile`, `UsdMicros` and `Time` each wrap one private field,
so a value of a kind is built only by that kind's constructors. Every
constructor that can be handed a value outside the kind checks it and answers
`None`: `Token::new`, `Name::from_sha256`, `Profile::new`, `UsdMicros::new`,
`UsdMicros::from_usd` and `Time::from_unix`. `Name::of` cannot fail, since any
text is a name; past the bound it takes the digest form. So a value outside its
kind cannot be built, and a message, whose fields are of these kinds, needs no
check of its own.

Two things follow. The writer renders any message without a check or a failure,
and every message that can be built renders inside the line limit:
`the_longest_message_of_each_type_fits_one_line` renders the longest of each
type, every value at its bound and every name and profile made of a character
the writer escapes in six bytes. And the reader's last step builds each value
through the same constructors (`token`, `dollars`, `name`, `time` and `profile`,
just above the tests), so what a reader accepts and what a caller can build are
the same values.

## `pub struct Name(NameForm);`

A name is held in one of two forms, `NameForm::Text` or `NameForm::Digest`, and
the form decides which of its two members carries it on the wire. `Name::of`
keeps text of at most 1,024 bytes as text, the empty text included, and makes
longer text into its SHA-256: the digest of its UTF-8 bytes, as 64 lowercase
hex digits. So no pool, model or session is beyond a line, however long its
name. `Name::from_sha256` takes a digest as a line carries it, 64 lowercase hex
digits and nothing else.

The reader's `name` gives the text form for text alone within the bound, the
digest form for a digest alone, and no name for two nulls, which a request's
`model` refuses. Both members, or text past the bound, are `malformed`: the
reader does not make such text into its digest, since a writer that sent it has
broken the kind. A digest is taken whatever the length of the text it stands
for, which the reader cannot know.

`text` answers the text, and `None` for a digest; `sha256` answers the digest
in either form. `names` compares a name with a candidate known as text: the same
text, byte for byte, for the text form, and for the digest form the candidate's
digest equal to the one held. A reader that knows its pools, models or sessions
by their text can thus find the one a line names, in either form.

## `fn sha256_hex(text: &str) -> String {`

`sha256_hex` spells a text's SHA-256 as a line carries it: each byte of the
digest as two lowercase hex digits, the high half first.

## `impl UsdMicros` › `pub fn from_usd(usd: f64) -> Option<Self> {`

Records keep dollars as a float, and the wire carries whole millionths.
`from_usd` is the one rule between the two, so that every producer of a cost or
an estimate gets the same number from the same figure: the figure times
1,000,000, rounded to the nearest whole number, a half going up (`round` takes
a half away from zero, and nothing below zero gets that far). It answers `None`
for a figure that is not finite, is below zero, or rounds to more than
$1,000,000. A converter that truncated would make $0.0000015 one millionth,
where this rule makes it two
(`a_recorded_dollar_figure_becomes_whole_millionths_by_one_rule`).

`UsdMicros::new` takes millionths already whole, as the reader does: a member
of dollars is read as a `u64` written in digits, so `1.5`, `1e3` and `-1` are
`malformed`, not rounded. A known zero is `0` and an unknown amount is null;
`Request::expected` and `Close::cost` are `Option<UsdMicros>`, and nothing turns
one into the other.

## `pub struct Time(u64);`

A time is a whole unix second, from 0, 1970-01-01T00:00:00Z, to the private
`LAST_SECOND`, 9999-12-31T23:59:59Z, the last second whose year has four digits.
`Time::from_unix` refuses a later one, so every time renders in the one form §27
gives, which the writer spells with `rfc3339_utc` (`src/util.rs`).

The reader's `time` reads a time only in that one spelling. It reads the text
with `unix_from_rfc3339` (`src/capacity/usage.rs`), bounds the second with
`Time::from_unix`, and writes it back, and the text must come out the same.
`unix_from_rfc3339` alone takes a lowercase `t` or `z`, drops a fraction and
applies an offset; the round trip refuses all three, and a date that does not
exist, such as 2026-02-30, is refused by `unix_from_rfc3339` itself
(`a_time_reads_only_in_the_one_spelling_it_is_written_in`). So the reader takes
exactly the times the writer can write.

## The messages

`Request` is the line a caller sends to ask; `Grant`, `Wait` and `Deny` are the
answers to it, gathered in `Answer`. `Close` is the line a caller sends when the
work under a grant ends; `Closed` and `CloseDeny` are the answers to it,
gathered in `CloseAnswer`. The fields are public and of the value kinds, so a
message is built as a plain struct.

A deny line has one type on the wire, `deny`, and two types here. §27's deny
row makes `work` null for a deny that answers a close, while a deny that
answers a request names its work or, for a line that could not be read, holds
null. So `Deny` keeps `work: Option<Token>`, and `CloseDeny` has `reason`, `at`
and `as_of` and no `work` field: a close's deny that names a work cannot be
built. The two share everything else: `deny_line` writes both lines, and
`RawDeny::checked` checks both lines' members. `parse_close_answer` then checks
that `work` is null and makes a `CloseDeny` of the rest.

The messages carry §27's two rules between members in their types, so neither
can be broken by a message that is built. A grant's pool and profile are one
`Option<Binding>`, whose `pool` is not optional, so there is no profile without
a pool; a reset is a field of `Outcome::Limited` alone, so only a limited close
carries one. A request's `model` is a `Name` and not an `Option`, so it is never
absent. The reader refuses as `malformed` a line that breaks one of these, in
each raw struct's `checked`; the writer has nothing to check.

## `pub fn render(&self) -> String {`

`render` on `Request`, `Answer`, `Close` and `CloseAnswer` gives a message's
one line, without the LF a sender writes after it. The line holds `protocol`
and `type` first, then every member of its type in §27's order, each null where
its value is absent: a member is never left out, since a reader refuses a line
that leaves one out. It cannot fail, since every value is already inside its
kind.

The members are added by `Line`, a private builder: `Line::open` writes the
brace, `protocol` and `type`; `text`, `number` and `time` add one member each,
and `name` adds a name's two (the text and null, null and the digest, or two
nulls); `close` adds the closing brace. `deny_line` writes a deny's line
through it for both `Deny` and `CloseDeny`; a `CloseDeny` passes no work, so
its line always holds `"work":null`, first after `type` as in every deny.

## `fn push_string(line: &mut String, text: &str) {`

The writer is written by hand, not taken from serde, because the protocol gives
every string one spelling and serde_json writes another. §27's spelling is
printable ASCII throughout: a quotation mark and a backslash each after a
backslash; every character outside U+0020 to U+007E as `\u` and four lowercase
hex digits for each of its UTF-16 code units, two for a character past U+FFFF;
and every other character as itself. serde_json writes short escapes such as
`\n` and `\t`, and writes a character outside ASCII as its raw UTF-8. A number
is written as its digits, and nothing is written between members but a comma,
or between a member's name and its value but a colon.

One message therefore has one line. `text_is_written_in_printable_ascii_one_way`
holds the spelling against one literal line, and
`the_rendered_lines_are_the_ones_section_27_gives` holds §27's six example lines
as `render` writes them, whole. A reader takes any spelling JSON allows for a
string (`text_reads_back_exactly_whatever_escapes_spell_it`): one spelling is
what the writer promises, not what a reader requires.

## `pub enum Refusal {`

A refusal is one of five codes, and `Refusal::reason` gives each as the token
a `deny` would carry: `line-too-long`, `unreadable`, `unsupported-version`,
`unknown-type` and `malformed`. `UnsupportedVersion` carries the version it
found, the one value any refusal holds. `reason` builds its token directly,
since each code is already a token (`every_refusal_has_its_own_reason`).

A refusal holds no text of the line it refused, and never serde's message:
`read_as` and `read_member` drop serde's error and give the step's refusal in
its place. Serde's
messages quote what they read, such as an unknown member's name or a value of
the wrong type, and a line may come from any program and hold anything. A
refusal is meant to be answered and shown, so it is kept to the codes the
protocol defines (`a_refusal_holds_no_text_from_the_line`). Its `Display` text,
from `thiserror`, states the code in words and, for a version, the number found.

## `pub fn parse_request(line: &[u8]) -> Result<Request, Refusal> {`

The four readers each read one kind of line: `parse_request` and `parse_close`
the lines a handler is sent, and `parse_answer` and `parse_close_answer` the
answers a caller reads back. Each takes the bytes before the LF: bytes, not
text, because whether the line is UTF-8 is one of the checks. A line handed over
with its LF, or with the CR a writer ending its lines with CR LF would leave,
is `unreadable` (`a_line_break_anywhere_is_unreadable`).

`parse_answer` reads `grant`, `wait` and `deny`, and `parse_close_answer` reads
`closed` and `deny`. A deny line with a null `work` reads through either, as a
`Deny` or as a `CloseDeny`. A deny line that names a work reads only through
`parse_answer`: `parse_close_answer` refuses it as `malformed`, because §27's
deny row makes `work` null for a deny answering a close
(`a_close_deny_refuses_non_null_work`). A type the reader does not read, another
exchange's included, is `unknown-type`: a close handed to `parse_request` is
refused, not read as something else.

## `fn frame(line: &[u8]) -> Result<&str, Refusal> {`

Every reader takes §27's ten steps in order, and the first check that fails
decides the refusal. `frame` is steps 1 to 6, the same for all four readers;
`message_type` is step 7; each reader's test of the type is step 8; `read_as`
into the type's raw struct is step 9; and that struct's `checked` is step 10.
The order is built so:

- **The length first** (step 1), before anything else is looked at, so that
  a line over 1,048,576 bytes is `line-too-long` whatever it holds, bytes that
  are not UTF-8 included.
- **UTF-8, line breaks and the opening brace before serde** (steps 2 to 4),
  as plain checks on the bytes. The brace is checked before any serde read, so
  a JSON array such as `[2]` is `unreadable` whatever a later read would make
  of it: a derived struct, such as step 9's, reads an array as a struct too,
  taking its elements as the members in order. UTF-8 is checked over the whole
  line, so bytes that are not UTF-8 are refused even inside a member that steps
  5 and 7 pass over. A CR or an LF is refused anywhere, though JSON allows one
  between members, because a line holds neither.
- **`protocol` read alone, then the JSON syntax** (steps 5 and 6). `read_member`
  first reads `protocol` alone and passes over the rest, as
  `src/capacity/usage.rs` reads a report's `schema` before the report. When that
  read succeeds, `read_as` reads the whole line again, in a pass of its own, as
  serde's `IgnoredAny`, which checks JSON's grammar and keeps nothing: one value
  with no text after it, so after step 4 one object; every escape well formed;
  and no control character unescaped in any string, a member's name included.
  Only then is the version found compared with `VERSION` (step 6). So a line of
  another version is refused as `unsupported-version`, and not as whatever
  member or type its version added: to a reader of version 1, a line of version
  2 with a new member or a new type is neither `malformed` nor `unknown-type`,
  even where the member's name or the type is an escape that no Rust string can
  hold, such as a lone surrogate. A line whose `protocol` is missing, repeated
  or not a `u32` in digits is `unreadable`, and so is a line that fails the
  syntax pass. Both reads give that one refusal, so their order changes no
  line's refusal, and `frame_reads_the_version_member_before_the_syntax_pass`
  holds the order in `frame`'s source text, since no refusal shows it. The
  version is read first so that a repeated `protocol` is refused at its second
  name, before any read visits the value after it.
- **Then `type`** (steps 7 and 8), through `message_type`, so that a line of a
  type this reader does not read is `unknown-type` before its members are
  judged. The type is compared as bytes, so a type string no Rust string can
  hold is a type no reader reads, and `unknown-type`.
- **Then the whole line, strictly** (step 9), into a raw struct under
  `deny_unknown_fields`: a member unknown, repeated, of the wrong JSON type or
  missing is `malformed`. Every nullable member is read through
  `crate::topology::events::strict::required`, so a member left out is refused
  even where null is allowed; serde alone would take a missing `Option` as null.
- **Then each value against its kind** (step 10), through the kinds' own
  constructors, and the two rules between members. `header` checks `protocol`
  and `type` again; it cannot refuse a line steps 5 to 8 passed, and is there so
  that no field serde fills is left unread. Last, `parse_close_answer` checks
  that a deny's `work` is null, after `RawDeny::checked` has passed it, and
  refuses a non-null one as `malformed`. That check is §27's deny row, and the
  only one a reader makes that another reader of the same type does not: it is
  its own `if` in the reader, so that taking it out would let a close's deny
  that names a work read.

Whatever the step, the refusal is the step's code alone: `read_as` and
`read_member` drop serde's error, and no text of the line reaches a refusal.

Once its six steps pass, `frame` gives back the line as text, the `&str` that
steps 7 and 9 read.

## `fn message_type(text: &str) -> Result<&'static [u8], Refusal> {`

`message_type` (step 7) reads the `type` member alone, through a `Word` of the
six types. Where the value's decoded bytes equal one of them, it gives back that
type's own static byte string, and where they equal none, the empty byte string:
never a copy of the value. Each reader compares the answer with the byte strings
of the types it reads (step 8); the empty one is none of them, so a type outside
the six is `unknown-type`. An ordinary type keeps its meaning however it is
spelled: a type whose letters are written as escapes decodes to the same bytes.
A type string that holds a lone surrogate decodes to bytes that are not UTF-8,
and so to no type a reader reads: `unknown-type`, where reading it as text would
fail and make it `malformed`.

## `fn read_as<'a, T: Deserialize<'a>>(text: &'a str, refusal: Refusal) -> Result<T, Refusal> {`

`read_as` reads the whole line into one type with serde_json's `from_str`, which
refuses any text after the value. Steps 5 and 9 go through it: step 5's syntax
pass into `IgnoredAny`, and step 9 into the type's raw struct.

## `fn read_member<'a, S: DeserializeSeed<'a> + Copy>(`

`read_member` reads one member alone, for step 5 (`protocol`) and step 7
(`type`), and reads its value through the seed it is given:
`PhantomData::<u32>`, which reads a `u32`, for `protocol`, and a `Word` of the
six types for `type`. It hands serde_json's deserializer the map visitor
`Member`, then calls its `end`, so text after the object is refused here too.
`Member::visit_map` reads every name in the object through a `Word` of the
chosen name alone, which answers the chosen name where the decoded name equals
it and `None` where it does not, copying nothing. The chosen member's value is
read through the seed, and every other value is passed over as `IgnoredAny`,
which serde_json skips with a loop, not by recursion, and which builds no value.
The seed is `Copy` because `next_value_seed` consumes it inside the loop.

`visit_map` refuses a repeat at its name: the second time it reads the chosen
name, it returns its error without reading the value after it. Otherwise it
reads the whole object, so a repeat is found wherever it comes, and keeps
nothing for any other name. Since `frame` reads `protocol` before its syntax
pass, no read of the line visits the value after a repeated `protocol`, while a
repeated `type` is found only after step 5's two reads have passed over the
whole line.

Names are compared as decoded bytes. A name spelled with escapes is the name
they decode to: `protocol` with an escaped letter is `protocol`, and a second
`protocol` in any spelling is a repeat. A name whose escape no Rust string can
hold, such as a lone surrogate, decodes to bytes no chosen name has, and is
passed over like any other unknown member. A chosen member given twice or not
at all is an error, and so is a value the seed cannot read; `read_member` gives
each the step's refusal, `unreadable` at step 5 and `malformed` at step 7.

## `struct Word<'w>(&'w [&'static [u8]]);`

A `Word` reads one JSON string, a name or a value, through `deserialize_bytes`.
serde_json answers that call for a string with its bytes, a lone surrogate's
escape included, and for an array by handing its elements to the visitor's
sequence method. As a visitor, `Word` has only `visit_bytes`, so an array, like
a number, `null`, a boolean or an object, is refused: `type` must be a string
(step 7). A name is always a string, since serde_json refuses any other key.

`visit_bytes` compares the decoded bytes with each byte string the `Word` holds,
and answers the one they equal, a static byte string, or `None` where they equal
none. It copies nothing: serde_json hands it a string with no escape as a slice
of the line, and one with an escape decoded into serde_json's own buffer, so a
string the `Word` does not hold needs no buffer of the reader's own, however
long it is. `Member` reads each name through a `Word` of the chosen name, and
`message_type` the type through a `Word` of the six types.

serde_json reads such bytes without its check for control characters, so a raw
control character inside a string would pass `Word` alone. Step 5's two reads
refuse it wherever it is: the version read in a value, since it reads
`protocol`'s as a `u32` and passes over the rest with that check, and the syntax
pass after it in a member's name, which the version read takes through `Word`.
Either way the line is `unreadable` before `type` is read. Where a nested value
follows such a name, the version read passes over that value, as over any
unknown member's, and may allocate serde_json's nesting scratch for it, growing
with its depth, before the syntax pass refuses the name.

## `impl RawClose` › `fn checked(self) -> Result<Close, Refusal> {`

`checked` takes a close's outcome only as its exact word, one of the five that
`Outcome::word` writes: `held`, `not-held`, `limited`, `not-started` or
`unknown`. Any other spelling, such as `Held` or `not_held`, is `malformed`.

## `mod tests {`

- `member_line` writes one line from a list of members, in the order given: each
  name quoted, each value as raw JSON.
- `with_member` gives the list with one member's raw value replaced in place;
  the member must be in the list.
- `gapped_line` writes the members' line with `gap` after the comma that ends
  its first member.
- `line_of_length` writes the members' line with spaces after its first comma,
  as many as make it `length` bytes.
- `without_member` gives the list without the named member, which must be in it
  exactly once.
- `refusals_of` gives what each of the four readers makes of a line: its
  refusal, or `None` where the reader reads it.
- `listed_request` is the request that `request_members` lists.
- `close_deny_members` lists a deny with a null `work`, as it answers a close;
  `deny_members` lists one that names its work, as it answers a request.
- `members_of_each_type` gives a valid line's members for each of the six types,
  a deny twice: `deny_members` and `close_deny_members`.
- `type_refusals` gives what the four readers make of a line of the list's type:
  `own` from each reader of that type, and `UnknownType` from the others. The
  one exception is a deny whose `work` is not null: `parse_close_answer` gives it
  `Malformed`, whatever `own` is.
- `with_markers` gives the list with one more member, whose name and value are
  the two marker texts.
- `listed_token` and `listed_time` build a token or a time the tests list, which
  must be a valid one.
- `listed_grant`, `listed_wait`, `listed_deny` and `listed_close_deny` are the
  grant, wait and two denies that `grant_members`, `wait_members`,
  `deny_members` and `close_deny_members` list.
- `answer_as_of` gives the answer with the given `as_of` in place of its own.
- `one_line` gives back the rendered line, checked to be one line: no CR or LF,
  and no longer than `MAX_LINE_BYTES`.
- In `bytes_that_are_not_utf8_are_unreadable`, the `?` stands for the one byte
  that is not UTF-8: the test writes 0xff in its place.
- In `a_refusal_holds_no_text_from_the_line`, the six lines are refused at steps
  5, 7, 8, 9, 9 and 10, in the order they are listed.
