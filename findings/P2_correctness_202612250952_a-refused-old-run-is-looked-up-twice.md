---
id: PR819-LEGACY-REFUSAL-PREFIX-DRIFT
severity: P2
disposition: deferred
category: correctness
pr: 819
reviewed_sha: 7a7cec2db3b10fdd35cc369f1ab1a94b2e238c5b
location: src/engine/resume.rs:68
provenance: introduced_by_feature
first_bad: 8af0486a959c0ea50295ecabc1864e67b10e25d5
guard: the change that retires the sequential engine (v0.2)
---

## Failure sequence

Established by reading, not by a run. Both parts need the run folders to change while `resume`
starts.

1. Two branches hold different runs whose ids begin alike. `upstroke resume` gets that short
   beginning on the branch with the schema 3 run. `route_resume` looks the id up, reads the run's
   log, finds an old schema and returns `None`, without the id it found.
2. Another command switches the checkout to the other branch, where the only match is a schema 4
   run.
3. `resume_harness` looks the short id up again for its refusal. The refusal names the schema 4
   run's log, says that it isn't the log of a schema 4 run and that it is from an older build, and
   tells the user to start a new run. That run could have been resumed.

`route_resume` also returns `None` when it can't read the schema in the log's first line, and drops
the reason. If the log changes to such a state after the first lookup, and the second lookup finds a
run again, the same refusal calls that run one from an older build.

The refusal starts no worker and writes nothing. The double lookup is older than this pull request:
before it, the sequential engine looked the id up again and read the log itself. The refusal that
names an older build came with it.

## What the change that takes this up should do

Look the run up once, and have every refusal name the log that was read. Say that a log's first line
can't be read when that is the reason, and not that the run is from an older build.
