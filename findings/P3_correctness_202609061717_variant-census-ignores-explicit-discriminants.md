---
id: REVIEW212-VARIANT-CENSUS-IGNORES-DISCRIMINANTS
severity: P3
disposition: deferred
category: correctness
pr: 212
reviewed_sha: 2c6d93d66d6144d39a3b1414f2cc7f9b20910a4c
location: src/topology/effects/vocab.rs:1428
provenance: introduced_by_feature
first_bad: 5bb996971d9bc92eb6b1f71528b4a41cb6fcfde4
guard: the next change to `src/topology/effects/vocab.rs`
---

## Failure sequence

Location as first recorded: `src/topology/effects/vocab.rs:1428`,
`declared_variants` and the `is_variant_line` it counts with (as of the
reviewed sha).

Finding 8 of PR #212's frontier pass.

`is_variant_line` accepts a line only when, after stripping the trailing
comma and any `(..)` payload, the identifier begins with an ASCII uppercase
letter and **every remaining character is ASCII alphanumeric**. A variant
written with an explicit discriminant -- `Timeout = 2,` -- leaves
`Timeout = 2` as the identifier, whose remaining characters include a space
and `=`, so the line is not counted.

Add `Timeout = 2,` to `InjectionMode`, update the exhaustive matches the
compiler demands, and forget `InjectionMode::ALL`. `declared_variants` counts
2 where the enum now has 3, `InjectionMode::ALL.len()` is still 2, the two
agree, and `every_all_lists_every_variant_of_its_enum`
(`src/topology/effects/vocab.rs:1507`) passes. The census exists to catch
exactly that omission and cannot.

The positive control in
`the_census_reads_variants_and_not_the_text_that_looks_like_them` does not
reach the gap: its fixture holds `One,`, `Three(Payload),` and, in the
injected-violation half, `Four,` -- a simple unit variant and a tuple
variant, and no discriminant. Standards §12 asks a source instrument to be
exercised over the shapes its subject can take.

## What the change that takes this up should do

Count a variant whose line carries an explicit discriminant, by taking the
identifier as the text before the first of `=`, `(` or `{` and trimming it,
rather than by requiring the whole body to be alphanumeric. Then extend the
positive control's fixture with a discriminant variant and a struct-bodied
one, and witness the change by adding a variant to a real `pub enum` of the
file without touching its `ALL` -- the mutation the census is for -- rather
than by asserting the parser against a fixture the old parser also handles.

## At #436's close (2026-12-08, ruling r238): the text scanner missed generic enums and a qualified discriminant, and its fixture wrote into the checkout

#436, batch one of the Codex cleanup lane, took this finding up and closed unmerged after two review
rounds. Both rounds required changes: round one read `51a8cc62`, round two read `db8f82c3` on base
`d5aff4f5`. Round two's frontier JSON is
https://github.com/sourcemaps/upstroke/pull/436#issuecomment-7180295203 and its regression lens is
https://github.com/sourcemaps/upstroke/pull/436#issuecomment-7180295610. Quotations below are from
those two comments.

**What #436 changed.** Round one's `fa4f1332` loosened `is_variant_line` to accept a discriminant.
Round two's `bbffd939` replaced it with a token scanner over the blanked source: `declared_variants`
(`src/topology/effects/vocab.rs:1300` at `db8f82c3`) matches `pub enum <name> {` and counts the
variants in the body. It also added fixtures that `rustc` compiles. Its trailers name round one's
`PR436-VARIANT-CENSUS-MULTILINE-DISCRIMINANTS` and `PR436-VARIANT-FIXTURE-VALIDITY`.

**It missed generic enums.** The scanner requires `{` right after the enum's name, so
`pub enum Added<T> { .. }` is never read, and an added generic enum passes where master's census
fails (witnessed at the base, `d5aff4f5`). Frontier P3 `PR436-CENSUS-SKIPS-GENERIC-ENUMS`, at
`src/topology/effects/vocab.rs:1307` as of `db8f82c3` (its title, failure sequence and witness):

