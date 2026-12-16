---
name: upstroke
description: Plans, validates, runs, monitors, answers, amends, resumes, and inspects capacity for multi-step coding work orchestrated by the upstroke CLI. Use when a user wants to author or validate an upstroke plan, run tasks unattended on an isolated run branch, monitor or answer parked runs, amend or resume a stopped run, or inspect agent pool capacity.
license: Apache-2.0
---

# Orchestrating coding work with upstroke

`upstroke` is a headless conductor for official AI coding-agent CLIs (Claude Code, Codex, GitHub Copilot, and Antigravity `agy`). It runs an annotated markdown plan on its own `upstroke/run-<id>` branch using isolated git worktrees (one per task in schema-4 runs; older schema 1-3 runs resume sequentially), verifies every task through objective gates (configured `[[gates]]`, or derived from standard Rust, Go, or Node project manifests; other repositories have no gates until configured) and model review (enabled by default, configurable), escalates failures up an explicit tier chain, and commits only verified work. Agents edit files and never commit; `upstroke` owns git, judges diffs rather than transcripts, and never pushes.

Use this skill when the user wants to plan, validate, run, monitor, answer, amend, resume, or check capacity for multi-step coding work conducted by `upstroke`.

## 1. Check setup and pool capacity first

Before drafting or running a plan, inspect the available agent CLIs and pool estimates so routing and capacity constraints are clear:

```bash
upstroke capacity [--config <path>] [--pools <path>] [--scope machine|repo]
upstroke connect [--force] [--pools <path>]
upstroke capacity --windows [--config <path>] [--pools <path>]
upstroke capacity --refresh [--config <path>] [--pools <path>] [--scope machine|repo]
```

- `upstroke capacity`: checks agent sign-in and reports every pool's estimated remaining capacity, resets, and a **read-only preview** of what the configured capacity strategy (`conserve`, `value-max`, or `deadline`) would do — in v0.1, capacity strategy output is hypothetical and does **not** change what the binder selects or demote pinned routes. `--scope machine` (the default) folds this repository's runs plus schema-4 runs in other repositories located through their machine owner records; **legacy (schema 1-3) runs in other repositories lack owner records and cannot be discovered**, so their spend and rate-limit signals are omitted from `--scope machine` estimates. `--scope repo` folds this repository's runs alone, overriding `[capacity] scope`. `--pools` defaults to `~/.upstroke/pools.toml`, and `--config` defaults to `./upstroke.toml` (optional), layered over the machine-level settings file `~/.upstroke/upstroke.toml` (beside `~/.upstroke/pools.toml`, read for every repository on the machine; when `upstroke capacity --pools <path>` is used, `upstroke.toml` beside that pools file). Across Upstroke commands, repository keys (`./upstroke.toml` or `--config <path>`) override `~/.upstroke/upstroke.toml` key-by-key inside tables and replace scalars and arrays whole.
- `upstroke connect`: discovers installed official agent CLIs, checks auth state, and writes `~/.upstroke/pools.toml` (or `--pools <path>`). Without `--force`, `upstroke connect` refuses to overwrite a differing existing pools file and prints **only the proposed replacement file text** (not a diff and without listing removed entries). `upstroke connect --force` rebuilds the pools file from discovered CLIs, carrying over only the six valid operator keys per matching pool for the same agent (`profile` for Claude Code pools only, `monthly_allowance`, `endpoint`, `usage_provider`, `usage_token_env`, `usage_account`) when the existing file parses as TOML and discarding hand-added pools or other tuned settings such as `reserve`. Always compare that proposed text against the existing pools file before seeking **explicit user approval** for `upstroke connect --force`, so every hand-added pool or custom key (such as `reserve`) that would be lost is disclosed to the user.
- `upstroke capacity --windows`: on the host runner, asks each eligible Claude Code and Codex subscription pool's own CLI for its usage windows and prints one `schema` 1 JSON document in place of the report. It sends no prompt and stores nothing (`upstroke` makes no network request of its own; any request is made by the started CLI). Under a container runner, no pool is asked (`not-asked` / `runner-is-container`). Conflicts with `--refresh` and `--scope`.
- `upstroke capacity --refresh`: run **only when the user explicitly asks**. Queries each opted-in pool's documented billing endpoint (`usage_provider`) over HTTPS through `curl` using credentials from `usage_token_env`, stores usage reports in the `capacity/usage/` subdirectory beneath the active pools file's directory (`~/.upstroke/capacity/usage/` by default, or `<pools-dir>/capacity/usage/` beside `--pools <path>` when a custom pools path is passed), and then prints the capacity report. Avoid pointing `--pools` inside a repository checkout: `--refresh` writes untracked report files there that can block a subsequent clean-tree `upstroke run`. This is the only flag of any command where `upstroke` makes HTTPS requests of its own; `run` and `resume` never call it.

