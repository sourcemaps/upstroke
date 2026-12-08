## 27. The capacity handler's protocol

Decided 2026-12-08. This section is the protocol a run, or any other program, speaks to the capacity handler (§13), `upstroke capacity serve` (§18). It is not built: there is no handler and no command, no run asks for capacity, and nothing speaks the protocol yet. Its messages, their writer and their reader are in the library, in `src/capacity/protocol.rs`. The exchange is one line in, one line back: the caller sends a request and reads one answer (`grant`, `wait` or `deny`); later it sends a close of its grant and reads one answer (`closed` or `deny`). The connection, and who may use it, are not part of version 1; the protocol authenticates nobody.

### Framing

A message is one JSON object on one line: UTF-8, with no CR and no LF anywhere in it, of at most 1,048,576 bytes. A sender writes the line, then one LF. A receiver reads through the first LF and reads the bytes before it as the line; the LF is not part of the line and is not counted. A CR is never part of a terminator: a writer on Windows writes LF alone. Input that ends with no LF is not a message, and nothing is answered. A receiver that has read more than 1,048,576 bytes with no LF answers `deny` with reason `line-too-long`, once, and reads no further line from that sender.

A writer writes no whitespace outside a string. Inside a string it writes a quotation mark as a backslash and a quotation mark, a backslash as two backslashes, and every character below U+0020 or above U+007E as a backslash, `u` and four lowercase hex digits for each of its UTF-16 code units; it writes no short escape, and every other character as itself. A written line is therefore printable ASCII throughout. A reader takes any spelling JSON allows for a string, and spaces or tabs between the parts of a line; a number or a time it reads only as **Kinds** below says.

### Version and reading order

The member `protocol` is in every line: a whole number from 0 to 4,294,967,295, written in digits only. One number covers the whole protocol, and this section is version 1.

The library has four readers: of a request, of an answer to a request, of a close, and of an answer to a close. Each takes these steps in order, and the first check that holds decides the refusal, shown here by its reason code:

| Step | Check | Refusal |
|---|---|---|
| 1 | the line is longer than 1,048,576 bytes | `line-too-long` |
| 2 | it is not UTF-8 | `unreadable` |
| 3 | it holds a CR or an LF anywhere | `unreadable` |
| 4 | its first byte that is not a space or a tab is not an opening brace (an empty line too) | `unreadable` |
| 5 | `protocol` read alone fails: bad JSON, trailing text such as a second object, the member missing or repeated, or not a whole number from 0 to 4,294,967,295 written in digits | `unreadable` |
| 6 | `protocol` is not 1 | `unsupported-version`, carrying the version found |
| 7 | `type` read alone fails: missing, repeated or not a string | `malformed` |
| 8 | `type` is not one this reader reads | `unknown-type` |
| 9 | the whole line: an unknown, missing, repeated or ill-typed member | `malformed` |
| 10 | a value outside its kind, or a rule between members broken | `malformed` |

A refusal holds no text from the line: it is one of these five codes, and the one value it carries is the version found at step 6. Steps 5 and 7 each read one member alone and pass over the others, which must still be JSON.

### Members

Every member of a type is in every line of that type, written in the order below after `protocol` and `type`, and null only where the last column says. A line that leaves a member out is `malformed` (step 9), even where null is allowed.

| Type | Members, in order | Null, and what it means |
|---|---|---|
| `request` | `work`, `class`, `agent` (tokens); `model`, `model_sha256` (a name); `expected_usd_micros` (dollars); `session`, `session_sha256` (a name) | `model` and `model_sha256` are never both null; `expected_usd_micros` null: not known; `session` and `session_sha256` both null: a new session |
| `grant` | `work`, `grant` (tokens); `pool`, `pool_sha256` (a name); `profile` (a profile); `at`, `as_of` (times) | `pool` and `pool_sha256` both null: no pool; `profile` null: no profile; `as_of` null: no reading, or one with no time |
| `wait` | `work` (token); `until` (time); `reason` (token); `at`, `as_of` (times) | `until` is never null; `as_of` null: no reading, or one with no time |
| `deny` | `work`, `reason` (tokens); `at`, `as_of` (times) | `work` null: the deny answers a line that could not be read, or a close; `as_of` null: no reading, or one with no time |
| `close` | `grant` (token); `outcome` (one of `held`, `not-held`, `limited`, `not-started`, `unknown`, exactly); `cost_usd_micros` (dollars); `resets_at` (time) | `cost_usd_micros` null: not known, while `0` is a known zero; `resets_at` null: no reset known |
| `closed` | `grant` (token); `at` (time) | none |

