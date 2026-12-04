# `src/plan/markdown.rs`

Extended notes for [`src/plan/markdown.rs`](../../../src/plan/markdown.rs).

These notes preserve the module comments after the annotation repairs. Item headings quote source lines for navigation.

## Module

Markdown plan adapter (DESIGN.md §9).

`##`/`###` sections become tasks (heading → title, prose → body). A plan
with no such sections falls back to top-level checklist items or numbered
plan-mode steps. The `<!-- upstroke: ... -->` annotation grammar overrides
the heuristics;
annotations are read from pulldown-cmark HTML events, never regexed out of
raw text. Unknown annotation attributes warn and never error.

# The concerns are private children; this module is their facade

`sections` finds the heading boundaries, `annotation` extracts and parses
the upstroke comments, `hints` harvests path mentions, `drafts` turns
either intake shape into one draft per task-to-be, and `assemble` resolves
ids, kinds, dependencies and artifacts into the IR. The dependency
direction is one-way and acyclic: `annotation`, `hints` and `sections` feed
`drafts`; `drafts` and `hints` feed `assemble`; every child feeds this
module and none of them is reachable from outside it.

`md_options` supplies the same parser options to every child. `parser_source`
makes lone-CR line boundaries visible to the parser without moving source
byte offsets. Both stay here so detection and the three parse walks use the
same input rules.

## `fn sniff(&self, raw: &str) -> bool {`

Detection reads the same normalized source the parse does. `str::lines`
splits only at LF, so a lone-CR plan whose first line is not a markdown
shape — a preamble above the first `##` — was refused here before
`parse_with_warnings` could accept it, while the LF and CRLF spellings of
the same plan were taken. DESIGN.md §9 supports all three. Normalization
moves line boundaries only, so it cannot widen what detection accepts: a
file with no markdown shape in it has none after the CRs become LFs
either.

## `fn parser_source(raw: &str) -> Cow<'_, str> {`

pulldown-cmark 0.13.4's HTML-block scanner advances only at LF, although
its paragraph scanner also recognizes lone CR. Give every walk the same
line boundaries. Replacing a lone ASCII CR by LF keeps byte ranges valid
against the original source used for bodies and the input hash. CRLF is
already supported and stays unchanged. The owned copy exists only when
this parser boundary needs normalization.

## `fn is_ordered_item(line: &str) -> bool {`

`1. step` / `1) step` — Claude Code plan mode often writes numbered steps.

## `assert!(tasks[0].depends_on.is_empty());`

Document-order dependencies: task N depends on task N-1.

## `assert_eq!(parsed.plan.artifacts.len(), 1);`

Bare plan with a Design task gets the default conventions brief.

## `assert_eq!(parsed.plan.tasks[0].suggested_tier, None);`

Bad values fall back rather than erroring.

## `let parsed = parse("## Task\n\n#### Done when\n- it works\n");`

Deeper heading form inside a section arms too.

## `pub struct WrittenAttributes {`

What one edit section's annotation wrote, held exactly as the private
`Annotation` of the `annotation` child holds it, less its `paths`, which
become the head of the section's path hints. An attribute that was not
written is `None`, the three lists included: `depends`, `needs` and `out`
each keep an unwritten list apart from one written empty, so unwritten is
`None`, and `depends=`, `needs=` or `out=` written empty is `Some` of an
empty list. The edit composer compares each written list with the run's,
so a list written empty over a task that has names there is a file
problem, while an unwritten one is not compared. A value the reader
refuses, an empty `id` or an unknown kind or tier, is `None` as well, with
the reader's warning.

## `pub struct EditSection {`

One `##` or `###` section of an edit file. Its title, body, acceptance
criteria and path hints are the four new values for the task it names, and
`written` is what its annotation wrote. The path hints are ordered as the
assembler orders a task's: the annotation's `paths` first, then each hint
found in the body that is not already there.

## `pub struct EditFile {`

The sections of an edit file in document order, and the reader's warnings
in the order it raised them.

## `pub fn parse_edit_file(raw: &str) -> EditFile {`

The edit file's reader: a second entry over the plan reader's own section
reader, `split_sections`, and draft builder, `section_draft`. A section of
an edit file therefore reads exactly as the same section of a plan does,
with the same warnings for an unknown, malformed or repeated attribute, a
second annotation or an unterminated one. A warning about a value the
reader refuses (an empty `id`, an unknown `kind`, `tier` or `min`) ends
with what holds for an edit, where the plan reader's ends with its
default. It stops before the assembler, so it raises none of the
assembler's warnings.

Nothing is defaulted. An edit file names tasks of a run that already
exists, and a default would invent an id, a kind or a dependency the run
does not have. So there is no id from the title, no kind by heuristic, no
dependency on the previous section and no conventions brief; what the
annotation did not write stays unwritten.

A file in which the section reader finds no section gives no section and
no warning. The checklist and numbered-step readers are not used, so a
checklist is not read as tasks here, though the plan reader would read it
so. `plan::detect` is not asked either: it chooses a plan's adapter, and
an edit file has one reader. So a section whose heading is underlined
with `---` is read here as in a plan, even alone in a file that
`plan::detect` would refuse.

