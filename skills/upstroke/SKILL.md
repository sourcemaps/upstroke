---
name: upstroke
description: Plans, validates, runs, monitors, answers, amends, resumes, and inspects capacity for multi-step coding work orchestrated by the upstroke CLI. Use when a user wants to author or validate an upstroke plan, run tasks unattended on an isolated run branch, monitor or answer parked runs, amend or resume a stopped run, or inspect agent pool capacity.
license: Apache-2.0
---

# Orchestrating coding work with upstroke

`upstroke` is a headless conductor for official AI coding-agent CLIs (Claude Code, Codex, GitHub Copilot, and Antigravity `agy`). It runs an annotated markdown plan on its own `upstroke/run-<id>` branch using isolated git worktrees (one per task in schema-4 runs; older schema 1-3 runs resume sequentially), verifies every task through objective gates and model review, escalates failures up an explicit tier chain, and commits only verified work. Agents edit files and never commit; `upstroke` owns git, judges diffs rather than transcripts, and never pushes.

Use this skill when the user wants to plan, validate, run, monitor, answer, amend, resume, or check capacity for multi-step coding work conducted by `upstroke`.

## 1. Check setup and pool capacity first

Before drafting or running a plan, inspect the available agent CLIs and pool estimates so routing and capacity constraints are clear:

```bash
upstroke capacity [--config <path>] [--pools <path>] [--scope machine|repo]
upstroke connect [--force] [--pools <path>]
upstroke capacity --windows [--config <path>] [--pools <path>]
upstroke capacity --refresh [--config <path>] [--pools <path>] [--scope machine|repo]
```

- `upstroke capacity`: checks agent sign-in and reports every pool's estimated remaining capacity, resets, and active strategy effect from runs on disk. `--scope machine` (the default) folds every run on this machine, while `--scope repo` folds this repository's runs alone, overriding `[capacity] scope`. `--config` defaults to `./upstroke.toml` (optional) and `--pools` defaults to `~/.upstroke/pools.toml`.
- `upstroke connect`: discovers installed official agent CLIs, checks auth state, and writes `~/.upstroke/pools.toml` (or `--pools <path>`). Without `--force`, it prints the difference and refuses to overwrite a differing existing pools file.
- `upstroke capacity --windows`: on the host runner, asks each eligible Claude Code and Codex subscription pool's own CLI for its usage windows and prints one `schema` 1 JSON document in place of the report. It sends no prompt and stores nothing (`upstroke` makes no network request of its own; any request is made by the started CLI). Under a container runner, no pool is asked (`not-asked` / `runner-is-container`). Conflicts with `--refresh` and `--scope`.
- `upstroke capacity --refresh`: run **only when the user explicitly asks**. Queries each opted-in pool's documented billing endpoint (`usage_provider`) over HTTPS through `curl` using credentials from `usage_token_env`, stores usage reports under `~/.upstroke/capacity/usage/`, and then prints the capacity report. This is the only flag of any command where `upstroke` makes HTTPS requests of its own; `run` and `resume` never call it.

## 2. Author an annotated markdown plan

Write plans to satisfy both the markdown plan parser and strict planner rules with zero warnings:

- **Optional preamble**: above the first task heading, include at most one `# <Title>` line and an `Assumptions:` block: either the single line `Assumptions: none`, or `Assumptions:` followed directly by one or more `- ` list items containing real text.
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
  - `needs` (optional): comma-separated artifact name(s) consumed by this task; the consumer must depend directly or transitively on the producer task (and a producer must exist), or validation warns.
- **Acceptance criteria**: after the task body, leave a blank line, write a standalone `Acceptance:` paragraph on its own line, and follow it immediately with one or more single-line `- ` bullets. Never use checkboxes or fenced code blocks inside acceptance criteria.
- **Task sizing and worker path boundaries**: size each task for one agent in one sitting (roughly 1-2 files or ~150 changed lines) with observable, testable criteria and settled design choices. Never assign worker tasks that touch the denied dot-directories `.git/**`, `.upstroke/**` (`**/.upstroke/**`), or `.claude/**` (`**/.claude/**`).

Minimal example plan (passes `upstroke validate` with zero errors and zero warnings):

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

- `upstroke validate <plan.md>` parses the plan, checks the dependency graph and artifact wiring, resolves routing chains, gates, and reviewers, and prints any warnings at zero spend. Pass `--emit-json` to write `plan.normalized.json` (the normalized IR) to the current directory, or `--config <path>` to override `./upstroke.toml`.
- `upstroke run <plan.md> --dry-run` prints the same preview and echoes any `--budget <usd>` ceiling with zero spend and no agent invocations.
- Fix every parser warning, dependency error, and gate or CLI issue before proceeding.
- Show the validated task graph, planned models and reviewers, gates, and any `--budget` cap to the user and obtain **explicit user approval** before running for real.
- Verify the git working tree is clean before running (`upstroke run` refuses a dirty working tree).

