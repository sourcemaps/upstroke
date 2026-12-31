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

npm does not install these for you:

- **Node.js 18+** — needed at runtime even when you install with `pnpm`, `yarn` or `bun`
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

Node.js resets ignored `SIGHUP`, `SIGINT` and `SIGQUIT` to their defaults when it starts and when
it starts the native binary. So `nohup upstroke ...` through this launcher does not survive a closed
terminal or a lost SSH connection, and `Ctrl-C` ends a background job in a script that ignores
those signals. The attempt that was running ends; `upstroke resume <run-id>` continues the run.
Started directly, without the npm launcher, the engine keeps an ignored signal ignored, so a
background job in such a script survives `Ctrl-C`.

For an unattended run, use one of these:

- `tmux` or `screen` (Linux and macOS).
- Linux: `log=$(mktemp /tmp/upstroke-XXXXXX) &&
  { setsid upstroke run plan.md --budget 15 >> "$log" 2>&1 < /dev/null & echo "$log"; }`. This
  creates a new log file in `/tmp` for each run and prints its path. Keep the log file outside the
  repository: a new file there that Git does not ignore makes the run refuse to start. macOS has no
  `setsid`.
- macOS: a `launchd` job.
- The native binary itself under `nohup`: the one in the platform package, or one installed with
  Cargo or from the releases page (see [Install](#install)).

**Stopping a run**

- **Linux and macOS:** send `SIGTERM` or `SIGINT` to the launcher, **not** `SIGKILL`. The launcher
  forwards `SIGTERM`, `SIGINT`, `SIGHUP` and `SIGQUIT` to the engine. It cannot forward `SIGKILL`,
  so `SIGKILL` to the launcher alone leaves the engine running.
- **Windows:** there is no graceful stop. Console `Ctrl-C` stops the engine at once, through the
  launcher or directly. A `SIGTERM` or `SIGINT` sent to the launcher's process is not passed on: it
  ends the launcher by force. When the engine ends, Windows ends its agents on the host runner. On
  the container runner there is no cleanup reaper, so agent containers can keep running until the
  next `upstroke run` or `upstroke resume` reclaims them.

Once the engine has ended, `upstroke resume <run-id>` continues the interrupted run.

## Unix Node.js launcher limitations

Two things do not pass through the launcher on Unix. If you need either, use the native binary.

- **Arguments and environment variables that are not UTF-8.** Node.js replaces the invalid bytes with
  `U+FFFD`, in paths such as `HOME` and `TMPDIR` too.
- **Open files beyond standard input, output and error.** File descriptor 3 and above, such as
  `/dev/fd/3` or a shell's `<(...)`, are not passed on and fail to open.

## Links and license

- Repository: [https://github.com/sourcemaps/upstroke](https://github.com/sourcemaps/upstroke)
- License: **Apache-2.0** (see `LICENSE` and `NOTICE`; the name is not part of the grant under
  Apache-2.0 §6).