## `pub fn preamble(raw: &str) -> &str {`

The text above the first section's heading, where that heading is the
one the plan reader finds: the first section `split_sections` returns,
the section reader the plan reader and `parse_edit_file` share. It is
not a scan of raw lines for the first that starts with `## `, which
would put the first task where the reader does not. A heading indented
by up to three spaces is still a heading, so it ends the preamble. A
`##` line inside a fenced block is code, and one in a blockquote or a
list item is quoted material, so neither ends it. An `Acceptance`,
`Done when` or `Success criteria` heading labels the criteria of the
section above rather than opening one, so it is not a section: above the
first section it stays in the preamble, which runs on to the next
heading.

When the reader finds no section, the preamble is the whole text. The
section reader's warnings are dropped here; the plan reader raises the
same ones when it reads the text.

The planner's judge checks the lines above the first task through this
function, so the judge and the reader agree on where that task begins.

## `.map_or(raw, |above| above.trim_end_matches(' ')),`

The reader's heading span starts at the `#`, or at a setext heading's
first character, after the up to three spaces its line may be indented
by. Those spaces are part of the heading's line, not of the text above
it, so they are trimmed and the preamble ends where that line begins.
The offset is one into the source the reader parsed, and it is valid in
`raw` as well: `parser_source` turns a lone CR into an LF byte for byte.

## `pub fn checklist_lines(raw: &str) -> Vec<usize> {`

The line, counted from 1, of every checklist box the plan reader's
parser marks. It runs that parser over `parser_source`'s text with the
reader's options and keeps each `TaskListMarker` event; it does not test
lines for `- [ ]`. So it agrees with the reader: a box in a quoted item,
a nested item or a numbered item is marked, `[x]` and `[X]` as well as
`[ ]`; a box inside a fenced or indented code block is not, and neither
is `[y]`.

A lone carriage return ends a line here as it does for the reader, since
`parser_source` has turned it into a line feed; a CRLF counts once.

It is one forward pass. The parser yields the markers in ascending
offset order, and `LineCounter`, the line counter below, walks the
text's bytes on from the previous marker's offset to each marker's,
never again from the start of the text and with no slice of it. So the
work stays linear in the text's length however many boxes it holds, as
every scan the planner's judge makes of a reply must be. The judge
refuses a plan with any line this returns.

## `pub fn text_item_lines(raw: &str) -> Vec<usize> {`

The line, counted from 1, of every list item the plan reader's parser
finds that holds text, in ascending order and each line once. An item
holds text when an `Event::Text` or `Event::Code` with a character that
is not white space lies inside it, at any depth, so an item whose only
text is in an item nested in it holds text too. An item's line is the
line where the parser starts it, at its `Event::Start(Tag::Item)`.

Like `checklist_lines`, it is one forward pass of that parser over
`parser_source`'s text with the reader's options, `md_options`, and its
lines are those of the line counter below. It keeps a stack of the open
items' lines and how many of them, from the outermost, are listed
already. Text with a character that is not white space lists each open
item not yet listed, outermost first, and an item's end takes it off the
stack. Items are listed in the order the parser starts them, so their
lines ascend; a line equal to the last one listed is skipped, which
gives `- - nested`, two items that start on one line, its line once.

The planner's judge counts an assumption only for such an item. The
judge's step 6 gives this function the whole plan, whose first lines are
the preamble, so the line numbers agree, and in the run of lines that
start with a hyphen and a space directly under the `Assumptions:` line
it counts a line only when this function lists it. Any other line above
the first task that starts so gets the problem that it is neither a
title line nor part of the assumptions. So a rule such as `- - -`, or an
item that holds only a link definition, such as `- [topic]: /notes`, or
only a comment, such as `- <!-- note -->`, is no assumption, though a
test of the line would count it: the parser finds no item with text
there, and the judge goes by the parser's reading.

## `struct LineCounter<'a> {`

The private line counter of `checklist_lines` and `text_item_lines`.
Each of them makes one over the text it parses, `parser_source`'s, and
asks it for the line at each box's offset, in the first, or at each
item's start, in the second. The counter holds the text's bytes as an
iterator, the offset it has reached and the line there; it starts at
offset 0 on line 1. Asked for an offset ahead of the one reached, it
walks the bytes between the two, adds the line feeds among them to its
line, and takes that offset as reached. Asked for an offset at or behind
the one reached, it walks nothing and counts no line. Either way it
gives the line it has reached.

So it walks the text's bytes forward once, however many offsets it is
asked for; the parser gives both functions their offsets in document
order, so each line is counted on from the last offset asked for, never
again from the start of the text. Neither function slices the text: an
offset is never used as an index into it, only to tell the counter how
far to walk. The counter counts line feeds alone, so a lone carriage
return, which `parser_source` has turned into a line feed, ends a line,
and a CRLF counts once.
