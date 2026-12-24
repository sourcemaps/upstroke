---
id: PR326-MANAGER-GIT-CHILDREN-CARRY-THE-VARIABLE-ALONE
severity: P2
disposition: deferred
category: correctness
pr: 326
reviewed_sha: 915c0646c1e502c74df596586d6232ce2df7a6fe
location: src/workspace_manager.rs:4915
provenance: pre_existing   # found in #326 round 3, measuring the same gap in src/workspace.rs's git_command
first_bad: 8a2b0bde66c87623874ba4a0a58364e8245828b8
guard: the change that adds `core.useReplaceRefs=false` to `ENGINE_GIT_SWITCHES`, or a minimum Git of 2.42
---

## Failure sequence

1. The machine runs Git 2.41, the oldest version `README.md` documents since #326 round 4. (Git 2.40 fails the same
   way; a v0.1 run refuses it by name.) An explicit `core.useReplaceRefs = true` is set in a system, global,
   repository or worktree configuration file, or in command-line configuration the process inherits.
2. `WorkspaceManager::command` (`src/workspace_manager.rs:4915`) and `read_only_git` (`:5358`) set
   `GIT_NO_REPLACE_OBJECTS=1`, and nothing else about replacements.
3. Git 2.40 and 2.41 read `core.useReplaceRefs` in their default configuration as
   `read_replace_refs = git_config_bool(...)`, which overwrites what the variable set. Git 2.42 made the variable
   final.
4. So the manager's funnel primitives and reads read the replaced graph. Its builder's own comment lists them:
   `worktree add`, `add`, `write-tree`, `cherry-pick`, `commit-tree`, `update-ref`, `rev-parse` and `diff` among
   them. An exact snapshot is then materialised and judged against the objects `git replace` points at, which
   `design/15`'s "What an exact snapshot is exact against" rules out.

**Measured with Git itself** on 2.40.0 and 2.41.0, with a `true` at each of those places:

- a child carrying the variable alone read the replaced graph;
- with `-c core.useReplaceRefs=false` as well, it read the recorded one, on 2.40.0, 2.41.0, 2.42.0 and 2.43.0.

This was not driven through the manager's code. The same Git behaviour made `src/workspace.rs`'s own replacement
witnesses fail on 2.40.0 and 2.41.0, until #326 added the setting to `git_command`. Those witnesses' fixtures pin
`core.useReplaceRefs = true` (`pin_replacement_refs_in`). The manager's fixture pins the same value in every base
repository it builds (`Fixture::new`, `src/workspace_manager/fixture.rs:325`). So on 2.41 the manager's witnesses
would read the replaced graph on the producer side. I did not run them there.

## Reachability, at `9bdb7b74` (2026-12-23)

**Git 2.41, `core.useReplaceRefs = true` and `git replace` together: tasks are built and judged on replaced files.** All
three are needed, and Git's default leaves the setting unset. This was read in the source, not run there.

At the commit this finding was found at, no production code built a `WorkspaceManager`. That has changed:

- The schema-4 path is active (`TOPOLOGY_ACTIVATION`, `src/topology/schema.rs:25`). `upstroke run` and `upstroke resume`
  build the manager there (`src/engine/topology/entry.rs:354` and `:604`).
- Both of the manager's Git builders, `WorkspaceManager::command` (`src/workspace_manager.rs:838-839`) and
  `read_only_command` (`:1010-1012`), pass `ENGINE_GIT_SWITCHES` and set `GIT_NO_REPLACE_OBJECTS=1`.
  `ENGINE_GIT_SWITCHES` (`src/workspace_manager/env.rs:488`) does not hold `core.useReplaceRefs`.

## What the change that takes this up should do

Do one of two things:

- Add `-c core.useReplaceRefs=false` to `ENGINE_GIT_SWITCHES`, which both builders pass, as `git_command` in
  `src/workspace.rs` does since #326 (`REPLACE_REFS_REFUSED`). Then name it in the test
  `both_builders_carry_the_engine_switch_set_and_its_bindings`, the way
  `every_git_child_of_this_module_is_built_where_replacements_are_refused` pins `git_command`.
- Raise the minimum Git to 2.42, where the variable is final.

The first works because a `-c` applies after every configuration file and after inherited command-line
configuration, and Git hands it to the children it starts. Measured: `worktree add`'s own `reset --hard`.

The runners' role processes are a separate matter: they must not carry either control process-wide, because a
role's own fixture repositories would lose their replacements. That half is repaired, and its finding
`PR326-SCHEMA4-ROLE-ENVIRONMENT-REFUSES-REPLACEMENTS-EVERYWHERE` is closed
(`9bdb7b74:findings/P2_correctness_202609262021_the-schema-4-role-environment-refuses-replacements-everywhere.md`).
