<h1><img src="assets/upstroke-wordmark.svg" alt="upstroke" height="80"></h1>

[![CI](https://github.com/sourcemaps/upstroke/actions/workflows/ci.yml/badge.svg)](https://github.com/sourcemaps/upstroke/actions/workflows/ci.yml)
[![license](https://img.shields.io/github/license/sourcemaps/upstroke.svg)](LICENSE)

`upstroke` runs a written plan through the coding-agent CLIs you already use (Claude Code, Codex,
GitHub Copilot, Antigravity's `agy`), unattended, and commits a task's work only after it passes
the run's gates (your build and test commands) and, by default, a model review.

A coding agent will tell you a task is done. Whether it is, you find out yourself: run the tests,
read the diff, send it back with the failure, try a stronger model, then again for the next task.
In [a recorded run](https://upstroke.rs/) an agent's fix built cleanly, passed all 722 tests and
was still wrong; the reviewer rejected it and the retry got it right. `upstroke` does that
supervision for you.

It is for work you have already designed and written down as a plan. You come back to:

- **Verified work on its own branch**, `upstroke/run-<id>`; your own branch is not touched.
- **Retries and escalation, done for you.** A failed gate or rejected review sends the task back
  with the gate log or the reviewer's required changes, then up to a stronger model, and when the
  chain runs out it becomes a question for you. An agent that needs a decision, or a change that
  cannot be reviewed, asks sooner. A question holds that task and its dependents while the rest
  keeps going.
- **Cheaper models first.** By default fixes, tests, docs and chores start on a small model,
  implementation on a mid-tier one, design and review on a frontier one.
- **A full account.** A ledger of every attempt, model and reported cost, and an event log that
  resumes the run after a crash, a question or a budget stop.

## How it works
Each task in the plan ([Plans](#plans)) runs in its own git worktree; schema 1–3 runs from older binaries are refused on `upstroke resume` (start a new run). Gates are your `[[gates]]`
commands or, with none configured, ones derived from `Cargo.toml`, `go.mod` or a `package.json`
test script; any other repository has no gates until you add them. A change verified against an
older head is checked again on the combined tree before it lands.

## Status
`v0.1.0`, the sequential conductor, is the only tagged release ([CHANGELOG](CHANGELOG.md)). This
README describes `master`, where v0.2 is in progress and unreleased; capacity is tracked for the
whole machine and reported, not acted on.

## Install
From a checkout of `master`, `cargo install --locked --path .` builds `upstroke` into Cargo's `bin`
directory (`~/.cargo/bin` unless you set another root), which must be on your `PATH`. You need Rust 1.85+ (edition 2024), Git 2.41+ (2.40 is refused) and
[Claude Code](https://docs.claude.com/en/docs/claude-code/overview) on `PATH`, on Windows, macOS or
Linux. A default run also needs the Codex CLI: its review plan names an alternative reviewer from
another model family, which is probed before the run is created, unless
`[routing] review = { cross_family = false }` ([design/17](design/17_design_configuration_reference.md), "Which CLIs a schema-4 run needs").
The Codex CLI must also list that reviewer's model, with the review's effort level and not as
retired. `codex debug models` shows the list; other Codex models may be missing from it.
On Windows, Codex can review but not implement.

To try `master` without compiling it, sign in to GitHub and open the latest
[Nightly run](https://github.com/sourcemaps/upstroke/actions/workflows/nightly.yml): it packages the
newest commit that passed CI, or links the run that already did. The archives are kept for five days.
They are not releases: `upstroke --version` prints the version in `Cargo.toml`, so only the archive
name and `SHA256SUMS` identify the commit.

## Quick start
| Command | What it does |
|---|---|
| `upstroke connect` | Discovers agent CLIs and writes `~/.upstroke/pools.toml`. |
| `upstroke skill status` | Shows where the skill that ships with Upstroke is installed, for each agent. |
| `upstroke skill install --agent claude-code` | Opt-in: writes that skill to `~/.claude/skills/upstroke/SKILL.md`, so the agent you talk to knows how to plan and supervise runs. Also `codex`, `copilot` and `antigravity`. |
| `upstroke skill uninstall --agent claude-code` | Deletes it again. |
| `upstroke validate plan.md` | Prints the task graph, model chains, gates and reviewers, at zero spend. |
| `upstroke run plan.md --dry-run` | The same preview; no agent is started. |
| `upstroke plan --out plan.md --brief brief.md --dry-run` | Checks what drafting a plan from a brief would use: the output path, the brief, the settings and the model it would ask. Asks no model, writes nothing, spends nothing. Drafting is not built yet. A run may still refuse the pool named: its profile and sign-in are not checked. |
| `upstroke capacity` | Checks sign-in once per agent and shows each pool's estimated remaining, from every run on this machine. |
| `upstroke capacity --refresh` | First asks each pool's billing endpoint what it has drawn this month, for pools you opted in. |
| `upstroke capacity --windows` | On the host runner, asks each eligible Claude Code, Codex and Antigravity subscription pool's own CLI for its usage windows and prints them as JSON in place of the report (under the container runner each such pool reads `not-asked`, `runner-is-container`); stores nothing. |
| `upstroke capacity serve [--pools <path>] [--dir <path>]` | On Unix, runs the local Unix-socket capacity handler (`serve.sock`) with a durable append-only decision log (`serve.log`) under `~/.upstroke/capacity/serve` (or `--dir`), loading pools from `~/.upstroke/pools.toml` (or `--pools`). |
| `upstroke run plan.md --budget 15` | Runs for real on a `upstroke/run-<id>` branch; needs a clean working tree. |
| `upstroke status [<run-id>]` | The ledger: attempts, models, cost. |
| `upstroke answer <question-id>` | Answers a question that parked a task. |
| `upstroke resume <run-id> [--budget 30]` | Continues a stopped run from its event log. |
| `upstroke resume <run-id> --amend edit.md` | Applies an edit of task text to a stopped run before anything is dispatched. |
| `upstroke export-decisions <run-id> [--format csv]` | Exports a finished run's routing decisions. |

`run` and `resume` exit `0` when the run is complete, `2` when it is parked on unanswered
questions, `3` when it stopped at its budget (raise it and `resume`), and `1` when it halted or
the command failed. A command-line usage error also exits `2`.

A run has no budget unless you set `--budget` or `[budgets]`. A budget stops new work once the
reported spend of finished work reaches it; work already started, and its reviews, can exceed it.
Costs are API-equivalent, so notional on a subscription, and a total marked `?` is missing a price
a CLI did not report.

## Plans
Tasks are top-level `##`/`###` sections, excluding acceptance headings; a plan with no task
sections uses its top-level checklist items or numbered steps instead. Dependencies follow document
order unless annotated: an HTML-comment annotation grammar refines a plan without changing how it
renders ([design/09](design/09_design_plan_ingestion.md)).
```markdown
## Design the pagination API
<!-- upstroke: id=api-design kind=design depends= tier=frontier out=api-contract -->

## Fix off-by-one in list endpoint
<!-- upstroke: id=fix-obo kind=fix depends=api-design min=mid paths=src/api/** -->
```
A task is ready to run unattended when its worker and reviewer can reach the same verdict:
observable acceptance criteria, named boundary conditions, inspectable evidence, choices settled
while you are present.

## Configuration
Pools are user-level, in `~/.upstroke/pools.toml`, written by `upstroke connect`; routing, gates and
budgets are repo-level, in `upstroke.toml`. Any of those settings can also be written once for the
whole machine, in `~/.upstroke/upstroke.toml`: the repository's file is laid over it and wins
wherever both speak, except that it can't widen a container you set up there. Zero config works;
the configuration reference is [design/17](design/17_design_configuration_reference.md).
```toml
[routing]
fix = { chain = ["small", "mid", "frontier"], attempts_per = 2 }
[budgets]
run_usd = 15.0                         # api-equivalent; reaching it ends the run (exit 3)
[[gates]]
name = "test"
cmd = "cargo test"
```

## Guarantees
- **Agents edit files; the engine owns git and never pushes.**
- **The engine never calls a model API.** Models run only inside the vendors' own CLIs.
- **A run makes no network request of its own.** One command does, and only when asked:
  `upstroke capacity --refresh` reads the documented billing endpoint of each pool you opted in,
  through `curl`, with a key from an environment variable you name
  ([design/13](design/13_design_capacity_engine.md)). `upstroke capacity --windows` makes none of
  its own: it starts Claude Code's, Codex's or Antigravity's own CLI for the subscription pools it
  asks, and any request to a provider is that CLI's.
- **Ground truth is the diff, not the transcript.** Gates and reviewers get the diff the engine
  captured.
- **An empty diff can never pass.**
- **Narrow permissions; reviewers are read-only.** Claude Code and Copilot workers get file tools
  plus exactly your gate commands. Antigravity workers may run exactly your gate commands too (one
  holding `*`, `)` or a line break is refused), but Antigravity's settings do not keep their file
  writes inside the working directory or turn off its built-in web search
  ([design/20](design/20_design_safety_and_permissions.md)). On the host runner
  a Codex worker runs in Codex's workspace-write sandbox, which limits what it writes, not which
  commands it runs. Every Codex attempt names its sandbox and approval policy itself, names the
  checkout as untrusted, lists no skills for the model, and turns off Codex's web tool, its image
  generation, its goals, the account's history and notes tools, its memories, its apps, and its
  plugins (your own plugins included). An administrator's configuration can override each of these.
  An MCP server in your own Codex configuration can still apply; one that a plugin brings is off
  with the plugin. Your own Codex command rules and the repository's do not apply, because Codex
  could run a command they allow outside the sandbox. A command they forbid can therefore run,
  inside the sandbox. A rule that must hold belongs in the administrator's rules, `/etc/codex/rules`
  on Linux. Codex workers are refused on Windows. On the
  host runner a Codex worker can by default write to the checkout and, unless your own Codex
  configuration shuts them out, to `/tmp` and the folder `TMPDIR` names. It can also write to a
  folder that configuration adds under `[sandbox_workspace_write]`. On the host runner a command of
  a worker or a reviewer can read any file you can, your Codex folder with its sign-in file included
  (measured on Linux outside WSL, not the computer's own `/dev`, processes outside the sandbox or
  Codex's own socket folder), whatever a `[permissions]` profile of yours denies. What an
  administrator sets for Codex can override this, the limits on writing and reading included;
  [design/20](design/20_design_safety_and_permissions.md) has the details. In an untrusted checkout
  on the host runner Codex leaves out the settings, hooks and command rules of the repository's
  `.codex/` folder and
  does not give the model the repository's `AGENTS.md`;
  [design/20](design/20_design_safety_and_permissions.md) names one older case this does not cover:
  a resume that upstroke now refuses.
  Codex still adds a skill's text when the prompt names it as `$name`, a repository's skill
  included. Put what your workers need in your own Codex configuration: it still applies to
  what the attempt does not set or leave out, the details of the sandbox included, unless an
  administrator's configuration decides otherwise. No worker gets a skip-all-permissions flag; the
  design's one exception is Codex under the container runner, where the container is the boundary
  ([design/20](design/20_design_safety_and_permissions.md)).
- **Review is independent unless you configure otherwise** ([design/11](design/11_design_verification_ladder.md)).
  A task that ran on the reviewer's own underlying model — matched by canonical model identity
  across CLIs, including catalogued cross-CLI aliases such as Claude hosted via Antigravity or
  Copilot — is reviewed by a model from another family; distinct or uncatalogued aliases under a
  different model name through another CLI are not detected. A fresh run is not created if
  that alternative cannot be probed, or if it is a Codex model that the Codex CLI does not list
  as usable at the review's effort ([design/17](design/17_design_configuration_reference.md)).
  With `[routing] review = { cross_family = false }` a model can
  review its own work, and the run warns, naming the tasks.
  A configured blast-radius second opinion is stricter: it needs both families, and both must pass.
- **Host commands are cleaned up.** On Windows every supervised command is assigned to a
  kill-on-close Job Object before its primary thread runs, so its ordinary descendants are
  terminated after a direct-child exit, a timeout or abrupt conductor death; Unix uses a process
  group and a cleanup reaper. Containers differ: on Windows a killed conductor's containers last
  until the next `run` or `resume`.

## Security
Host-run mode is for trusted repositories and plans, because gates run the candidate's own build
and test code as your OS account. Use a dedicated OS account or VM for untrusted input
([design/20](design/20_design_safety_and_permissions.md)).

## Documentation
- [DESIGN.md](DESIGN.md) and [`design/`](design/): the design, one section per file.
- [MAINTAINING.md](MAINTAINING.md): how changes are reviewed and merged.
- [CONTRIBUTING.md](CONTRIBUTING.md), [CODING_STANDARDS.md](CODING_STANDARDS.md) and [CHANGELOG.md](CHANGELOG.md).
- [`findings/`](findings/): the review finding ledger.

## Licence
**Apache License 2.0**, see [LICENSE](LICENSE) and [NOTICE](NOTICE). The name is not part of the
grant (Apache-2.0 §6): use "upstroke" to refer to this project, not to present a modified version
as the original.

Outside contributions are not being accepted at present; [CONTRIBUTING.md](CONTRIBUTING.md) says
why, and carries the workflow and the Contributor Licence Agreement. Bug reports and questions are
welcome as issues. Rust changes follow the [coding standards](CODING_STANDARDS.md), and the design
lives in [DESIGN.md](DESIGN.md).
