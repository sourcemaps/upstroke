# `src/planner/reply.rs`

Extended notes for [`src/planner/reply.rs`](../../../src/planner/reply.rs).

[Source on GitHub](https://github.com/sourcemaps/upstroke/blob/master/src/planner/reply.rs).

## Module

`crate::planner::reply` is the judge of the agent's reply. `judge` takes the
whole reply and either accepts the plan it holds, as an `Accepted`, or returns
the problems of the first step that finds any, each with the `Rule` it breaks. A
problem's rule is the numbered line of the prompt the reply did not keep. The
steps take the rules in the prompt's order and leave it twice: the task count
(rule 7) is taken in step 5, before step 6 holds the reply to rules 5 and 6; and
step 9 checks rule 3 again, on the fields the reader built, and rule 10's one
line. Outside its tests nothing here calls an agent or reads or writes a file.

`Accepted` holds the plan's text, its lines ended by line feeds alone; the id
and kind of each task, in the plan's order; and how many assumptions the plan
states.

## `judge` and its eleven steps

`judge` runs eleven steps, each a private function. The marker scan of step 1
reads the reply as given and copies none of it, a `\r` directly before a line
feed ending a line with it, and the later steps work on the plan alone. The
steps run in this order:

1. `markers`, `Rule::Markers`: the plan is the text strictly between the one
   line that is exactly `OPEN` and the one line after it that is exactly
   `CLOSE`, borrowed from the reply. The scan visits each line once: a line's
   text is the line without its line feed and without one `\r` directly before
   that line feed, and a last line with no line feed keeps its `\r`. A code
   fence exempts no line.
   `a_carriage_return_ends_a_marker_line_only_with_its_line_feed` holds how a
   marker line ends: a reply that ends every line with `\r\n` is accepted, its
   text ending lines with line feeds alone, and a reply whose opening marker is
   followed by `\r\r\n`, or whose closing marker is followed by a `\r` that ends
   it, is refused as holding no such line. The two counts of marker lines are
   `usize`: a count cannot pass the number of lines of the reply, so counting
   cannot overflow or panic, however many marker lines the reply holds.
   `a_marker_count_past_sixteen_bits_is_refused_with_its_count` holds that
   65,537 opening lines are refused with that count, and, through
   `counts::counter_type`, that the two counts are `usize`: with counts written
   `(0, 0)`, which Rust reads as `i32`, it fails.
2. `size`, `Rule::Size`: the plan is measured as its length less one byte for
   each `\r\n` in it, the length it will have once folded. A plan over
   `MAX_PLAN_BYTES` gets that one problem and is not copied. Any other plan is
   folded, each `\r\n` turned into `\n` in a copy of the plan alone, and no line
   of the folded plan may be longer than `MAX_LINE_BYTES`. Every later step, and
   `Accepted`, uses the folded plan.
   `a_crlf_plan_is_measured_after_its_line_ends_are_folded` hands the step a
   plan that ends its lines with `\r\n` and is 65,536 bytes once folded, and
   longer as given: the step returns it folded. With one byte more it returns
   the one problem, naming 65537 bytes, and gives the fold nothing.
3. `characters`, `Rule::Characters`: no character `refused_character` refuses,
   and no numeric character reference nor any of `NAMED_REFERENCES`, anywhere in
   the text, code included, both found in one forward scan.
4. `sections`, `Rule::Sections`: no line made only of `-` characters, which
   would underline the line above it into a heading, and no checklist item.
5. `task_sections`: the edit file's reading of the plan, `parse_edit_file`,
   finds at least one section (`Rule::Sections`) and at most `MAX_TASKS` of them
   (`Rule::Count`).
6. `above_first_task`, `Rule::Preamble` and `Rule::Assumptions`: above the first
   task, as `preamble` finds it, only blank lines, one title line at most, and
   the assumptions stated exactly once, as the line `Assumptions: none` or as
   the line `Assumptions:` followed directly by lines that start with a hyphen
   and a space. Such a line counts as an assumption only when it is a list item
   with text as the reader's parser reads it, one of the lines
   `crate::plan::markdown::text_item_lines` returns for the plan; any other is
   refused as neither a title line nor part of the assumptions, and the next
   such line is read the same way. The count is `Accepted`'s `assumptions`.
   `a_dash_line_under_assumptions_that_is_no_list_item_with_text_is_refused_and_not_counted`
   refuses `- - -` and `- [topic]: /notes` alone under `Assumptions:`, and
   `- - -` between two items, each time with the one problem for its line, and
   counts two plain items.
7. `written`, `Rule::Written`: each section states an id, a kind the reader
   knows and `depends=`, as the edit file reads them, and its id holds no byte
   outside the lower-case letters `a` to `z`, the digits and the hyphen. Each
   problem names the section by its title.
   `an_id_outside_the_alphabet_is_refused_before_the_plan_reader_is_asked`
   refuses the ids `API_v2`, `a_b`, `Fix` and `a.b`, accepts `quiet-flag` and
   `t40`, and accepts a task that states `depends=,`, which the reader reads as
   no dependency: step 7 checks only that `depends=` is stated.
8. `read`, `Rule::Reads`: the engine's plan reader parses the plan, and its
   error and each of its warnings is a problem.
9. `decoded`: no string of a task's fields, as the reader built them, holds a
   refused character or a line feed. A line feed in an acceptance criterion is
   told as one problem of `Rule::Acceptance` for the task, however many line
   feeds its criteria hold; a refused character in any field, a criterion
   included, and a line feed in any other field keep `Rule::Characters`.
10. `acceptance`, `Rule::Acceptance`: every task the reader built has an
    acceptance criterion, and a task with none is named by its id.
    `a_list_under_an_acceptance_line_that_is_no_paragraph_of_its_own_is_not_read`
    holds a task whose line `Acceptance:` follows its line of text directly to
    this step's one problem, which names it by its id: the reader reads no
    criterion for it. With a blank line above `Acceptance:` the task is
    accepted. The test also finds that sentence 10 and the prompt's grammar both
    ask for that blank line.
11. `graph`, `Rule::Graph`: the validator's own `check_graph` of the read plan:
    each line of its validation error, the text of any other error, and each
    warning it adds.

Each step stops at its own problems: a step that finds any returns every one it
found, and no later step runs. A reply is told all that is wrong at the first
step it fails, and nothing a later step would say of text an earlier step has
not passed. Long lines, refused characters, character references and checklist
items are named five at most (`LISTED`), through `listed`, and the rest are
counted in one more problem, such as `and 2 more such lines`. The two halves of
steps 3 and 4, and the two rules of steps 6 and 9, are returned together.

`a_reply_that_breaks_two_rules_is_told_of_the_earlier_step_alone` holds that a
reply is told only of the first step it fails: a reply of 41 tasks with no
assumptions line is told of the count alone, at step 5, though the same reply
cut to 40 tasks is told of the missing assumptions line, at step 6.

Steps 9 to 11 are one private function, `judge_read`, over the `Plan` the reader
built, so a test can hand them a plan no reply produces; it returns the problems
of the first of the three that finds any.

`every_rule_has_one_reply_that_breaks_it_alone` holds each rule to its step: for
each rule, `judge` refuses one reply that breaks it with problems of that rule
only. As `judge` stops at the first step that finds a problem, that alone would
not show that the reply breaks no rule a later step holds, so for every rule but
Markers the test also runs every step on the reply without stopping, through its
helper `every_step`, and finds at least one problem, every one of them of that
rule. Steps 2 to 8 run on the text between the marker lines as step 1 returns
it, the written step on the sections `parse_edit_file` finds there, and steps 9
to 11 on the plan the reader builds from that text through `crate::plan::detect`
and `parse_with_warnings`, whether it warns or not. The Markers reply holds no
closing line, and so no plan; `judge` alone is asked of it. The Written reply
states no `kind=` at all: with `kind=wibble` the plan reader would warn too, at
step 8, and the reply would break two rules. The Sections reply's line of dashes
stands below a blank line, so that it underlines no line into a heading.

## Why the order bounds the work

The steps that need no parser come first, and each later step works only on what
the earlier ones let through. The marker scan visits each line of the reply
once, however long the reply is, and copies none of it. Before any parser sees
the plan, the size step holds it to 64 KiB, measured before it is copied, and
each line to 1,000 bytes.
`the_marker_scan_visits_each_line_of_a_megabyte_of_fences_once` counts the lines
it visits in a reply of over a megabyte: one visit for each.
`the_text_outside_the_marker_lines_is_never_copied` holds that only the plan is
copied, with over a megabyte of prose on each side of it.

The plan reader, in step 8, runs only on at most 40 sections that each state an
id. Steps 5 and 7 make that so with the edit file's reading, which counts the
sections and reads what each states but derives no id. For a section that states
no id the plan reader allocates a slug of its title, through `unique_slug`,
which tries `-2`, `-3` and so on against every id already taken: for sections
that share a title its work grows with the cube of their number, and a plan of
64 KiB has room for thousands of `## a` headings. The reader is asked only once
every section states an id, so no slug is allocated.

Three tests hold the order through a count of the plan reader's calls, kept in
tests only by `counts` (below), which is 0 after each refusal:

- `forty_tasks_are_accepted_and_forty_one_are_refused_before_the_plan_reader_is_asked`
- `a_section_that_states_no_id_kind_or_depends_is_refused_by_name_before_the_plan_reader_is_asked`
- `an_id_outside_the_alphabet_is_refused_before_the_plan_reader_is_asked`

The reader's warnings stay under about 41 MB. Each warning about an annotation
quotes its section's title, and each malformed token of an annotation gives one;
64 KiB holds at most 32,768 tokens. With no line made only of `-`, no heading is
underlined, so a title comes from one heading line of at most 1,000 bytes, which
would bound the warnings at about 32 MB. The bound is higher because a decoded
title can be longer than its source line. A named reference such as `&nGt;`,
five bytes, decodes to two characters of six bytes, and step 3 lets it through,
as neither character is refused. A heading line of 998 bytes holding 199 of them
gives a title of 1,194 bytes, and one such section whose annotations hold 31,936
malformed tokens, on 64 lines within both limits, gives about 40.6 MB of
warnings. Step 5's reading goes through the same section and annotation code, so
the warnings it drops are bounded the same way.

That arithmetic measures text, the bytes of the plan reader's own warnings, and
not the problems step 8 builds from them. Step 8 writes each warning through
`visible`, which spells each tab and each line feed as eight bytes, such as
`<U+0009>`, and step 3 lets a tab through, so a problem can be nearly eight
times its warning. A title of `A`, 995 tabs and `B` makes a 1,075-byte warning
into an 8,062-byte problem. One section with that title whose annotation holds
499 malformed tokens on each of 64 lines, 65,018 bytes in all, gives 34,331,200
bytes of warnings and 257,468,032 bytes of problems, measured on one such line
and scaled by 64. Step 8 holds the warnings while it builds the problems, so in
that case about 290 MB of text is held at once, and more memory than that, as a
`String` may reserve about twice its length (measured once: 1,272 long, 2,484
reserved).

## The two halves of `counts`

`counts` is two modules of one name, the last items of the file before
`mod tests`. The `#[cfg(not(test))]` half holds four empty functions, `line`,
`read`, `folded` and `counter_type`, so a build that is not a test counts and
records nothing. The `#[cfg(test)]` half holds the same four functions and four
thread-local cells they set: `line` counts the lines the marker step visits,
one call for each; `read` the calls of the plan reader, one at the start of
step 8; `folded` the bytes given to the fold, the length of the plan as given,
which step 2 folds only once it has measured it; and `counter_type` records the
type name of what it is given, the marker step's pair of counts, once its scan
ends. The test half also has `take_lines`, `take_reads`, `take_folded` and
`take_counter_type`, which each return their value and reset it, a count to 0
and the type name to the empty text.

They exist so a test can hold how the judge works, not only what it returns:
that the reply is scanned once, that no step before the reader's asks it, that
only the plan is copied, and that the marker counts are `usize`.
`the_marker_scan_visits_each_line_of_a_megabyte_of_fences_once` finds one visit
for each line of a reply of over a megabyte. The three tests listed above find
no call of the plan reader after a refusal before step 8, and
`a_warning_of_the_plan_reader_refuses_the_plan` finds one after a refusal at
step 8. `a_crlf_plan_is_measured_after_its_line_ends_are_folded` finds nothing
given to the fold when step 2 refuses a plan over the limit, and
`the_text_outside_the_marker_lines_is_never_copied` finds the fold given the
plan's bytes alone, with over a megabyte of prose around it. The counters are
thread-local, so tests that run at the same time on other threads do not add to
one another's counts.

## The edit file's warnings are not reported

Step 5 reads the plan with `parse_edit_file`, which goes through the same
section and annotation code as the plan reader in step 8, reading the text as an
edit rather than as a plan. Each warning it gives is a plan-reader warning in
other words. Some are word for word the same; where they differ, as for an
unknown `tier=`, the edit file gives the consequence for an edit,
`an edit changes only title, body, acceptance and path hints`, and the plan
reader the one for a plan, `ignored, routing chooses the tier`. Reported, each
would name one finding twice, once with a consequence that does not hold for a
plan. So step 5 drops its warnings, steps 5 to 7 use only the sections and what
each states, and step 8 reports the plan reader's own.

## Character references are refused on the raw text

Step 3 refuses every numeric character reference (`&#` and decimal digits, or
`&#x` or `&#X` and hexadecimal digits, then `;`) and the named references
`&NewLine;`, `&lrm;` and `&rlm;`, wherever they stand, code included. A
reference can stand for a character no field of a task may hold, such as U+202E
or a line feed, and the reader's parser decodes it in a heading or a list item.

They are refused on the raw text, before any parser reads it, because only the
raw text holds them all. The reader trims a decoded title and a decoded
criterion, so in `## Title&#x2028;` the separator is trimmed away before any
field could show it; and it keeps a task's body as written, so a reference in a
body line or an assumption is never decoded at all. A check of the decoded
fields alone would miss both. Nothing a plan needs is lost: a character a plan
may hold can be written as itself, and a plan about character references
describes them in words.

`refused_reference`, asked at a character, gives the refused reference that
starts there, if any, and reads no further than a numeric reference's digits and
the byte after them, so the one forward scan that asks it at each character
stays linear in the plan's length.
`&amp;`, `&lt;`, `&Tab;`, `&#;`, `&#10` with no `;` and `let r = &value;` are
not refused. Both lists are held by
`a_numeric_character_reference_or_one_of_the_three_named_ones_refuses_the_plan_wherever_it_is`,
which puts a reference in a heading, a criterion, a body line, an assumption, a
fenced block and an annotation.

The three names, `NAMED_REFERENCES`, are this module's own list: the named
references that stand for a refused character or a line feed, as the HTML table
was known when the list was written. The parser's own table was not read for it.
`&Tab;` is not on it, because rule 3 allows the tab.

Step 9 is the guard that does not rest on the list. It reads every string of
every task's fields after the reader has decoded them, and refuses each refused
character and each line feed it finds, however it got there. A named reference
the list lacks that decodes to a refused character in a title or a criterion is
refused there, so a refused character at step 9 is the sign that a name belongs
on the list. A line break is no such sign: a line feed in a criterion makes it a
criterion of more than one line, as a code block inside its list item does, and
step 9 tells it under the acceptance rule. A body is kept as written and holds
no decoded character: step 3's first half has read every character of it. Step 9
does not refuse the tab: a tab in a heading line reaches the title as written,
and refusing it would refuse a reply that kept every rule.

`a_refused_character_or_a_line_feed_in_a_field_the_reader_built_is_refused`
hands `judge_read` a read plan changed by hand, with U+202E in a title, a line
feed in a criterion, U+2028 in a path hint and a refused character in each other
field, and finds each named with its task and field, the line feed under the
acceptance rule; a tab in a title gives no problem.

`a_code_block_in_a_criterion_is_a_line_break_under_the_acceptance_rule` frames a
plan whose one task's one criterion is a list item holding a fenced code block
of two lines, and finds the one problem of `Rule::Acceptance` for task 1; a
criterion wrapped over two lines, a list item and a line that continues it, is
accepted. Handed a read plan whose first task has a line feed in its title, two
line feeds and a bell in its criterion, and a second criterion with a line feed,
`judge_read` names the title's line feed and the bell under `Rule::Characters`,
and the three line feeds in the criteria as one problem of `Rule::Acceptance`,
between the two.

## Checklist items and numbered lists

Step 4's second half asks `checklist_lines`, beside the reader in
`crate::plan::markdown`, for the line of every box the reader's own parser
marks. It runs the parser the reader runs, with the reader's options, and
returns the line of each `Event::TaskListMarker`, counting line feeds forward
from the last one, so it stays linear. A test of raw lines would refuse a box
inside a code block, which the reader reads as code, and miss one inside a
quote, which the parser marks. A box is refused wherever the parser marks one:
after the last task, directly under `Assumptions:`, in an acceptance list.

A box is refused because, with a section present, every list item is that
section's text: a checklist after the last task is read as part of it, and a
person reading the plan would see tasks no run will make. Models write boxes
most often in acceptance lists, and rule 4 names them.

A numbered list is accepted. It is the ordinary way to write a task's steps, and
under a heading it is that task's text: the reader keeps it in the task's body,
and nothing is dropped. The judge cannot tell a list of steps from a list of
would-be tasks, so rule 4 says how a numbered list is read. With no heading
above it, a numbered list is no task: step 5 refuses a plan with no section, so
the plan reader's reading of such a plan, which makes a task of each numbered or
boxed item, is never reached.

`a_checklist_item_is_refused_wherever_the_readers_parser_finds_one` also holds a
numbered list after a task to a plan the judge accepts, and
`a_numbered_plan_has_no_section_and_is_refused` holds a plan of a numbered list
with no heading to step 5's one problem.

## An artifact no `out=` names

Rule 11 tells the agent to make a task that `needs=` an artifact depend on the
first task whose `out=` names it, and step 11 refuses a plan where one does not,
with the graph check's warning. An artifact no `out=` names can only be the
reader's own `conventions-brief`: when no task names an artifact with `out=`, the
reader gives that artifact to the first task of kind `design`, if there is one.
The rule's words do not cover a task that `needs=conventions-brief`; the graph
check's text does. Its warning, the problem step 11 returns, names the artifact
and the task that makes it in full. The re-ask sends a warning of at most 200
bytes as it is, and rewrites a longer one as the notes of
`crate::planner::request` describe: it drops the first word, `task`, shortens
the needing task's id to at most 32 bytes, keeps `conventions-brief` whole, and
names the producer in full when its id fits the rest of the 200 bytes, at least
63 of them. A longer producer id is shown as its first bytes and `…`, which no
id holds, so those bytes are not the producer's whole id, even when they are
another task's: the producer is the first task of kind `design`, and its id
starts with them. Either way the re-ask tells the agent which task to depend on,
though no `out=` in its plan names that task. A `needs=` of an artifact no task
makes is the plan reader's own warning, at step 8.

The graph check gives no warning in the self case, as the design of plan
ingestion has it (`design/09_design_plan_ingestion.md`): "A task that `needs` an
artifact it is itself recorded as producing is not warned about." The reader
records one producer for each artifact an `out=` names, the first such task, so
a task whose annotation states `out=x needs=x` and an empty `depends=` gets no
warning. Sentence 11 now says so in its last words, "unless the task is itself
that first task". A second task that also states `out=x needs=x` is not the
recorded producer of `x`, and gets the warning unless it depends on the first.

`a_task_that_makes_and_needs_one_artifact_is_accepted_and_the_rule_excepts_it`
holds the self case: a task `a` alone that states `out=x needs=x` and an empty
`depends=` is accepted; with `depends=a`, its own id, it is refused with the
graph check's `dependency cycle: a -> a`; a second such task `b` that does not
depend on `a` gets the warning; and sentence 11 ends with those last words.

## What an accepted plan is

An accepted plan is one `validate`'s plan and graph steps accept with no
warning. `validate::analyze` reads a plan with `plan::detect` and the adapter's
`parse_with_warnings`, which is step 8, and checks it with `check_graph`, which
is step 11. Step 8 refuses a plan on any error or warning of the reader, and
step 11 on any error or warning of the graph check, so neither of those two
steps of `analyze` refuses or warns about the accepted text. The judge asks more
of a plan than `validate` does, a criterion on every task and the assumptions
stated among them, so not every plan `validate` takes is one the judge accepts.
The rest of `analyze`, the configuration, the routes and the gates, is not the
judge's, and the claim is about those two steps only.

`an_accepted_plan_passes_validates_plan_and_graph_steps_with_no_warning` holds
it for seven plans the judge accepts: the small good plan; the same with two
assumptions; with no title; three tasks, the third with two dependencies; `out=`
and `needs=` wired through `depends=`; `paths=`; and a numbered list of steps in
a task. Its list also holds three near misses, which the judge refuses for a
warning: the graph check's, for a task that needs an artifact and does not
depend on the task that makes it, and the plan reader's, for an unknown
attribute and for a `needs=` of an artifact no task makes. It writes each
accepted text to a file and gives it to `analyze` with no configuration file and
a pools file that names no pool, and asserts `Ok` with no warning. The texts
given to `analyze` must number exactly seven, so a judge that let a near miss
through, as one that dropped the plan reader's warnings or the graph check's
would, fails the test.

## `const QUOTED_BYTES: usize = 32;`

`QUOTED_BYTES` is the most bytes of a character reference a problem quotes. A
numeric reference may have any number of digits, so step 3 quotes at most the
first 32 bytes of each refused reference; every byte of one is ASCII, so the cut
falls between characters.

## `const TITLE_BYTES: usize = 64;`

`TITLE_BYTES` is the most bytes of a section's title a problem quotes. Step 7
names each section by its title, spelled out through `visible` and then cut to
at most 64 bytes by `cut`, on a character boundary.

## `const ID_BYTES: usize = 64;`

`ID_BYTES` is the most bytes of a task's id a problem quotes. Step 10 names each
task with no acceptance criterion by its id, spelled out through `visible` and
cut by `cut` to at most 64 bytes.

## `const CHARACTER_REFUSED: &str =`

`CHARACTER_REFUSED` is what step 3 says after naming a refused character and its
line: that no control, bidirectional or separator character is accepted but the
line feed and the tab.

## `const REFERENCE_REFUSED: &str = concat!(`

`REFERENCE_REFUSED` is what step 3 says after quoting a refused character
reference: that it is not accepted, and to write no numeric character reference
and none of `&NewLine;`, `&lrm;` and `&rlm;`.

## `const CHECKLIST_REFUSED: &str =`

`CHECKLIST_REFUSED` is what step 4 says after naming the line of a checklist
item: that it is a checklist item, `[ ]` or `[x]` at the start of a list item,
and to write the line without the box.

## `const NEITHER: &str = "is neither a title line nor part of the assumptions";`

`NEITHER` is what step 6 says after naming a line above the first task: each
line there that is neither blank, a title line, the line `Assumptions:` or
`Assumptions: none`, nor an assumption step 6 counts.

## `const NO_ASSUMPTIONS: &str = "the plan states no assumptions above its first task";`

`NO_ASSUMPTIONS` is what step 6 says when no line above the first task is
`Assumptions:` or `Assumptions: none`.

## `const NO_ITEM: &str = "the Assumptions: line is followed by no \"- \" line";`

`NO_ITEM` is what step 6 says when no line that starts with a hyphen and a space
directly follows the line `Assumptions:`. A line step 6 refuses as no list item
with text still follows it, so `- - -` alone under `Assumptions:` gets the
problem for its line and not this one.

## `const DECODED_REFUSED: &str =`

`DECODED_REFUSED` is what step 9 says under `Rule::Characters` after naming a
refused character, or a line feed outside a criterion, and the field of the task
that holds it: that the field holds it once the reader has decoded it, and to
write that text without the character reference.

## `fn character_problem((line, c): (usize, char)) -> String {`

`character_problem` is step 3's problem for the refused character `c` on line
`line` of the plan. It names the character by its code point, `U+` and four
upper-case hexadecimal digits or more, and the line, then says
`CHARACTER_REFUSED`.

## `fn reference_problem((line, reference): (usize, &str)) -> String {`

`reference_problem` is step 3's problem for the character reference `reference`
on line `line` of the plan. It quotes the reference as written, cut to
`QUOTED_BYTES` and spelled out through `visible`, then says `REFERENCE_REFUSED`.

## `fn checklist_problem(line: usize) -> String {`

`checklist_problem` is step 4's problem for a checklist item on line `line` of
the plan: it names the line, then says `CHECKLIST_REFUSED`.

## `let mut list: Option<usize> = None;`

In `above_first_task`, `list` is the number of lines that start with a hyphen
and a space read so far under the line `Assumptions:` just above, refused ones
included. It is `Some(0)` on that line and `None` again from the first line that
does not start with a hyphen and a space; if `list` is still `Some(0)` there, or
when the text above the first task ends, step 6 says `NO_ITEM`.

## `fn said(text: &str) -> String {`

`said` is step 8's problem for a text the plan reader said, its error or one of
its warnings: the words `the plan reader says:` and the text through `visible`.

## `fn fields(task: &Task) -> Vec<(&'static str, &str)> {`

`fields` gives each string of the fields of `task` the reader built, with the
name a problem gives its field, in the order step 9 reads them: the id, `id`;
the title, `title`; each acceptance criterion, `acceptance criterion`
(`CRITERION`); each path hint, `path hint`; each dependency, `dependency`; each
artifact the task needs, `needed artifact`; and each it makes, `made artifact`.

## `fn decoded_problem(n: usize, field: &str, c: char) -> String {`

`decoded_problem` is step 9's problem, of `Rule::Characters`, for the character
`c` in the field `field` of task `n` of the read plan, tasks counted from 1: it
names the task, the character by its code point and the field, then says
`DECODED_REFUSED`.

## `fn cut(text: &str, most: usize) -> &str {`

`cut` returns the longest prefix of `text` of at most `most` bytes that ends on
a character boundary. It asks `text.get(..end)` for each `end` from the smaller
of `most` and the text's length down to 0, and keeps the first prefix it gets:
`get` gives none for an end inside a character, and the empty text for 0, so a
cut never splits a character and always finds a prefix, with no slice.

## `fn refusal(rule: Rule, texts: Vec<String>) -> Result<(), Vec<Problem>> {`

`refusal` gives nothing when `texts` is empty, and otherwise each of them as a
problem of `rule`, as the error a step returns.

## `fn problems(rule: Rule, texts: Vec<String>) -> Vec<Problem> {`

`problems` makes each of `texts`, in order, a problem of `rule`.

## `fn framed(plan: &str) -> String {`

`framed`, in the tests, puts `plan` between the two marker lines, with a line of
prose above them, `Here is the plan.`, and one below, `That is all.`, each line
ending with a line feed. A line feed is added after a `plan` that is not empty
and does not end with one, so the closing marker stands on a line of its own.

## `fn good_plan() -> String {`

`good_plan` is a small whole plan that every step of the judge accepts: the
title line `# Two small tasks`, the line `Assumptions: none`, and two tasks,
`first`, of kind `implement`, and `second`, of kind `test`, which depends on
`first`. Each task has one line of text and, below a blank line, `Acceptance:`
and one criterion. The plan ends with a line feed.

## `fn texts_of(rule: Rule, reply: &str) -> Vec<String> {`

`texts_of` gives the texts of the problems of `rule`, in order, when `judge`
refuses `reply`, and no text when it accepts it. It gives no text either when
`judge` refuses the reply at a step whose problems are of other rules.

## `fn refused(reply: &str, rule: Rule, text: &str) {`

`refused` asserts that `judge` refuses `reply` with one problem and no other:
`text`, of `rule`.

## `fn too_long(number: usize) -> String {`

`too_long` is the size step's problem for line `number` of the plan when that
line holds 1,001 bytes, one more than `MAX_LINE_BYTES`.

## `fn framed_with(old: &str, new: &str) -> String {`

`framed_with` is `good_plan()` with `old` replaced by `new`, framed. It asserts
first that `old` occurs in the good plan exactly once, so that a change to
`good_plan` cannot leave a test changing another part of it, or none, unseen.

## `fn character_at(code: &str, n: usize) -> String {`

`character_at` is the characters step's problem for the character `U+<code>` on
line `n` of the plan, `code` written as the problem writes it, such as `0007`.

## `fn reference_at(r: &str, n: usize) -> String {`

`reference_at` is the characters step's problem for the character reference `r`
on line `n` of the plan, `r` being what the problem quotes.

## `fn dashes_at(n: usize) -> String {`

`dashes_at` is the sections step's problem for line `n` of the plan when it is
made only of `-` characters.

## `fn boxed_at(n: usize) -> String {`

`boxed_at` is the sections step's problem for a checklist item on line `n` of
the plan.

## `fn neither_at(n: usize) -> String {`

`neither_at` is step 6's problem, of `Rule::Preamble`, for line `n` of the plan,
above the first task, that is neither a title line nor part of the assumptions.

## `fn no_id(title: &str) -> String {`

`no_id` is the written step's problem for the section titled `title` that states
no id, an empty `id=` included.

## `fn no_kind(title: &str) -> String {`

`no_kind` is the written step's problem for the section titled `title` that
states no kind the reader knows.

## `fn no_depends(title: &str) -> String {`

`no_depends` is the written step's problem for the section titled `title` that
states no `depends=`.

## `fn task(id: &str, extra: &str) -> String {`

`task` is a whole task with the id `id`: the heading `## Task <id>`, an
annotation that states `id=<id>`, `kind=implement` and `depends=` with `extra`
directly after it, the line `Do <id>.`, a blank line, `Acceptance:` and the one
criterion `<id> is done`, then a blank line, so tasks can be joined one after
another. What `extra` holds before its first space is the value of `depends=`:
the task depends on none when `extra` is empty or starts with a space, as in
`task("a", " out=x")`, and on `a` in `task("b", "a needs=x")`.

## `fn framed_tasks(tasks: &[String]) -> String {`

`framed_tasks` is the reply that holds the line `Assumptions: none`, a blank
line and `tasks` one after another, framed. Its plan has no title line.

## `fn reader_says(text: &str) -> String {`

`reader_says` is the reads step's problem for the plan reader's own `text`.

## `fn decoded_at(n: usize, code: &str, field: &str) -> String {`

`decoded_at` is step 9's problem, of `Rule::Characters`, for the character
`U+<code>` in the field `field` of task `n` of the read plan, the field named as
`fields` names it.

## `fn no_criterion(id: &str) -> String {`

`no_criterion` is the acceptance step's problem for the task `id`, which has no
acceptance criterion.

## `fn read_good_plan() -> Plan {`

`read_good_plan` is `good_plan()` as the plan reader reads it, through
`crate::plan::detect` and the adapter's `parse`: the `Plan` that tests change by
hand into plans no reply produces, for `judge_read`.

## `let two_opens = format!("{OPEN}\n{}", framed(&plan));`

In `no_opening_line_two_openings_and_a_closing_line_first_are_each_refused`,
the reply with two opening lines is `framed` with one more opening line above
it. The first opening line is followed by the prose, the second by the plan:
taking the first would accept a plan that holds a marker line. Step 1 takes
neither and refuses the reply with the count of its opening lines.

## `let inside = good_plan()`

In `the_first_task_is_where_the_reader_puts_it`, `inside` is the good plan with
its assumptions line moved into its first task, above `Do the first thing.`,
and that task's heading indented by three spaces. The reader reads an indented
heading as one, and step 6 takes the text above the first task from `preamble`,
which finds the first section as the reader does, so the plan states no
assumptions above its first task and is refused with `NO_ASSUMPTIONS`. A line
scan that took the first unindented heading for the first task would read the
assumptions inside the indented one as above it.

## `let plans = [`

In `an_accepted_plan_passes_validates_plan_and_graph_steps_with_no_warning`,
each entry of `plans` is a text's name, the text, and whether it is one of the
good plans. The seven good plans come first, then the three near misses, which
the judge must refuse: first the one the graph check warns about, then the two
the plan reader warns about.
