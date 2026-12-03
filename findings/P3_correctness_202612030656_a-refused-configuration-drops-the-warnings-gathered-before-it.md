---
id: CW-05
severity: P3
disposition: deferred
category: correctness
pr: 475
reviewed_sha: a3bc646f888928edc2b3c1a6234beb5ec5b2908e
location: src/config.rs:551
provenance: pre_existing
first_bad: 170cf078699597df540282f8cd4bd688bdb68f64
guard: a loader test giving a pools file one warning and then a refusal, asserting that the refusal comes back with the warning; and a capacity --windows test asserting that the warning prints before the error line
---

## Failure sequence

The configuration loader the capacity report uses (`src/config.rs:551`) gathers warnings while it reads the pools file and, when the file is then refused, gives back the refusal alone: the warnings it gathered are dropped. A pools file whose first pool misspells `profile` as `profiel` and whose second pool's `kind` is invalid makes `upstroke capacity --windows` print only the refusal; the first pool's warning shows once the second pool is fixed. A refused configuration asks no pool, so no reading is affected. The frontier review of pull request 475 reported it at the reviewed commit as CW-05 (P2), and the operator's triage reproduced it there. The loader is master's, unchanged by that pull request, so ruling r198 files it as P3, and design 18 now states what a refused configuration prints.

## What the change that takes this up should do

Give the gathered warnings back with the refusal, so that each command prints them before its error line, and drop design 18's sentence that a refused configuration prints only the refusal. Add the guard this file names. Then delete this file.
