## 18. CLI surface

```
upstroke connect                     # discover installed agent CLIs, auth, plans; writes ~/.upstroke/pools.toml
upstroke design <brief>              # v0.3: interactive design phase (until then: Claude Code plan mode)
upstroke validate <plan>             # parse, task table, routing + capacity preview
upstroke run <plan> [--dry-run] [--budget <usd>] [--config <path>]
upstroke resume <run-id> [--amend <file> [--basis <text>]]
upstroke status [<run-id>] [--follow]
upstroke answer <question-id> [--option N | --text "..."]
upstroke amend <run-id> <file> --dry-run              # whether the run would admit an edit to its tasks' text; appends and writes nothing
upstroke capacity [--refresh] [--scope machine|repo]  # all pools: remaining, resets, active strategy effect
upstroke capacity --windows [--config <path>] [--pools <path>]
upstroke capacity serve [--pools <path>] [--dir <path>] # Unix, stage 1 built: local capacity handler over a Unix socket
upstroke export-decisions <run-id> [--format jsonl|csv] # landed 2026-08-12: local versioned attempt projection to stdout
upstroke skill install --agent <claude|codex|antigravity|all> [--scope user|project] [--dry-run] [--force]
upstroke skill status [--agent <claude|codex|antigravity|all>] [--scope user|project]
upstroke skill uninstall --agent <claude|codex|antigravity|all> [--scope user|project] [--dry-run] [--force]
```

The export reads only the named, non-live run's event log and `plan.normalized.json`: it makes no HTTP request, branch switch, lock acquisition, or write. JSONL is the default; CSV has the same logical rows, with nested review passes and path hints represented as quoted JSON cells. See §25 for schema 2, legacy unknowns, and the measured/derived boundary.

`upstroke amend <run-id> <file> --dry-run` asks whether a run would admit an edit to its tasks'
text, and appends and writes nothing. Without `--dry-run` the command refuses before it reads
anything, and points to `upstroke resume --amend`, which applies an edit. The file is read to its
end, as `validate` reads a plan,
so a file piped to the command is read in full. The file holds one `##` or `###` section per task,
read by the plan reader's own section reader; a section's title, body, acceptance criteria and path
hints (its `paths=` values, then the hints in its body) are the task's four new values, and nothing
is defaulted. Each section names its task with `id=`. A warning of the file's reader, a file with
no section, a section whose `id=` is missing or empty, an id the run does not have, and a `kind`,
`tier`, `min`, `depends`, `needs` or `out` written with a value other than the run's, an empty
list where the run has names included, are each reported, and with any of them the fold is not
asked. A differing `depends`, `needs` or `out` is printed as a list of quoted names, so a name that holds a comma does not read as two. Otherwise the
run's fold, at the log's committed lines, is
offered one `plan_amended` record holding one edit per section, and the command prints its answer:
`would admit`, with what each edit changes, or `would refuse`, with the fold's own reason
(§5, §26). A run that finished parked or at its budget takes no record until it is resumed, and
is reported as not checked, with the command that resumes it: for a stop at the run ceiling the
run-end report's `upstroke resume <id> --budget <usd>`, otherwise, a stop at a task ceiling
included, `upstroke resume <id>`, since `--budget` replaces the run ceiling alone; the answer names
the resume that would take an edit file: that command with `--amend <file>` after it, `<file>`
printed as written. For a stop at a task ceiling the answer then adds the run-end report's note: a
run ceiling given on an earlier command line and a config given to an earlier resume are not kept,
and giving them again on the command keeps them; for a stop at the run ceiling it adds the run-end
report's note that a config given to an earlier resume is not kept and to give `--config` again on
the command. No path is put into the command: a path is not
shell text, and an edit read from
a pipe cannot be read again, so the operator names the file, or supplies the edit again. Likewise,
every printed `upstroke resume` command (`status`, run-end budget reports, `amend --dry-run`, and
`answer` on a stopped run) emits a copyable command only when the run id is shell-safe across POSIX
and Windows shells (ASCII alphanumeric first byte, remaining bytes ASCII alphanumeric or `-`, `_`,
`.`); otherwise it omits the copyable command, prints the id with injective Rust debug escaping so
control characters and whitespace variants stay distinguishable, explains that schema-4 resume
refuses non-ULID run ids, and for legacy runs directs the operator to the exact directory name under
`.upstroke/runs/`, checking that it is unique ignoring ASCII case, with options placed before `--`
and passed as one literal argument without shell expansion (or a shell-safe, unambiguous prefix /
direct non-`cmd.exe` invocation on Windows), omitting any command-specific follow-up note when the
command itself is suppressed. Status, report, and `amend` run-id headers and run-path lines
debug-quote values containing Unicode line or paragraph separators (`\u{2028}`, `\u{2029}`) so a
rejected run id cannot split a row before the refusal, and `upstroke answer` formats each
identifier in its receipt line injectively (debug-quoting empty identifiers or any identifier
holding whitespace, controls, Unicode line separators, backslashes, or quotes) so distinct answers
never collide and a run or question id cannot split the receipt into extra lines or forge a
following command. Control
characters in the file's or the log's text are printed visibly. The exit code is 0 when the fold
would admit the edit and 1 otherwise.

