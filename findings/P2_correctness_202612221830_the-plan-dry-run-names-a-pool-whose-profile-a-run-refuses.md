---
id: PR798-UNUSABLE-POOL-PROFILE
severity: P2
disposition: deferred
category: correctness
pr: 798
reviewed_sha: ad127570e8da81152d82541fb0b93e074350fe6a
location: src/planner/prepare.rs:198
provenance: introduced_by_feature
first_bad:
guard: the change that builds drafting, which must check the profile before it starts an agent
---

# The plan dry run names a pool whose profile a run refuses

## Failure sequence

1. The pools file gives the reviewer's agent, Claude Code, a pool of kind `subscription-window`
   whose `profile` is a relative path.
2. The loader accepts it.
3. The dry run names that pool and exits 0.
4. A run refuses the same profile before it starts an agent. The refusal comes from the sign-in
   module of the host preflight.
5. The same holds for a missing profile directory, for a profile of another agent, and for any
   profile while `CLAUDE_CODE_OAUTH_TOKEN` is set.

## What is known

- The dry run starts no agent and spends nothing.
- Design section 18 says that the dry run does not check the profile.

## What the change that takes this up should do

Use the run's own profile check, not a second copy of it. Refuse in its words before anything is
asked.
