---
id: CLAUDE-FILE-TOOLS-WRITE-OUTSIDE-THE-CHECKOUT
severity: P2
disposition: deferred
category: security-trust
pr: TBD
reviewed_sha: 4cab7a9c27d2920cef1c1b35f1e77abfff088787
location: src/agent/claude.rs:192
provenance: pre_existing
first_bad: 37ba19c16a5f1e89657b7ae52aa74ff41b67b682
guard: the change that limits a Claude Code worker's file tools to its checkout and its ordered artifacts and closes the CLI's own ways to write elsewhere for a worker and a reviewer, with tests that compare the whole lists of allowed and denied rules for both profiles
---

# A Claude Code worker's file tools write outside its checkout

## Failure sequence

1. `permission_settings` allows an edit profile the tools `Edit`, `Write` and `NotebookEdit` by
   their bare names. A bare name allows the tool on every path that no other rule refuses.
2. A worker calls one of them on a path outside its checkout: a file in the home folder, a file in
   another task's worktree, a file in the main checkout, or a file in the run's own folder that its
   task did not order.
3. Claude Code writes the file. The engine captures the checkout alone, so the write is not in the
   diff that gates and reviewers judge, and nothing in the run reports it.

The CLI has two more ways out, and they are open to a read-only reviewer as well as to a worker.
A session can open a Git worktree, which writes in the main repository. It can also write Markdown
in Claude Code's own memory folders, `projects/<repository>/memory` and `agent-memory` in its
configuration directory, where the user's own sessions read it.

## Measured

Linux, Claude Code 2.1.263 and 2.1.356, 2026-12-23, offline, with a stand-in for the model service.
With the settings file upstroke writes today, the writes of step 2 all land, and so do a worker's
and a read-only reviewer's `MEMORY.md` in both memory folders. A shell start-up file, Git's own
folder and the CLI's settings folder are refused by the CLI itself.

Not measured: macOS, Windows, other versions of Claude Code, a real container.

An output artifact that a task orders lies outside the checkout too, in the run's `.upstroke`
folder, so a repair has to keep that write.