## 2. Author an annotated markdown plan

Write plans to satisfy both the markdown plan parser and strict planner rules with zero warnings:

- **Size limits**: keep the plan **at most 65,536 bytes** (after CRLF-to-LF folding) and **no line longer than 1,000 bytes**; strict planner checks (`Rule::Size`) refuse plans or lines above these limits before reading them.
- **Preamble (optional title, required assumptions)**: above the first task heading, only the `# <Title>` line is optional (at most one line); under the strict planner rules, an `Assumptions:` block is **required** (either the single line `Assumptions: none`, or `Assumptions:` followed directly by one or more `- ` list items containing real text).
- **Task count and headings**: include between **1 and 40** tasks. Head each task with `##` or `###` (do not name a task `Acceptance`, `Done when`, or `Success criteria`, which arm acceptance lists).
- **Forbidden markdown constructs**: never write horizontal rules made only of hyphens (such as `---` or `- - -`) and never write checklist boxes (`[ ]`, `[x]`, `[X]`) in any list anywhere in the plan, including acceptance lists. Numbered lists under a task heading are task steps, not separate tasks. Keep the file clean UTF-8 (LF endings; no disallowed control, line/paragraph separator, or bidi characters; no numeric character references at all, such as `&#10;` or `&#39;`; and none of `&NewLine;`, `&lrm;`, or `&rlm;`).
- **Task annotations**: place one HTML comment directly under (or inline in) each task heading using the canonical form:
  `<!-- upstroke: id=<id> kind=<kind> depends=<ids> paths=<globs> -->`
- **All 8 valid annotation keys**:
  - `id` (required): unique across the plan; lowercase ASCII `a-z`, digits `0-9`, and hyphens `-` only.
  - `kind` (required): one of the 7 `TaskKind` values: `design`, `implement`, `fix`, `refactor`, `test`, `docs`, `chore`.
  - `depends` (required): comma-separated task IDs with no spaces (for example `depends=first,second`), or empty `depends=` for no dependencies (omitting `depends` falls back to document order). Every ID must exist in the plan with no cycles.
  - `paths` (recommended): comma-separated files or globs with no spaces (for example `paths=src/api/**,Cargo.toml`), combined with path hints extracted from the task body.
  - `tier` (optional): suggested starting tier: `small`, `mid`, or `frontier`.
  - `min` (optional): binding minimum tier floor: `small`, `mid`, or `frontier`.
  - `out` (optional): comma-separated artifact name(s) produced by this task.
  - `needs` (optional): comma-separated artifact name(s) consumed by this task; a producer (`out=`) must exist, and unless this task is itself the first task whose `out=` names that artifact (never add a self-dependency, which creates a cycle of one), the consumer must depend directly or transitively on that producer task, or validation warns.
- **Acceptance criteria**: after the task body, leave a blank line, write a standalone `Acceptance:` paragraph on its own line, and follow it immediately with one or more single-line `- ` bullets. Never use checkboxes or fenced code blocks inside acceptance criteria.
- **Task sizing and worker path boundaries**: size each task for one agent in one sitting (roughly 1-2 files or ~150 changed lines) with observable, testable criteria and settled design choices. Never assign worker tasks that touch the denied dot-directories `.git/**`, `.upstroke/**` (`**/.upstroke/**`), or `.claude/**` (`**/.claude/**`).

Minimal example plan (passes `upstroke validate` with zero errors and zero warnings in a clean environment — no repo or machine config overrides, gate-resolution or review-plan warnings, or unreadable/unfollowed capacity runs under configured pools; otherwise `upstroke validate` can report machine-level settings overrides, gate-resolution or review-plan warnings, or capacity warnings such as unreadable/unfollowed indexed runs under `warnings:`):