`upstroke resume <run-id> --amend <file> [--basis <text>]` reads the file and the run's log before
the resume takes its locks and composes the edits as the dry run does. A file problem is printed
and the command exits 1 with nothing appended or dispatched. Otherwise it prints what it offers,
and the resume
offers one `plan_amended` record to the run's fold after its recovery and before it dispatches
anything, under its locks. Before that, the resume itself refuses the record when a task it edits
is not, in the log it holds, the task the offer read: the same recorded entry, with the title,
body, acceptance and path hints the offer's list was compared with. The command reads the file and
the run again each time it is run, so it meets this only when the log's entry at a task it edits
changed between that read and the resume's lock, however the log came to differ; a caller that
holds an offer meets it whenever the log it resumes differs there. A new
offer of the edit, one read from a pipe supplied again, reads the run as it stands. A refusal of
the offer, the resume's own or the fold's, ends the resume with its reason, the amendment not
appended and nothing dispatched, `run_resumed` standing, and the run resumable as it stands. The
record's author is a human via `resume --amend` and its basis the `--basis` text, empty without
it. An amendment's id is derived from its basis and its edits, so the same basis and edits are
applied to a run once. Offered again to a run that still resumes, they are refused, whatever was
amended in between: as already applied when the fold is reached, or first by the resume's own
refusal above; a run that has completed or halted refuses the resume itself, as it refuses any.
Under a different `--basis` the same edits are a new amendment, and the fold judges it as any
other: it is admitted only if every edit changes its task's text as it then stands. A file with
other text is a new amendment and replaces the tasks' text whole, which is the operator's act, and
its offer lists every value it changes. The dry run asks under its own fixed id and does not report
an amendment as already applied. `AlreadyApplied`: this amendment is in the log. Resume without
`--amend`. `Unchanged`: nothing of this offer was applied. Remove or correct that task's section and
offer again. A run another process holds is refused at its lock, as any resume is, so a run in
progress cannot be amended yet.

A command stopped by an error prints `error:` and the reason on stderr. The reason may span lines,
as a failed plan validation's list does, and every line after the first is indented two spaces, so
no text inside it can start a line of its own. A carriage return or tab inside it becomes one space,
and any other control character but a line feed is written as its `\u{..}` escape.

`connect` prints an agent summary with its auth state and pool, or its reason for being skipped.
The summary marks a pool whose `kind` is a default. Discovery notes follow on indented continuation
lines; each physical note line is prefixed separately and control characters become spaces, so a
note cannot create an unprefixed warning record. A skipped agent's error is reported once. Warnings
follow the agent summaries, then `wrote <path>`, `unchanged: <path>`, or the refusal with the proposed
file and what `--force` keeps. §17 describes that file and its rewrite rules.

