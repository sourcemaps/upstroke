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
of its own. No limit is applied to the brief here: `MAX_BRIEF_BYTES` is for the
command that will take the brief.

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

Each text is cut twice. `cut_quoted` leaves a text of at most 200 bytes
(`PROBLEM_BYTES`) whole; in a longer one it cuts each quoted run, the text
inside each pair of backticks (the first with the second, the third with the
fourth, and so on), to at most 32 bytes (`QUOTED_BYTES`), keeping both
backticks. `cut` then cuts the result to at most 200 bytes. Both take their
prefix through `prefix`: the longest prefix within the bound that the checked
`get` gives, counting down from the bound, or from the text's length when it is
shorter, with no slice. It asks `text.get(..end)` for each `end` in turn and
keeps the first prefix it gets: `get` gives none for an end inside a character,
where a slice would panic, so a cut never splits a character, and it gives the
empty text for 0, so a prefix is always found.

The quoted runs are cut first so that a long quoted name cannot push the words
after it off the line. The graph check quotes task ids and artifacts, and a task
id may be 200 bytes long. Its longest text, a task that needs an artifact it
does not depend on, has 93 bytes of its own words around three quoted runs, so
with each run cut to 32 bytes it takes at most 189 bytes and its reason
survives `cut` whole. A long text with no backtick, such as a dependency cycle,
is cut at its end only, as before.
`a_long_quoted_id_is_cut_so_each_graph_problem_keeps_its_reason` judges a plan
whose task has a 200-byte id twice, once with an unknown dependency and once
needing an artifact it does not depend on: the two re-asks differ, and each
line keeps its reason whole, with each id cut to its first 32 bytes.
`a_text_over_200_bytes_has_each_quoted_run_cut_to_32_and_then_the_whole_to_200`
keeps a text of exactly 200 bytes whole, its 40-byte quoted run with it, and
cuts a 430-byte text's ten runs to 32 bytes each and then the whole to 200.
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
drops characters, from a quoted run or from the end, so a cut text is still one
line with no refused character in it.

## `fn lines(texts: &[&str]) -> String {`

`lines` returns `texts`, each on a line of its own: each text followed by a line
feed, in the order given. `prompt` writes `GRAMMAR_ABOVE_KINDS` and
`GRAMMAR_BELOW_KINDS` through it, the grammar's lines above and below the line
that lists the kinds.
