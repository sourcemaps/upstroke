# `src/planner.rs`

Extended notes for [`src/planner.rs`](../../src/planner.rs).

## Module

`crate::planner` is the contract of a plan from a prompt: what the planner will
tell the agent it asks for a plan, and what it will hold that agent's reply to.
This file holds what the two sides rest on: the two marker lines, the limits,
the eleven rules, `Problem`, `refused_character` and `visible`. Its two children
are the two sides: `request` writes the prompt and the re-ask, and `reply`
judges a reply.

There is no command, no agent call and no spend in this module yet, and nothing
outside its tests reads or writes a file. The forbid prologue at the top of each
of its files keeps the crate's disallowed methods, types and macros out, and no
inner `allow` can lower a `forbid`.

## `OPEN` and `CLOSE`

The plan in a reply is the text strictly between the one line that is exactly
`OPEN` and the one line that is exactly `CLOSE`: from the byte after the opening
line's line feed to the first byte of the closing line. The judge turns `\r\n`
into `\n` before it looks, so the marker lines of a reply written with CRLF
compare equal too.

Each marker is a whole line, for three reasons.

- A whole line is found without reading any Markdown, in one pass over the
  reply's lines, however long the reply is. The price is that a code fence
  exempts nothing: a marker line inside a fence is still a marker line. That is
  why rule 1 tells the agent to write each of the two lines once and nowhere
  else, not even in an example or a code block.
- The marker text can stand inside a sentence without making a marker. Rule 1
  names both markers in the middle of its sentence, and the prompt's example
  shows them as lines of their own, so the whole prompt holds each marker line
  exactly once, and the judge accepts the whole prompt as a reply.
- The plan cut out between two whole lines starts and ends on a line boundary,
  so its lines are the reply's lines unchanged and nothing of a marker's line
  reaches the plan reader. A problem that names a line counts from the plan's
  first line, as line 1.

## `MAX_PLAN_BYTES`, `MAX_LINE_BYTES`, `MAX_TASKS` and `MAX_BRIEF_BYTES`

`MAX_PLAN_BYTES` (65,536) bounds the plan between the marker lines, and
`MAX_LINE_BYTES` (1,000) each line of it. The judge's second step checks both as
soon as the plan is cut out, before the character scan, the Markdown parser or
the plan reader sees it, so each later step works on at most 64 KiB. A plan over
the limit gets that one problem, and no line of it is measured. The reply around
the plan has no limit here: the marker scan visits each of its lines once, and a
test runs it over a megabyte.

They are bytes because bytes are what the steps after them pay for. `str::len`
is a byte count, known without a scan, and both the memory a plan takes and the
work of each later scan follow it. A count of characters would let a plan of
four-byte characters through at four times the size. Rule 2 states both limits
in bytes too, so the agent is told the unit the judge measures in.

`MAX_TASKS` (40) is the one limit that is not bytes: it counts the sections the
edit file finds, which are the tasks the engine would run, and the judge holds a
plan to it before the plan reader is asked.

`MAX_BRIEF_BYTES` (65,536) is the most bytes a brief may hold. No code reads it
yet: `request::prompt` fences whatever brief it is given. It is the bound the
command that takes a brief will hold that brief to.

`tells` returns a `&'static str`, so rules 2 and 7 write 65536, 1000 and 40 as
literals: a change to one of those constants changes its rule's text with it.

## The eleven rules: `pub enum Rule {`, `Rule::ALL` and `tells`

`Rule` names the rules in the order the prompt lists them, and `Rule::ALL` lists
all eleven in that order: Markers, Size, Characters, Sections, Preamble,
Assumptions, Count, Written, Reads, Acceptance and Graph.

`Rule::tells` is what the prompt states: `request::prompt` writes each rule's
text as one numbered line, `1. ` to `11. `, in the order of `Rule::ALL`, so the
text is the rule as the agent reads it, word for word. Each text is one line
that ends with `.`, because a line feed in it would split its numbered line; the
test in this module holds that for every rule, and holds `Rule::ALL` to eleven
distinct entries. `tells` is a `match` with one arm for each rule and no
wildcard arm, so a new rule does not compile until it has its text.

A `Problem` is one thing the judge found: the `Rule` it breaks, and a `text` of
one line. The rule ties the problem to the numbered line of the prompt the agent
did not keep; the re-ask sends the agent the text alone.

## `refused_character` and `visible`

`refused_character` is the one set of characters the planner refuses: every
`char::is_control` character but the line feed and the tab (so the carriage
return, escape, delete and the C1 controls such as U+0085), the line and
paragraph separators U+2028 and U+2029, and the bidirectional controls U+061C,
U+200E, U+200F, U+202A to U+202E and U+2066 to U+2069. Rule 3 states the same
set in words.

A person reads the plan before anything runs, and each of these characters can
make the text on the screen differ from the text the engine reads: a
bidirectional control reorders what is shown, a separator breaks a line where
a person sees none, and a control such as the carriage return or escape can
overwrite or hide text in a terminal. The judge asks `refused_character` of the
plan's raw text, and again of each field the plan reader built, which may hold a
character a reference was decoded into. The judge turns `\r\n` into `\n` before
either, so only a lone carriage return is refused.

`visible` spells out each character `refused_character` refuses, and the line
feed and the tab as well, as `<U+XXXX>`: the code point in upper-case
hexadecimal, four digits or more, as `format!("<U+{:04X}>", c as u32)` writes
it. Every other character is kept, so `é` stays `é`. A plan may hold a line feed
and a tab, but a problem's text is one line: a line feed would split it, and a
tab in a quoted title would not be seen.

`visible_spells_out_every_refused_character_and_the_line_feed`, the test in this
module, puts the line feed, the tab, a sample of controls and every separator
and bidirectional control through `visible`, and checks that each is spelled
out and that nothing the function refuses is left; `é` passes unchanged.

Every value a problem quotes goes through `visible`: a character reference, a
section's title, a task's id, and each text of the plan reader and of the graph
check. A problem's text is then one line with no refused character in it,
whatever the reply held, and the re-ask, which sends the problems back to the
agent, carries no such character back to it. The judge's test
`every_problem_is_one_line_of_visible_text_whatever_the_reply_held` holds that.