> The census silently skips public generic enum declarations

> Add and re-export `pub enum Added<T> { Item(T) }` -> the scanner skips the header because the name
> is followed by a generic parameter list -> the expected set of eleven enums still passes

> Compiled the added enum with rustc 1.85.0 and inserted it into an in-memory copy of the reviewed
> vocab.rs. The exact head scanner returned identical names and counts before and after insertion.

Regression lens, item 2:

> **The enum census silently accepts a twelfth public enum.** I added and re-exported
> `pub enum Envelope<T> { Value(T) }` in isolated copies of both revisions, leaving the expected
> eleven names untouched. `every_all_lists_every_variant_of_its_enum` exited `101` on the base and
> `0` on the candidate. The new parser requires `{` immediately after the enum name, so it skips a
> declaration with generic parameters.

**It missed a qualified discriminant.** A comma inside a qualified path's type arguments reads as a
variant separator. Frontier P3 `PR436-CENSUS-QUALIFIED-DISCRIMINANT-COMMA`, at
`src/topology/effects/vocab.rs:1316` as of `db8f82c3` (its title, failure sequence and witness):

> A qualified constant after unary negation adds a phantom variant

> Add `Timeout = !<u8 as Number<u16, u32>>::VALUE` and include Timeout in ALL -> scanner treats the
> type-argument comma as a separator -> census reports four variants against three correct ALL
> entries

> Compiled the three-variant fixture with rustc 1.85.0 and ran the exact head scanner and blanker.
> The count assertion failed with four instead of three.

**Its fixture wrote into the checkout.** The fixture compiler runs `rustc` with its working
directory set to `CARGO_MANIFEST_DIR` (`src/topology/effects/vocab.rs:1473` at `db8f82c3`), and
`rustc` creates a temporary directory there. Frontier P3 `PR436-CENSUS-FIXTURE-WRITES-IN-CHECKOUT`
(its title, failure sequence and witness):

> The new compiler fixture fails with a read-only source checkout

> Run the compiled test harness with the source checkout mounted read-only -> rustc tries to create
> an rmeta directory in the checkout -> the census test reports a valid fixture as a compile failure

> Ran the reviewed binary's the_census_counts_outer_declarations_across_formatting_and_discriminants
> test in the read-only sandbox. It exited 101 because rustc could not create its rmeta directory.

Regression lens, item 3:

> **The census fixtures now require a writable checkout.** Both fixture tests exited `101` on the
> read-only checkout. Even with `-o -`, rustc creates an `rmeta…` temporary directory in its working
> directory, which the helper sets to `CARGO_MANIFEST_DIR`. I reproduced the write on Rust 1.85.0
> and 1.97.1. The compiler should run in a per-test temporary directory.

**Its records.** Frontier P3 `PR436-ENUM-REPAIR-TRAILER-ATTRIBUTION`, at `findings/PROCESS.md:682`
as of `db8f82c3` and `b87a43ac` alike, on `bbffd939`'s two `Finding:` trailers (its title, failure
sequence and witness):

> Two trailers cause the documented lookup to miss both enum repair IDs

> Record both repair IDs as Finding trailers on bbffd939 -> Git renders them as one comma-separated
> field for the documented lookup -> neither ID resolves to its repair commit

> Ran the documented git log trailer format and exact awk comparison over base..head. Both enum
> repair IDs returned no commit.

The regression lens, on #436's body:

> Its mutation receipts name `last_task_key` and `is_variant_line`, both removed since round one.
> Those receipts need their original SHA or replacement evidence.

**What the change that takes this up should do, in addition to the section above.** A census that
reads source text has to handle the declaration shapes the compiler accepts, generic parameters and
type arguments and qualified paths inside a discriminant among them. Each shape needs a witness that
fails on the old scanner. Any `rustc` fixture has to run in a per-test temporary directory and write
nothing to the checkout. r238 reads the owner's direction that this finding waits "until we have
compiler checked design"; r238 marks that match as its own inference. #436's `fa4f1332` and
`bbffd939` remain on the kept branch for reference; neither is on master.
