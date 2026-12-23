---
id: MOUNT-CHECK-READS-THE-START-FOLDER
severity: P3
disposition: deferred
category: security-trust
pr:
reviewed_sha: 7af5db59d680bb39d98666c2fc49919b82ee08c0
location: src/engine/topology/entry/checks.rs:283
provenance: pre_existing
first_bad:
guard: the repair in the pull request that files this record
---

# A mount of the checkout passes when a run starts below the top level

Found by a separate code review on 2026-12-22, not by a pull request's review.

## Failure sequence

    upstroke.toml uses the container runner and names a `[runner]` mount whose source is a folder of the repository, such
    as `/srv/shop/other`
    -> from `/srv/shop` the run is refused, because a mount may not reach the repository it integrates into (design 26)
    -> from `/srv/shop/widget` the check binds `widget` as the repository root, so `other` does not overlap it
    -> the mount is accepted, and a container gets the operator's own checkout, writable if the mount says so

    a resume started from `/srv/shop/widget` repeats the same check over the recorded mounts, with the same result

The mount is the operator's own setting, no worker can bring it about, and the Git directory stays withheld in every
case. That is why this is a P3.

## Repair

`checkout_mount_context` already opens the workspace and reads the Git directories from its top level. It binds that top
level as the repository root too, in place of the folder the command was started in. A fresh run and a resume share the
function.
