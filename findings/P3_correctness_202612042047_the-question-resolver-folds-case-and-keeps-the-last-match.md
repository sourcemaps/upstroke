---
id: QUESTION-RESOLVER-FOLDS-CASE-AND-KEEPS-THE-LAST-MATCH
severity: P3
disposition: deferred
category: correctness
pr: 435
reviewed_sha: d62550f1f7779ac683594f003b1b9d931f1d82bc
location: src/engine/topology/observe.rs:491
provenance: pre_existing
first_bad:
guard: a resolver test with two open questions whose ids differ only in case, asserting that upstroke answer with one id answers that question and no other
---

# The question resolver folds case and keeps the last match

## Failure sequence

1. A run's log holds two open questions whose ids differ only in ASCII case, `q-A` and `q-a`.
2. `upstroke answer q-A` resolves the id through `observe::open_question_candidates`
   (`src/answer.rs:181`), which loops over the run's open questions
   (`src/engine/topology/observe.rs:484-496`).
3. Each open question whose id equals the wanted one ignoring ASCII case replaces the exact match
   kept before it: `if id.eq_ignore_ascii_case(wanted) {` and then
   `candidates.exact = Some(found);` (`src/engine/topology/observe.rs:491-492`).
4. The exact match kept is the last such question in the loop's order, here `q-a`. The answer is
   recorded for `q-a`, another task's question, and `q-A` stays open.

The legacy resolver does the same over a run's question file names: `legacy_candidates`
(`src/answer.rs:148`) keeps the last name equal to the wanted id ignoring case
(`src/answer.rs:169-170`). Neither loop records that two questions matched.

## Where it was seen

#435 (`upstroke decide`, closed unmerged on 2026-11-29), round four, frontier pass at its head
`4ab46b80`, witness `round4_offline_apply_exact_id`: `decide` and `answer` ran in sequence, the
proposal returned `q-A` and the published answer `q-a`
(`~/selfhost-d1-20261125/evidence/review-frontier-4ab46b8.md:33`); both passes graded it, and the
note records that the regression pass reproduced it with replay-valid `q-A` and `q-a`. #435's
triage named it `PR435-EXACT-PROPOSAL-ANSWER-HANDOFF` and graded it P1 as that pull request's
handoff (`~/selfhost-d1-20261125/evidence/round4-triage.json`, `distinct[1]`, SHA-256
`3cb3366dd866bd56fa8506d9065efc13a6cb688f7f2ba5ba7601eec119a6530f`). Ruling r182's design note
lists it among master's own, filed and not fixed
(`~/selfhost-rulings-20261113/r182-research-agents-design-note/decision.md:197`). Its records
worker wrote it up on master `a35414ea`, where the resolver's lines were 486 and 487; they are 491
and 492 at `d62550f1`, which this record cites.

## What is established, and what is not

- Established on master `d62550f1`: both resolvers compare ids ignoring ASCII case and keep the
  last equal one (the lines above).
- Established on #435's head: with `q-A` and `q-a` open, `answer q-A` answered `q-a`
  through this code.
- Not established: a route on master that puts two such ids in one run.
  *Inferred, not established:* the engine mints question ids only as `q-` and a ULID
  (`src/interaction.rs:124-126`), so it needs a log with hand-written ids.
- Graded P3 here. The note leaves master's grade to the findings pull request; #435's P1 graded
  that feature's handoff, and no route on master to two such ids is established.

## What the change that takes this up should do

Resolve an id that matches one question exactly, byte for byte, to that question, and refuse an
id that matches more than one question ignoring case, naming them, rather than keep the last; in
both resolvers, with a test that opens two questions whose ids differ only in case and asserts that
`upstroke answer` with one id answers that question and no other.
