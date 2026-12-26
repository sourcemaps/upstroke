---
id: ANTIGRAVITY-READS-THE-USERS-MCP-RESOURCES
severity: P3
disposition: deferred
category: security-trust
pr: 796
reviewed_sha: 3067307facecf370c8677e1d6177d06af0412287
location: src/agent/antigravity.rs:605
provenance: pre_existing
first_bad: aa1b61e3d164709abdc626277061695c6eecbef7
guard: none yet, because no deny rule was found that stops the two calls
---

# Antigravity agents read what the user's MCP servers offer

An MCP server that the user has set up in Antigravity can offer resources: texts such as notes or
database entries. The CLI lets an agent list and read them, and asks nobody.

## Failure sequence

1. The user's own Antigravity configuration has an MCP server with resources.
2. A text in the change under review leads the agent to the CLI's tools `list_resources` and
   `read_resource`. The CLI asks no permission for these two, and no rule of the user is needed.
3. What the server offers goes to the model, in a read-only attempt too. From there it can reach
   the attempt's answer, or a web search.

Measured on Linux with `agy` 1.6.2 and 1.6.3, without a signed-in account and outside a container,
in both modes. The adapter's rule `mcp(*)` stops the tools of such a server, but not these two
calls, and neither did eighteen other rules. Only a user who has set up such a server is affected,
and turning it off with `agy mcp disable` prevents this. Nobody has tried a sub-agent, a server that
comes with a plugin, a remote server, or an address that the agent makes up.

## What does not repair it

- A settings key: the CLI refuses `mcpEnabled` as unknown.
- `agy mcp disable`, run by upstroke: it changes the user's own file, for all their sessions.
- A home folder of its own for each attempt: the CLI would not find its sign-in there, and gate
  commands would not find what they look for through `HOME`.

## A lead for the change that takes this up

A fixed list of tools for each attempt. The vendor documents agents of the user's own that name
their `tools` and leave out the CLI's own with `excludeDefaultComponents`; `--agent` starts one.
Such a list could leave out the two tools above. The agent's file has to lie in
`~/.gemini/config/agents/`, and such an agent does not get the CLI's own instructions. So the change
has to show that gate commands, edits and resumed conversations still work, on each version it
names.