`capacity` reports every pool from what is on disk: the signals and the self-metered draw folded
from every run on the machine (§13), or from this repository's alone with `--scope repo` or
`[capacity] scope = "repo"`, the flag outranking the setting, and whatever provider reports the
capacity tracker stored. It prints one `scope:` line saying which, from how many runs and
repositories. It also probes each agent's CLI for its sign-in, which is why probing lives here
and not in `validate`. `--refresh` and `--windows` are the capacity tracker (§13). `--refresh`
is the only flag of any command with which upstroke makes a network request of its own; a
request made under `--windows` is made by a Claude Code, Codex or Antigravity it starts, as an agent's requests
in a run are the agent's (§4). With `--refresh`, before the report, it asks the usage endpoint of
each pool that names a `usage_provider` (§17), through `curl`, and prints one line per such pool
— `stored` with what was reported, `skipped` with what was missing (no `usage_token_env`, a
variable that is not set, no account), or `failed` with the provider's status or `curl`'s own
error — and then the report, which now reads what was stored. A refresh that stores nothing is
not an error: the command exits `0` once the report is printed, and each pool's line is where
its outcome is. Without `--refresh` the command asks no provider, and without `--windows` it
asks no CLI for its windows; no other command does either. To keep the reports current, schedule
`upstroke capacity --refresh` with the machine's own scheduler; there is no daemon.

With `--windows`, the command prints no report. It asks each Claude Code, Codex and Antigravity subscription pool's own
CLI for its usage windows (§13) and writes one JSON document, `schema` 1, to standard output; each
warning the configuration gave goes to standard error first, one line each, with each backslash
doubled and each control character and each character above U+007E written as `\uXXXX` (one for
each UTF-16 unit), so that two different warnings never print as the same line. That keeps two
different texts apart, not two pools: the loader writes a pool's name and its agent's name into one
text, and two pools can give the same one. The configuration is read by the loader a fresh schema-4
run uses, not as the report reads it: what that loader refuses is refused here, because the runner
is read from it (§13 says what this does not cover). When the configuration is refused, only the
refusal is printed, as the `error:` line: no warning gathered before it is printed with it, so an
earlier pool's warning is not shown until the refusal is fixed (CW-05). It is printed as an
`error:` reason is (above): a line feed inside it starts an indented line. The report's reading
gives such a refusal as a warning only when the settings it reads alone (`[routing.strategy]` and
`[capacity]`, with the pools file) are accepted, and a line feed in it, as in a runner `kind` that
holds one, splits that warning across lines; when they are refused too, the report stops with the
same `error:` line. The document lists every pool of the pools file, in order, as `read`,
`unavailable` or `not-asked`, with the reason for each that was not read. The reasons are codes,
and the set can grow while `schema` stays 1: a reader goes by `state`. Under `schema` 1, each
`read` pool's `windows` array begins with the leading `"five_hour"` and `"week"` rows
(`"model": null`) — account-wide for Claude Code and Codex, and holding only the Gemini-group
quota for Antigravity (not account-wide across its hosted third-party models) — followed by any
`model_windows` rows, each carrying its own `"window"` (`"five_hour"` or `"week"`) and `"model"`
(`"opus"`, `"sonnet"`, `"haiku"`, `"fable"`, `"third_party"`, or `"unknown"`): Claude Code's
`model_scoped` entries report `"window": "week"`, while Antigravity's hosted Claude and GPT models
draw on the separate shared third-party quota, reported in `model_windows` as `"window": "five_hour"`
and `"window": "week"` with `"model": "third_party"`. The command exits 0 when every write of the
document and the flush reported success, whatever each pool's state. It exits 1,
with an `error:` line on standard error, when the configuration cannot be read or is refused, when
a CLI it started could not be shown to have ended, or when a write of the document or the flush
reports an error; standard output may then hold nothing, a part of the document or all of it but
its last byte, and none of it is to be used. Exit 0 does not show that a document was delivered: a
standard output that is closed, or open for reading only, reports no error (Rust's standard output
takes a bad descriptor as written; seen on Linux), and the command then exits 0 having written
nothing. If standard error refuses that line too, the command panics, as every command does then. A
reader uses a document only when the exit is 0 and standard output holds one whole JSON document of
`schema` 1, and a window only when its pool and the window are both `read`. It judges a figure's
age from `as_of` against its own clock (`age_seconds` is `received_at` less `as_of`, never below 0:
the time the CLI took to finish and be collected, any difference between the provider's clock and
this machine's, and the age of a copy the CLI answered from all count in it, and it does not say
which), treats a window whose `resets_at` has passed as reset, and reads standard error: a
configuration warning there can mean a pool was asked under another account than its file intended.
A reading whose `as_of` is `null` carried no time. Upstroke knows when it received those figures
and not how old they were.