## 4. Run, monitor, answer, amend, resume, and export

### Run a plan

```bash
upstroke run <plan.md> [--budget <usd>] [--interaction never|on-block|on-milestone] [--config <path>]
```

- `--budget <usd>`: API-equivalent dollar ceiling overriding `[budgets] run_usd`. The run starts no new work once the reported spend of finished work reaches it (exit `3`); work already started, and its reviews, can exceed it, and an attempt whose CLI reports no price (Codex, for example) counts as zero.
- `--interaction never|on-block|on-milestone`: overrides `[interaction] mode` (`never` is the CI / non-interactive setting; questions park their tasks and the run reports them instead of waiting).
- `--config <path>`: repo config path (default `./upstroke.toml`, optional).

**Exit codes for `upstroke run` and `upstroke resume`**:
- `0`: run complete
- `1`: error or run halted
- `2`: parked on one or more unanswered human questions (CLI usage errors also exit `2`)
- `3`: stopped at budget ceiling (raise `--budget` and `resume`)

### Monitor progress

```bash
upstroke status [<run-id>] [--follow]
```

- Omit `<run-id>` for the most recent run, or pass a full run ID or unambiguous prefix.
- Add `--follow` to replay recorded events and stream new events one line per event until the run finishes.

### Answer parked questions

```bash
upstroke answer <question-id> --option <N>
upstroke answer <question-id> --text "<answer>"
upstroke answer <question-id> --decline
```

- `<question-id>` accepts a full ID or unambiguous prefix.
- `--option <N>`, `--text "<answer>"`, and `--decline` are mutually exclusive (`--decline` gives up on the task and blocks its dependents).
- Always present the parked question, context, and numbered options to the user first, and submit only their explicit decision. If the run is live it picks up the answer automatically; if stopped, continue with `upstroke resume <run-id>`.

### Preview amendments and resume runs

```bash
upstroke amend <run-id> <edit.md> --dry-run
upstroke resume <run-id> [--amend <edit.md> [--basis "<reason>"]] [--budget <usd>] [--interaction never|on-block|on-milestone] [--config <path>]
```

- `upstroke amend <run-id> <edit.md> --dry-run`: `--dry-run` is **mandatory**; without it, `upstroke amend` refuses before reading or writing anything. It validates `<edit.md>` (one `##` or `###` section per task in the plan's markdown grammar, each naming its task with `id=`) and checks whether a non-stopped schema-4 run's fold would admit edits to task **title, body, acceptance criteria, and path hints** without writing or appending anything (changing `kind`, `tier`, `min`, `depends`, `needs`, or `out` is refused). On a stopped run (parked or at budget), it reports the run as stopped and prints the `upstroke resume <run-id> ... --amend <file>` command instead.
- `upstroke resume <run-id>`: continues an interrupted, parked, or budget-stopped run from its event log (with the same exit codes `0`, `1`, `2`, `3` as `run`).
  - `--amend <edit.md>` applies the edit file to a schema-4 run after recovery and before dispatching anything; if the edit file has problems or the fold refuses it, nothing is dispatched.
  - `--basis "<reason>"` records why the plan is amended and requires `--amend`. The same basis and edits apply once; under a different basis, every edit must change its task's text as it then stands.
  - `--budget <usd>` sets the run ceiling at resume. Budgets are **re-derived at resume** rather than inherited from the stopped run, so re-specify `--budget` whenever a CLI ceiling is needed.
  - `--interaction never|on-block|on-milestone` overrides `[interaction] mode` for the resumed run.
  - `--config <path>` defaults to the config path recorded by the run.

### Export routing decisions

```bash
upstroke export-decisions <run-id> [--format jsonl|csv]
```

- Reads a settled, non-live run's event log and `plan.normalized.json` and writes decision rows to stdout (`jsonl` by default, or `csv`). Makes no HTTP request, branch switch, lock acquisition, or file write.

## 5. Hard safety rules

- **Never bypass gates or hand-edit Upstroke run internals.** Never disable or work around verification gates, and never manually create, edit, or delete files under `.upstroke/runs/`, `~/.upstroke/runs/`, `events.jsonl`, `plan.normalized.json`, `questions/`, `answers/`, `run.lock`, or `upstroke` run git refs. Use the `upstroke` CLI exclusively.
- **Never spend without explicit user approval.** Never execute `upstroke run` without `--dry-run`, and never execute `upstroke resume` (it has no dry run), unless the user has explicitly approved executing the validated plan, scope, and any budget cap. Never run `upstroke capacity --refresh` unless the user explicitly asks for it.
- **Never answer parked questions autonomously.** Whenever a run parks on a human question, surface the full question and options to the user, wait for their instruction, and submit only their choice through `upstroke answer`.
- **Never silently modify agent skill or configuration directories.** Never create, edit, symlink, or remove files inside `~/.claude`, `~/.agents`, `~/.codex`, or `~/.gemini` without explicit user opt-in; skill installation is strictly opt-in.
