# `src/planner.rs`

Extended notes for [`src/planner.rs`](../../src/planner.rs).

[Source on GitHub](https://github.com/sourcemaps/upstroke/blob/master/src/planner.rs).

## Module

`crate::planner` is the contract of a plan from a prompt: what the planner will
tell the agent it asks for a plan, and what it will hold that agent's reply to.
This file holds what the two sides rest on: the two marker lines, the limits,
the eleven rules, `Problem`, `refused_character` and `visible`. It has three
children: `request` writes the prompt and the re-ask, `reply` judges a reply,
and `prepare` makes the checks the command makes before it would ask an agent,
and its dry run's text.

There is no agent call and no spend in this module yet.
`upstroke plan --dry-run` calls `prepare`, which reads the brief, the
configuration and the pools file and looks at `--out` and its directory, and
writes nothing; nothing else
outside its tests reads or writes a file. The forbid prologue at the top of each
of its files keeps the crate's disallowed methods, types and macros out, and no
inner `allow` can lower a `forbid`.

## `OPEN` and `CLOSE`

The plan in a reply is the text strictly between the one line that is exactly
`OPEN` and the one line that is exactly `CLOSE`: from the byte after the opening
line's line feed to the first byte of the closing line. The marker scan reads
the reply as given and copies none of it: a `\r` directly before a line feed
ends a line with it, so the marker lines of a reply written with CRLF compare
equal too, while a marker followed by `\r\r\n`, or a last line that is a marker
and a `\r` with no line feed, is no marker line. The plan alone is folded, each
`\r\n` turned into `\n`, once the judge's second step has measured it.

Each marker is a whole line, for three reasons.

- A whole line is found without reading any Markdown, in one pass over the
  reply's lines, however long the reply is. The price is that a code fence
  exempts nothing: a marker line inside a fence is still a marker line. That is
  why rule 1 tells the agent to write each of the two lines once and nowhere
  else, not even in an example or a code block.
- The marker text can stand inside a sentence without making a marker. Rule 1
  names both markers in the middle of its sentence, and the prompt's example
  shows them as lines of their own, so a prompt in which no line of the brief,
  as it stands in its fence, is a marker line holds each marker line exactly
  once, and the judge would accept that whole prompt as a reply. A brief whose
  last line is a marker line with a lone `\r` after it and no line feed holds no
  marker line read alone, but in its fence a line feed follows that `\r`, so the
  line is a marker line there. A brief that holds a marker line is shown whole
  in its fence, so the prompt then holds that line more than once and is no
  accepted reply. Only the agent's reply is judged.
- The plan cut out between two whole lines starts and ends on a line boundary,
  so its lines are the reply's lines, changed only by the fold of their line
  ends, and nothing of a marker's line, its `\r` included, reaches the plan
  reader. A problem that names a line counts the plan's first line as line 1.

## `MAX_PLAN_BYTES`, `MAX_LINE_BYTES`, `MAX_TASKS` and `MAX_BRIEF_BYTES`

`MAX_PLAN_BYTES` (65,536) bounds the plan between the marker lines, and
`MAX_LINE_BYTES` (1,000) each line of it. The judge's second step checks both as
soon as the plan is cut out, before the character scan, the Markdown parser or
the plan reader sees it, so each later step works on at most 64 KiB. It measures
the plan as it will be once folded: its length less one byte for each `\r\n` in
it, counted in one pass. A plan over the limit gets that one problem, is not
copied, and no line of it is measured. Any other plan is folded, each `\r\n`
turned into `\n` in a copy of the plan alone, and each line of the folded plan
is measured. The reply around the plan has no limit here: the marker scan reads
it as given, visits each of its lines once and copies none of it.
`the_marker_scan_visits_each_line_of_a_megabyte_of_fences_once` runs the scan
over a megabyte, `the_text_outside_the_marker_lines_is_never_copied` puts over a
megabyte of CRLF prose around a plan and finds the fold given the plan's bytes
alone, and `a_crlf_plan_is_measured_after_its_line_ends_are_folded` has step 2
pass a CRLF plan that is 65,536 bytes once folded, and refuse one byte more with
the one problem and no fold.

They are bytes because bytes are what the steps after them pay for. `str::len`
is a byte count, known without a scan, and both the memory a plan takes and the
work of each later scan follow it. A count of characters would let a plan of
four-byte characters through at four times the size. Rule 2 states both limits
in bytes too, so the agent is told the unit the judge measures in.

`MAX_TASKS` (40) is the one limit that is not bytes: it counts the sections the
edit file finds, which are the tasks the engine would run, and the judge holds a
plan to it before the plan reader is asked.

`MAX_BRIEF_BYTES` (65,536) is the most bytes a brief may hold, and `prepare`'s
`read_brief` holds every brief to it, a `--brief` file and the text given on the
command line alike. It accepts at most 65,536 bytes and refuses a longer brief,
and it reads at most 65,537: the one byte past the limit is how it tells a brief
of exactly the limit from a longer one. A brief of 65,537 bytes is read whole
and refused; only a file over 65,537 bytes keeps a tail that is never read.
`request::prompt` applies no limit and fences whatever brief it is given, so the
bound is held before the prompt is written. Two of `prepare`'s tests hold it:
`a_brief_of_exactly_the_limit_is_read_and_one_byte_more_is_refused_from_a_file_and_from_the_argument`
reads a brief of 65,536 bytes and refuses one of 65,537, from a file and from
the text, and `a_brief_is_read_through_one_bounded_read` gives `read_brief` a
reader that would hand out 100 KiB and finds it handed out at most 65,537 bytes.

`tells` returns a `&'static str`, so rules 2 and 7 write 65536, 1000 and 40 as
literals, and a change to one of those constants has to be made there too.

## The eleven rules: `pub enum Rule {`, `Rule::ALL` and `tells`

Each `Rule` is a rule the prompt states and the judge holds a reply to. `Rule`
names them in the order the prompt lists them, and `Rule::ALL` lists all eleven
in that order: Markers, Size, Characters, Sections, Preamble, Assumptions,
Count, Written, Reads, Acceptance and Graph.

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

## What each sentence binds

Each sentence of `Rule::tells` asks for something a step of the judge checks,
and some of its words only say how to write it. The steps are those of
`reply::judge`, numbered 1 to 11 in the order it runs them, as in the judge's
notes. For each sentence, and for the lines of the plan grammar the prompt
shows, this section names the words a step checks and the step that checks them,
and the words that say how and that no step checks.

Sentence 1, the marker lines, is step 1. Step 1 counts the lines that are
exactly each marker, a code fence exempting none, and refuses a reply that has
no such line, more than one, or the closing line first. So "exactly", "once" and
"nowhere else, not even in an example or a code block" are all checked there.

Sentence 2 is step 2, on the plan after its line ends are folded. Step 2 counts
the plan's length with each `\r\n` as one byte, and measures each line of the
folded plan, so both limits are checked, in the bytes the sentence names.

Sentence 3 is steps 3 and 9. Step 3 refuses, anywhere in the folded plan, code
included, each character `refused_character` refuses, the set the sentence's
first part names, and each numeric character reference and each of `&NewLine;`,
`&lrm;` and `&rlm;`. Step 9 asks `refused_character` again of every field the
plan reader built, which may hold a character a reference was decoded into, and
refuses a line feed there too: in a criterion under rule 10, and in any other
field under rule 3.

Sentence 4 is steps 4 and 5, a section being what the reader reads as one. Step
5 takes the tasks to be the sections `parse_edit_file` finds, each opened by a
`##` or `###` heading that stands in no list or quote, and refuses a plan with
none. The words "starts with", said of the heading line, are checked by no step:
the reader reads a heading with up to three spaces before its `##` as well. A
numbered list is no section, so step 5 never counts its items as tasks: under a
heading it stays that task's text, and a plan of numbered items with no heading
has no section and is refused. Step 4 refuses each line made only of `-`
characters, with or without spaces and tabs around them, and each checklist item
where the reader's parser marks one, in any list, acceptance lists included.

Sentence 5 is step 6, on the lines above the first task as `preamble` finds
them: each must be blank, a title line that starts with "# ", or part of the
assumptions, and a second title line is refused. A plan with no title line
passes, as "if you want one" allows.

Sentence 6 is step 6 too, an assumption being a list item with text as the
reader's parser reads it. Above the first task exactly one line must be
`Assumptions:` or `Assumptions: none`, and at least one line that starts with
"- " must follow `Assumptions:` directly. Each such line, up to the first that
does not start with "- ", is an assumption only when `text_item_lines` names it,
as a list item the reader's parser finds with text in it; any other is refused
as neither a title line nor part of the assumptions, and is not counted. The
number of assumptions the judge returns is the number of lines it counted, one
for each assumption. Sentence 6's examples, "a rule such as - - -", "a link
definition" and "a comment alone", say how a "- " line can fail to be such an
item, and no step looks for any of them: step 6 asks the parser alone.

Sentence 7 is step 5. A plan with no section is refused there under rule 4, as
above, and one with more than 40 under rule 7, before the plan reader is asked.

Sentence 8 is step 7, on what the edit file reads from each section's
annotation: the three stated attributes and the letters of the id. A section
must state a non-empty `id=`, a `kind=` the reader knows and `depends=`, which
may name no id, so "for a task that depends on none, write depends= with no id
after it" meets step 7; a section with no annotation states none of the three.
Every byte of the id must be a lower-case letter a to z, a digit or the hyphen.
`<!-- upstroke: ... -->` is the comment the reader reads as an annotation.

Sentence 9 is step 8: the plan reader reads the plan, and its error and each of
its warnings refuse it. Through step 8 the reader binds the grammar lines below.

Sentence 10 is step 10 and step 9's one-line check. Step 10 refuses each task
in which the reader read no criterion: "at least one acceptance criterion the
reader reads". Which list is read as a task's criteria is the reader's reading,
which the sentence's second part states: a list under an `Acceptance:` line that
is no paragraph of its own is not read, and a task with no other criterion is
refused at step 10. Step 9 refuses a task whose criteria hold a line feed, once
for the task, under rule 10: "each of them one line as the reader reads it". The
words "leave a blank line above that line" and "write none there" say how to
make that line a paragraph of its own and how to keep a criterion one line, and
no step checks either: none looks for the blank line or for a code block, only
at what the reader read.

Sentence 11 is step 11, the graph check on the read plan. A repeated id ("each
id once"), a `depends=` that names no task of the plan ("only this plan's ids")
and a cycle ("no cycle") are its errors. A task that needs an artifact and
depends neither directly nor through others on the task the reader records as
making it, which is the first whose `out=` names it when one does, gets its
warning unless it is that task: "depend, directly or through others, on the
first task whose out= names it, unless the task is itself that first task". An
artifact no task makes is the reader's own warning, at step 8.

The grammar lines are the plan reader's, and step 8 binds them through sentence
9: whatever the reader warns of refuses the plan. Line by line:

- The task line: its heading opens a section, as sentence 4 says (steps 5 and
  8); its annotation is read from that section (steps 7 and 8); and the list
  after its line Acceptance: is read as the task's criteria when that line is a
  paragraph of its own, which the blank line after the task's text makes it
  (steps 9 and 10). "On the next line" is checked by no step: no step looks at
  which line of its section the annotation stands on.
- The annotation line: step 7 checks `id=`, `kind=` and `depends=`; step 8
  refuses a second annotation in a section, an attribute the reader does not
  know, one given twice and a token with no `=`, each a warning of the reader's;
  and step 9 checks the characters of the id, the dependencies, the artifacts
  and the paths the reader built from it.
- The kinds line: step 7 refuses a `kind=` the reader does not know, and
  `the_kinds_the_prompt_lists_are_the_kinds_the_reader_reads` holds the line's
  list to the reader's kinds.
- The comma line: at step 8 the reader splits a list of ids or paths at its
  commas, and a space ends the attribute, so an id after it stands alone as a
  token with no `=`, which the reader warns of;
  `a_task_with_two_dependencies_written_as_the_prompt_says_reads_as_two` holds
  that the line's example reads as two ids.
- The paths line: the reader reads `paths=` into the task's path hints at step
  8, and step 9 checks their characters; a task with no `paths=` is accepted, as
  "if you know them" allows.
- The artifacts line: the reader reads `out=` and `needs=` at step 8, and warns,
  which refuses the plan there, when a task needs an artifact no task makes;
  step 11 holds their wiring, as sentence 11 says; and step 9 checks the
  characters of each artifact.
- The last line's measure, "at most two files or about 150 changed lines", is
  checked by no step: no step counts the files or the lines a task will change.

So the words that say how and that no step checks are these, and no others:

- sentence 4's "starts with";
- sentence 6's examples;
- sentence 10's "leave a blank line above that line";
- sentence 10's "write none there";
- the grammar's "on the next line";
- the grammar's "a line Acceptance:" and its "- " line for each criterion: the
  reader reads a list of criteria under other labels too, `Done when:` among
  them, and items with other markers, `+` among them, and no step refuses those;
- the grammar's "at most two files or about 150 changed lines".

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
plan's text at step 3, and again at step 9 of each field the plan reader built,
which may hold a character a reference was decoded into. Both work on the plan
step 2 folded, each `\r\n` turned into `\n`, so a carriage return is refused
wherever it is not the one directly before a line feed.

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

`prepare` writes through `visible` too: every agent, model, pool and warning it
prints, in a refusal or in the dry run, and the whole text of an error the
configuration loader returns, which it refuses with on one line. A path it
prints goes through its `shown`, which writes the path's UTF-8 text through
`visible` and each byte that is not UTF-8 as a mark such as `<0xFF>`.