**`capacity serve`, decided 2026-11-25 (Unix, stage 1 built).** The capacity handler (§13) is a
subcommand of the one binary, `upstroke capacity serve [--pools <path>] [--dir <path>]`, started
explicitly by the operator, under the machine's own service manager if they choose; a run does not
start it (and `capacity --refresh` above still has no daemon). It runs until the operator stops it,
keeps its private state under `--dir` (`<serve_dir>`, default `~/.upstroke/capacity/serve`, holding
`serve.lock`, `serve.log`, and `serve.sock`), and listens on a local Unix domain socket
(`serve.sock`) for the version-1 protocol (§27); unlike the rest of `capacity`, which is classed
`CommandClass::ReadOnly`, it is classed `CommandClass::Write` alongside `run` and `resume` (a class
that governs how a command's process and its children are contained, not whether it writes files:
`capacity --refresh` already stores reports under `~/.upstroke/capacity/usage/`). On Unix, startup
loads pools once from `--pools` (default `~/.upstroke/pools.toml`, starting with an empty list if
the default file is absent; it reads no `./upstroke.toml` or machine-level `upstroke.toml` and
reads no subscription windows yet), validates `--dir`'s raw Unix path before any filesystem touch
(refusing empty paths, interior NUL bytes, root-only paths such as `/`, and any `.` or `..` path
component, so `--dir .` and `--dir ./serve` are refused; trailing `/` bytes are stripped so
`O_NOFOLLOW` applies to the leaf component), verifies that the immediate parent of `<serve_dir>` is
safe (requiring `parent_uid == euid || parent_uid == 0` — refusing parents owned by another
unprivileged user even at `0755` or sticky `1777` — in addition to refusing world-writable
non-sticky parents unconditionally and group-writable non-sticky parents when
`parent_uid != euid || parent_gid != egid`, permitting Linux UPG `umask 0002` `0775` parents owned
by the same effective user and group), ensures `<serve_dir>` is a real non-symlink directory owned
by the effective user with exact mode `0700` (creating it atomically at `0700` when absent and
never chmodding an existing directory), and re-verifies `<serve_dir>`'s actual kernel parent via
`openat("..")` against both `(dev, ino)` equality and the same parent owner/mode rule (stage 1
verifies only the immediate parent directory, not higher ancestors above it; §20). Permitting a
group-writable `0775` non-sticky parent owned by `(euid, egid)` assumes `egid` is a private user
group; on hosts with a shared primary group (such as macOS `staff` with `umask 0002`), other members
of `egid` who can traverse to `<parent>` could rename `<serve_dir>`, so operators on shared-group
hosts should keep `<parent>` mode `0755`/`0700` or sticky. It then acquires
the single-instance advisory lock on `serve.lock`, replays the append-only `serve.log` (truncating
an unterminated torn trailing line with a warning on stderr), and binds `serve.sock` (`0600`). At
runtime it serves up to 64 concurrent connections (excess connections arriving while 64 are active
are closed immediately with no reply), enforces a 5-second line read deadline (measured from the
first byte of an incomplete line until its LF) and a 5-second reply write timeout (closing
connections silently with no reply on timeout or EOF before LF, which clients treat as `Unreached`,
§27), handles persistent non-`WouldBlock` `accept` errors (such as `EMFILE`/`ENFILE`) by emitting
one throttled `warning:` line on stderr per error episode and backing off briefly (`50ms`,
interruptible by `SIGINT`/`SIGTERM`) rather than busy-spinning, and if spawning a connection worker
thread fails (for example under task/process limit exhaustion), releases the connection slot, closes
the accepted connection silently with no reply (observed by clients as `Unreached`, §27), and emits
one throttled `warning:` line on stderr per failure episode (cleared once a worker thread starts
successfully). It exits `0` on clean `SIGINT` or
`SIGTERM` shutdown (stopping accept, draining active connections, unlinking `serve.sock` while
still holding `serve.lock` only if `lstat` still matches the socket's bound `(dev, ino)`, and
releasing the lock). Any startup failure (invalid `--pools`, invalid `--dir`, unsafe parent or
serve directory, held `serve.lock`, overlong socket path, missing home directory without `--dir`),
corrupt or unfollowable `serve.log` replay, or fatal runtime append/sync error refuses with an
`error:` line on stderr and exits `1`. On Windows (and other non-Unix targets), it refuses with a
one-line `error:` message on stderr stating that Unix-only support is built and exits `1`.

