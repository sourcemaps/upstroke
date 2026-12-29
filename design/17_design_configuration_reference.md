## 17. Configuration reference

Config has two scopes (v2.1, widened 2026-11-23). The **machine level** is one directory, `~/.upstroke/`, and holds what is the operator's rather than a repository's: `pools.toml`, because subscriptions travel with the person — **pools are user-level**, discovered and written by `upstroke connect` — and an optional `upstroke.toml` of settings wanted in every repository on the machine. The **repo level** is the repository's own `upstroke.toml`: **routing and gates are repo-level overrides** on derived defaults. Both settings files are one schema, and the repository's is laid over the machine's and wins wherever both speak, except that it can't widen a container you set up ("Two scopes", below). A fresh repo on a fresh machine runs with zero config.

The home directory is the value of `HOME`, on Windows of `USERPROFILE`; the other of the two counts only when that one isn't set. A value that isn't an absolute path names no home directory. Write-capable library defaults that were not given a private root refuse when that rule names no home; callers can choose an explicit root.

`~/.upstroke/pools.toml` (written by `connect`, hand-editable):

```toml
[pools.claude-max]
kind = "subscription-window"
agent = "claude-code"
window = "5h"
weekly = true
sources = ["signals", "self", "local-logs"]
safety_margin = 0.15
reserve = 0.20                      # headroom for the user's interactive sessions

[pools.copilot]
kind = "credits"                    # "request-pool" on legacy annual plans
agent = "copilot"
sources = ["signals", "self"]
monthly_allowance = "auto"

[pools.local]                       # v0.2
kind = "unmetered"
agent = "aider"
endpoint = "http://homeserver:11434/v1"

[pools.anthropic-api]               # a pool the capacity tracker can ask about (§13)
kind = "api-key"
agent = "claude-code"
monthly_allowance = 200             # dollars: what a reported spend is measured against
usage_provider = "anthropic-cost"   # which documented usage endpoint `capacity --refresh` asks
usage_token_env = "ANTHROPIC_ADMIN_KEY"  # the NAME of the variable holding the key, never the key
```

**A pool's name.** The name in `[pools.<name>]` is what attempts are attributed to. The reader's own
warnings and refusals about a pool name it by its table: whole when the name is at most 64
characters, counted as TOML reads the key, and by its length alone past that, as
`[pools.<redacted: N characters>]`, the bound a key has (below). The pool keeps its name whatever
its length, and the capacity report and `capacity --windows` print it whole.

**What `connect` writes.** The file above is an operator's. The one `upstroke connect` writes is a
persisted format with two readers — `config`, for every `run`, `validate` and `capacity` that loads
pools, and `connect` itself on its next run — and it has this shape:

- One `[pools.<name>]` table per agent whose CLI probed and answered discovery, in registry order,
  **named after the agent** (`claude-code`, `copilot`, `codex`, `antigravity`) rather than after a
  plan: discovery does not establish a tier, and the pool is the operator's to rename. An agent
  that is not usable on the machine gets a comment saying so and no table.
- The keys: `kind` and `agent` always; `window = "5h"` and `weekly = true` for a
  `subscription-window` pool; `sources = ["signals", "self"]`, the two sources v0.1 reads, never
  `local-logs` or `provider-endpoint`; `safety_margin = 0.15` and `reserve = 0.20`, §13's defaults.
  Then the operator's own keys, written only when the existing file held them in a pool of the same
  name that names the same agent or none, an empty `agent` counting as none: `profile` (for a Claude
  Code pool only), `monthly_allowance` as a number (`"auto"` is the reader's default and is not
  written), `endpoint`, and the three usage keys, `usage_provider`, `usage_token_env` and
  `usage_account`. If the pool of that name names another agent, one warning names that agent, with
  its control characters escaped, and says they were not carried. A `profile` saved in a pool of any
  agent but Claude Code is left out with a warning, because a run refuses it (below), and the pool's
  other keys are still carried. `connect` invents none of the six. An allowance must be a positive,
  finite number or the string `"auto"`. An invalid allowance produces a warning and leaves the
  discovered `auto` default; the pool's other keys are carried by their own rules. The usage
  keys are carried as a set or not at all: where the reader would refuse them (below), a warning
  says why, without repeating a value that may be a credential, and none of the three is written.
  `sources` stays the two connect discovers; the reader takes a named `usage_provider` as the
  `provider-endpoint` source's opt-in, so the written file need not list it.
