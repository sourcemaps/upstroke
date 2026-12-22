---
id: PR326-A-SPELLING-THE-FILESYSTEM-EQUATES-READS-REPLACEMENTS-IN-THE-MANAGED-REPOSITORY
severity: P1
disposition: accepted-risk
category: correctness
pr: 326
reviewed_sha: 13e03389585405289c022e5bcb2ff5d00c3327cc
location: src/runner/host/environment.rs:309
provenance: fix_regression   # corrected on the owner's ruling of 2026-09-29: at master d6f65cbb the gate passes through the missed spelling, and #326's repair makes it fail; the Provenance section gives the measurement
first_bad: b2e6dc60c45916b57759ff5bc310a86a3f511bc1   # the path-scoped include it escapes; prior finding LEGACY-WORKSPACE-V1-RUNNER-READS-THE-REPLACED-GRAPH-OVER-A-RECORDED-SNAPSHOT
guard: a report of a role that names a Git directory with such a character without meaning to
---

## What is left

A v0.1 role reads the replaced graph over a snapshot the v0.1 workspace wrote from the recorded one, so the
producer and the role disagree, where the role names its Git directory in a spelling that the filesystem equates
and the conditions do not match. In a component that holds a byte outside ASCII each run of such bytes, with the
ASCII character before it unless that is a dot, is matched by a wildcard; every other character
of the path is matched as itself, a letter in either case where its directory folds case. Four kinds of spelling
are left:

1. a character matched as itself, written as a look-alike: the Kelvin sign for `k`, the long s for `s`, `ß` for
   `ss`;
2. a letter matched as itself that joins the character before it: `ß` for `ſs`, where the wildcard covers `ſ` and
   not the `s`;
3. a run whose only character outside ASCII the filesystem reads as an ASCII one, U+037E as `;`, U+1FEF as the
   grave accent and, where it equates compatibility forms, `²` as `2`, or ignores, such as a zero-width joiner;
4. a character the filesystem ignores, such as a zero-width joiner, that the role's spelling adds where no wildcard
   takes it up: inside `repo`, or between the two dots of `..é`. The directory's own name need not hold one.

The test `a_role_reads_the_recorded_graph_of_a_repository_under_an_accented_path_in_every_spelling` witnesses the
spellings that are matched.

## Measurement

With an entirely ASCII repository path on a case-folding ext4 mount (`mkfs.ext4 -O casefold`, a `chattr +F`
directory), `worktrees` with the Kelvin sign, U+212A, for its `k`, and with the long s, U+017F, for its last `s`,
name the same directory as `worktrees`, and a linked worktree's Git directory named through either read the
replacing blob at `6acf1216` and at `c453705f`, on Git 2.41.0 and 2.43.0 (plain Git over each constructor's
conditions, `git --git-dir=<spelling> cat-file -p`; `WORKTREES` read the recorded one at `6acf1216`). The other
kinds follow from the pattern and from Unicode's folding and normalization; no filesystem was mounted for them. For
the fourth, ext4's own comparison (`libext2fs`) equates `repo` and `..é` with the same names holding an added
U+200D, and on both versions of Git the conditions match neither of those spellings.

## Cause

`matched` (`src/runner/host/environment.rs:309` at `13e03389`) spells a folding component's ASCII letters as
classes of both cases and leaves every other byte literal. Git's `includeIf.gitdir:` is a byte pattern over the
realpath of the command's Git directory, and on Linux that realpath keeps the spelling it was given, while the
filesystem, not Git, decides which other spellings name the same directory. `matching` writes wildcards only for
runs of bytes outside ASCII.

## Reachability

It needs live replacements in the managed repository, a filesystem that folds those characters onto ASCII ones or
ignores them (measured on case-folding ext4 only), and a role, its tools or its gate command that names the Git
directory explicitly in such a spelling, through `--git-dir`, `GIT_DIR` or a path built from input. A gate that let
Git find the repository from its working directory read the recorded bytes in every run.

## Provenance

`fix_regression`, on the owner's ruling of 2026-09-29, which corrected an earlier `pre_existing`. At master
`d6f65cbb` both the producer and the roles read replacements, so the gate passes in every spelling; the recorded
producer of #326 (`a9535c42`) and the include it escapes, added at `b2e6dc60` (round 4), make the missed spelling
fail. The measurement reproduces at `c453705f` as well as at `6acf1216`, so it predates round 6. The prior finding
for this consumer disagreement is `LEGACY-WORKSPACE-V1-RUNNER-READS-THE-REPLACED-GRAPH-OVER-A-RECORDED-SNAPSHOT`.

## Accepted risk

No case or Unicode conversion turns an ordinary letter into the Kelvin sign or the long s, so a role has to write
one deliberately, and a role that wants replacements can already turn them on. The only alternative that closes it
takes `git replace` away from every other repository the roles read, for every managed repository on a disk that
ignores case, because `worktrees` itself holds a `k` and an `s`.

The same holds for `ß`, which no conversion makes from `ss` or `ſs`. The third kind can come about unmeant:
normalization itself turns U+037E and U+1FEF into ASCII, and a tool may drop a character the filesystem ignores.
The directory's name has to hold such a character first. The fourth asks nothing of the directory's name, but no
case or Unicode conversion adds a character the filesystem ignores: a role writes it, or copies a path that holds
it.

Decided on the owner's behalf on 2026-12-22 by ruling r449, continuation 1 (Claude Opus 5.6 at max), under the
owner's words of 2026-12-22T00:21:08Z: 'for all decisions use opus on max, or astra on max'. Ruling r443 of the
same day, under the same words, extends this to the all-ASCII components of a path that also holds other ones.
Ruling r444 of the same day, under the same words, extends it to the first three kinds, and its continuation 1 to
the compatibility forms of the third and, by its rule for a spelling found after it, to the fourth.
This does not record that the owner read or accepted this item.

It is an exception to the rules in `MAINTAINING.md` step 5 and `findings/PROCESS.md` that a reproduced finding is
fixed or rejected. To undo it: set `core.useReplaceRefs=false` without a condition whenever the disk ignores case,
and set the disposition back to `deferred`.
