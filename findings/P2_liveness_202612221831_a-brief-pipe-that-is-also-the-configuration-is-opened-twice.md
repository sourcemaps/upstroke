---
id: PR798-BRIEF-REOPEN
severity: P2
disposition: deferred
category: liveness
pr: 798
reviewed_sha: ad127570e8da81152d82541fb0b93e074350fe6a
location: src/planner/prepare.rs:185
provenance: introduced_by_feature
first_bad:
guard: the change that builds drafting, or one that makes the loader refuse a configuration file that is not a regular file
---

# A brief pipe that is also the configuration is opened twice

## Failure sequence

1. The current directory holds a named pipe with the configuration file's default name.
2. The same pipe is given to `--brief`, with no `--config`.
3. One writer sends a line that is valid as a brief and as configuration, and closes.
4. The brief is read and accepted.
5. The configuration loader then opens the same pipe again. It waits for a writer that never comes.

## What is known

- No lock is held and nothing is spent. An interrupt ends the wait.
- Every command that loads its configuration waits in this way on such a pipe.

## What the change that takes this up should do

Read a file once when it is both the brief and the configuration, or refuse a configuration that is
not a regular file. Do it in the loader and for every command. Show with a test under a deadline
that the command ends.
