## 18. CLI surface

```
upstroke connect                     # discover installed agent CLIs, auth, plans; writes ~/.upstroke/pools.toml
upstroke design <brief>              # v0.3: interactive design phase (until then: Claude Code plan mode)
upstroke plan --out <file> [--brief <file> | <prompt>] [--config <path>] --dry-run # checks what drafting a plan would use; asks, writes and spends nothing
upstroke validate <plan>             # parse, task table, routing + capacity preview
upstroke run <plan> [--dry-run] [--budget <usd>] [--config <path>]
upstroke resume <run-id> [--amend <file> [--basis <text>]]
upstroke status [<run-id>] [--follow]
upstroke answer <question-id> [--option N | --text "..."]
upstroke amend <run-id> <file> --dry-run              # whether the run would admit an edit to its tasks' text; appends and writes nothing
upstroke capacity [--refresh] [--scope machine|repo]  # all pools: remaining, resets, active strategy effect
upstroke capacity --windows [--config <path>] [--pools <path>]
upstroke capacity serve [--pools <path>] [--dir <path>] # Unix, stage 1 built: local capacity handler over a Unix socket
upstroke capacity ask --work <token> --class <token> ((--candidate <agent:model> | --candidate-sha256 <agent:hex>)... | --agent <agent> (--model <model> | --model-sha256 <hex>)) [--expected-usd-micros <u64>] [--session <name> | --session-sha256 <hex>] [--socket <path> | --dir <path>] # Unix: request a capacity permit
upstroke capacity close --grant <token> --outcome held|not-held|limited|not-started|unknown [--cost-usd-micros <u64>] [--input-tokens <u64>] [--output-tokens <u64>] [--cache-creation-input-tokens <u64>] [--cache-read-input-tokens <u64>] [--reasoning-output-tokens <u64>] [--session <name> | --session-sha256 <hex>] [--resets-at <rfc3339|epoch>] [--socket <path> | --dir <path>] # Unix: close a capacity grant
upstroke export-decisions <run-id> [--format jsonl|csv] # landed 2026-08-12: local versioned attempt projection to stdout
upstroke skill status                                 # where the skill that ships with upstroke is installed, for each agent; writes nothing
upstroke skill install --agent <agent> [--force]      # opt-in: write it into that agent's skill folder
upstroke skill uninstall --agent <agent> [--force]    # delete it from there
```

The export reads only the named, non-live run's event log and `plan.normalized.json`: it makes no HTTP request, branch switch, lock acquisition, or write. JSONL is the default; CSV has the same logical rows, with nested review passes and path hints represented as quoted JSON cells. See §25 for schema 2, legacy unknowns, and the measured/derived boundary.

`upstroke plan --out <file> --dry-run` checks what asking an agent to draft a plan would use, and
asks, writes and spends nothing. It checks the output, the brief and the configuration, in that
order, and prints the agent, model, effort and pool (when there is one) that would be asked, the
sizes of the prompt and the brief, the exact output path and its directory, and the future limit of
two calls within one 30-minute budget. Each configuration warning is printed first, on a `warning:`
line of its own. Only `--dry-run` is built. Without it the command refuses before it reads anything.
Drafting a plan and writing it are not built. The brief is the prompt text or the `--brief` file,
exactly one of them, at most 65,536 bytes of UTF-8 that is not only whitespace, read once. A pipe
works. A pipe that nobody writes to makes the command wait, as `cat` does; this is intended, and no
lock is held. The configuration is read as `validate` reads it, and a refusal carries the loader's
message. The binding and the effort are those of the primary reviewer, even where review is turned
off. A container runner is refused. The pool is the one a reviewer on that agent would use (§19):
the agent's first pool, passing over its paid pools while it has an included one. The pool's
`profile` and the agent's sign-in are not checked. A run checks them before it starts an agent
(§17), so the dry run can name a pool that a run then refuses.

