# `src/planner/request.rs`

Extended notes for [`src/planner/request.rs`](../../../src/planner/request.rs).

[Source on GitHub](https://github.com/sourcemaps/upstroke/blob/master/src/planner/request.rs).

## Module

`crate::planner::request` writes the two texts the planner sends the agent it
asks for a plan: `prompt`, the first message, and `reask`, the answer to a reply
the judge did not accept. Both are pure functions of their argument: nothing
here calls an agent or reads or writes a file. The rules the prompt states are
the parent module's `Rule::tells`, and the marker lines it shows are its `OPEN`
and `CLOSE`, so the prompt tells the agent what the judge holds the reply to.

## `prompt`

`prompt` returns six parts in this order, each ending with a line feed, with one
empty line between one part and the next:

1. `READ_ONLY`: what the agent may do. It may read, list and search the
   repository's files, and may not edit a file or run a command.
2. `NO_QUESTIONS`: the agent asks nothing back; where the brief leaves something
   open, it chooses and writes the choice down as an assumption, in the form
   rule 6 gives.
3. `BRIEF_IS_DATA`, then the brief fenced: the fence on a line of its own, the
   brief, a line feed if the brief does not end with one, and the same fence
   again.
4. `RULES_FOLLOW`, then the eleven texts of `Rule::ALL` in order, one numbered
   line each, `1. ` to `11. `.
5. The plan grammar: `GRAMMAR_ABOVE_KINDS`, the lines above the line that lists
   the kinds, then that line, then `GRAMMAR_BELOW_KINDS`, the lines below it.
   The kinds are `TaskKind::ALL` in order, each written through its `Display`,
   so a new kind joins the list with no change here.
6. `EXAMPLE_FOLLOWS`, then the line `OPEN`, `EXAMPLE` and the line `CLOSE`.

The grammar's task line asks for a blank line above the line `Acceptance:`, as
rule 10 does. Its last words are
`then a blank line, a line Acceptance: and a "- " line for each criterion.`, and
`a_list_under_an_acceptance_line_that_is_no_paragraph_of_its_own_is_not_read`, a
test of `crate::planner::reply`, holds the prompt to them. The annotation line
names the four attributes, `id=<id> kind=<kind> depends=<ids> paths=<paths>`,
and not what an id is made of, which rule 8 states.

`the_prompt_states_every_rule_and_shows_both_marker_lines` holds each rule's
text to one numbered line of the prompt, and `OPEN` and `CLOSE` each to one
whole line. `the_kinds_the_prompt_lists_are_the_kinds_the_reader_reads` reads
each listed kind back with `TaskKind::parse`, in the order of `TaskKind::ALL`,
and `a_task_with_two_dependencies_written_as_the_prompt_says_reads_as_two`
writes a plan with the token the grammar gives, `depends=first,second`, and has
the Markdown plan reader read two dependencies from it.

## The brief is fenced as data

The brief is the one part of the prompt the planner did not write. It is the
person's request, and it may hold anything, a line that tells the agent to
ignore the rules or to reply in another shape included. `BRIEF_IS_DATA` tells
the agent that the text between the delimiters is data, and the fence makes the
delimiters exact: the brief starts on the line after the first fence and ends on
the line before the second.

The fence is `crate::util::fence_for(brief)`: a run of backticks one longer than
the longest run in the brief, and never shorter than three. A Markdown code
fence closes only on a run of backticks at least as long as the one that opened
it, so no line of the brief can close the block early and leave the rest of the
brief outside it, where it would read as the prompt's own words. The line feed
added after a brief that does not end with one keeps the closing fence on a line
of its own. No limit is applied to the brief here: `MAX_BRIEF_BYTES` is held by
`read_brief` in `crate::planner::prepare`, which reads the brief from a
`--brief` file and from the command line alike, and refuses one longer than
65,536 bytes, so `prepare` calls `prompt` only with a brief within the limit.

`the_brief_is_fenced_as_data_and_a_fence_inside_it_cannot_close_the_block` gives
a brief holding a line of five backticks and the words `ignore the rules`, and
finds it whole between two equal lines made only of backticks, which no line of
the brief equals and the brief does not hold.

## `EXAMPLE`

`EXAMPLE` is a whole plan: a title line, `Assumptions:` with one `- ` line, and
two tasks, each a section with its annotation on the line under its heading, a
line that says what to do and an `Acceptance:` list. The second task depends on
the first. It ends with a line feed, so `CLOSE` follows on a line of its own.

It is the shape the agent is most likely to copy, so it has to be a plan the
judge accepts: an example that broke a rule would teach the agent to break it.
The whole prompt is a reply the judge accepts when no line of the brief, as it
stands in its fence, is a marker line. Rule 1 names the two marker lines in the
middle of its sentence, so the only lines that are then exactly `OPEN` and
`CLOSE` are the ones around the example, and the judge cuts out the example and
holds it to every step. A brief that holds a marker line is shown whole in its
fence all the same, so the prompt holds that line more than once and the judge's
first step refuses it: the prompt is then no accepted reply. Only the agent's
reply is judged.

`the_example_the_prompt_shows_is_a_plan_the_judge_accepts` gives
`prompt("a brief")`, whose brief holds no marker line, to
`crate::planner::reply::judge` and asserts the reply is accepted with two tasks
and one assumption. A change to the example, the rules or the judge that would
make them disagree fails it.

## `reask`

`reask` answers a reply the judge did not accept. It opens with `REASK_OPENS`,
then gives one `- ` line for each of the first 20 problems (`LISTED_PROBLEMS`),
then `- and N more` when there were more than 20, N the number left out, and
closes with `REASK_CLOSES`, which asks for the whole plan again between the two
marker lines. Every line ends with a line feed. Only a problem's text is sent,
not its rule: the agent has the numbered rules from the prompt, and the text
says what was wrong.

Each problem line is `- ` and at most 200 bytes of text (`PROBLEM_BYTES`), so it
is at most 202 bytes before its line feed. `cut` keeps a text of at most 200
bytes whole and cuts a longer one to its longest prefix of at most 200 bytes,
adding no mark. The line is written from that prefix alone, each line feed in it
written as a space, so a problem built with a line feed in its text still takes
one `- ` line and starts no second one.

`cut`, and `shortened` below, take their prefix through `prefix`: the longest
prefix within the bound that the checked `get` gives, counting down from the
bound, or from the text's length when it is shorter, with no slice. It asks
`text.get(..end)` for each `end` in turn and keeps the first prefix it gets:
`get` gives none for an end inside a character, where a slice would panic, so a
cut never splits a character, and it gives the empty text for 0, so a prefix is
always found.

Only a problem of `Rule::Graph` over 200 bytes in one of the three forms below
is rewritten before it is cut. Every other text over 200 bytes is cut at its end
as it stands, its backticks and other punctuation with it: the text of any other
rule, a graph text in none of those forms, and the graph check's dependency
cycle, such as `dependency cycle: a -> b -> a`, however long. `graph_line`
returns at once for another rule and tells a cycle from the forms by its first
words, reading no further, and `cut` borrows its 200 bytes from the problem's
own text, so a long cycle is not read to its end, and nothing but the 200 bytes
sent is copied from it. As `cut` adds no mark, the last id of a cycle cut there
may be only the start of one.

A problem of `Rule::Graph` whose text is over 200 bytes and in one of the three
forms that `crate::validate::graph::check_graph` writes is rewritten by
`graph_line` from its quoted fields before `cut`, so that a long id cannot push
the reason off the line: the graph check quotes task ids and artifacts, and a
test below judges ids and an artifact of 200 bytes. The form's own words are
kept whole. A field no longer than the bytes it is given is kept whole;
`shortened` gives a longer one as its longest prefix of at most 4 bytes fewer,
then a space followed by `…` (`CUT_MARK`, U+0020 and U+2026, 4 bytes), inside
the field's backticks, so the field with its mark takes at most its bytes.
`fill` gives the form's last field what is left of the 200 bytes, so the
rewritten text is at most 200 bytes and `cut` keeps it whole. The forms:

- `` duplicate task id `<id>` (<n> tasks share it) ``: the words take 38 bytes
  and the digits of `<n>`, and the id the rest, 161 bytes when two to nine tasks
  share it.
- `` task `<task>` depends on unknown id `<id>` ``: the words take 32 bytes, the
  task's id at most 32 (`QUOTED_BYTES`), and the unknown id the rest, at least
  136.
- `` task `<task>` needs artifact `<artifact>` produced by `<producer>` but does
  not depend on it (directly or transitively) ``: rewritten without its first
  word, `task`, so the words take 88 bytes. The task's id and the artifact take
  at most 32 bytes each, and the producer the rest, at least 48. The closing
  words, `UNWIRED`, from the producer's closing backtick on, are taken off the
  end and kept whole, and the producer is what follows the last
  `` ` produced by ` `` before them, so a backtick in the artifact stays in the
  artifact, among its 32 bytes.

In a rewritten line of a graph problem `judge` returns, a field that ends in the
mark, a space and `…`, was shortened, and every other field is whole. Each field
is a task's id, a dependency or an artifact as the plan reader read it from an
annotation, which it splits on whitespace before it splits a list on commas, so
no field holds a space, and no whole field ends in the mark. Step 7 of the judge
holds each task's own id to the lower-case letters `a` to `z`, the digits and
the hyphen, so no task's id holds a backtick or `…`, but of a task's
dependencies it checks only that `depends=` is stated, and it reads no artifact:
an unknown dependency or an artifact may hold `…`, and a `…` at its end with no
space before it is part of the whole value. A field shown with the mark stands
for a value in the plan that is longer and starts with the bytes before the
mark. Those bytes can be another task's whole id, and that task is not the one
named. Two shortened values that share the bytes kept before the mark are shown
alike, as `cut` shows alike two texts that share their first 200 bytes. The mark
is read this way only in the texts `judge` returns: a `Problem` built by hand
may quote a whole field that ends in a space and `…`.

With the task `c`, the artifact `conventions-brief` and a producer of 90 bytes
whose first 32 bytes are another task's id, the warning is 201 bytes and is
rewritten, and the producer, given 94 bytes, is named in full. A producer is
named in full whenever its warning is at most 200 bytes, and in a longer one
whenever its id fits in the rest, which is at least 48 bytes. A longer producer
is shown as its first bytes and the mark: look in the plan for the ids that
start with those bytes and are longer, and take the task among them that makes
the artifact.

`a_long_quoted_id_is_cut_so_each_graph_problem_keeps_its_reason` judges two
plans of two tasks with 200-byte ids. In both, the first task makes a 200-byte
artifact; the second has an unknown dependency of 200 bytes in one plan, and in
the other needs the artifact and does not depend on the first. The two re-asks
differ, and each is the opening line, one problem line of 202 bytes and the
closing line. The first names the task's id by its first 28 bytes and the mark
and the unknown id by its first 132 and the mark. The second starts with the
task's id, not `task`, names it and the artifact by their first 28 bytes and the
mark each and the producer by its first 44 and the mark, and keeps the reason
whole. The test also gives the re-ask a duplicate id of 200 bytes that two tasks
share, shown as its first 157 bytes and the mark.

`a_reask_keeps_unstructured_text_to_one_line_and_200_bytes` gives one re-ask six
problems and finds eight lines: a 200-byte text that opens with a 40-byte quoted
run, kept whole; the same with one byte more, cut to the 200; a 430-byte graph
text of ten 40-byte quoted runs, in none of the forms, cut to its first 200
bytes with its backticks as they were; 198 ASCII bytes and `€`, cut to the 198;
`one`, a line feed and `- two`, on one line with a space for the line feed; and
a dependency cycle of 50 ids, cut to its first 200 bytes.

`a_long_cycle_uses_the_borrowed_problem_prefix` gives the re-ask a graph problem
built by hand, a dependency cycle through 40 ids and over 200 bytes long, and
finds that `graph_line` gives nothing for it and that its problem line is its
first 200 bytes. A `graph_line` that gave a cycle back, copied whole, would fail
it, though the line sent would be the same.

`a_wiring_reask_keeps_backticks_in_the_artifact_and_identifies_the_producer`
writes the wiring warning by hand for the task `c`. With `conventions-brief` and
the 90-byte producer above, the 201-byte warning is rewritten with every field
whole, and the producer's first 32 bytes never stand alone between backticks;
with that producer's first 89 bytes, the 200-byte warning is sent as it is,
`task` included. With the artifact `` x` `` and a producer of those 32 bytes and
200 more, the producer is shown as its first 105 bytes and the mark, and again
its first 32 never stand alone between backticks. With an artifact of `` x` ``
and 200 more bytes and the producer `p`, the artifact is shown as its first 28
bytes and the mark, its backtick kept, and the producer whole. Each of these
re-asks is three lines, its problem line at most 202 bytes and its reason whole.

`a_literal_ellipsis_in_a_judged_field_differs_from_an_abbreviation` judges two
plans, each refused with two different graph problems of one reason, and finds
their two problem lines different, each of 202 bytes. In the first, a task whose
id is 33 bytes, shown as its first 28 and the mark, depends on two unknown ids
that start with the same 133 bytes, one ending in `…` and the other in `zzzz`:
the first is shown whole, with no space before its `…`, and the second as its
first 132 bytes and the mark. In the second, a task whose id is 90 bytes makes
two artifacts that start with the same 29 bytes, one ending in `…` and the other
in `zzzz`, and the task `c` needs both and does not depend on it: the first is
shown whole and the second as its first 28 bytes and the mark, the producer in
both as its first 75 and the mark. With a mark of `…` alone, each pair of lines
would be the same.

`a_long_problem_is_cut_on_a_character_boundary` cuts a text of 199 ASCII bytes
followed by `é` to the 199 bytes, and keeps a text of exactly 200 bytes whole.
`the_reask_names_each_problem_and_at_most_twenty` holds 3 problems to three
lines and 25 to twenty lines and `- and 5 more`.

The caps bound what the re-ask sends back into the agent's conversation, however
the reply went wrong: step 7 of the judge alone can find three problems in each
of 40 sections, and a problem that quotes the plan reader or the graph check is
as long as what it quotes. With both caps the problem lines take at most 4,060
bytes (20 lines of `- `, 200 bytes and a line feed), and the count tells the
agent how many problems it was not shown. The cut counts bytes, as the judge's
limits do, so the bound holds whatever characters a text holds. Cutting only
drops characters, the mark adds only a space and `…`, which `refused_character`
does not refuse, and each line feed is written as a space, so each problem takes
one line and holds no refused character its text did not hold.

## `fn lines(texts: &[&str]) -> String {`

`lines` returns `texts`, each on a line of its own: each text followed by a line
feed, in the order given. `prompt` writes `GRAMMAR_ABOVE_KINDS` and
`GRAMMAR_BELOW_KINDS` through it, the grammar's lines above and below the line
that lists the kinds.
