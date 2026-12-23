---
id: LINKED-RUNS-LETS-A-MOUNT-REACH-A-PRIVATE-HALF
severity: P2
disposition: deferred
category: security-trust
pr: 353
reviewed_sha: 56820b0dbb4f6531c70298a3f34949bc4c93cc82
location: src/runner/container/resolve.rs:222
provenance: introduced_by_feature
first_bad: 8dd66c194900374dfd9ed5e435cb31a22ee55bba
guard: the change that withholds the directory the private root's runs entry names from every configured mount
---

# A linked runs directory lets a mount reach another run's private half

## Failure sequence

The private root's `runs` entry is a link to a directory elsewhere, which run creation follows and start-up accepts. A `[runner]` mount names, as its source, another run's private half, by the link's spelling or by its own. `MountContext::bind_with` withholds the resolved private root and nothing that `runs` resolves to, the source resolves to a path outside the private root, and no exclusion overlaps it. The mount is recorded, and every role's container receives that other run's private artifacts and worktrees, writable for implement and gate roles when the mount is. Design 26 section 6 says that a source inside the private root, and so in any run's private half, is refused. A resume and each container runner ask the same function, so none of them refuses it either. Reproduced at the reviewed commit through `resolve_mounts`: with a plain `runs` directory the same two sources are refused.

## What the change that takes this up should do

Withhold what `runs` resolves to beside the private root itself, in the one function that every caller binds through. A link at `runs` stays accepted: it is the operator's storage.
