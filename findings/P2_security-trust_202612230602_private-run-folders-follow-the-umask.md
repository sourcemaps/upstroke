---
id: PRIVATE-RUN-FOLDERS-FOLLOW-THE-UMASK
severity: P2
disposition: deferred
category: security-trust
pr: TBD
reviewed_sha: 4cab7a9c27d2920cef1c1b35f1e77abfff088787
location: src/workspace_manager/root.rs:145
provenance: pre_existing
first_bad: dc564758ae90f179b93d915aa28d785d11eacb63
guard: the change that sets the mode of the two private folders a run makes
---

## Failure sequence

On Linux and macOS a run makes two private folders under the user's `.upstroke` folder: the run's private half, with its transcripts, reviews and gate logs, and its execution root, with its checkouts. Both are made with the mode the umask gives them.

The user works under umask 022, in a home folder that other local accounts may enter. Both folders get mode 0755. Another local account can then read the run's checkouts, transcripts and reviews, also those of a project the user keeps in a closed folder.

The second place is `src/rundir/publication.rs:201`, where the private half is made. It has followed the umask since the commit `first_bad` names. The execution root has done so since 7a83e698824ee516b71d31c6728b64149f5642a0.

## What the change that takes this up should do

Give each of the two folders mode 0700 directly after the run makes it, whatever the umask, also when a resume has to make its execution root again. A folder that is already there keeps its mode, and so do the folders above the two. Windows is not affected.