Two rules join members: a non-null `profile` only with a pool, and a non-null `resets_at` only when `outcome` is `limited`. A line that breaks either is `malformed` (step 10).

| Member | What it is |
|---|---|
| `work` | One piece of work on the machine, named the same each time that work asks. The caller makes it unique; the protocol cannot check that. Upstroke's own client will begin it with the run's id. |
| `class` | The kind of work the capacity is for. It may hold a slash. |
| `agent` | The agent adapter's id; pools are per agent (§13). |
| `model`, `model_sha256` | The model the work will run. |
| `expected_usd_micros` | The caller's estimate of the work's cost. |
| `session`, `session_sha256` | The agent session the work resumes. |
| `grant` | The grant's id, never given twice; in a close and in `closed`, the grant being closed. |
| `pool`, `pool_sha256`, `profile` | The pool the grant binds, and its credential profile's path. A pool with a null profile runs under the caller's own default login for that agent. |
| `at` | By the answerer's clock, when it first gave the answer: a grant or a `closed` given again keeps the `at` it had (see **Exchanges safe to repeat**), so in `closed` it is when the close was first recorded. |
| `until` | By the answerer's clock, when to ask again. |
| `reason` | Why the answer is a wait or a deny, as a reason code (see **Kinds**). |
| `as_of` | The earliest time carried by the readings the answer rests on, when each of them carried one; otherwise null (no reading, or one with no time). It is never the time the request was received. |
| `outcome` | How the work under the grant went: `held` (it ran to its end and its own check passed), `not-held` (it did not), `limited` (the pool refused it, with the reset when known), `not-started` or `unknown`. |
| `cost_usd_micros` | What the work cost: `0` a known zero, null not known. |
| `resets_at` | The pool's reset, with `limited` only. |

### Kinds

