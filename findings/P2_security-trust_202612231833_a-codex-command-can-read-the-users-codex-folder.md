---
id: PR817-SANDBOX-READS-CODEX-HOME
severity: P2
disposition: deferred
category: security-trust
pr: 817
reviewed_sha: 23e55a0a30c9d234ef1ecc7805a1e9ac16491edd
location: src/agent/codex.rs:346
provenance: pre_existing
first_bad: f27020d6102320d82c4673e2bf77da7aae29aafe
guard: the change that keeps a Codex attempt's commands out of the user's Codex folder on Linux; design section 20's sentences on what a command can read change with it
---

# A command in a Codex attempt can read the user's Codex folder

## Failure sequence

1. A user runs upstroke with Codex as the worker or the reviewer. Their Codex folder can hold
   the sign-in file, saved sessions, the history and, with memories on, Codex's notes.
2. upstroke names Codex's sandbox and its permission profile. That limits what a command writes. On
   the host runner it lets a command read every file the user can, in a read-only attempt too,
   unless an administrator's configuration denies the read. Measured on Linux outside WSL, the
   sandbox hides three things: the computer's own `/dev` behind a small one, the processes
   outside the sandbox in `/proc`, and Codex's own socket folder. The rest of `/` stayed in place,
   and a file outside the checkout was read.
3. Text in the repository, or in the change under review, asks the model to print one of those
   files. The command runs without a question, and its output goes to the model.
4. From there it can reach the change, the reviewer's reply, or an MCP server the user configured.

A `[permissions]` profile with which the user denies such reads does not help by itself, because the
command line names another one. An administrator's `requirements.toml` can deny them.

## Measured

Linux, codex-cli 0.177.1, 2026-12-23, with a stand-in for the model service: a worker and a
reviewer, new and resumed. A command printed the notes, the history, a saved session and the
sign-in file. A new worker's command printed `config.toml` too.

The three things hidden: Linux outside WSL, 2026-12-25, `codex sandbox` alone, read-only and
workspace-write.

Not measured: macOS, Windows, other Codex versions.

## Why it is open

The owner was asked whether #817 may merge, once repaired, reviewed and green, with this one known
gap written in the documents and filed as an open security P2. Their answer, 2026-12-23T19:27:34Z:
"yes to all, but we can include the repair in v0.2.0 I dont mind". This is an exception to the rule
on open security findings, for #817 and this finding only. The repair is a separate pull request.

## What the change that takes this up should do

On Linux, give the attempt a permission profile of upstroke's own that denies what is in the Codex
folder, entry by entry and by the real path of a linked one, and that carries over the four
`[sandbox_workspace_write]` settings from the user's and the administrator's files. `packages` has
to stay readable: Codex's own installer puts Codex there, and the sandbox starts Codex again inside
itself. With the whole folder denied, every command fails and the attempt still ends with exit code
0. Leave the profile out where an administrator selects a profile or lists the allowed ones. Show it
on what a command can read, not only on the argument list. Say what still can be read: every other
file the user can read, apart from what the sandbox hides or an administrator's configuration
denies, and what holds on macOS and Windows, where nothing was measured.
