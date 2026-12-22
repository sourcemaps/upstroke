---
id: A-COMMITTED-LINK-TAKES-A-GATE-OUT-OF-ITS-CHECKOUT
severity: P1
disposition: deferred
category: correctness
pr:
reviewed_sha: 39675bf31ad32ddc2504dae652c5c0fda1d56cb9
location: src/workspace_manager/objects.rs:68
provenance: pre_existing
first_bad:
guard: the repair in the pull request that files this record
---

# A gate follows a link a worker made to the operator's installed packages, and `npm ci` empties them

Found on 2026-12-22, while a change to the derived gates was checked. Shown in a whole run of upstroke by the repair's
own test on the commit above, and by hand with Git 2.43.0 and npm 10.9.8.

## Failure sequence

    a project ignores its installed packages by a pattern with a slash at its end, `node_modules/`
    -> a worker's checkout holds no packages, so the worker links the operator's folder into it
    -> `git add -A` captures the link, because a pattern with a slash at its end matches a folder and not a link
    -> the gates' fresh checkout holds the link, and it leads into the operator's checkout
    -> a gate `npm test` passes on the operator's packages, which are not part of the change
    -> a gate `npm ci` ends with 0 and leaves the operator's own folder empty

With the pattern `node_modules` Git ignores the link, and nothing is lost. A link to any other place takes a gate there
in the same way, and once merged it does so for every later task.

Two changes can also lead a link out only together. One adds a link that stays inside by way of a folder, the other makes
that folder a link to the top of the checkout. Each passes alone, and the gates of the check on the moved head follow the
link out.

Any worker that can start a program can make a link. A Codex worker has a shell. Claude Code and Copilot workers get file
tools and the gate commands, and a gate command runs a build or test script that the worker wrote.

## Repair

Before the gates of an attempt run, and before those of a change that is checked again on a moved head, follow the links in
the checkout. When one leads out and the change added it or altered anything on its way, fail the change like a red gate,
run nothing, and tell the worker which link it is. A link the operator committed before the run, with nothing on its way
changed, stays the operator's own.
