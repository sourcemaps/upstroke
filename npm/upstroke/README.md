# upstroke

Headless orchestration engine for AI coding agents — the conductor, not an instrument.

`upstroke` turns an annotated markdown plan into a dependency graph of tasks, dispatches each task
to the coding-agent CLIs you already use, verifies changes through objective gates and independent
model review, escalates failures up a model chain, and commits only what passes on its own
`upstroke/run-<id>` branch.

## Install

```bash
npm install -g upstroke
```

Works with `npm`, `pnpm`, `yarn`, and `bun`. This package ships prebuilt native binaries via
platform-scoped `optionalDependencies` and defines zero lifecycle scripts, so `--ignore-scripts`
works without extra configuration.

Alternative installation options:

- Cargo: `cargo install upstroke --locked`
- Prebuilt archives: [GitHub Releases](https://github.com/sourcemaps/upstroke/releases)

## Supported platforms

| Platform | Architecture | Package | Rust target |
|---|---|---|---|
| Linux | x64 | `@upstroke/cli-linux-x64` | `x86_64-unknown-linux-musl` |
| Linux | arm64 | `@upstroke/cli-linux-arm64` | `aarch64-unknown-linux-musl` |
| macOS (`darwin`) | arm64 | `@upstroke/cli-darwin-arm64` | `aarch64-apple-darwin` |
| macOS (`darwin`) | x64 | `@upstroke/cli-darwin-x64` | `x86_64-apple-darwin` |
| Windows (`win32`) | x64 | `@upstroke/cli-win32-x64` | `x86_64-pc-windows-msvc` |

**Windows arm64:** Windows arm64 is not yet built natively. The Windows x64 build runs under
emulation: `npm install -g upstroke --cpu=x64` works only with an x64 build of Node.js; on arm64
Node.js, download the Windows x64 archive from
[GitHub Releases](https://github.com/sourcemaps/upstroke/releases) instead.

## Runtime prerequisites

Agent CLIs are user-level tools discovered by `upstroke connect` and are not declared as npm
dependencies:

- **Git 2.41+** (Git 2.40 is refused)
- **Claude Code** on `PATH`
- **Codex CLI** for the default cross-family review plan (unless
  `[routing] review = { cross_family = false }`; on Windows, Codex can review but not implement)
- **GitHub Copilot CLI** (optional)
- **Google Antigravity `agy` CLI** (optional)
- **Docker CLI** (optional, required only for container runner mode)

## Quick start

| Command | What it does |
|---|---|
| `upstroke connect` | Discovers installed agent CLIs and writes `~/.upstroke/pools.toml`. |
| `upstroke validate plan.md` | Prints the task graph, model chains, gates, and reviewers at zero spend. |
| `upstroke run plan.md --budget 15` | Runs the plan on a `upstroke/run-<id>` branch (needs a clean working tree). |
| `upstroke status [<run-id>]` | Shows the run ledger: attempts, models, and reported cost. |
| `upstroke resume <run-id> [--budget 30]` | Continues a stopped run from its event log. |

### Exit codes

- `0` — Run completed successfully.
- `1` — Run halted or command failed.
- `2` — Run parked on unanswered questions, or a command-line usage error.
- `3` — Run stopped at its budget (raise the budget and run `upstroke resume`).

## Unattended runs

Node.js resets inherited ignored `SIGHUP` dispositions to default at startup and when spawning the
native binary, so `nohup upstroke ...` invoked through the npm launcher does not survive a terminal
close or SSH disconnect. The running attempt terminates mid-flight, though the run can be continued
with `upstroke resume <run-id>`.

For unattended runs, use one of these alternatives:

- Run inside `tmux` or `screen`.
- Detach into a new session with `setsid` (for example:
  `setsid upstroke run plan.md --budget 15 > run.log 2>&1 < /dev/null &`).
- Invoke the platform package's native binary directly under `nohup`, or install natively via Cargo
  (`cargo install upstroke --locked`) or
  [GitHub Releases](https://github.com/sourcemaps/upstroke/releases).

## Links and license

- Repository: [https://github.com/sourcemaps/upstroke](https://github.com/sourcemaps/upstroke)
- License: **Apache-2.0** (see `LICENSE` and `NOTICE`; the name is not part of the grant under
  Apache-2.0 §6).