```markdown
# Add a quiet flag to export

Assumptions:
- Default output without `--quiet` remains unchanged.

## Add the quiet CLI flag
<!-- upstroke: id=quiet-flag kind=implement depends= paths=src/cli.rs -->
Add a `--quiet` flag to suppress progress lines while keeping the exported output unchanged.

Acceptance:
- Running with `--quiet` suppresses progress lines
- Running without `--quiet` preserves existing progress output

## Add tests for quiet output
<!-- upstroke: id=quiet-tests kind=test depends=quiet-flag paths=tests/export_quiet.rs -->
Add tests covering both default and `--quiet` invocations.

Acceptance:
- Tests pass for both default and `--quiet` runs
```

Once your installed `upstroke` supports `upstroke plan`, check `upstroke plan --help` before relying on it for automated plan drafting; until then, author and refine annotated markdown plans directly using the grammar above.

## 3. Validate and obtain explicit user approval before spending

Always preview the plan at zero spend before executing anything:

```bash
upstroke validate <plan.md> [--emit-json] [--config <path>]
upstroke run <plan.md> --dry-run [--budget <usd>] [--config <path>]
```

- Run `upstroke validate <plan.md>` and `upstroke run <plan.md> --dry-run` **from the target repository root** (never from a scratch directory): validation resolves `config_root` from the current working directory to discover the default `./upstroke.toml` and derive project gates, so running from outside the target repository can preview different models and gates than the live run will execute. `upstroke validate <plan.md>` parses the plan, checks the dependency graph and artifact wiring, resolves routing chains, gates, and reviewers, and prints any warnings at zero spend. Pass `--emit-json` to write `plan.normalized.json` (the normalized IR) to the current directory, or `--config <path>` to override `./upstroke.toml` while `~/.upstroke/upstroke.toml` remains layered beneath it (repo keys winning key-by-key inside tables and replacing scalars and arrays whole). Under `warnings:`, `upstroke validate` can report machine-level settings overrides, gate-resolution or review-plan warnings, and capacity warnings (such as unreadable or unfollowed indexed runs when pools are configured), in addition to plan or config warnings.
- `upstroke run <plan.md> --dry-run` prints the same preview and echoes a CLI `--budget <usd>` flag with zero spend and no agent invocations. Both `validate` and `run --dry-run` previews omit `[budgets]` from both the repo config (`./upstroke.toml` or `--config <path>`) and `~/.upstroke/upstroke.toml`. `[budgets] run_usd` (or `--budget`) and `[budgets] task_usd` are enforced independently: setting only `task_usd` leaves **aggregate run spend uncapped** (each new task starts with zero prior task spend, a task finishing above `task_usd` on its first attempt does not stop the run, and integration/review charges accrue on the run).
- Fix every parser warning, dependency error, and gate or CLI issue before proceeding.
- Inspect `--budget`, the repo config (`./upstroke.toml` or `--config <path>`), **and** `~/.upstroke/upstroke.toml` for `[budgets]` (`run_usd` and `task_usd`, repo overriding machine), then show the validated task graph, planned models and reviewers, gates, and **both ceilings separately** — the effective **run ceiling** (explicitly stating **"no run ceiling"** whenever neither `--budget` nor `[budgets] run_usd` is set, even if `task_usd` is configured) and the effective **per-task ceiling** (explicitly stating **"no task ceiling"** when `[budgets] task_usd` is unset, or **"no budget caps (unlimited spend)"** when neither ceiling is set) — and obtain **explicit user approval** before running for real.
- Verify the git working tree is clean before running: `upstroke run` refuses **untracked files** as well as modified files. Keep draft plan files outside the repository working tree and pass their external path while running `validate`, `run --dry-run`, and `run` from the target repository root; if `--emit-json` is used from the target repository root, remove or move the standalone emitted `plan.normalized.json` out of the checkout (or obtain explicit user approval to commit or ignore it) before running `upstroke run`.

## 4. Run, monitor, answer, amend, resume, and export

### Run a plan

```bash
upstroke run <plan.md> [--budget <usd>] [--interaction never|on-block|on-milestone] [--config <path>]
```