The output file would be created in an existing directory that is not Upstroke's own state, under a
name where nothing exists. Upstroke's own state here means four directories, followed where one is a
link: `~/.upstroke` (or `upstroke` in the temporary directory when no home is set), its `runs`,
`.upstroke` in the current directory, and its `runs`. Any other place where Upstroke keeps files is
outside this contract. A `.upstroke` part anywhere in the path, and the name `upstroke.toml`, are
refused too. The path reported is the resolved directory and the name, and is the exact path that
was checked. The route through links, changes made while the command runs, and a second mount are
outside this contract. Nothing is reserved, so a later writer checks again and creates the file only
if it is still absent. Both paths are printed in quotes: printable ASCII as it is, except the
percent sign; every other unit as a percent sign and two uppercase hex digits for a Unix byte or
four for a Windows UTF-16 unit. The command exits 0 when everything passed and no write or flush of
the report reported an error, 1 for a refusal or for a write or a flush that reported an error, and
2 for a command line that does not parse. As with `--windows` below, exit 0 does not show that the
report was delivered. A standard output that is closed, or open for reading only, reports no error,
and the command then exits 0 having written nothing. Every refusal is one line that ends in
`Nothing was asked or spent.`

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

`upstroke skill` manages the skill that ships with upstroke (`skills/upstroke/SKILL.md`, compiled
into the binary), which shows an agent you talk to how to plan and supervise runs. It is opt-in: no
other command writes, updates or deletes it. The three forms need no repository and no configuration
file, make no network request and start no process, so they are classed `CommandClass::ReadOnly`.

| `--agent` | Folder under the home directory | Agents that read it |
|---|---|---|
| `claude-code` | `.claude/skills` | Claude Code |
| `codex`, `copilot` | `.agents/skills` | Codex, GitHub Copilot, Antigravity (app and CLI) |
| `antigravity` | `.gemini/config/skills` | Antigravity |

The home directory is the one that holds `~/.upstroke`. It must be an absolute path to an existing
directory. A setting that moves an agent's own folder, such as `CLAUDE_CONFIG_DIR`, is not followed,
which is why the full path is always printed. The agent itself does not have to be installed.

In each folder upstroke owns two names, the directory `upstroke` and the file `SKILL.md` inside it,
and only as an ordinary directory and an ordinary file. A symbolic link, a junction or anything else
at either name is reported and left alone, with or without `--force`. Everything above those names
is the user's and is followed as the operating system follows it, links included; missing
directories are made. Through such a link two of these folders can be one folder, and a change to
one is then a change to both; upstroke does not look for that, so its report names only the agents
the table gives for the folder you asked for. `upstroke skill status` afterwards shows every folder
as it is.

`status` prints one entry per folder: `not installed`, `installed`, `differs` (edited, or written by
another version of upstroke), `not managed` with the reason, or `cannot be read` with the error.
Line endings are not compared, and at most one byte more of a file is read than the skill itself
could fill, which is enough to see that a longer file differs.

`install` writes the file when it is missing and does nothing when it is installed. `uninstall`
deletes the file, leaves the directory, and does nothing when there is no file. Both refuse a file
that differs unless `--force` is given, which replaces or deletes it without a backup. Uninstalling
from a folder that several agents read takes the skill from all of them, and the report names the
ones in the table above.

`install` writes the text to a new file beside `SKILL.md`, syncs it and renames it over that name,
so the name holds the old file, no file, or the whole new one. It promises no more than that. It
takes no lock and looks at the file once: a change another program makes while the command runs can
be lost, and of two installs at once the last rename stays. If `upstroke` itself is replaced by a
link during that time, the change lands where the link points. The home directory is taken to be
writable only by its user, so anything that could interfere could also change `SKILL.md` itself. The
rename is not synced, so after a power cut the old state may be back. The old file's permissions are
not carried over. An install that is killed can leave a hidden `.staged-*.tmp` file beside
`SKILL.md`, which is safe to delete.