- Comments carry what discovery found: a header naming the version, the write time (RFC 3339, UTC)
  and where the model roster came from; per agent, the auth state — one of *signed in*, *NOT signed
  in* and *could not be determined*, never the second for the third — each discovery note on its
  own line, and a sentence saying the `kind` is a default where the CLI could not say.
- Strings and table keys are TOML-encoded to preserve their values. Finite positive allowances
  are written as numbers the configuration reader accepts. Every comment payload is written one
  line per line with forbidden control characters replaced, so a discovery note cannot become a
  setting or make the file malformed.

**What `profile` does.** A pool's `profile` is the directory handed to the pool's agent as its
credential location: `CLAUDE_CONFIG_DIR` for Claude Code, so the CLI runs on the account logged
in there, and the engine handles no token. The host runner sets it. A worker runs under the
profile of its attempt's pool: the first candidate pool of the attempt's agent, in file order,
that the run's signals do not hold exhausted (with every candidate held, the first whose
recorded reset is two minutes past, or else the first; a retry that resumes its session keeps its
pool). A `credits` or `api-key` pool is a candidate only while the file lists no other kind of
pool for its agent (§19). A review process runs under the profile of its agent's first candidate,
and a probe that names no account under that of its agent's first pool in the file, whatever pool
an attempt is bound to. A gate gets no credential location. The value is used as written, with no
`~` expansion, so it must be an absolute path. A profile is supported for Claude Code on the host
runner only. Before any agent CLI is started, the engine refuses a profile on the container runner,
a profile for another agent, a relative path (`~/…` among them), or one whose directory is missing
or not a directory, checking every pool that names one. It also
refuses any profile while `CLAUDE_CODE_OAUTH_TOKEN` is set, because that token overrides a
profile's credentials. A fresh run makes these checks in `prepare_fresh`, before its lease, so a
refused run leaves no run directory and no private half. A resume makes them first in its
pre-flight, under its locks. The refusals are the same, word for word, on both. Pre-flight then runs the agent CLI's capability
probe under the profile and, for Claude Code alone, its sign-in check (`claude --setting-sources ""
auth status --json`), on a fresh run and on a resume, once under each account Claude Code's pools
use, in file order: each profile they name, and the default account when any of them names none or
Claude Code has no pool. It stops at the first account that is signed out or whose check fails to
answer, and that account refuses the run before it starts or resumes; a CLI that cannot say passes.
The check asks with no user, project or local settings loaded, as a worker loads none, so a
credential that only a settings file supplies (an `apiKeyHelper`, say) does not count. An agent
whose pools use more than sixteen distinct accounts is refused before its sign-in is checked.
Other agents' sign-in is not checked at pre-flight, so a signed-out Codex fails at its first
attempt (`PR408-CODEX-SIGN-IN-NOT-PREFLIGHTED`). The legacy
(schema 1–3) coordinator refuses any pool that names a profile.

**What the usage keys do.** They opt a pool into the capacity tracker (§13), and only an operator
writes them. `usage_provider` names which documented usage endpoint `upstroke capacity --refresh`
asks for this pool: `anthropic-cost`, `openai-cost`, `github-ai-credits` or
`github-premium-requests`, spelled exactly; any other value is refused at load, naming the four.
`usage_token_env` is the **name** of the environment variable the tracker reads the credential
from at the moment it asks, never the credential itself, which never belongs in the file. A value
that is not a variable's name (letters, digits and underscores, not starting with a digit, at
most 64 characters) is refused without being repeated, since the usual way to get there is
pasting the key. So is a value with a credential's shape, even where its characters would make a
name: one that starts as a provider's token does (`github_pat_`, `ghp_`, `gho_`, `ghu_`, `ghs_`,
`ghr_`, `sk-`, `sk-ant-` or `xoxb-`, matched exactly, case included) or one longer than 64
characters. A GitHub fine-grained token is letters, digits and underscores, so only the shape
tells it from a name. The refusal names the pool and says the key takes a variable's name, and
`connect` applies the same check, so it does not carry such a value. `usage_account` is the
account, where the provider reports per account (a GitHub login); it is placed in the
request's address, so it is refused unless it is letters, digits, `.`, `_` and `-`. A usage key
with no `usage_provider` is refused, because the likeliest cause is that key misspelled. A
provider with no `usage_token_env`, or with no account it needs, loads with a warning and is
skipped at refresh: neither is a reason to refuse a run. A pool that names a provider has
`provider-endpoint` among its `sources` whether or not the file lists it; `provider-endpoint`
listed with no provider is, as before, parsed and not read. Every amount a provider reports is
measured against `monthly_allowance`, so that key is what turns a report into a ceiling, and it
must be in the provider's units: dollars for the two cost endpoints, AI credits or premium
requests for GitHub's.

