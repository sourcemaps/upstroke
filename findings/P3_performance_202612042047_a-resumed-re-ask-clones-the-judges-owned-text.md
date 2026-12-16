---
id: PR470-JUDGE-TEXT-REDUNDANT-COPIES
severity: P3
disposition: deferred
category: performance
pr: 470
reviewed_sha: 5c9bb8ca84bab8156f56a46166413990c2f5e7c4
location: src/review.rs:589
provenance: introduced_by_feature
first_bad:
guard: "a change of its own to ask_twice in the review module, after #470: the owned re-ask moved into the resumed request and the reply detail borrowed at the judge's call"
---

# A resumed re-ask clones the judge's owned text, and the reply detail is cloned for a judge that borrows it

## Failure sequence

1. A judge returns `Judged::Reask(text)`, and `ask_twice` keeps the owned `String` as `reask`
   (`src/review.rs:763`, and `:823` in the other acceptance arm).
2. The second invocation resumes the session, and its prompt is `reask.clone()`
   (`src/review.rs:589`): both buffers live through that last call, which is the re-ask's last
   consumer.
3. Each reply's detail is cloned before the judge reads it,
   `let answer = outcome.detail.clone().unwrap_or_default();` (`src/review.rs:748`), though the
   judge takes a borrow (`judge(&answer)`, `src/review.rs:751`), even for a late reply the strict
   mode then discards.

Raised by #470's first review pair at `5c9bb8ca`, in both lenses: the frontier as this id, citing
`standards/06_standards_ownership_mutation_resources.md:22` ("`clone()` MUST NOT be used to satisfy
the borrow checker"); the regression lens, the re-ask half only, as
`PR470-RESUMED-REASK-COPIES-OWNED-PROMPT`, this finding's alias, suggesting `std::mem::take`. Saved
texts: `~/selfhost-plan-prompt-20261201/pr2/evidence/review-frontier-5c9bb8c.md` and
`~/selfhost-plan-prompt-20261201/pr2/evidence/review-regression-5c9bb8c.full.md`; triage
`~/selfhost-plan-prompt-20261201/pr2/evidence/triage-1.md:15`. Read only, no witness. #470's ledger,
merged with it as `1cd1f3df`, carries it `deferred`; the note records why: the repair needs
production lines in `ask_twice`.

## On master

At `d62550f1` the lines are as cited. The re-ask copy is #470's own; master's default judge still
answers a parse failure with `Judged::Reask(REASK_PROMPT.to_owned())` (`src/review.rs:870`). The
detail copy is older: the same `let answer` line is once on master before #470's merge
(`1cd1f3df^1`) and once at `d62550f1`.

## What the change that takes this up should do

Move the owned re-ask into the resumed request, by move or `std::mem::take`, instead of cloning it,
and borrow the reply detail at the judge's call instead of cloning it; a change of its own to
`ask_twice`, not pull request 4 of the `upstroke plan` series, which, the note records, ruling r180
lets change `ask_twice`'s visibility and nothing else.