| Kind | What it holds |
|---|---|
| Token | 1 to 128 bytes, each an ASCII letter, an ASCII digit or one of the seven characters full stop, underscore, colon, slash, at sign, plus sign and hyphen (`._:/@+-`); the first an ASCII letter or digit. |
| Name (a pool, model or session name) | Two members, `<x>` and `<x>_sha256`, never both non-null. `<x>` holds the exact text when its UTF-8 is at most 1,024 bytes, the empty text included. Past that `<x>` is null and `<x>_sha256` holds the SHA-256 of the text's UTF-8 bytes as 64 lowercase hex digits. Text over the bound is malformed. |
| Profile (a credential profile's path) | 1 to 98,301 bytes of any text, exact. |
| Dollars | A whole number of millionths of an API-equivalent dollar, 0 to 1,000,000,000,000, in digits. |
| Time | `YYYY-MM-DDTHH:MM:SSZ`, 1970-01-01T00:00:00Z to 9999-12-31T23:59:59Z, in that one spelling only. `SS` is `00` to `59`, so a leap second such as `2016-12-31T23:59:60Z` is malformed. |

A reason is a token. The reasons are the reader's five codes above and, for an answerer, `unknown-grant`, `closed-otherwise` and `work-open` (see **Exchanges safe to repeat**). Any token reads as a reason, so a new code needs no new version; a wait's or a deny's other reasons are the handler's to define.

### Exchanges safe to repeat

An answerer holds at most one open grant for a `work`. A request for a `work` whose grant is open is answered with that grant again, member for member, when its other members are the same, and with `deny` and reason `work-open` when they differ. The first close of an open grant is recorded and answered `closed`, whose `at` is when that close was first recorded. A later close with the same `outcome`, `cost_usd_micros` and `resets_at` is answered with that `closed` again; one that differs is answered `deny` with reason `closed-otherwise` and changes nothing. A close of a grant the answerer holds no record of is answered `deny` with reason `unknown-grant`. So a caller that lost an answer sends the same line again.

### Changing version 1

From the first release that ships `capacity serve`, version 1 is fixed. Any change after which a line one side may write under version 1 is refused, or read with another meaning, by the other side needs a new version number, in either direction: the changed reader with the earlier writer, or the earlier reader with the changed writer. A bound narrowed or widened is such a change; a new reason code is not. Until that release, version 1 is this section on master, and it may change under the same number with a changelog line.

### Limits

Every bound of version 1:

| What | Bound |
|---|---|
| A line | at most 1,048,576 bytes, its LF not counted |
| The version | a whole number from 0 to 4,294,967,295 |
| A token | 1 to 128 bytes |
| A name's text | at most 1,024 bytes of UTF-8; past that, the name is sent as its SHA-256 |
| A profile | 1 to 98,301 bytes |
| Dollars | 0 to 1,000,000,000,000 millionths, that is $0 to $1,000,000 |
| A time | 1970-01-01T00:00:00Z to 9999-12-31T23:59:59Z, in whole seconds |

A name sent by its digest cannot be shown as text. When a pool is granted with no profile, the answerer's readings are of its own default login, and nothing shows that the caller's is the same. A null `as_of` does not say which of its two cases holds. A cost above $1,000,000 cannot be written, and a reset the caller cannot read as a time is sent as null. An answerer that no longer holds a grant's record answers `unknown-grant`. Not in version 1: how a dead holder's grant ends, renewal, a handshake, effort, pool units, and the reading itself. No command exists, so no help text states any of this.

### Upstroke's own client (not built)

1. It is a trait with one method per exchange, over these types only: `ask(&Request) -> Result<Answer, Unreached>` and `close(&Close) -> Result<CloseAnswer, Unreached>`. `Unreached` means no version-1 answer was read: no connection, a lost reply, or a line the reader refused. It is never made into a `deny`: a deny is the handler's decision, and `Unreached` is what §13's fallback, or its wait, acts on. After it, the same request or close may be sent again (see **Exchanges safe to repeat**).
2. When the client is built, its test installs a client that grants a pool and profile the run's own policy would not choose, under a grant id no other gives, and asserts that the worker started under that profile and that the attempt recorded that pool and that id. That test fails if the run asks, records the id and binds by its own policy.
3. The engine starts a worker only from a value whose one constructor is private to the client's module.

### Examples

One line of each type, as the writer writes it.

A request, whose session name holds a character outside printable ASCII:

```json
{"protocol":1,"type":"request","work":"run-01m9:build","class":"implement","agent":"claude-code","model":"claude-opus-5-5","model_sha256":null,"expected_usd_micros":2500000,"session":"sess-\u00dcNI-0042","session_sha256":null}
```

The grant answering it, which binds a pool and its profile:

```json
{"protocol":1,"type":"grant","work":"run-01m9:build","grant":"g-0001","pool":"claude-max-b","pool_sha256":null,"profile":"C:\\Users\\ci\\.claude-b","at":"2026-12-08T04:30:00Z","as_of":"2026-12-08T04:25:12Z"}
```

A wait, with a reason the handler defines:

```json
{"protocol":1,"type":"wait","work":"run-01m9:build","until":"2026-12-08T09:00:00Z","reason":"pools-busy","at":"2026-12-08T04:30:00Z","as_of":null}
```

A deny of a repeated request for that work whose members differ:

```json
{"protocol":1,"type":"deny","work":"run-01m9:build","reason":"work-open","at":"2026-12-08T04:31:00Z","as_of":null}
```

A close of the grant, limited by its pool, with its cost and the pool's reset:

```json
{"protocol":1,"type":"close","grant":"g-0001","outcome":"limited","cost_usd_micros":2193900,"resets_at":"2026-12-08T09:00:00Z"}
```

The closed answer to that close:

```json
{"protocol":1,"type":"closed","grant":"g-0001","at":"2026-12-08T05:10:00Z"}
```
