---
id: RUN-WITHOUT-HOME-USES-A-SHARED-FOLDER
severity: P2
disposition: deferred
category: security-trust
pr:
reviewed_sha: 56820b0dbb4f6531c70298a3f34949bc4c93cc82
location: src/engine/topology/entry.rs:165
provenance: pre_existing
first_bad: dc564758ae90f179b93d915aa28d785d11eacb63
guard: the pull request that files it
---

# A run without a home folder keeps its private files in a shared folder

## Failure sequence

1. An operator on a machine with other local users starts `upstroke run` with neither `HOME` nor `USERPROFILE` set.
2. `default_private_root` in `src/rundir.rs` finds no home and answers with `upstroke` under the system's temporary folder, normally `/tmp/upstroke`. `prepare_fresh` takes it as the run's private root.
3. The checks on that root look at whether it is a folder and whether its name is UTF-8. None looks at who owns it or who may write in it.
4. Another user who made that folder first owns it. They can rename and replace what is in it: the worktrees where workers edit and gates run, and the run's reviews and settings.

5. `upstroke resume` of a run with a log of schema 1 to 3 takes the same folder for one file, `git/recorded-objects.gitconfig`, which it writes and which Git then reads as settings for the checkout (`src/engine/resume.rs:57`).

Steps 1 to 4 were seen at `56820b0d` with the folder made first and open to everybody, which stood in for one that another user owns: the run was admitted, finished, and wrote its private half and its worktrees there. Step 5 was read in the code. On macOS and Windows the temporary folder is normally the user's own; neither was tried.

## What the change that takes this up should do

Refuse a new run when neither variable is set, before anything is locked or created, as `upstroke capacity serve` does. Refuse the resume of an older run in the same way. A resumed schema-4 run keeps the folder its log records.
