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
Each task in the plan ([Plans](#plans)) runs in its own git worktree; a run an older binary created (schema 1–3) resumes on the sequential path instead. Gates are your `[[gates]]`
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
- **No gate starts on a change that leads a link out of its checkout.** Once, before the first gate,
  upstroke follows every link there, once as the system does and once as Node's `realpathSync` does,
  which drops a name and the `..` after it from a target without looking at what the name is. When
  the change added or altered a link that leads out either way (for example a committed virtual
  environment whose `python3` leads to `/usr/bin/python3`), or altered a name on that way, it fails
  instead: `npm ci` through a link to your `node_modules` would empty that folder. This also covers
  two changes that lead a link out only together. Where a build still resumes a run of event schema
  1 to 3, that run's gates start without this check. An absolute target always counts as outside. A
  link the change made also fails when its target has a `..` after a name, as in `a/../b`, because
  programs read that in different ways. So does any link when the change altered a name on its way
  as the system goes, and a target on that way has such a `..`. That can fail a harmless change, or
  two harmless ones once they meet in the merged result, but only where a link with such a `..` was
  there before. Each link is read from the folder it stands in: a program that copies it elsewhere,
  or joins its target to a path that goes through another link, can still be led out, and so can one
  that mixes the two ways so that it meets an altered name only off the way as the system goes; none
  is known. On Windows a name where nothing is counts as altered when the way leads out, but by
  itself not for the rule about a `..` on the way. A link that a gate's own script makes is not
  looked at. On Linux and macOS a folder or a link whose path is too long for the system to look at
  fails the change too, whoever made it; on Windows an error for the length of a path stops the run.
  On Windows a file that only Cygwin's programs take for a link stops the run. A link that takes
  more than 64 links to come to its end always counts, whoever made it, and so does one that goes
  round in a loop, and one whose way meets a link under another spelling than the checkout has,
  meets the same link twice in the same text, has more than 4,095 bytes of targets on it (1,023 on
  macOS), or on Windows has a name in a target that Cygwin's programs read as another, or goes past
  a link with more of the way after it, as one to a folder has, to another link with a `..`:
  programs can go wrong there. Where that first link leads is not asked, so one to a file or to
  nothing counts too, also where no program goes wrong. While such a link is in the repository,
  every change with gates fails. The failure names it, and you have to correct it or take it out.
  Any other link you committed yourself does not count while no change alters it or a name on its
  way; what cannot be told counts as altered.
- **Narrow permissions; reviewers are read-only.** Claude Code and Copilot workers get file tools
  plus exactly your gate commands. Antigravity workers may run exactly your gate commands too (one
  holding `*`, `)` or a line break is refused), but Antigravity's settings do not keep their file
  writes inside the working directory or turn off its built-in web search
  ([design/20](design/20_design_safety_and_permissions.md)). On the host runner
  a Codex worker runs in Codex's workspace-write sandbox, which limits what it writes, not which
  commands it runs. Every Codex attempt names its sandbox and approval policy itself, names the
  checkout as untrusted, and offers the model no skills, your own included. So on the host runner
  Codex leaves out the settings, hooks and command rules of the repository's `.codex/` folder and
  does not give the model the repository's `AGENTS.md`;
  [design/20](design/20_design_safety_and_permissions.md) names one older case this does not cover.
  Codex still adds a skill's text when the prompt names it as `$name`, a repository's skill
  included. Put what your workers need in your own Codex configuration: it still applies to
  everything the attempt does not set, the details of the sandbox included. No worker gets a
  skip-all-permissions flag; the design's one exception is Codex under the container runner, where
  the container is the boundary ([design/20](design/20_design_safety_and_permissions.md)).
- **Review is independent unless you configure otherwise** ([design/11](design/11_design_verification_ladder.md)).
  A task that ran on the reviewer's own underlying model — matched by canonical model identity
  across CLIs, including catalogued cross-CLI aliases such as Claude hosted via Antigravity or
  Copilot — is reviewed by a model from another family; distinct or uncatalogued aliases under a
  different model name through another CLI are not detected. A fresh run is not created if
  that alternative cannot be probed ([design/17](design/17_design_configuration_reference.md));
  only a run an older binary created (schema 1–3) warns and falls back to the
  frozen same-model reviewer. The Codex roster-upgrade refusal in
  [§17](design/17_design_configuration_reference.md) also applies to those older runs when the CLI
  passes the entire earlier roster and its required efforts but fails an added model or effort.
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
