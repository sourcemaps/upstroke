---
id: CLAUDE-ATTEMPTS-SHARE-A-MEMORY-FOLDER
severity: P2
disposition: deferred
category: security-trust
pr: TBD
reviewed_sha: a4716312fc94bf1380bcb378bedf3fbc9202f5e8
location: src/agent/claude.rs:190
provenance: pre_existing
first_bad: 37ba19c16a5f1e89657b7ae52aa74ff41b67b682
guard: the change that turns Claude Code's auto memory off in the per-run settings file of every attempt, with a test that reads the written file for an edit and a read-only profile
---

# Claude Code attempts share a folder of saved notes

## Failure sequence

1. Claude Code keeps one folder of notes for each repository, `projects/<repository>/memory` under
   its configuration directory. It asks every session to save notes there, and it gives the folder's
   index, `MEMORY.md`, to every later session as the user's own memory.
2. `permission_settings` writes only `permissions` into the per-run settings file, and the empty
   `--setting-sources` does not turn the memory off.
3. A worker saves a note. All worktrees of one repository share the folder.
4. The reviewer of that worker's change gets the note in its first request, outside the diff and
   outside the fence that marks repository text. So do later tasks and later runs.
5. In container runs every repository has the same workspace path and the same credential volume, so
   a note from one repository reaches attempts in another.

Notes that the user's own sessions saved for the repository reach attempts in the same way.

## Measured

Linux, Claude Code 2.1.263 and 2.1.356, 2026-12-23, offline, with a stand-in for the model service:
a worker's request names the folder, a note written there is in the first request of a reviewer in
another worktree, and with the container's paths in that of a reviewer of another repository. A
resumed session gets it too.

Not measured: macOS, Windows, other versions of Claude Code, a real container.
