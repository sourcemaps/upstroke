# `src/planner/reply.rs`

Extended notes for [`src/planner/reply.rs`](../../../src/planner/reply.rs).

## Module

`crate::planner::reply` is the judge of the agent's reply. `judge` takes the
whole reply and either accepts the plan it holds, as an `Accepted`, or names
every problem the first failing step found, each with the `Rule` it breaks. The
steps hold the reply to the rules the prompt states, in the prompt's order, so a
problem's rule is the numbered line of the prompt the reply did not keep.
Outside its tests nothing here calls an agent or reads or writes a file.

`Accepted` holds the plan's text, its lines ended by line feeds alone; the id
and kind of each task, in the plan's order; and how many assumptions the plan
states.

## `judge` and its eleven steps

`judge` turns each `\r\n` into `\n`, then runs eleven steps, each a private
function, in this order:

1. `markers`, `Rule::Markers`: the plan is the text strictly between the one
   line that is exactly `OPEN` and the one line after it that is exactly
   `CLOSE`. A code fence exempts no line.
2. `size`, `Rule::Size`: the plan is at most `MAX_PLAN_BYTES`, and no line of it
   is longer than `MAX_LINE_BYTES`.
3. `characters`, `Rule::Characters`: no character `refused_character` refuses,
   and no numeric character reference nor any of `NAMED_REFERENCES`, anywhere in
   the text, code included.
4. `sections`, `Rule::Sections`: no line made only of `-` characters, which
   would underline the line above it into a heading, and no checklist item.
5. `task_sections`: the edit file's reading of the plan, `parse_edit_file`,
   finds at least one section (`Rule::Sections`) and at most `MAX_TASKS` of them
   (`Rule::Count`).
6. `above_first_task`, `Rule::Preamble` and `Rule::Assumptions`: above the first
   task, as `preamble` finds it, only blank lines, one title line at most, and
   the assumptions stated exactly once.
7. `written`, `Rule::Written`: each section states an id, a kind the reader
   knows and `depends=`, as the edit file reads them.
8. `read`, `Rule::Reads`: the engine's plan reader parses the plan, and its
   error and each of its warnings is a problem.
9. `decoded`, `Rule::Characters`: no string of a task's fields, as the reader
   built them, holds a refused character or a line feed.
10. `acceptance`, `Rule::Acceptance`: every task the reader built has an
    acceptance criterion.
11. `graph`, `Rule::Graph`: the validator's own `check_graph` of the read plan:
    each line of its validation error, and each warning it adds.

Each step stops at its own problems: a step that finds any returns every one it
found, and no later step runs. A reply is told all that is wrong at the first
step it fails, and nothing a later step would say of text an earlier step has
not passed. Long lines, refused characters, character references and checklist
items are named five at most (`LISTED`), and the rest are counted in one more
problem, such as `and 2 more such lines`. The two halves of steps 3 and 4, and
the two rules of step 6, are returned together.

Steps 9 to 11 are one private function, `judge_read`, over the `Plan` the reader
built, so a test can hand them a plan no reply produces; it returns the problems
of the first of the three that finds any.

`every_rule_has_one_reply_that_breaks_it_alone` holds each rule to its step: for
each rule, one reply that breaks it alone gets problems of that rule only.

## Why the order bounds the work

The steps that need no parser come first, and each later step works only on what
the earlier ones let through. The marker scan visits each line of the reply
once, however long the reply is, and the size step holds the plan to 64 KiB and
each line to 1,000 bytes before any parser sees it.
`the_marker_scan_visits_each_line_of_a_megabyte_of_fences_once` counts the lines
it visits in a reply of over a megabyte: one visit for each.

The plan reader, in step 8, runs only on at most 40 sections that each state an
id. Steps 5 and 7 make that so with the edit file's reading, which counts the
sections and reads what each states but derives no id. For a section that states
no id the plan reader allocates a slug of its title, through `unique_slug`,
which tries `-2`, `-3` and so on against every id already taken: for sections
that share a title its work grows with the cube of their number, and a plan of
64 KiB has room for thousands of `## a` headings. The reader is asked only once
every section states an id, so no slug is allocated.

Two tests hold the order through a count of the plan reader's calls, kept in
tests only, which is 0 after each refusal:

- `forty_tasks_are_accepted_and_forty_one_are_refused_before_the_plan_reader_is_asked`
- `a_section_that_states_no_id_kind_or_depends_is_refused_by_name_before_the_plan_reader_is_asked`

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

`refused_reference` reads no further than a reference's digits, so the one
forward scan that asks it at each character stays linear in the plan's length.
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
the list lacks that decodes to such a character in a title or a criterion is
refused there, so a reply refused at step 9 is the sign that a name belongs on
the list. A body is kept as written and holds no decoded character: step 3's
first half has read every character of it. Step 9 does not refuse the tab: a tab
in a heading line reaches the title as written, and refusing it would refuse a
reply that kept every rule.

`a_refused_character_or_a_line_feed_in_a_field_the_reader_built_is_refused`
hands `judge_read` a read plan changed by hand, with U+202E in a title, a line
feed in a criterion, U+2028 in a path hint and a refused character in each other
field, and finds each named with its task and field; a tab in a title gives no
problem.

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
check's text does. Its warning names the artifact and the task that makes it, so
the re-ask tells the agent which task to depend on, though no `out=` in its plan
names that task. A `needs=` of an artifact no task makes is the plan reader's own
warning, at step 8.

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
a task. It writes each accepted text to a file and gives it to `analyze` with no
configuration file and a pools file that names no pool, and asserts `Ok` with no
warning.