**When it is rewritten.** Two comparisons against the file already there, because two questions
are asked. *May* it be replaced: only if both complete TOML documents parse to equal tables, or
`--force` is given; otherwise `connect` refuses, prints the file it would have written, and exits
non-zero. Quoted values retain their whitespace and escapes; equivalent string spellings,
formatting and table order do not cause a conflict. Integer and float values remain distinct.
For example, an older writer's integer allowance `10000000000000000` differs from this writer's
float `1e16` and requires `--force` once. No universal cross-version `Unchanged` behavior is
promised. Malformed TOML, including malformed comments, requires `--force`. A read error other
than a missing file is reported even with `--force`.

There is one roster-upgrade exception: while the model list of the Codex CLI is short, `connect`
does not change a saved Codex pool, even with `--force`. The list is short when the probe read it
and a Codex model of this build's catalog is missing from it, is retired, or lacks one of the five
efforts. `connect` then asks the CLI for the list again. If it gets it, this second reading counts
too, by name only: a list that lacks a model of the catalog there is short as well, but a lost
effort or a retirement that shows only there is not seen. If it doesn't, the probe's reading decides
alone. A saved Codex pool is one named `codex`, with or without an `agent` key, or one whose
`agent` is `codex`. Its protected bytes run from the line with its header to the line with its last
value, and on through the comment lines directly below. Comments above the header and elsewhere in
the file are not protected, so a rewrite may drop them. If the new file would hold every saved
Codex pool under the same name with the same bytes, the ordinary rules of this section
apply, with one difference: without `--force`, a file with a saved Codex pool is not
rewritten when it differs only in comments or spelling. A rewrite with `--force` is made
in place, as every rewrite is, so one that is cut off can still lose what the file held. If
not, `connect` refuses and leaves the whole file as it was. It also refuses where it cannot tell:
the file is not valid TOML, `pools` or an entry in it is not a table, or a Codex pool is written
inline, in dotted keys or with a further table inside it. The way out is
`upstroke connect --pools <new-path>`, which writes the discovery to another file; copy what you
need by hand. Without a saved Codex pool a short list only warns. A probe that fails, as for a CLI
that is absent or gives no readable list, is not a short list, and it protects nothing. Once the
list is full again, a deliberate `--force` rewrite works as below.

Before any write, `connect` re-reads the pools file and compares its presence and bytes with
the snapshot read before discovery. If either differs, it refuses, leaves the saved bytes
alone and asks the operator to run `connect` again; `--force` does not override this check.
This includes a file created or removed during discovery and a comment-only edit. Both reads
use the same private helper. The comparison and write are two separate steps, not an exclusive
operation: a change after the comparison and before the write can still be overwritten.

*Should* it be rewritten: outside the exception above, if anything but the first generated
write-time header differs, comments included, so a login between two runs updates the auth comment
while an unchanged machine leaves the file, and the date on it, alone. `--force` carries `profile`
(for Claude Code only), `monthly_allowance`, `endpoint` and the three usage keys over from the pools
of the same name in the existing file that name the same agent or none, an empty `agent` counting as
none, and replaces everything else. For a pool of the same name that names another agent, one
warning names that agent and says they were not carried; for a `profile` in a pool of any agent but
Claude Code, a warning says it was not carried, and the pool's other keys are carried. A file that
does not parse carries nothing. Invalid allowances are omitted with the warning described above.
Repeated connects using the same writer leave an unchanged machine's file alone once its settings
and nonvolatile content match.

