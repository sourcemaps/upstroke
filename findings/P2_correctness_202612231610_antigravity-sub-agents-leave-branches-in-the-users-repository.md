---
id: ANTIGRAVITY-SUB-AGENTS-LEAVE-BRANCHES-IN-THE-USERS-REPOSITORY
severity: P2
disposition: deferred
category: correctness
pr: 796
reviewed_sha: 9893c203b4dab5994e4d89a9e6bb4ba357abaedd
location: src/agent/antigravity.rs:107
provenance: pre_existing
first_bad:
guard: none yet, because no setting of the CLI was found that turns its sub-agents off
---

# Antigravity's sub-agents leave branches in the user's repository

`design/04_design_invariants.md` says that agents edit files and the engine owns Git. The
Antigravity CLI does not keep to that: it makes branches and worktrees of its own.

## Failure sequence

1. An Antigravity worker or reviewer starts a sub-agent in the CLI's `branch` or `share` mode. The
   model decides that. Rules on the tools that start a sub-agent did nothing when they were tried.
2. The CLI runs `git worktree add` in the checkout, which is a worktree of the user's repository. So
   the repository gets a branch `subagent-…` and a worktree entry, and the CLI's folder
   `~/.gemini/antigravity-cli/worktrees/` gets a folder.
3. The attempt ends, and all three stay. The user finds branches that no upstroke record names. Each
   further sub-agent of this kind leaves another three.

This was measured on Linux with `agy` 1.6.2 and 1.6.3 and Git 2.43.0, and not on another system. The
engine passes over worktrees that it does not know, so nothing was found that stops a later run.

## A lead for the change that takes this up

A value for Git's `worktree.guessRemote` that is not a boolean should stop every `git worktree`
command and nothing else. Set beside the adapter's other Git settings, it would keep the CLI from
making such a worktree at all. Nobody has tried it. It would also break a gate that uses worktrees
in the worker's own session. The other way is to remove, after an attempt, what its sub-agents left.

That change also removes the last sentence of the paragraph in `design/16_design_agent_adapters.md`
that begins with "Three things stay open".