Each form exits `0` when it is done or there was nothing to do, `1` when it refused or failed, with
the reason on stderr, and `2` on a usage error. A failure leaves `SKILL.md` as it was, except when
only the report could not be printed; the error then says that the change was made.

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
holds one, becomes a space there; when they are refused too, the report stops with the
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
by the same effective user and group), creates `<serve_dir>` atomically at `0700` when absent,
opens it with `O_DIRECTORY | O_NOFOLLOW`, verifies that it is a real non-symlink directory owned by
the effective user, re-verifies `<serve_dir>`'s actual kernel parent via `openat("..")` against
both `(dev, ino)` equality and the same parent owner/mode rule (stage 1 verifies only the immediate
parent directory, not higher ancestors above it; §20), and enforces exact mode `0700` — when a
freshly created `<serve_dir>` inherits its parent's setgid bit (`2700`, with zero group/other
bits), `serve` clears only that inherited setgid bit on the open directory descriptor to exact
`0700` and re-stats it, while still never chmodding any pre-existing directory. Permitting a
group-writable `0775` non-sticky parent owned by `(euid, egid)` assumes `egid` is a private user
group; on hosts with a shared primary group (such as macOS `staff` with `umask 0002`), other members
of `egid` who can traverse to `<parent>` could rename `<serve_dir>`, so operators on shared-group
hosts should keep `<parent>` mode `0755`/`0700` or sticky. It then acquires
the single-instance advisory lock on `serve.lock`, replays the append-only `serve.log` (truncating
an unterminated torn trailing line with a warning on stderr), and binds `serve.sock` (`0600`). At
runtime it serves up to 64 concurrent connections (excess connections arriving while 64 are active
are closed immediately with no reply), bounds each `poll` wakeup to at most 64 `accept` calls
before returning to check the shutdown self-pipe so `SIGINT`/`SIGTERM` remain responsive under a
burst of connections, enforces a 5-second line read deadline (measured from the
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

**`capacity ask` and `capacity close` (Unix client built; refused on Windows).** The CLI client
subcommands for `capacity serve` are `upstroke capacity ask` and `upstroke capacity close`; like
the read-only `capacity` report and unlike `capacity serve`, both are classed
`CommandClass::ReadOnly` and conflict with top-level `capacity` flags (`--config`, `--pools`,
`--refresh`, `--windows`, `--scope`). On Unix, both resolve the target socket in precedence order:
explicit `--socket <PATH>`, else `--dir <PATH>` joined with `serve.sock`, else
`~/.upstroke/capacity/serve/serve.sock` (`--socket` and `--dir` are mutually exclusive).

`upstroke capacity ask` builds and validates a Protocol v1 `request` locally before touching any
socket: `--work <TOKEN>` and `--class <TOKEN>` (Protocol v1 tokens), an optional integer-only
`--expected-usd-micros <U64>` (`0..=1_000_000_000_000`), an optional `--session <NAME>` or
mutually exclusive `--session-sha256 <HEX>` (64 lowercase hex digits; either requires exactly one
candidate), and a required candidate specification in one of two mutually exclusive forms:
(1) repeatable `--candidate <AGENT:MODEL>` and/or `--candidate-sha256 <AGENT:HEX>` (1 to 16
candidates with unique exact `<AGENT>` tokens), preserving exact CLI argv interleaving order across
both flags (order breaks ties only in the handler, §27) and splitting each value on the **first**
`:` so arbitrary colons inside `<MODEL>` are preserved without escaping; or (2) single-candidate
`--agent <AGENT>` paired with `--model <MODEL>` or `--model-sha256 <HEX>`, which also serves as the
single-candidate escape hatch when a custom `<AGENT>` token itself contains `:`. Model and
session text longer than 1,024 UTF-8 bytes is hashed to its SHA-256 form on the wire (§27).

`upstroke capacity close` builds and validates a Protocol v1 `close` locally before touching any
socket: `--grant <TOKEN>`, `--outcome` (`held`, `not-held`, `limited`, `not-started`, or
`unknown`), an optional integer-only `--cost-usd-micros <U64>` (`0..=1_000_000_000_000`;
grant-local increment, never a cumulative session total), five optional integer-only token-count
flags (`--input-tokens`, `--output-tokens`, `--cache-creation-input-tokens`,
`--cache-read-input-tokens`, `--reasoning-output-tokens`, each `0..=1_000_000_000_000`, with
`--reasoning-output-tokens <= --output-tokens` enforced locally when both are given and `tokens`
sent as `null` when all five are omitted), an optional `--session <NAME>` or mutually exclusive
`--session-sha256 <HEX>` (text longer than 1,024 UTF-8 bytes hashed to SHA-256 on the wire; refused
locally with exit `1` when `--outcome` is `not-started`), and an optional
`--resets-at <RFC3339|EPOCH>` accepting non-empty all-ASCII-digit Unix epoch seconds (no signs,
decimals, exponents, or whitespace) or an RFC 3339 timestamp whose UTC instant falls within
`1970-01-01T00:00:00Z..=9999-12-31T23:59:59Z` (any RFC 3339 fractional seconds are dropped and
timezone offsets converted to whole UTC seconds; leap seconds, whitespace padding, and out-of-range
values are refused locally). Passing `--resets-at` with any non-`limited` outcome (`held`,
`not-held`, `not-started`, or `unknown`) is refused locally with exit `1` strictly before opening
any socket.

On Unix, the client transport (`src/capacity_serve.rs`) validates the socket path (non-empty, no
interior NUL, no trailing `/`, has parent directory and file name, and fits the platform's
`sun_path` limit: 107 bytes on Linux, 103 on macOS), opens the socket's immediate parent directory
with `O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC` and verifies via `fstat` that it is a real non-symlink
directory owned by `euid` with no group, other, or special mode bits (`mode & 0o7077 == 0`,
matching `serve`'s `0700` directory), runs `lstat` on the socket path to verify a non-symlink Unix
domain socket owned by `euid` with no group or other permission bits (`mode & 0o077 == 0`),
connects and immediately verifies the kernel-authenticated peer UID equals `euid` via `SO_PEERCRED`
on Linux or `getpeereid` on macOS (other Unix targets return `Unreached::UnsupportedPlatform`),
writes the line plus LF under a 5-second monotonic write deadline, half-closes the write side,
reads one LF-terminated reply line up to 1,048,576 bytes (§27) under a 10-second monotonic read
deadline, parses the Protocol v1 answer, and enforces strict response correlation (§27).

Whenever a correlated Protocol v1 answer is received, stdout always carries that answer's single
printable-ASCII JSON line followed by one LF (flushed), and nothing is written to stderr. Exit
codes are deterministic: `0` for `Grant` (`ask`) or `Closed` (`close`); `3` for `Wait` (`ask`);
`4` for `Deny` (`ask`, matching `work` or one of the five protocol reader refusal codes with
`work: null`) or any valid parsed `CloseAnswer::Deny(_)` (`close`, since Protocol v1 close denies
carry `work: null` and no `grant` field); `2` for Clap CLI usage/parse errors (missing required
flags, unknown flags, invalid `--outcome`, non-`u64` integer values, or mutually exclusive flags);
and `1` for local validation refusals, any `Unreached` failure (including handler not running,
insecure socket or parent, peer-UID mismatch, timeout, silent close, protocol refusal, or
uncorrelated reply), Windows/non-Unix refusal, or a reported stdout write or flush error. On local
validation refusals, `Unreached`, and Windows refusals (which run after local request validation
and state that Unix-only support is built and nothing was requested/closed), stdout stays empty and
stderr carries a single `error:` line; on a reported stdout write or flush error, stdout may hold
nothing, a partial line, all bytes except the trailing LF, or the complete line if flush fails
(none of it is to be used), stderr carries an `error:` line, and exit is `1`. As with `--windows`
above, exit `0` (or `3`/`4`) does not guarantee delivery on a broken descriptor: on Linux, Rust's
`std::io::stdout()` treats a closed or read-only descriptor as written (`Ok`), so the command exits
with the answer's status code (`0` on `Grant`/`Closed`, rather than `1`) having written nothing;
callers should act on stdout only when it holds one whole Protocol v1 JSON line, and Protocol v1
repeat idempotency (§27) makes re-sending the identical `ask` or `close` safe.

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

The reports of `validate`, `run --dry-run`, `capacity`, `capacity --refresh` and `connect` sanitize
each assembled line as `status` sanitizes its lines: a line feed, carriage return or tab becomes a
space, and any other control character becomes its visible escape, whoever wrote the text: the plan,
a settings file, a run's log, an agent's CLI or a provider. A typed `\u{` is shown there as it was
typed. The widths of the preview's columns measure the sanitized cells. Two texts of `connect`
differ: a discovery note keeps its line breaks, as said above, and every other control character in
it becomes a space; in the proposed file of a refusal every one but a line feed is shown as an
escape, because the user compares that text with the file on disk.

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