**Frozen across versions** (the owner's rule, r6 answer 4). The pool keys listed above — `kind`,
`agent`, `window`, `weekly`, `sources`, `safety_margin`, `reserve`, `profile`,
`monthly_allowance` and `endpoint` — and the default pool name, the agent's id, are frozen. A
change adds a new key beside the old one, which is still read. The default pool name never
changes, so carrying an operator's keys from a pool of the same name that names the same agent or
none (a `profile` for Claude Code only) keeps working from one version to the next; otherwise a
warning says they were not carried. The reader still warns on an unknown key and refuses an unknown
value. `usage_provider`, `usage_token_env` and `usage_account` were added beside the ten on
2026-11-23, under that rule, and are frozen with them.

**Two scopes: the machine level and the repo level.** Every setting below can be written in
either file. The machine-level `upstroke.toml` sits beside the pools file, `~/.upstroke/upstroke.toml`,
and is what a repository with no settings of its own runs under; the repository's `upstroke.toml`
is laid over it. The rules:

- **A table merges key by key**, at every depth, so `[engine] max_per_pool` from the machine and
  `[engine] shell` from the repository both stand, and an inline table such as
  `review = { tier = "frontier" }` merges the same way.
- **Anything else replaces whole**: a scalar, and an array. `[[gates]]`, `[[pins]]`,
  `[[routing.overrides]]` and `notify` are arrays, so a repository that writes any `[[gates]]`
  runs exactly its own and none of the machine's. Appending would make a repository's gates depend
  on a file outside it, with no way for the repository to take one away.
- **The machine-level file must be a valid configuration on its own.** It is read and checked
  first, as the whole of a configuration, and a refusal names it; a `[runner] kind = "container"`
  there with the `image` left to each repository is refused, because a repository with no file
  would run under it. The merged result is then checked and a refusal names the repository's file,
  adding that the machine-level file is applied beneath it, since the cause can be a key that file
  supplied or the two together.
- **A repository can't widen a container you set up.** Where the machine-level file chooses the
  container runner, a fresh run refuses a repository's file that adds or changes a mount or a
  credential volume, because those name your folders and accounts. It may drop your mounts, or name
  another `image` the runtime already holds. It may also raise `run_usd`; `--budget` outranks both
  files. A container that only the repository's file sets up does not protect you from that
  repository.
- **What the machine file decided is said.** A run, a `validate` and a `capacity` whose settings
  include a machine-level key the repository left alone warn once, naming both files and each
  such key by its dotted path (`engine.max_parallel`, `gates`). A path whose keys after the
  section, joined by dots, run past 64 characters is named by the section and that length alone,
  as `routing.<redacted: N characters>`. A machine-level file that decides nothing says nothing. A
  warning about a machine-level key names the machine-level file. When the settings laid together
  are read without a refusal and raise a warning the machine-level file raised alone, with the
  same words either side of the file it names and the same keys, that warning is left out, so it
  is given once and against the machine-level file; every other warning they raise is given,
  against the repository's file.
- **The machine level is the pools file's directory.** `connect --pools` and `capacity --pools`
  name another pools file, and the settings file, the usage reports and the run index (§13, §15)
  are then looked for beside it. A pools file kept in a repository's own root puts the
  machine-level settings at that repository's `upstroke.toml`: that is one file and one layer.
- **A resume reads both files as they are today**, as it already read the repository's (§15).
  The run's record names only the repository's file.

Repo-level `upstroke.toml` — overrides only; everything below has a derived default:

```toml
[engine]
on_task_failure = "halt"            # halt | continue
max_parallel    = 1                 # >1 runs that many task pipelines at once (schema 4)
max_per_agent   = 1                 # concurrent invocations of one agent; default max_parallel
max_per_pool    = 1                 # concurrent invocations drawing on one pool; default max_parallel
max_merge_repairs = 2               # autonomous generations per original task; then HUMAN
shell           = "powershell"      # gate shell; default = platform native

[interaction]
mode      = "on_block"              # never | on_block | on_milestone
notify    = ["cli", "desktop"]      # + "telegram", "slack" in v0.2
ask_before = { frontier_escalation_over_usd = 5.0 }

[capacity]
scope = "machine"                   # machine | repo: which runs feed the capacity views (§13)

[budgets]
run_usd  = 15.0                     # API-equivalent; omit = unlimited
task_usd = 4.0
# Both ceilings sum REPORTED dollars, so they bound only the routes that report
# any. A run whose implementer is Codex and whose reviewer is Claude Code is
# bounded on the review half alone — the Codex half reports tokens and no price
# (§21), and is bounded by its own subscription window instead. The ledger says
# so with `?`; this comment exists because `--budget 15` otherwise reads like a
# guarantee about the whole run. A token-denominated ceiling is v0.2 capacity
# work if it is ever wanted.

[routing.strategy]
mode = "value-max"                  # conserve | value-max | deadline
spend_down_after = 0.7              # >70% of window left near reset → bias tiers up

[routing]                           # chains are ABSTRACT TIERS — the binder picks models and pools
fix       = { chain = ["small", "mid", "frontier"], attempts_per = 2 }
implement = { chain = ["mid", "frontier"], attempts_per = 2 }
review    = { tier = "frontier", timeout_secs = 5400 }
                                      # independent budget per pass; includes one format re-ask

[routing.effort]                    # optional role-wide standard; outranks pins and tier defaults
implementation = "xhigh"
review = "max"

[[routing.overrides]]                 # at least one of start_at / second_opinion
paths = ["src/auth/**", "migrations/**"]
start_at = "frontier"                 # optional — omit to add a reviewer without raising the floor
second_opinion = "different-vendor"   # binder must add a reviewer from another model family

[[pins]]                            # optional determinism — otherwise the binder chooses
tier  = "frontier"
agent = "claude-code"
model = "claude-opus-4-8"
effort = "max"                      # optional; default is the tier's when no role policy applies.
                                    # Validated at load —
                                    # the provider rejects an unknown level with a 400 mid-turn,
                                    # so a typo would otherwise cost a whole attempt.

[[gates]]
name = "check"
cmd  = "cargo check --all-targets"
timeout_secs = 600

[[gates]]
name = "test"
cmd  = "cargo test"
timeout_secs = 1200
```

**What a settings file refuses.** The same rules bind the machine-level file and the repository's; one more, under "Two scopes", binds only the repository's. A mistake that would silently delete a control is an error at load, before a lock, a workspace or a run directory exists; a mistake that only degrades what the run can say about itself is a warning that names the key, and a key past 64 characters by its length alone, as `<redacted: N characters>`. A refusal the TOML parser or serde writes holds a key to the same bound. Where it names a table as one (the path after a repeated key, or the name in a header that repeats a header or a key) it holds that name or path, as the message shows it, to 16 characters. It holds an unknown variant, a value that is none of a setting's words, to 16 characters too, and prints whole the names it lists as expected, which are the schema's own. Where the message and the file do not show where a name ends, it gives the length of the whole run and none of its text. So: an unknown top-level section name (anything outside `routing`, `pins`, `gates`, `engine`, `interaction`, `budgets`, `runner`, `capacity`) is an error naming it and the accepted eight, the same treatment as the sections below it — a misspelled section used to disappear whole, with no warning, deleting the largest unit a typo can delete. An unknown key in `[runner]`, `[engine]`, `[budgets]`, `[capacity]`, `[interaction]`, its `ask_before` table, `[routing.strategy]`, or a `[[gates]]` entry is an error naming the accepted keys — `[engine]` included, because `on_task_failure` and `shell` sit in that table beside the ceilings, and `on_task_failur = "continue"` left to a warning is a halted run the operator asked to continue; an unrecognised `kind`, `on_task_failure`, `mode`, `second_opinion`, `[capacity]` `scope` or effort value is an error, while an unrecognised `shell` warns and takes the platform default, and an unrecognised `[routing.strategy]` `mode` warns and is echoed as written; a zero ceiling, timeout or `attempts_per` is an error, as is a gate `timeout_secs` the run record cannot hold (more than 18,446,744,073,709,551 seconds, since `run_started` records it in milliseconds as a 64-bit count), a budget ceiling that is not a positive finite number of dollars, or an `ask_before` threshold that is negative or not finite; and two `[[gates]]` entries may not share a `name`, compared without regard to ASCII case because a case-insensitive filesystem keeps one log file for both, since the name is what a gate's log file and its failure report carry. A resume reads `[[gates]]` by what its log records (§15): a run whose log records its gates takes them from the record, so today's section is compared with them and never refused over — every shape above is a warning naming the recorded gates as what runs — while a run whose log predates the gate record settles its gates from today's file on that resume and reads the section exactly as a fresh run does. Nothing else in the file reads differently on a resume except the `[engine]` ceilings, which warn there rather than refuse, and the one rule under "Two scopes", which a resume does not check because it keeps the container its run recorded. `upstroke capacity` reads only `[routing.strategy]`, `[capacity]` and the pools file: a file that parses as TOML but is refused over any other section still gives the report, with the refusal as one warning that names the settings file read; a refusal in a section it reads still fails it, and so does a file that does not parse as TOML at all (a syntax error, a key repeated within a table, bytes that are not UTF-8), whose sections cannot be read apart. `capacity --refresh` uses only the pools file but takes that same reading first, because the report follows it in the same command: what would fail the report stops the command with no provider asked and nothing stored.

**Which CLIs a schema-4 run needs.** Before a schema-4 run commits anything, it probes the shell and every agent its chains and its review plan name. A probe that fails stops the run's creation at P4, before its commit record, naming the CLI. So every CLI the review plan names must be installed where the run executes its roles: on `PATH` for the host runner, in the image for the container runner.

The review plan names its primary reviewer: the review tier's `[[pins]]` entry, or the catalog's binding for that tier. Where the primary's model family is in the catalog, and unless `cross_family = false` (below), it also names an alternative from another family whose adapter this build carries: the first such catalog entry at that tier, which reviews instead of the primary any task the primary's exact model implemented, unless the task has an explicit second opinion. With this build's adapters, no pins and the default `frontier` review tier, the primary is `claude-code/claude-opus-5` and the alternative is `codex/gpt-6-astra`, so the Claude Code and Codex CLIs must both be installed and the GitHub Copilot CLI is not needed; a `mid` or `small` review tier pairs with a Copilot-served model instead.

The Codex models this build knows are `catalog::known_models("codex")`, from `CATALOG`. These OpenAI frontier models, in order, are `gpt-6-astra`, `gpt-5.6-sol`, `gpt-6.2-sol`, `gpt-6.2-astra` and `gpt-6.3-astra`. Appending Astra 6.3 keeps `gpt-6-astra` as the default alternative. To select Astra 6.3, pin the exact model name `gpt-6.3-astra` with `agent = "codex"` and set effort separately. Fresh and resumed attempts pass the same explicit `--model` and configured `model_reasoning_effort`.

The probe demands no particular model: it reads the CLI's local catalog (`codex debug models`) and reports what is listed. For each model that is the exact name, the efforts and the retirement time, if the CLI gives one. A list that cannot be read whole fails the probe.

A schema-4 run then checks only the Codex models it binds, each at the effort it runs at there. For a new run those are every rung of every task's chain and, unless reviews are off, the primary reviewer, the alternative and every second opinion. The alternative counts even if no task needs it. For a saved run they are the same bindings as recorded, those of finished tasks and passed rungs included, plus the bindings of its merge repairs and any agent an answer has chosen for one. An agent that an open question only offers is not checked until an answer picks it. A model passes if the list has its exact name, does not show it as retired and gives the effort. It counts as retired from the retirement time in the list onwards, by the clock at the moment of the check. A model that is only announced for retirement still passes, and a time that is missing or cannot be read is no evidence of a retirement. If the list names a model twice, both entries must pass. No other agent's bindings are checked against a list.

A refusal names the role, the binding, the effort and the reason, and nothing is replaced: neither the model, nor the effort, nor the reviewer. A new run is refused at P4, before its commit record, so no run is created and no work starts. A resume that finds a recorded binding unsupported is refused before it appends an event, and what the run recorded stays as it was. An answer that picks a binding the list doesn't support is not recorded, and its task is not started. The refusal names the question, which stays open. An answer that was published while the run still has other work stops none of it: the run warns once, goes on, and asks the other open questions before it comes back to this one. If the question is still open then, the command ends with the refusal. When nothing else can run, the open questions without such a warning are asked first, in their order, and the first refusal ends the command. The questions behind it wait for the next resume. A published answer can't be replaced: a resume takes it once the list supports the binding again, and otherwise a new run is needed. A command that runs or resumes a run reads the list once, before its work starts. If a model or an effort that a recorded binding needs leaves the list later, a resume that would go on with the work is refused until the list supports the binding again. A catalogued model that the run does not bind and no answer picks can be missing, retired or short of an effort without stopping the run; it only makes the list short for `connect`, as described above.

The capacity calibrator (§13) prices every Codex model at [OpenAI's Standard short-context text rates](https://developers.openai.com/api/docs/pricing), as a fixed API-equivalent estimate. For Astra 6.3 it counts, per million tokens, $8 for uncached input, $0.40 for cache reads, $40 for output, and $10 for a cache write kept 30 minutes or $20 for one kept 12 hours. Grant-local counts carry no request sizes, cache retention or service tiers. So Standard speed is assumed, and burn evidence prices cache writes at the 30-minute rate, as a lower bound (§27). Recorded costs still take precedence. The calculation version stays 1. A retained Astra 6.3 close without a recorded cost now has token-derived burn evidence, and the pending draw (§13, §27) applies the same rule as for every other model. OpenAI charges more for a request with over 272,000 input tokens, cached input included. So complete counts give a complete burn only with no cache write and at most 272,000 input tokens in all. Any other counts give at most a lower bound. A close with complete counts and no recorded cost draws the highest Standard list price its tokens can have, in place of the forecast. That price takes cache writes at the 12-hour rate. Over 272,000 input tokens in all, it takes every token at OpenAI's long-context rates: twice the input, cache-read and cache-write rates, and one and a half times the output rate. Partial counts without a recorded cost draw the larger of the forecast and their price at the 30-minute and short-context rates, so they never lower the draw below the forecast. In a draw, a token price rounds up to a whole micro-dollar. Any other close with unknown burn draws the largest of the forecast, the reported cost and the price of the reported tokens. A positive complete burn or lower bound, not the draw, enters the same-class median (§27). Codex still reports no price to run budgets.

All five Codex models share the same five-hour and weekly windows. The extra row adds no quota. In capacity placement (§27), Codex and Copilot now both have 25 model-effort pairs. At equal fit and reset, cache warmth, candidate order and then pool order break the tie.

`[routing] review = { cross_family = false }` names no alternative, so the alternative stops being a reason to probe its CLI; a CLI that any remaining binding needs — the primary's own, an implementation chain's, a `second_opinion` override's — is still probed and required. The alternative can share its CLI with the primary (a `mid` review tier pinned to `copilot/claude-sonnet-5` has `copilot/gemini-3.1-pro` as its alternative, both served by the `copilot` agent), and then that CLI is still probed for the primary. The switch is the way to keep reviewing when the other family's account is out of capacity, short of `enabled = false`. The primary then also reviews the tasks its own model implemented; where a task with no explicit second opinion can run on that model, the plan warns once, naming the primary and those tasks. Unset, or `true`, it is the behaviour above; on a task-kind entry it is refused. It turns off only that opportunistic alternative: a `[[routing.overrides]]` entry's `second_opinion` is an explicit request, still resolves to another family, and is still probed and required.

This is the plan a run resolves when it starts. A run records its review plan, and a resume keeps the reviewers recorded, though a recorded Codex reviewer must still pass today's Codex probe and be in the list it reads, at the recorded effort.

This build creates schema 4 runs and refuses to resume schema 1–3 runs before taking a lock, probing agents or writing files. Start a new run. The advice to restore the full roster and retry applied to earlier builds that supported sequential resume.

In those builds, unrelated optional probe failures could produce a warning and same-model review. A schema 4 run requires every enabled reviewer it names, including an alternative no task currently needs. Missing support for a Codex reviewer’s model or review effort stops creation or continuation without dropping or replacing that reviewer. Other agents’ models are compared with no list; their CLI can still refuse one when it is started with it.
