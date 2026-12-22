---
id: R375-PAID-POOL-FAILOVER
severity: P1
disposition: deferred
category: security-trust
pr: TBD
reviewed_sha: 7af5db59d680bb39d98666c2fc49919b82ee08c0
location: src/engine/assembly.rs:208
provenance: pre_existing
first_bad: 529ef606c4b6423b729ac414ac23e14e56d951fd
guard: the change that drops paid pools from the candidate list of a schema-4 run
---

## Failure sequence

A schema-4 run reads its pools from the pools file. Each pool has one of five kinds.
`SubscriptionWindow`, `RequestPool` and `Unmetered` are included: work on them costs nothing
beyond what the operator already pays. `Credits` and `ApiKey` are the kinds an operator marks as
paid, and work on them can cost money of its own. `FrozenPlans::pools_for` returns every pool the
file lists for an agent, in file order, of any kind. `FrozenPlans::pool_for` returns the first
listed pool, of any kind.

Take a pools file that lists two pools for one agent: a subscription pool and a paid pool, either
`Credits` or `ApiKey`.

(a) The subscription pool is listed first. The first attempt runs on it and is rate limited.
`FrozenPlans::pools_for` returns both pools, and the paid pool is not held exhausted. So the attempt
is settled for a retry, and the next attempt starts on the paid pool. Nobody asks the operator. The
run has moved its worker onto a pool that can spend the operator's money.

(b) The paid pool is listed first. The first attempt of the run starts on the paid pool, even
though the subscription pool is free. A reviewer also takes its agent's first listed pool, through
`FrozenPlans::pool_for`, whether that pool is paid or not.

Both orders were reproduced on the reviewed commit, for both paid kinds, with a fake runner over the
real assembly. Nothing on record shows that anyone was billed.

`first_bad` is 529ef606c4b6423b729ac414ac23e14e56d951fd because it is the first commit in which the
attempt after a rate limit can take another listed pool. Commit
c73910e51743a770a19928f223cd3115b7dcc7c8 later made that retry immediate. (b), taking the first
listed pool of any kind, is older than both commits.

## What the change that takes this up should do

If the file lists any included pool for the agent, leave out every paid pool, including one that
has a budget. This applies to the pools a run starts on and fails over to, to the pools a deferred
task waits on, and to a reviewer's pool and profile.

An agent that lists only paid pools, or no pools, is served as it is now. A retained attempt's retry
stays on the pool its session ran on. The checks pre-flight makes do not change.

Schemas 1 to 3 are resumed by the legacy coordinator. They never fail over and are not part of this
finding.