`upstroke run --dry-run` executes everything except agents: parse, route, and print task → kind → chain (with source of each decision: config/annotation/override) → gates → pool + strategy effect, at zero spend. It exists from day one; it is both the config-iteration loop and the sales demo.

`status` prints the settled view: the report and its ledger (§13), then a `state:` line wherever
the run is still owned or stopped without finishing, the `upstroke answer` command for each open
question, and the transcripts path. Report and ledger rows, warnings, question contexts,
resume and answer commands, and paths sanitize each assembled terminal line. Newlines, carriage
returns and tabs in recorded fields become spaces; other control characters become visible
escapes. The renderer adds layout newlines after sanitation, including the separate resume
command. Ledger widths measure sanitized cell text. Persisted JSON and event values stay intact.
Outside `status`, the same rule holds for the line announcing a question, for the question as
`upstroke answer`, the attached prompt and the detached wait display it, for the answer command the
detached wait prints, and for the line announcing a wait for a usage-limit reset. There a question's
context keeps its own line feeds as line breaks, and each of its lines is sanitized by that rule.
Where a question, the line announcing it or the waiting line holds a control character other than a
tab, line feed or carriage return, a typed `\u{` in it is shown as `\u{5c}u{`, so typed text reads
apart from an escape.
A schema-4 run whose log holds `plan_amended` records (§26) lists them after the ledger, and the
report `run` and `resume` print when they end lists them before its total: `amendments (N):`, then
one line per record in log order, with its id, `human via` and how it reached the run, the tasks it
edits, and its basis when it has one. Each of those texts is printed in double quotes as the log
holds it, untrimmed, with a quote or backslash inside it escaped. It is cut to its first 64 bytes
for the id and for each task's id, 40 for the `via` text and 120 for the basis, with `…` after the
closing quote when it was cut, and eight tasks are named before `and N more`. A run with no such
record prints nothing for them.
`status --follow` first replays the run's history from the
beginning and then prints each event as it arrives, **one line per event**: the record's own time
of day with the zone the record wrote (`14:03:07Z`; a reader in UTC+2 sees the engine's clock,
not theirs), two spaces, then the body. Abbreviation requires a valid Gregorian date, hours
`00..23`, minutes and seconds `00..59`, an optional fraction with at least one digit, and a
`Z` or signed `HH:MM` offset with hours `00..23` and minutes `00..59`. Lowercase `t` and `z`
are accepted too. Other timestamps stay whole. Leap-second values retain their date because
this renderer does not check the historical leap-second schedule. The body names the task
where the event has one, the reason
where the record carries one, and the decision the engine made with it. A failed attempt says
which ladder move follows and whether the task was parked on a question, and each half of that
settlement renders on its own, so no pairing is dropped. A terminal failure says whether the run
halts or continues, the policy frozen with it. A declined question is a decline, never an answer,
and the line reports the halt policy frozen with the decline. Task failure has its own later
event, which a log that stopped between the two does not yet carry. A question no channel could
reach a person with is unanswered. An attempt is "passed" only on the record's own claim of success — no failure and
every review pass passed — and a review that rejected the code or reached no verdict is named by
pass and model beside the failure's reason, on the record the engine writes (a `review failed:`
failure with the pass's outcome) as much as on one carrying the outcome alone. A resume says how
many uncommitted paths it discarded; a deferral wait says how long it waited as seconds with
exactly three decimal places, preserving every recorded millisecond, and which round. Public
`status::describe` truncates any submillisecond remainder supplied directly by a caller.
A terminal task failure carries the transition's own reason and kind whether it stands alone
or rides on the attempt that caused it. A
finished run names its outcome in words and, when halted, the task it halted at — or that the
record names none. Every field on the line is on-disk data, so the
line is one line by construction: a newline, carriage return or tab inside a quoted reason becomes
one space and any other control character is written as its `\u{..}` escape rather than reaching
the terminal. The set of events a line can describe is closed — a variant the binary does not know
is a build error, never a line that renders as nothing. The line is a contract with an operator,
not a debug aid, and a change to it is a change to this section.

### `upstroke skill`

`upstroke skill` manages the opt-in agent skill file embedded in the `upstroke` binary
(`skills/upstroke/SKILL.md`, compiled via `include_str!`). Skill management is strictly opt-in: no
other subcommand and no `cargo install` step ever reads or writes agent skill directories
implicitly. Every `upstroke skill` subcommand makes zero network requests and spawns zero child
processes, and is classed `CommandClass::ReadOnly` (containing no supervised agent process tree).
`install` and `uninstall` require an explicit `--agent <claude|codex|antigravity|all>`; `status`
defaults to `--agent all`; all three default to `--scope user`.

