---
id: CODEX-FILES-DECIDE-AN-ATTEMPTS-CONFINEMENT
severity: P1
disposition: deferred
category: security-trust
pr:
reviewed_sha: 94a375a054a13c1b5d48444ce94481c1cb9700ee
location: src/agent/codex.rs:320
provenance: pre_existing
first_bad: f27020d6
guard: the pull request that files this record repairs it
---

## Failure sequence

`build_args` leaves part of an attempt's confinement to Codex's own files. Two sequences follow from it.

### A resumed attempt

The sandbox is passed on a fresh attempt only, and a resumed session does not keep a `workspace-write` sandbox. Codex takes the mode from its configuration files.

1. A task's first attempt runs in the `workspace-write` sandbox.
2. The attempt fails a gate, and the retry resumes its session.
3. Where no configuration file names a mode and the repository is not trusted, the resumed session is read-only. It changes no file, and Codex exits 0.
4. Where a configuration file asks for full access, the resumed session has no sandbox. It can write outside its workspace.

### A trusted repository

1. The user's Codex trusts the repository, which is an ordinary step in Codex.
2. The checkout an attempt runs in has a `.codex/` folder. The repository may have committed it, or only the candidate may hold it.
3. Codex loads that folder. It can start a program outside the sandbox and widen what the attempt may do, on a fresh attempt, on a resumed one, and in a reviewer's read-only attempt.

Design section 20 says that reviewers are read-only. This breaks it.

Both sequences were measured on 2026-12-22 with a throwaway Codex home and a local stand-in for the model service. The second one also ran through the engine's own binary.

## Limits

- Only Linux 6.8 with codex-cli 0.177.1 and Git 2.43.0 was measured. macOS and Windows were not, and Codex can review on Windows.
- A session started read-only, as a reviewer's is, stayed read-only when it was resumed under every user configuration tried.
- The second sequence needs a trusted repository. A linked worktree of a trusted repository counts as trusted, and a clone does not.
- The README already says that gates on the host run the candidate's code as the user. So the new reach is in runs whose gates run no candidate code, and beside a reviewer.
- A run in a container was not measured. The checkout has a path of its own there, and the container is the boundary.
- No released version has the Codex adapter.

## What the change that takes this up should do

Decide all of it on the command line of every attempt, fresh or resumed:

- the profile's sandbox, ahead of `resume`. Codex accepts the option there and refuses it after the session;
- the approval policy `never`;
- the checkout as untrusted, named by its resolved path. Another spelling of the path, through a symbolic link, does nothing.

With these, a resumed session held the named mode under every configuration tried, and nothing in the folder took effect in any attempt. The cost is that the model no longer gets the repository's `AGENTS.md`. The user's own stays.

One case is left. A run that an older build created (schema 1 to 3) hands the adapter its private folder as it was configured. If a symbolic link leads there, the reviewer's checkout is named by the wrong path.
