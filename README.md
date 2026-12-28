<h1><img src="assets/upstroke-wordmark.svg" alt="upstroke" height="80"></h1>

[![CI](https://github.com/sourcemaps/upstroke/actions/workflows/ci.yml/badge.svg)](https://github.com/sourcemaps/upstroke/actions/workflows/ci.yml)
[![license](https://img.shields.io/github/license/sourcemaps/upstroke.svg)](LICENSE)

**722 tests passed. The fix was still wrong. It never got committed.**

A coding agent tells you it's done. Then you run the tests, read the diff, send it back, and start
again with the next task. `upstroke` does that part for you. Give it a written plan, and it works
through it with the agents you already use (Claude Code, Codex, GitHub Copilot, Antigravity). It
commits only what passes your build and test commands, if there are any, and by default a model
review. The agent's word counts for nothing.

The 722 tests are from [a run recorded in August 2026](https://upstroke.rs/#evidence) on a published
.NET library. The agent's fix built cleanly and passed every one of them, but it could break the
build of projects that use the library. The reviewer rejected it, `upstroke` sent it back with the
reasons, and the second try was right.

`upstroke` is also built with itself. More than 1,600 commits in this repository came out of its own
runs, and `git log --oneline -E --grep="^upstroke: .+ attempt"` lists them.

```sh
upstroke validate plan.md          # shows the tasks, models, checks and reviewers; spends nothing
upstroke run plan.md --budget 15   # works through the plan on a branch of its own
```

[Install it](#quick-start), and run it only on repositories and plans you trust: the checks run the
repository's own code as your OS account ([Security](#security)).

**Status:** `v0.1.0` is the only tagged release. This page describes `master`, where v0.2 is in
progress and unreleased ([what differs](https://upstroke.rs/#versions)).

## What doesn't get through

| When an agent… | `upstroke`… |
|---|---|
| says it's done but changed nothing | fails the attempt. An empty diff can never pass. |
| fails your build or test command | sends the work back with the end of the log, then up that task's list of models, then to you. |
| passes every test and is still wrong | has a reviewer waiting, told to look for reasons to reject the change. |
| gets a review reply with no readable verdict | asks the reviewer once more, then counts it as a fail. |
| changes a binary file, or more than fits in one review | doesn't trim the change to fit. It asks you. |
| runs on the reviewer's own model | gives the review to a model from another family, unless you turn that off. |
| finishes after other work has landed | checks the two together before anything reaches the branch. |

Review is on unless you turn it off, and the rows about it hold only while it is on.

You come back to a branch, `upstroke/run-<id>`, with the work that passed. `upstroke` doesn't commit
to your own branch and never pushes: read the work, then merge it or throw it away. If a task needs
a decision from you, only that task and the ones that depend on it wait. Declining the question ends
the whole run, unless you set it to go on. After a crash, an unanswered question or a budget stop,
`upstroke resume` continues from the run's event log.

## Quick start

**Only run it on repositories and plans you trust.** [Security](#security) says why.

You need Rust 1.85+ to build it, Git 2.41+, and the Claude Code and Codex CLIs on your `PATH`, on
Windows, macOS or Linux. In a checkout of this repository:

```sh
cargo install --locked --path .
```

Then, in your own repository, with your plan committed:

| Command | What it does |
|---|---|
| `upstroke connect` | Finds your agent CLIs and writes `~/.upstroke/pools.toml`. |
| `upstroke validate plan.md` | Shows what a run would do. Spends nothing. |
| `upstroke run plan.md --budget 15` | Runs the plan. This spends money, and needs a clean working tree. |
| `upstroke status` | Shows the latest run: every attempt, its model and its reported cost. |
| `upstroke answer <question-id>` | Answers a question that is holding up a task. A stopped run then needs `resume`. |
| `upstroke resume <run-id> --budget 30` | Continues a stopped run. It doesn't remember the last `--budget`, so give one again. |

- **No Codex?** It reviews the work that the usual reviewer's own model wrote. To do without it, put
  `review = { cross_family = false }` under `[routing]` in `upstroke.toml`. A second opinion you
  configure can still need it. On Windows, Codex can review but not write the code.
- **Rather not write the plan by hand?** `upstroke skill install --agent claude-code` teaches the
  agent you talk to how to write a plan and look after a run.
- **Rather not compile?** Sign in to GitHub and open the latest
  [Nightly run](https://github.com/sourcemaps/upstroke/actions/workflows/nightly.yml). It has
  archives of a recent commit that passed CI, or links the run that does. They are not releases.

[design/18](design/18_design_cli_surface.md) has every command, and the
[skill's guide](skills/upstroke/SKILL.md) the exit codes of `run` and `resume`.

## The plan

The plan is your part: a Markdown file with one section per task. Say what done means, and settle
the open choices while you are still there to settle them. `upstroke` doesn't repair a bad plan.

```markdown
## Design the pagination API
<!-- upstroke: id=api-design kind=design depends= tier=frontier out=api-contract -->

## Fix off-by-one in list endpoint
<!-- upstroke: id=fix-obo kind=fix depends=api-design min=mid paths=src/api/** -->

The last page loses its final item when the total is a multiple of the page size.

Acceptance:
- With 20 items and a page size of 10, page 2 returns items 11 to 20.
- A test covers a total that is an exact multiple of the page size.
```

The comments are optional ([design/09](design/09_design_plan_ingestion.md)). Without them, each task
waits for the one before it, and words in the heading choose the first model: "fix" or "test" a
small one, "design" a frontier one, and a heading with no word it knows a mid-tier one.

The checks are your own commands. If you set none, they come from a `Cargo.toml`, a `go.mod` or the
`package.json` test script at the root of the repository. **Any other repository has none until you
add them** to `upstroke.toml`, and until then only the review checks the work:

```toml
[[gates]]
name = "test"
cmd = "make test"
```

[design/17](design/17_design_configuration_reference.md) is the reference for the settings.

## What it promises, and where that ends

- **Agents edit files; `upstroke` owns Git and never pushes.** Each task gets its own worktree.
- **Models run only inside the vendors' own CLIs.** `upstroke` never calls a model API, and a run
  makes no network request of its own. One command does, when you ask: `upstroke capacity --refresh`
  reads the billing endpoints you opted in to.
- **Review is independent unless you configure otherwise.** `upstroke` can't tell when two CLIs
  offer the same model under names it doesn't know, and a reviewer you pin that isn't in its model
  list gets no stand-in from another family, only a warning. With `cross_family = false` a model can
  review its own work, and the run warns, naming the tasks.
  A configured blast-radius second opinion is stricter: it needs both families, and both must pass
  ([design/11](design/11_design_verification_ladder.md)).
- **Host commands are cleaned up**, with the ordinary processes they start. On Windows every
  supervised command is assigned to a kill-on-close Job Object before its primary thread runs; Unix
  uses a process group and a cleanup reaper, and code that deliberately leaves the group escapes
  them. Containers differ: on Windows a killed run's last until the next `run` or `resume`.
- **A pass isn't proof.** Two runs of one task with the same settings ended differently: review
  rejected one, and the other stopped to ask a question ([design/23](design/23_design_risks.md)).
- **A budget isn't a hard cap.** There is none unless you set one. It stops new work, not work
  already started or its reviews, and counts only the cost a CLI reports, which Codex, Copilot and
  Antigravity don't. Costs are at API prices, so notional on a subscription.
- **Capacity is reported, not acted on.** `upstroke capacity` estimates what is left in each of your
  plans. Runs don't act on those estimates yet.

## Security

Host-run mode is for trusted repositories and plans, because gates run the candidate's own build
and test code as your OS account. That code can find your own checkout and change it, and the run's
records in `.upstroke` too. Use a dedicated OS account or VM for untrusted input.

Agents get narrow permissions, but those are a second line of defence, not an OS boundary:

- **Antigravity's** settings do not keep its file writes inside the working directory. They can't
  turn off its built-in web search either, for a worker or a reviewer.
- **Codex's** sandbox on the host limits what a worker writes, not which commands it runs. Your own
  Codex configuration applies to whatever `upstroke` doesn't set, and Codex still adds a skill from
  the repository when the prompt names it as `$name`.
- **A container** doesn't close the network, and one that only the repository's own `upstroke.toml`
  sets up does not protect you from that repository.

Before you rely on any of this, read [the full limits](design/20_design_safety_and_permissions.md)
and [what each agent's settings do and don't stop](design/16_design_agent_adapters.md).

## Documentation

- [DESIGN.md](DESIGN.md) and [`design/`](design/): the design, one section per file.
- [CHANGELOG.md](CHANGELOG.md), and [`findings/`](findings/), the open problems we track.
- [MAINTAINING.md](MAINTAINING.md) and [CODING_STANDARDS.md](CODING_STANDARDS.md): how changes are
  made, reviewed and merged.

## Licence

**Apache License 2.0**, see [LICENSE](LICENSE) and [NOTICE](NOTICE). The name is not part of the
grant (Apache-2.0 §6): use "upstroke" to refer to this project, not to present a modified version
as the original.

Outside contributions are not being accepted at present; [CONTRIBUTING.md](CONTRIBUTING.md) says
why, and carries the workflow and the Contributor Licence Agreement. Bug reports and questions are
welcome as [issues](https://github.com/sourcemaps/upstroke/issues).