- `--budget <usd>`: API-equivalent dollar ceiling replacing only `[budgets] run_usd` (never `[budgets] task_usd`). The run starts no new work once the reported spend of finished work reaches the run ceiling (`--budget` / `[budgets] run_usd`). It also stops if a task needs another attempt after its own reported spend has reached the per-task ceiling (`[budgets] task_usd`); a task that finishes successfully above that ceiling does not stop the run. Both stops exit `3`. Work already started, and its reviews, can exceed a ceiling. Budget ceilings sum only reported dollar amounts: an invocation whose CLI reports no price (Codex, for example) contributes zero on its own, **while any priced review pass on an unpriced worker's attempt still adds its reported cost to both the run and task ceilings**.
- `--interaction never|on-block|on-milestone`: overrides `[interaction] mode` (`never` is the CI / non-interactive setting; questions park their tasks and the run reports them instead of waiting).
- `--config <path>`: repo config path (default `./upstroke.toml`, optional), layered over `~/.upstroke/upstroke.toml`.
- **Blocking and timeouts**: both `upstroke run` and `upstroke resume` block until the run ends. `--interaction never` only disables waiting on user answers (otherwise a non-TTY run waits up to `[interaction] wait_on_block_secs`, default 30 minutes, when blocked) and does **not** bound run duration: a single attempt alone can run up to `DEFAULT_ATTEMPT_TIMEOUT` (30 minutes) before verification gates and model reviews, and killing a foreground `upstroke` process mid-attempt marks that attempt interrupted with uncharged spend that counts against no budget ceiling in `Spend::replay`. Agents with short shell tool limits **must** start `upstroke run` and `upstroke resume` in a **detached session whose lifetime, process group, and stdio (stdin, stdout, and stderr redirected away from the tool's pipes to null and an external log file outside the repository) survive the tool call** (for example `setsid` with redirected stdin, stdout, and stderr on Unix, or a detached background process/session on Windows) — not plain shell `&` alone, which keeps the child in the tool's process group and holding its output pipe, where tool timeout cleanup kills the run mid-attempt — and monitor progress via `upstroke status`, rather than running them in the foreground with `--interaction never`.

**Exit codes for `upstroke run` and `upstroke resume`**:
- `0`: run complete
- `1`: error or run halted
- `2`: parked on one or more unanswered human questions (CLI usage errors also exit `2`)
- `3`: stopped at a budget ceiling, covering both the run ceiling (`--budget` / `[budgets] run_usd`) and the per-task ceiling (`[budgets] task_usd`). Check which ceiling the run-end report names and whether the run is **schema-4** or **legacy (schema 1-3)**:
  - **Schema-4 runs**: `upstroke resume --budget <usd>` replaces `[budgets] run_usd` (never `[budgets] task_usd`). If a task ceiling tripped, raise `[budgets] task_usd` via an external `--config <path>` copy or the repo config (`./upstroke.toml` or `--config <path>`) — or in `~/.upstroke/upstroke.toml` only with explicit user approval to change the machine-wide default — which does not reset the root checkout.
  - **Legacy (schema 1-3) runs**: `upstroke resume` accepts `--budget` on the CLI but **ignores it** during budget enforcement (`resume_harness_inner_on` does not copy CLI `budget_usd` into preflight `RunOptions`); legacy runs enforce only `[budgets] run_usd` and `[budgets] task_usd` from configuration (repo or `--config` layered over `~/.upstroke/upstroke.toml`). Do **not** edit the tracked repo config or place an untracked config file inside the repository when resuming a legacy run: when a legacy run stops at a budget ceiling (or parked) with no attempt in flight, `resume` loads the config and then runs `git reset --hard HEAD` and `git clean -qfd` (`discard_uncommitted`) with no kept recovery pin, erasing uncommitted tracked edits and untracked config files in the checkout (and refuses switching branches if the checkout is dirty on another branch). Instead, set `[budgets] run_usd` and/or `[budgets] task_usd` in an external copy of the effective config outside the repository and pass it via `--config <path>` (re-passing that `--config <path>` on any subsequent `resume`, since `--config` passed only to an earlier `resume` is not kept automatically).
  - Across all resumes, `upstroke resume` does **not** persist or inherit CLI `--interaction` from a prior `run` or `resume` (when omitted, it falls back to config `[interaction] mode`, default `on_block`), so re-pass prior CLI `--interaction` alongside prior CLI `--budget` (for schema-4 runs) and any prior resume `--config` if needed.

### Monitor progress

```bash
upstroke status [<run-id>] [--follow]
```

- Omit `<run-id>` for the most recent run, or pass a full run ID or unambiguous prefix.
- Add `--follow` to replay recorded events and stream new events one line per event until the run finishes.
- `upstroke status` truncates each open question's context to the first line (120 bytes) and omits options (schema-4 status omits context too, listing only the question ID, origin, and task key). Run bare `upstroke answer <question-id>` with empty input (for example non-interactively with empty stdin) to print the full question, context, and numbered options without writing an answer (empty input is refused with nothing recorded) before presenting them to the user.

### Answer parked questions

```bash
upstroke answer <question-id>
upstroke answer <question-id> --option <N>
upstroke answer <question-id> --text "<answer>"
upstroke answer <question-id> --decline
```

- `<question-id>` accepts a full ID or unambiguous prefix.
- **Inspect the full question first**: because `upstroke status` truncates open-question context to the first line (120 bytes) and omits options (schema-4 status lists only IDs), run bare `upstroke answer <question-id>` with empty input — for example `< /dev/null` on Unix, `< NUL` in `cmd.exe`, or `"" | upstroke answer <question-id>` in PowerShell (PowerShell reserves `<` and rejects `< NUL` before `upstroke` runs, whereas piping an empty string sends an empty line that `interaction::interpret` trims to empty and refuses without writing an answer) — to print the full question, context, and numbered options (to stderr) without writing an answer.
- `--option <N>`, `--text "<answer>"`, and `--decline` are mutually exclusive. **Always submit displayed choices by option number (`--option <N>`) or decline via `--decline`** (reserving `--text` for free-text guidance); never copy a displayed option's label into `--text`. Per `interaction::interpret` and schema-4 `answer_for`, copying a displayed give-up option label into `--text` on an ordinary schema-4 retry question records an ordinary `Answered` response and can **retry** the task instead of declining it, whereas on an `ApproveSpend` question passing the exact displayed decline option label via `--text` (or stdin) **does** match option 2 at schema-4 ingestion (`chosen_index`) and triggers a decline (with full halt or lineage-failure impact).
- **Declining halts the entire run by default (and fails a repair lineage under `"continue"`)**:
  - **Live vs. stopped halt policy**: a **live** `upstroke run` or `upstroke resume` process uses the `[engine] on_task_failure` value it **loaded when that process started** (from that invocation's repo or `--config` file layered over `~/.upstroke/upstroke.toml`, default `"halt"`); editing either config file on disk while the process is running does **not** change the live process's halt policy. Verify what policy was effective when the live process started (and if config files may have changed since startup, warn the user that the live process will apply its startup-loaded policy, not the current files on disk). A **stopped** run applies the effective `[engine] on_task_failure` loaded by the next `upstroke resume` (from its repo or `--config` file layered over `~/.upstroke/upstroke.toml`, default `"halt"`).
  - **Halt vs. `"continue"` impact**: under `"halt"` (the default), declining a question halts the entire run (exit `1`), skips unfinished independent tasks, and makes the run **non-resumable** (requiring a new run). Under effective `[engine] on_task_failure = "continue"`, declining fails **that task and, for a schema-4 merge-repair task, every unmerged member of its repair lineage including the original (root) task**, and blocks their dependents (already-merged ancestors remain merged, and unrelated tasks continue); never tell the user that declining a repair task under `"continue"` fails only that repair task.
  - **Every decline form carries this impact**: `--decline`, `--option <N>` choosing the question's (`skip`) decline or give-up option (even though that option's own text says its dependents will be blocked), numeric decline text (`--text "<N>"` or `<N>` on stdin matching that numbered (`skip`) option, per `interaction::interpret`), keywords `skip`, `decline`, `fail`, or `abandon` (case-insensitive) via `--text` or stdin, and on an `ApproveSpend` question passing the exact displayed decline option label via `--text` or stdin (matched as option 2 by schema-4 `chosen_index`). Always explain this halt or lineage-failure impact to the user before submitting any form of decline.
- Always present the full parked question, context, and numbered options to the user first, and submit only their explicit decision. If the run is live it picks up the answer automatically; if stopped, continue with `upstroke resume <run-id>`.

### Preview amendments and resume runs

```bash
upstroke amend <run-id> <edit.md> --dry-run
upstroke resume <run-id> [--amend <edit.md> [--basis "<reason>"]] [--budget <usd>] [--interaction never|on-block|on-milestone] [--config <path>]
```

- `upstroke amend <run-id> <edit.md> --dry-run`: `--dry-run` is **mandatory**; without it, `upstroke amend` refuses before reading or writing anything. It validates `<edit.md>` (one `##` or `###` section per task in the plan's markdown grammar, each naming its task with `id=`) and checks whether a non-stopped schema-4 run's fold would admit edits to task **title, body, acceptance criteria, and path hints** without writing or appending anything (changing `kind`, `tier`, `min`, `depends`, `needs`, or `out` is refused). On a stopped run (parked or at budget), it reports the run as stopped and prints the `upstroke resume <run-id> ... --amend <file>` command instead.
- **Whole-section replacement**: each edit section in `<edit.md>` replaces the task's title, body, acceptance criteria, and path hints **whole** ("nothing is defaulted": any omitted field is cleared, and dry-run or offer output prints only the names of changed fields). Every edit section must restate everything intended to stay.
- `upstroke resume <run-id>`: continues an interrupted, parked, or budget-stopped run from its event log (blocks until the run ends — under short shell tool limits, start in a **detached session whose lifetime, process group, and stdio redirected away from the tool's pipes to null and an external log file outside the repository survive the tool call** as with `run`, rather than plain shell `&` alone, and monitor progress via `upstroke status` — with the same exit codes `0`, `1`, `2`, `3` as `run`; halted runs are non-resumable).
  - `--amend <edit.md>` applies the edit file to a schema-4 run after recovery and before dispatching anything (using the whole-section replacement semantics above); if the edit file has problems or the fold refuses it, nothing is dispatched.
  - `--basis "<reason>"` records why the plan is amended and requires `--amend`. The same basis and edits apply once; under a different basis, every edit must change its task's text as it then stands.
  - `--budget <usd>`: budgets are **re-derived at resume** (from the repo or `--config` file layered over `~/.upstroke/upstroke.toml`) rather than inherited from the stopped run. On **schema-4 runs**, `--budget <usd>` replaces only `[budgets] run_usd` (never `[budgets] task_usd`); to raise `[budgets] task_usd`, use an external `--config <path>` copy or the repo config (or `~/.upstroke/upstroke.toml` only with explicit user approval to change the machine-wide default), which does not reset the root checkout. On **legacy (schema 1-3) runs**, `upstroke resume` accepts `--budget` on the CLI but **ignores it** during budget enforcement (`resume_harness_inner_on` does not copy CLI `budget_usd` into preflight `RunOptions`); legacy runs enforce only `[budgets] run_usd` and `[budgets] task_usd` from configuration. Do **not** edit the tracked repo config or place an untracked config file inside the repository when resuming a legacy run: on a budget-stopped or parked legacy run with no attempt in flight, `resume` loads the config and then runs `git reset --hard HEAD` and `git clean -qfd` (`discard_uncommitted`) with no kept recovery pin, erasing uncommitted tracked edits and untracked config files in the checkout (and refuses switching branches if the checkout is dirty on another branch). Instead, set `[budgets] run_usd` and/or `[budgets] task_usd` in an external config copy outside the repository passed via `--config <path>`, and re-pass that `--config <path>` on any subsequent `resume` (it is not kept automatically), alongside prior CLI `--budget` (for schema-4 runs) and prior CLI `--interaction` (`upstroke resume` does **not** persist or inherit CLI `--interaction` from a prior `run` or `resume`, falling back to config `[interaction] mode`, default `on_block`).
  - `--interaction never|on-block|on-milestone` overrides `[interaction] mode` for the resumed run. `upstroke resume` does **not** persist or inherit CLI `--interaction` from a prior `run` or `resume` — when omitted, `resume` falls back to config `[interaction] mode` (default `on_block`, resolved from the repo config layered over `~/.upstroke/upstroke.toml`), so re-pass prior CLI `--interaction` alongside prior CLI `--budget` (for schema-4 runs) and any prior resume `--config` if needed.
  - `--config <path>` defaults to the repo config path recorded at run start (a `--config` passed only to an earlier `resume` is not kept automatically), with `~/.upstroke/upstroke.toml` still layered beneath it.

### Export routing decisions

```bash
upstroke export-decisions <run-id> [--format jsonl|csv]
```

- Reads a settled, non-live run's event log and `plan.normalized.json` and writes decision rows to stdout (`jsonl` by default, or `csv`). Makes no HTTP request, branch switch, lock acquisition, or file write.

## 5. Hard safety rules

- **Never bypass gates or hand-edit Upstroke run internals.** Never disable or work around verification gates, and never manually create, edit, or delete files inside `.upstroke/runs/` or `~/.upstroke/runs/` (such as `events.jsonl`, run-directory `plan.normalized.json`, `questions/`, `answers/`, or `run.lock`) or `upstroke` run git refs. Use the `upstroke` CLI exclusively. (Removing a standalone `plan.normalized.json` created outside run directories by `upstroke validate --emit-json` is fine.)
- **Never spend without explicit user approval.** Never execute `upstroke run` without `--dry-run`, and never execute `upstroke resume` (it has no dry run), unless the user has explicitly approved executing the validated plan, scope, and both effective ceilings disclosed **separately** (checked across `--budget` — noting that legacy schema 1-3 `resume` ignores CLI `--budget` — the repo config `./upstroke.toml` or `--config <path>`, and `~/.upstroke/upstroke.toml`, where `[budgets] run_usd`/`--budget` and `[budgets] task_usd` are enforced independently: explicitly state **"no run ceiling"** whenever no effective run ceiling is set — neither `--budget` nor `[budgets] run_usd`, or on legacy schema 1-3 `resume` whenever `[budgets] run_usd` is unset — even if `task_usd` is configured, **"no task ceiling"** when `[budgets] task_usd` is unset, or **"no budget caps (unlimited spend)"** when neither ceiling is set). Never run `upstroke capacity --refresh` unless the user explicitly asks for it.
- **Never answer parked questions autonomously.** Whenever a run parks on a human question, inspect and surface the full question, context, and numbered options to the user (using bare `upstroke answer <question-id>` with empty input: `< /dev/null` on Unix, `< NUL` in `cmd.exe`, or `"" | upstroke answer <question-id>` in PowerShell), wait for their instruction, and submit only their choice through `upstroke answer`. **Always submit displayed choices with `--option <N>` or decline with `--decline`** (reserving `--text` for free-text guidance), never by copying a displayed option's label into `--text` (per `interaction::interpret` and schema-4 `answer_for`, copying a displayed give-up label into `--text` on an ordinary schema-4 retry question records `Answered` and can **retry** the task instead of declining it, whereas on an `ApproveSpend` question passing the exact displayed decline option label via `--text` or stdin matches option 2 via `chosen_index` and triggers a decline). Before submitting any form of decline (`--decline`, `--option <N>` choosing a (`skip`) decline or give-up option, numeric decline text `--text "<N>"` or `<N>` on stdin matching that numbered (`skip`) option per `interaction::interpret`, case-insensitive keywords `skip`, `decline`, `fail`, or `abandon` via `--text` or stdin, or on an `ApproveSpend` question the exact displayed decline option label via `--text` or stdin), verify which `[engine] on_task_failure` policy governs: a **live** `run` or `resume` process uses the policy it **loaded when that process started** (from its repo or `--config` file layered over `~/.upstroke/upstroke.toml`, default `"halt"`; editing files on disk does **not** change the live process's halt policy — warn the user if config files may have changed since startup), while a **stopped** run applies the policy loaded by the next `upstroke resume`. Explain that under `"halt"` declining halts the entire run (exit `1`), skips unfinished independent tasks, and makes the run non-resumable, and under effective `[engine] on_task_failure = "continue"` declining fails **that task and, for a schema-4 merge-repair task, every unmerged member of its repair lineage including the original (root) task**, blocking their dependents (already-merged ancestors remain merged, and unrelated tasks continue).
- **Never silently modify agent skill or configuration files.** Never create, edit, or overwrite `~/.upstroke/upstroke.toml` or `~/.upstroke/pools.toml` (including via `upstroke connect --force`) without explicit user approval, and never create, edit, symlink, or remove files inside `~/.claude`, `~/.agents`, `~/.codex`, or `~/.gemini` without explicit user opt-in; skill installation is strictly opt-in.
