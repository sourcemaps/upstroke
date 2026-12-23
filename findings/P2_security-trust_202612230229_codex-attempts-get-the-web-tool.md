---
id: CODEX-ATTEMPTS-GET-THE-WEB-TOOL
severity: P2
disposition: deferred
category: security-trust
pr:
reviewed_sha: a4716312fc94bf1380bcb378bedf3fbc9202f5e8
location: src/agent/codex.rs:326
provenance: pre_existing
first_bad: f27020d6102320d82c4673e2bf77da7aae29aafe
guard: the change that makes `build_args` turn off Codex's web tool, the apps of the user's account and Codex's plugins on every attempt
---

# A Codex attempt gets the web tool, the account's apps and Codex's plugins

## Failure sequence

1. `build_args` names the sandbox, the approval policy and the checkout's trust, but says nothing of
   three things Codex turns on by default: its built-in web tool, the apps connected to the user's
   ChatGPT account, and its plugins, those installed on the account included.
2. So every attempt is offered them, a reviewer's included, fresh or resumed.
3. The web tool takes search words and addresses. An app reaches another service in the user's name.
   A plugin can bring an MCP server of its own.
4. Text in the repository, or in the change under review, could ask the model to send private
   content out through one of them, or to fetch it.

The sandbox does not cover this: these calls are made by Codex or its provider, not by a command.

## Measured

Linux, codex-cli 0.177.1, 2026-12-23, with a stand-in for the model service and, for the apps and
the plugins, a stand-in for the account; both sandbox modes, fresh and resumed:

- the web tool is offered, and a call to it leaves Codex;
- with a ChatGPT sign-in every tool of a connected app is offered, and one marked read-only runs;
- the MCP server of a plugin installed on the account starts, and its tool marked read-only runs;
- tools marked destructive, and tools without a mark, were refused in every run.

`web_search="disabled"`, `features.apps=false` and `features.plugins=false` on the command line took
all three away, also in a resumed session and in a sub-agent, and against the user's own
configuration. The MCP server in the user's own Codex configuration went on working.

Not measured: a real account, a real app or plugin, whether a real model follows such a text, macOS,
Windows, other Codex versions.

## What the change that takes this up should do

Turn all three off on every attempt, for writers and reviewers, fresh and resumed, whatever the
profile's own arguments say. Keep the user's own MCP servers. Show it on the requests Codex sends,
not only on the argument list.
