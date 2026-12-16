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

Supports installation with `npm`, `pnpm`, `yarn`, and `bun`; **Node.js 18+** is required at runtime
for the `upstroke` launcher (even when installed with `pnpm`, `yarn`, or `bun`). This package ships
prebuilt native binaries via platform-scoped `optionalDependencies` and defines zero lifecycle
scripts, so `--ignore-scripts` works without extra configuration.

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

These runtime prerequisites — including system tools (such as Node.js 18+ and Git 2.41+) and
user-level agent CLIs discovered by `upstroke connect` — are not declared as npm dependencies:

- **Node.js 18+** — required at runtime even when installed with `pnpm`, `yarn`, or `bun`, because
  the `upstroke` launcher starts with `#!/usr/bin/env node` (matching `engines.node >=18` in
  `package.json`)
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

Node.js resets inherited ignored `SIGHUP`, `SIGINT`, and `SIGQUIT` dispositions to default at
startup and when spawning the native binary:

- `nohup upstroke ...` invoked through the npm launcher does not survive a terminal close or SSH
  disconnect (the running attempt terminates mid-flight, though the run can be continued with
  `upstroke resume <run-id>`).
- Likewise, in non-interactive shell scripts that ignore `SIGINT`/`SIGQUIT` for background jobs, a
  terminal `Ctrl-C` terminates an npm-launched run even though it would spare a directly invoked
  native binary.

For unattended runs, use one of these alternatives:

- Run inside `tmux` or `screen` (Linux and macOS).
- **Linux-only:** Detach into a new session with `setsid` (for example:
  `setsid upstroke run plan.md --budget 15 > run.log 2>&1 < /dev/null &`). macOS does not ship
  `setsid`; on macOS, run inside `tmux` or `screen`, manage the job with `launchd`, or invoke the
  platform package's native binary directly under `nohup` (or install natively via Cargo or
  [GitHub Releases](https://github.com/sourcemaps/upstroke/releases)).
- **macOS:** Manage the job with `launchd`.
- Invoke the platform package's native binary directly under `nohup`, or install natively via Cargo
  (`cargo install upstroke --locked`) or
  [GitHub Releases](https://github.com/sourcemaps/upstroke/releases).

**Stopping a run:**

- **Linux and macOS (Unix):** For a graceful shutdown, send `SIGTERM` or `SIGINT` — **not**
  `SIGKILL` — to the launcher PID. The launcher registers signal handlers before spawning and
  forwards `SIGTERM`, `SIGINT`, `SIGHUP`, and `SIGQUIT` to the native binary; `SIGKILL` cannot be
  caught or forwarded, so sending `SIGKILL` to the launcher PID alone leaves the native `upstroke`
  engine running.
- **Windows:** `upstroke.exe` does not register a Windows console `Ctrl-C` handler, so pressing
  console `Ctrl-C` (`CTRL_C_EVENT`) — or invoking and signaling `upstroke.exe` directly — stops the
  engine immediately rather than performing a graceful shutdown. On the host runner, Windows ends
  supervised child agents with the console/Job Object; on the container runner, Windows has no
  cleanup reaper, so agent containers can remain running until the next `upstroke run` or
  `upstroke resume` reclaims them. Through the npm launcher, Node.js on Windows does not forward
  POSIX `SIGTERM` (or `SIGINT` sent via `process.kill` or `kill -TERM <node_pid>`) to JavaScript
  signal handlers (sending them to the launcher PID forcibly terminates the launcher), while on
  console `Ctrl-C` the launcher catches `SIGINT` without calling `child.kill('SIGINT')` (so it does
  not preempt `upstroke.exe` with `TerminateProcess`) and waits for `upstroke.exe` to exit. In all
  cases, `upstroke resume <run-id>` continues the interrupted run.

## Unix Node.js launcher limitations

Because the npm launcher runs under Node.js and spawns the native binary as a child process, two
Unix-specific limitations apply when invoking `upstroke` through the npm shim:

- **Non-UTF-8 Unix arguments and environment variables:** Node.js lossily decodes invalid UTF-8 byte
  sequences into Unicode replacement characters (`U+FFFD`) in both `process.argv` (command-line
  arguments) and `process.env` (environment variables, including path-valued variables such as
  `HOME` and `TMPDIR` that the native engine reads as raw OS strings) before JavaScript executes.
- **Inherited non-standard file descriptors:** The launcher spawns the native binary with
  `stdio: 'inherit'`, forwarding only `stdin`, `stdout`, and `stderr` (fds 0–2). Extra inherited
  file descriptors beyond standard streams (such as fd 3 accessed via `/dev/fd/3` or shell process
  substitution `<(...)`) are not forwarded to the child process and fail to open (for example with
  `ENOENT`).
- **Workaround:** Invoke the platform package's native `upstroke` binary directly, or install
  natively via Cargo (`cargo install upstroke --locked`) or
  [GitHub Releases](https://github.com/sourcemaps/upstroke/releases).

## Links and license

- Repository: [https://github.com/sourcemaps/upstroke](https://github.com/sourcemaps/upstroke)
- License: **Apache-2.0** (see `LICENSE` and `NOTICE`; the name is not part of the grant under
  Apache-2.0 §6).