**Scopes and canonical paths.** Under `--scope user`, the anchor directory is resolved from
environment variables in platform order matching `util::user_upstroke_dir()` (`USERPROFILE`, then
`HOME` on Windows; `HOME`, then `USERPROFILE` on Unix, ignoring empty values) and deliberately
ignores agent-specific overrides such as `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, and `XDG_CONFIG_HOME`.
Under `--scope project`, the anchor directory is `std::env::current_dir()`, with zero `git`
subprocesses, so it works identically in non-git projects and git repositories. Canonical target
paths beneath the scope anchor are fixed:

| Agent | `--scope user` (under home directory) | `--scope project` (under current directory) |
|---|---|---|
| `claude` | `.claude/skills/upstroke/SKILL.md` | `.claude/skills/upstroke/SKILL.md` |
| `codex` | `.agents/skills/upstroke/SKILL.md` | `.agents/skills/upstroke/SKILL.md` |
| `antigravity` | `.gemini/config/skills/upstroke/SKILL.md` | `.agents/skills/upstroke/SKILL.md` |

**Target deduplication and shared-path display.** Targets are resolved in canonical agent order
(`claude`, `codex`, `antigravity`) and deduplicated by resolved path before preflight, mutation,
and rendering, while preserving the full list of agents that share each path. Under
`--scope project`, `codex` and `antigravity` share `<project>/.agents/skills/upstroke/SKILL.md`:
with `--agent all`, the shared path is processed once and reported as
`codex, antigravity: <path> — ...`; when only one of the sharing agents is requested, the line
annotates the sharing (`<agent> (shared with <other>): <path> — ...`). Because the file is shared,
uninstalling either `codex` or `antigravity` at project scope removes the skill for both, and
`uninstall` warns accordingly (`note: removing <path> also affects shared agent(s): <other>.`).

**Comparison, install, status, and uninstall semantics.** Line-ending normalization converts `\r\n`
sequences to `\n` both for the canonical bytes written on `install` and when comparing an existing
regular file on disk against the binary's bundled `SKILL.md` (lone `\r` bytes are preserved so stray
carriage returns still register as differing). `status` is read-only and reports each target as
`not installed`, `up to date`, `modified` (regular file differing from the normalized bundled bytes,
including local edits or another `upstroke` version), or `refused — <reason>`. `install` writes
absent targets (`installed`), is idempotent on identical normalized bytes (`unchanged`, exit `0`),
and refuses differing regular files (including local edits or another `upstroke` version) unless
`--force` is passed (`overwritten`). `uninstall` is idempotent on absent targets (`not installed`,
exit `0`), removes regular files matching normalized bundled bytes, and refuses differing regular
files (including local edits or older `upstroke` versions) unless `--force` is passed.
`--dry-run` on `install` or `uninstall` runs the same
preflight and prints `would install`, `would overwrite`, `would remove`, `unchanged`,
`not installed`, or `refused — <reason>` without mutating the filesystem.

**Preflight and path checks.** `install` and `uninstall` perform an all-or-nothing preflight
across every deduplicated target before any filesystem mutation. Dry runs and preflight refusals
make no filesystem changes. A non-dry-run preflight refusal prints the `no files were changed.`
message. The scope anchor must exist
and be a directory and is canonicalized (`fs::canonicalize`). Every relative path component down to
`SKILL.md` is walked with `fs::symlink_metadata`, refusing any symlink, junction, or Windows
reparse point (`FILE_ATTRIBUTE_REPARSE_POINT`), any non-directory parent component, and any
non-regular leaf file. **`--force` never overrides safety refusals.**

**Install write contract.** Missing parent directories are created one component at a time.
Install stages canonical LF bytes beside the target with exclusive `File::create_new` under a
unique `.upstroke-skill-staged-<ULID>.tmp` name and flushes the file. On Unix, the staged file
handle stays open through verification, publication, and cleanup to pin `(dev, ino)` so a concurrent
replacement of the staged path before cleanup is detected. On non-Unix, the handle closes before
pathname operations.

Before either publication path, install rechecks the parent directory chain, destination
expectations, and staged file type, length, contents, and Unix `(dev, ino)`.

- Absent-target installs without `--force` publish atomically without replacement via
  `fs::hard_link(&staged, &dest)`, followed by verified staged cleanup. An `AlreadyExists` error
  refuses publication and preserves the existing file. On any other hard-link error, including
  `Unsupported` or `PermissionDenied` (`EPERM` on filesystems without hard-link support such as
  vfat/exFAT), install rechecks the destination parent directory chain against the canonical
  anchor and falls back to exclusive `File::create_new` + `write_all` + `sync_all`, followed by
  verified staged cleanup. The fallback writes in place, so a mid-write I/O failure can leave a
  partial `SKILL.md`. A completed fallback syncs the file for `fsync` durability.
- With `--force`, install publishes by `fs::rename(&staged, &dest)`, which provides atomic
  visibility without `fsync` durability.

Cleanup re-verifies the parent directory chain and staged file before unlinking it. Cleanup
retains `.upstroke-skill-staged-<ULID>.tmp` if verification fails, including on non-Unix after an
early write failure before length and contents are established.

**Uninstall contract.** With `--force`, uninstall re-verifies the parent directory chain and
unlinks `SKILL.md` directly. Without `--force`, it renames `SKILL.md` aside to a unique sibling
`.upstroke-skill-uninstall-<ULID>.tmp` and re-verifies its contents against the bundled bytes
before unlinking it. If uninstall detects a concurrent edit, it refuses the uninstall and
attempts a no-replace restore via `fs::hard_link`. On any hard-link error other than
`AlreadyExists`, it re-verifies the backup and parent directory chain and falls back to
exclusive `File::create_new` + `io::copy` from the verified handle + `sync_all`.

On Unix, uninstall unlinks the edited backup only after re-verifying both the backup and
restored destination against the pinned staged handle. On non-Unix or when a destination
collision or backup verification mismatch occurs on any platform, uninstall leaves the backup
pathname untouched beside `SKILL.md`. The refusal reports `edited copy preserved at ...` for a
verified retained backup, `newer file exists at ..., edited copy preserved at ...` for a
collision with a verified backup, or `staged backup at ... is missing or could not be verified`
when the backup fails verification.

After removing `SKILL.md`, uninstall re-verifies that `<skills-root>/upstroke` is a real
directory inside the canonical anchor. It refuses if an ancestor fails parent-chain validation.
If the directory is present, uninstall attempts a best-effort, non-recursive `fs::remove_dir`
only on `<skills-root>/upstroke`, leaving every parent directory in place. It reports
`removed (directory removed)` on success or `removed` if the directory is already absent or
`remove_dir` returns any error, including a non-empty directory, an unwritable parent, a missing
directory, or an active working-directory lock. A directory removal error allows uninstall to
continue with the remaining targets.

**Output and exit codes.** Every rendered line passes through `one_line` sanitization
(`TerminalLines`). Newlines, carriage returns, and tabs become spaces and other control
characters become visible `\u{..}` escapes. When an `install` or `uninstall` fails after completing
earlier targets, the CLI writes and flushes the partial report to stdout before printing
`error:` on stderr and exiting `1`. The partial report includes the project-scope clean working
tree reminder if an earlier target wrote or overwrote files. If writing or flushing stdout
also fails, the CLI attaches that failure as context to the primary error. Stdout errors on
otherwise successful commands also exit `1` without panicking.

Exit codes are `0` on success (including idempotent no-ops, unrefused `--dry-run`, and `status`
reports), `1` on `install` or `uninstall` refusal (including `--dry-run` refusals) or fatal/I/O
error (including an unresolvable or invalid scope anchor on `status`), and `2` on CLI usage
error.

**Clean working tree note.** Project-scoped installs (`--scope project`) write files inside the
current directory. In a git repository, those files are untracked (or modified) and `upstroke run`
refuses untracked files, so project-scoped skill files must be committed or `.gitignore`d before
running `upstroke run`. When a non-dry-run project-scoped `install` writes or overwrites files, the
CLI prints a reminder note to that effect. In project scope, retained
`.upstroke-skill-staged-<ULID>.tmp` and `.upstroke-skill-uninstall-<ULID>.tmp` files also count
as untracked files that `upstroke run` refuses until removed or ignored.
