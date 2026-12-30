# Changelog

## Unreleased

- A Codex model that OpenAI retires no longer blocks runs that don't use it. Once the Codex CLI
  stopped listing one of the models Upstroke knows, every run that needed Codex was refused,
  whichever Codex model it used. Upstroke now checks only the Codex models a run binds, each at the
  effort it runs at. That covers workers and reviewers, the alternative reviewer included. The check
  comes before a new run is created, before a saved one goes on, and before an answer that picks
  another agent is recorded. A model that `codex debug models` doesn't list, lists as retired or
  lists without that effort is refused, and no other model takes its place. If a saved run names a
  retired model, it can't go on: start a new run with models the CLI lists. If the model is missing
  only because the Codex CLI is too old, upgrade the CLI and resume the run. `upstroke connect` still
  compares the list with every Codex model Upstroke knows. While one is missing, retired or short of
  an effort level, it doesn't change a saved Codex pool, even with `--force`. Use
  `upstroke connect --pools <new-path>` to write what it finds to another file.
- `upstroke validate --emit-json` no longer writes through a link at `plan.normalized.json`. A
  repository could commit one, and the command then replaced the content of the file it led to,
  inside the checkout or outside it, or made a new file where it led. The command now refuses a link
  there and leaves it as it is.
- `upstroke connect` now lists a Codex login by API key as `api-key`. Earlier versions listed it as
  `subscription-window`. If you sign Codex in with an API key and your pools file has the old label,
  change that pool's `kind` to `api-key` and restart the capacity handler.
- A release run now builds everything from scratch instead of starting from a build cache kept
  between runs. It publishes only the five archives it built for that release.
- A Codex attempt, fresh or resumed, now names its sandbox, the approval policy `never` and its
  checkout as untrusted, and offers the model no skills, your own included. A resumed attempt used
  to take its sandbox from Codex's configuration, and a repository the user's Codex trusts could
  widen any attempt through its `.codex/` folder, a reviewer's included. On the host runner that
  folder's settings, hooks and command rules now do nothing in an attempt, and the model is no
  longer given the repository's `AGENTS.md`; put what workers need from them in your own Codex
  configuration, except command rules, which do not apply from there either. Codex still adds a
  skill's text when the prompt names it as `$name`, a repository's skill included. Not covered: the
  container runner, where the checkout has another path and the container is the boundary, and a run
  from an older build (schema 1 to 3) resumed with its private directory behind a symbolic link. An
  attempt whose checkout path is not valid UTF-8 is refused.
- The capacity handler's protocol version 1 (still pre-release, updated under `"protocol": 1`;
  `DESIGN.md` §27, with §10 and §13 updated to match) and its pure first-stage decision ledger now
  support multi-candidate cross-adapter requests. On the wire, `request` replaces single
  `agent`/`model`/`model_sha256` with an ordered, non-empty `candidates` array of 1 to 16 map-only
  `{agent, model, model_sha256}` objects with distinct exact `agent` tokens (and requires exactly 1
  candidate when resuming a non-null `session`/`session_sha256`); `grant` now carries a non-null
  `agent` naming the granted candidate's agent (even on an unbound grant); and `close` now carries
  nullable `tokens` (a map-only object with all five required keys `input`, `output`,
  `cache_creation_input`, `cache_read_input`, and `reasoning_output`, each null or in
  `0..=1_000_000_000_000`, at least one non-null when present, and `reasoning_output <= output` when
  both are non-null) and nullable `session`/`session_sha256` (both required null when `outcome` is
  `not-started`). In the ledger, ordinary placement scans `candidates` in caller order and each
  candidate's listed pools in file order, granting the first unheld listed pool; whenever any
  candidate has a listed pool, unlisted candidates are skipped and all-held listed pools wait
  `pools-busy` until the earliest hold end, issuing an unbound grant on `candidates[0].agent` only
  when no candidate has a listed pool. Session placement matches kept non-`not-started` grants
  globally across all agents on both `request.session` and `close.session` by SHA-256 (denying
  `session-agent-mismatch` if any matching grant belongs to another agent) before falling back to
  same-agent `by_work`. Active rate-limit holds live in a dedicated `(grant.agent, pool_sha256)`
  table separate from the 4,096-entry closed-grant ring (`MAX_CLOSED_GRANTS`), so evicting old
  closed grants past `MAX_CLOSED_GRANTS` never drops a still-active hold (expired holds are pruned
  when a later open grant closes). Repeat checks now include the exact ordered `candidates` list on
  `request` and `tokens` plus `session`/`session_sha256` on `close`, and `Ledger::apply` and
  `Ledger::replay` verify `grant.agent` membership, unbound first-candidate binding, active holds,
  and session placement without consulting live pool lists or window readings.
  On Unix, `upstroke capacity serve` answers over a local socket; `upstroke capacity ask` sends it
  a request and `upstroke capacity close` a close. Windows refuses all three. The command takes no
  live window readings, so it does not rank pools by them. No run asks for capacity yet.
- `upstroke capacity --windows` now also asks each eligible Antigravity subscription pool's own CLI
  (`agy usage --json`) for its five-hour (`5h`) and weekly (`weekly`) Gemini quota windows plus the
  optional sibling shared third-party Claude/GPT quota group on the host runner; upstroke itself
  calls no model, stores nothing, reads no credential store, and nothing routes on the readings
  (though `agy usage --json` itself may refresh and save an expired
  token). Only the default login is asked (multiple default-account Antigravity pools deduplicate to
  one call); an Antigravity pool naming a `profile` reads `not-asked`
  (`profile-not-supported-for-agent`). Under the container runner, each Antigravity subscription
  pool reads `not-asked` (`runner-is-container`). On the host runner, setting `GEMINI_API_KEY` or
  `GOOGLE_API_KEY` (any value, empty included) stops default-account Antigravity pools
  (`override-variable-set`), and the window reader strips `GEMINI*` and `GOOGLE*` variables
  alongside `CLAUDE*`, `ANTHROPIC*`, `CODEX*`, and `OPENAI*` from every CLI subprocess it starts.
  The reader parses stdout as one strict JSON object, selects the unique Gemini group into the
  leading `"model": null` `"five_hour"` and `"week"` rows, and parses the optional sibling
  third-party group (`"Claude and GPT models"` / `3p-*`) into `model_windows` as `"five_hour"` and
  `"week"` rows with `"model": "third_party"` (reporting `model_windows` as `absent` when no
  third-party group is present, or `unreadable` when multiple third-party groups appear or its
  `buckets` are malformed, without voiding valid primary Gemini `windows`, while failing closed as
  `cli-answer-unrecognised` if a group matches both Gemini and third-party predicates; other
  unrelated groups are ignored, and `as_of` and `age_seconds` stay `null`).
  Unlike Claude Code and Codex (whose reported used percentages pass through as given, except that a
  Claude Code share below 0.005 prints as `0`),
  Antigravity reports `remaining_fraction` in `0.0..=1.0`, which is inverted and rounded to
  hundredths of a percent (`1` to `0`, `0` to `100`, emitted as an integer when whole and as a
  decimal to at most two places otherwise); an invalid, out-of-range, or negative-zero
  `remaining_fraction` that parses as JSON marks only that window `unreadable`, whereas a JSON
  number too large to represent as an `f64` (such as `1e400`) anywhere in the document fails parsing
  and voids the whole read (`cli-answer-unrecognised`). An absent, `null`, or empty `reset_time`
  yields `resets_at: null`, while an invalid, out-of-range, or non-future `reset_time` marks only
  that window `unreadable` without voiding its sibling.
- Three cases are repaired in which `upstroke capacity --windows` printed a document that Upstroke's
  own strict reader of saved window documents refuses whole; no command uses that reader yet. A
  known model that Claude Code lists more than once is now one row. An unreadable row never replaces
  one that can be read. If the rows that can be read differ, the one row has the highest use and
  `resets_at` is `null`, so the document gives no reset time for such a model. A share below 0.005
  percent prints as `0`, where a very small one printed as `1e-8` and negative zero as `-0.0`. A
  pool in the pools file whose `agent` is empty or blank is now refused like one with no `agent`,
  where it loaded with a warning before: give it its agent's name, such as `claude-code`.
- `upstroke capacity --refresh` starts `curl` with only the environment variables named here, where
  it inherited the whole environment: `PATH`, `http_proxy`, `https_proxy`, `HTTPS_PROXY`,
  `all_proxy`, `ALL_PROXY`, `no_proxy`, `NO_PROXY`, `CURL_CA_BUNDLE`, `SSL_CERT_FILE`,
  `SSL_CERT_DIR`, `LANG` and `LC_ALL`, and on Windows also `SystemRoot`, `windir`, `TEMP`, `TMP`
  and `PATHEXT`. On Windows a name is matched whatever its ASCII case; elsewhere only as written
  here, so an upper-case `HTTP_PROXY` is not kept and `PATHEXT` is not kept at all. The entries of
  `upstroke`'s environment with these names are kept as they are, in their order, every entry of a
  repeated name included. The host runner composes `curl`'s environment from them: it replaces
  every `PATH` entry with one `PATH` holding the first one's value, and supplies its own
  `GIT_NO_REPLACE_OBJECTS`, with the value `1`, in place of any exported one. Of any other name
  kept more than once, in any spelling on Windows, `curl` receives only the last
  entry's value. Any other variable `curl` reads, such as
  `SSLKEYLOGFILE`, no longer applies to a refresh, and no setting restores it. A credential stored
  under one of the names kept, such as a user and password in a proxy's address, still reaches
  `curl`. The address, the headers and the billing credential still reach it on standard input,
  the operator's proxy and certificate settings still apply, and its first argument is still `-q`,
  so it reads no `.curlrc`.
- `upstroke` can run Google's Antigravity CLI (`agy`) as the `antigravity` agent, and the catalog
  holds five base models for it: `gemini-4-neon` (frontier), `gemini-4-carbon` (mid), and
  `gemini-4-hydrogen` (small), plus hosted Anthropic models `claude-opus-5-5` (frontier) and
  `claude-sonnet-5-5` (mid) with `low`/`medium`/`high` effort ceilings (`xhigh` and `max` refused).
  No existing default selection changes. The prompt goes on stdin, and the permissions
  go inline, as settings for that session only. The answer is read only from the last non-blank line
  of stdout, which must be a `result` event with a JSON object payload and the only such event in
  the stream. Any other ending, such as text or an event after the `result`, or a second `result`,
  fails the attempt and reports no usage, and an event that cannot be read fails it too. A denied
  action the CLI reports, or a list of them that cannot be read, fails the attempt, and is reported
  ahead of a timeout, the output limit, the exit code and a quota error; a timeout comes next, then
  the output limit. `upstroke` never adds the CLI's skip-all-permissions flag. An effort the model
  lacks is refused before the run starts, naming the levels it has and the settings that choose one.
  `upstroke validate` and a fresh schema-4 run check the workers and the planned reviewers, and the
  run does so before it takes a lease; a cross-family alternative is checked only when a task
  without a second opinion can run on the primary reviewer's underlying model (including catalogued
  cross-adapter aliases). A resume does not check the workers
  again: it keeps the bindings its run recorded, or takes today's when an old log recorded none, and
  an effort the model lacks is refused when the command is built, before its process starts. Limits:
  the session settings cannot turn off the CLI's built-in web search, in either a read-only or an
  edit profile; an edit profile's writes are not confined to the working directory on the host
  runner; an edit profile's gate command that is blank or holds `*`, `)` or a line break is refused,
  as is a settings text over 8,192 bytes, or arguments over 16,000 bytes in all, each counted as its
  length in bytes plus 2, on every system (the program's path is not measured); an extra argument
  may not name one of the adapter's own flags; no reset time is read from a rate-limit message; a
  pool's `profile` is refused for this agent; and in a container, a credential volume alone does not
  sign the CLI in. `.gemini` under the home directory joins the host credential locations a
  configured container mount may not expose.
- Self-review detection (`ReviewPlan::passes_for`, `self_review_risk`, and `self_review_warning` /
  `cross_family = false` warnings) now compares canonical underlying model identity across adapters
  rather than requiring exact `(agent, model)` equality: for example, a worker running
  `antigravity/claude-opus-5-5` (including effort-suffixed names such as
  `antigravity/claude-opus-5-5-high`) or `copilot/claude-opus-5` with primary reviewer
  `claude-code/claude-opus-5-5` or `claude-code/claude-opus-5`, respectively (and symmetrically in
  the reverse direction) now rebinds to the cross-family alternative reviewer (such as
  `codex/gpt-6-astra` when `cross_family` is enabled and available), or emits a self-review warning
  naming the task's matching binding(s) and the primary reviewer when `cross_family = false` or no
  alternative family is usable; distinct or uncatalogued aliases under a different model name
  through another CLI are not matched.
- `upstroke connect --force` no longer carries a pool's settings, such as its `profile`, to a pool
  of the same name that belongs to another agent; a warning names the agent they belong to and says
  they were not carried. A saved pool whose `agent` is missing or empty still keeps its settings. A
  `profile` is carried for Claude Code only, the one agent a run supports it for: for any other
  agent's pool a warning says it was not carried, and the pool's other settings are carried. The
  header `connect` writes in the pools file now says when it carries a `profile` and the usage keys.
- The capacity handler's protocol is written down (`DESIGN.md` §27) and its messages are in the
  library: a request, its answer (grant, wait or deny) and a close, each one line of JSON marked
  `"protocol": 1`. Beside the protocol, the library now holds the handler's pure, deterministic
  first-stage decision ledger. It handles requests and closes. A request sent again unchanged while
  its work's grant is open gets that grant again. A close sent again unchanged gets the same
  `closed` answer. Neither repeat changes the ledger.
  It tracks up to 4,096 open grants and 4,096 closed grants. A `limited` close holds
  the pool until reset, or for 600 seconds if the reset time is unknown. A session stays with its
  pool. The ledger can `apply` and `replay` decision records. Its own reason codes are `pools-busy`,
  `session-pool-busy`, `session-pool-gone` and `grants-full`. On Unix, `upstroke capacity serve`
  answers from the ledger, and `upstroke capacity ask` and `upstroke capacity close` are its
  clients. It holds no window readings, so it reports `as_of: null`. No run asks for capacity yet.
- When the machine-level settings file and the repository's are read together, a warning the
  machine-level file raises whose own text holds that file's path, in a key or a value, is given
  once, against the machine-level file, where the settings laid together raise it in the same
  words; it could be given twice. A repository warning is no longer left out for holding its own
  file's path, or for a `[[gates]]` entry's unknown keys that, joined into one list, read like the
  machine-level entry's. No warning's wording changes.
- The engine's own Git commands now sync the objects and refs they write
  (`core.fsync=committed,reference`), before a schema-4 run's log records a merge. Until now, a
  power cut or a kernel crash shortly after a merge could lose the merged work although the log
  named it. Whether both survive still depends on the file system and the drive; `design/19` has
  examples. Not covered: a file that another Git command, such as a gate's own `git add`, wrote just
  before the cut. The pull request that adds this line has the steps for a repository that an
  earlier version left damaged.
- A question is shown with its control characters made visible wherever `upstroke` prints it to a
  terminal: in the line announcing it, and as `upstroke answer`, the attached prompt and the
  detached wait display it. The line announcing a wait for a usage-limit reset is printed the same
  way. A tab or carriage return is shown as a space, a line feed breaks the line within a question's
  context and is shown as a space anywhere else, and any other control character is shown as its
  `\u{..}` escape; each was printed as it was, so a task's title, an acceptance criterion or an
  agent's words could move the cursor or clear the screen. What is recorded is unchanged.
- A warning or refusal the pools file's reader writes about a pool names a pool whose name is longer
  than 64 characters by that length alone, as `[pools.<redacted: N characters>]`; it printed the
  name whole at any length. A name of 64 characters or fewer is named whole as before, the pool
  keeps its name, and the capacity report and `capacity --windows` print it as they did.
- The note naming the settings a machine-level file supplies measures a dotted path as one name.
  When the keys after the section, joined by dots, run past 64 characters, the note shows the
  section and `<redacted: N characters>` and none of the path's text; each key was measured alone,
  so a long string holding dots was printed whole when every part fit. An unknown `[routing]` kind
  of 59 to 64 characters with a `chain` beneath it is now named by length, and a longer one shows
  the path's length, not the kind's.
- Live schema-4 startup attempts to write `*\n` when the checkout-root `.upstroke/.gitignore` is
  missing or is a readable, empty regular file. A nonempty entry passes this check if it is a
  readable regular UTF-8 file containing `*`. `Workspace::ensure_run_exclusions` now appends that
  line instead of replacing a file's contents.
- `run` and `resume` refuse observed symbolic links at `.upstroke`, at `.upstroke/runs`, immediately
  under `runs` or directly inside an enumerated run directory. Resume also walks the selected public
  directory recursively. The scan treats `NotFound` as absence and refuses other inspection errors.
  Resume compares the public folder's path with the recorded one. Both commands also refuse a
  starting directory outside the checkout Git reports.
- A resume refuses a private run folder inside the current checkout. Resume checks the resolved
  private run directory and its ancestors, stopping before the first one that also contains the
  authorized private root. A non-directory `.git` entry, including a stale gitfile, counts as a
  checkout marker. A `.git` directory counts when it contains a `HEAD` entry. The probe follows
  `.git` links and treats `NotFound` as absence. A fresh run doesn't make this check.
- Recovery compares the pin in each stale-clean verification start it processes with the name
  generated for the run and sequence. It also checks the prepared candidate in each task's last
  generation when it reaches candidate recovery. Any gate executed after recovery uses the command
  and runner policy recorded for that run, so resume only runs you started.
- Before re-reading captured inputs, fresh startup compares the plan, captured settings, pools file
  and manifest paths with the worktree lease. Unix compares device and inode and refuses unexpected
  input lookup errors. Windows compares canonical paths. A failed lookup of the lease pathname is an
  I/O error on either platform.
- For users of the library, a breaking change under SemVer: `candidate_diff`, `changed_paths`,
  `changed_paths_pausing`, `proposal_cherry_pick` and `repair_materialize` of `WorkspaceManager`
  require full, nonzero hexadecimal IDs in the repository's storage format. Resolve revision names,
  abbreviations and expressions to full IDs first. For `changed_paths` and `changed_paths_pausing`,
  pass a base ID. Where you previously passed a pathspec, filter the paths of a `PathSet::Prefixes`
  answer. A `PathSet::RepoWide` answer carries no paths and can cover changes anywhere in the
  repository. An exact pathspec result needs a separate path-limited comparison. For a whole-index
  comparison against `HEAD`, pass the full ID of the slot's `HEAD`. The pick methods take one commit
  ID per call. Each `repair_materialize` pick starts with a slot reset to `HEAD`, so successive
  single-commit calls cannot replace a range. `proposal_state` and `proposal_state_pausing` take the
  picked commit's full ID as a new last argument.
- For users of the library, also breaking: `add_worktree` passes `-` to Git to select a previous
  checkout when one resolves. Other dash-leading checkout arguments are refused before slot and
  intent checks. Recovery refuses a recorded `-` before writing a new intent.
- For users of the library, also breaking: ref target reads, publishability checks, and ref
  creation, compare-and-swap and deletion require names beginning with `refs/`. Ref writes skip
  loose-lock reclamation for names outside the run namespace, except for integration create and
  compare-and-swap on the exact generated integration branch. Eligible locks also have to pass the
  content and packed-ref checks.
- Resume refuses an initially observed schema 1–3 log before taking locks or writing files. Start a
  new run. A repository can commit such a run, and its resume wrote and deleted files where the
  run's log and links led. `status` and `export-decisions` still read such a run; the `resume` that
  `status` may name for it is refused. Other entries of this section that speak of resuming such a
  run are about builds before this change.
- A clean committed log opens for append without overwrite access. Resume proves the cutting handle
  before trimming a torn tail and compares the synced bytes through the append handle and the public
  name.
- A refusal the TOML parser or serde writes measures each name whole. An unknown, repeated or dotted
  key past 64 characters and an unknown variant past 16 are named as `<redacted: N characters>`,
  also when the name holds a backtick or the parser's own words; a key of 64 characters or fewer
  that holds a backtick is now named whole, where a piece of it past 16 characters was hidden. Where
  the parser names a table (the path after a repeated key, the name in a header that repeats a
  header or a key) the bound is 16 characters as the message shows the name; a header's name was
  held to 64. After a repeated or dotted key that holds a backtick, named or given by its length,
  the parser's words that follow it are printed, where before a length could hide them: `in table`
  and a table path within that bound, `in document root`, or `attempted to extend non-table type`
  and the type the parser names, such as `(boolean)`. A repeated key in a table is matched against
  the file at the error's position, and a run that holds a backtick and cannot be matched is
  withheld whole. The names such a refusal lists as expected are the schema's own and are printed
  whole; a long one was given by its length.
- A schema-4 run that stopped in the middle of an attempt used to forget what that attempt had
  already cost, so resuming it could go past `--budget` or `[budgets] run_usd` and `task_usd`. When
  an error or a halt ends an attempt, the run now records the price its worker reported and
  what its review passes had cost so far, in a new `attempt_charged` event (`DESIGN.md` §26), and
  counts them against those ceilings, after a resume too. `upstroke status` and
  `upstroke export-decisions` show them. What a worker or reviewer process that had not returned
  cost is still unknown, and so is the cost of one that had returned when its runner then failed, for
  example while removing its container, and so is what an attempt cost when `upstroke` itself was
  interrupted (Ctrl-C) or killed during it, even if its agents had already reported a price, so such
  a run's total is a lower bound. A review price that is negative or not finite is no longer added to
  a review's cost, in a run of any schema. In the library, `review::ReviewCx` has a new field,
  `spent` (`None` if the caller does not need prices during a pass), and is no longer `Send` or
  `Sync`. An older build refuses to open a run that holds the new event.
- A configuration key longer than 64 characters is no longer printed whole by the loader's own
  messages: the warning for an unknown key in a pool of the pools file, the refusals of an unknown
  key in `[runner]`, `[capacity]`, `[[gates]]` and `[engine]`, the refusal of a
  `[runner.credential_volumes]` entry with an empty agent id or volume name, the warning for an
  unknown `[routing]` kind and the note naming the settings a machine-level file supplies name it
  as `<redacted: N characters>`. A key of 64 characters or fewer is still named whole, with one
  exception: that note gives the keys after a path's section by length when, joined by dots, they
  run past 64 characters (the entry above).
- `upstroke capacity --windows` is new: it asks each Claude Code and Codex subscription pool's own
  CLI for its five-hour and weekly windows, and Claude Code's also for its per-model windows (a
  Codex pool gives only their state), and prints them as one JSON document. It calls
  no model, stores nothing and reads no credential store; nothing routes on it. A pool is asked only
  on the host runner: when the configuration names the container runner, each Claude Code or Codex
  subscription pool reads `not-asked` (`runner-is-container`). A Claude Code pool with no profile is
  not asked when the inherited `CLAUDE_CONFIG_DIR` is empty or relative, and a Codex pool when the
  inherited `CODEX_HOME` is (`profile-not-absolute`, unless an earlier reason applies). A Codex pool
  is asked under the inherited `CODEX_HOME`, and one that names a profile is not asked
  (`profile-not-supported-for-agent`). A Codex reading's `as_of` is null: Codex's answer carries no
  time. The command reads the configuration with a fresh run's loader and stops on what that
  loader refuses, printing the refusal alone; beyond the profile's own checks it does not make a
  run's pre-flight checks, it does not read a resumed run's recorded runner, and with `--pools`
  naming a file in another directory it reads the machine-level settings beside that file.
- `upstroke status`, and the report `run` and `resume` print when they end, now list the
  `plan_amended` records in a schema-4 run's log under `amendments (N):`, one line each: its id, how
  it reached the run, the tasks it edits and its basis, each quoted as the log holds it. A run with
  none prints what it printed before.
- The `error:` text of a command stopped by an error now indents every line after its first by two
  spaces, and prints a carriage return or tab as one space and any other control character but a
  line feed as its `\u{..}` escape (`PR454-AMENDMENT-ID-TERMINAL-CONTROLS`).
- `upstroke plan --out <file> --dry-run` is new. Give it a brief, as text or with `--brief <file>`.
  It checks what drafting a plan would use: the output path, the brief and the settings. It prints
  the agent, model and effort that would be asked, and the pool if there is one. It asks no model,
  writes nothing and spends nothing. Drafting a plan is not built yet; without `--dry-run` the
  command refuses. A real run may still refuse the pool named, because the dry run does not check
  the pool's `profile` or the agent's sign-in.
- `upstroke amend <run> <file> --dry-run` is new: it says whether a run would admit an edit file's
  changes to its tasks' text, and appends and writes nothing.
- Unless an administrator's configuration turns one back on, a Codex attempt, a reviewer's included,
  no longer gets Codex's built-in web tool, its image generation, its goals, the account's history
  and notes tools, its apps or its plugins, your own included, whatever your own Codex configuration
  says. An MCP server in your own Codex configuration can still apply; one that a plugin brings is
  off with the plugin. Codex's memories are off in an attempt too, if you had turned them on. Put
  what workers need in the plan.
  Your own Codex command rules (`rules/*.rules`) no longer apply to an attempt either, nor do the
  repository's where an administrator's configuration trusts the checkout: Codex could run a command
  they allowed outside the sandbox, in a review too. The rules that forbid a command are left out
  with them, so such a command can run, inside the sandbox. Where an administrator's
  `requirements.toml` lists the allowed permission profiles with `:read-only` and `:workspace` among
  them and no other setting of theirs decides otherwise, a Codex reviewer's commands can no longer
  write, and a Codex worker runs under `:workspace` even if you or the administrator made a wider
  profile the default. Without such a list, Codex now names only the checkout to the model as a
  workspace root, not the folders your own configuration adds in
  `[sandbox_workspace_write].writable_roots`; an attempt that may edit can still write to them.
  Where an administrator's settings let a command ask to leave the sandbox,
  Codex's automatic reviewer can no longer say yes, even if you turned it on, unless the
  administrator sets or requires that reviewer. A permission-request hook still can. What an
  administrator sets for Codex can override this. On the host runner a command in an attempt can
  still read any file you can, your Codex folder included (measured on Linux outside WSL, not the
  computer's own `/dev`, processes outside the sandbox or Codex's own socket folder); an
  administrator can deny the read. Measured on Linux with codex-cli 0.177.1 and nowhere else,
  offline, with a stand-in for the model service, the ChatGPT account and the automatic reviewer;
  what the sandbox hides with `codex sandbox` alone;
  [design/20](design/20_design_safety_and_permissions.md) names what was read in Codex's source or
  not measured.
- A library profile's Codex `extra_args` that would override the adapter's own are now refused.
- `upstroke amend <run> <file> --dry-run` now gives a run stopped at its budget the command the
  run-end report gives for the stop's kind, `upstroke resume <id> --budget <usd>` for a stop at the
  run ceiling and `upstroke resume <id>` for a stop at a task ceiling, and reads an edit file piped
  to it to its end, as `validate` reads a plan (`PR458-BUDGET-RESUME-OMITS-CEILING`,
  `PR458-PIPE-EDIT-READ-AS-EMPTY`).
- The report `run` and `resume` print when a run stops at a task ceiling, and `upstroke status` of a
  legacy run so stopped, now give `upstroke resume <id>` rather than `upstroke resume <id> --budget
  <usd>`, which replaced the run ceiling and left the task ceiling that stopped the run; raise
  `[budgets] task_usd` and resume. For both legacy and schema-4 runs (and, for schema-4 runs, in
  `upstroke amend --dry-run`'s answer), a note line under the command says a run ceiling given on an
  earlier command line and a config given to an earlier resume are not kept by that resume, and to
  give them again on that command; a stop at the run ceiling prints a note reminding operators to
  give `--config` again if an earlier resume used an alternate config
  (`PR465-TASK-STOP-HINT-OVERRIDES-RUN-CEILING`, `PR472-LEGACY-RESUME-IGNORES-BUDGET-FLAG`).
- Legacy (schema 1–3) `upstroke resume <id> --budget <usd>` now honours `--budget` instead of
  silently ignoring it, and validates the value before taking the worktree lock (refusing `0`,
  negative, `NaN`, and `inf`). A budget stop on a legacy resume whose guarded recovery left files
  in place preserves them instead of discarding them (emitting a warning naming remaining uncommitted
  paths if a rejected retry also ran), and a subsequent legacy resume on a dirty checkout after a
  post-interruption budget stop refuses before discarding or dispatching, naming the uncommitted
  paths and advising the operator to move, revert, or remove them (or use `--config` for a ceiling
  edit) before resuming again (`PR472-LEGACY-RESUME-IGNORES-BUDGET-FLAG`).
- `upstroke resume <run> --amend <file> [--basis <text>]` is new: before it dispatches anything, the
  resume offers the run's fold one `plan_amended` record holding the file's edits, and a refusal
  ends it with nothing dispatched. `upstroke amend --dry-run` now names that command for a stopped
  run.
- `upstroke resume --amend` now refuses, with no amendment appended and nothing dispatched, an edit
  whose offer read a task the run no longer holds as read; the offer's last printed line says the
  resume checks this (`PR466-OFFER-OMITS-INTERVENING-FIELD-CHANGES`).
- An edit file's `needs=` or `out=` written empty over a task that has names there is now a file
  problem, in `upstroke amend --dry-run` and `upstroke resume --amend` alike
  (`PR466-EMPTY-ARTIFACT-LISTS-ARE-IGNORED`).
- The schema-4 fold now admits or refuses a `plan_amended` record that edits tasks' text.
- Capacity is now tracked for the machine rather than for a repository; `[capacity] scope = "repo"`
  or `upstroke capacity --scope repo` folds only this repository. Nothing routes on any of this yet.
  Only an attempt that passed, in a run of any schema, clears another run's rate limit on its pool,
  and only when its worker finished after that limit was met.
- `upstroke capacity --refresh` is new: the capacity tracker, asking each pool's `usage_provider`
  for this month's draw (`usage_token_env`, `usage_account`); no other command makes a network
  request of its own.
- Settings now have a machine level: `~/.upstroke/upstroke.toml`, beside the pools file, is read
  beneath every repository's own; with no such file, a repository is read exactly as before.
- `upstroke capacity` and `validate` now show the usage-limit signals and spend of a schema-4 run
  when it is the repository's latest.
- A schema-4 run's pre-flight, on `upstroke run` and `resume`, now refuses it when Claude Code's
  account or a Claude Code pool's `profile` is not signed in, as `claude --setting-sources ""
  auth status --json` reports it; a CLI that cannot say whether it is signed in still passes
  (`PR386-PROFILE-AUTH-NOT-PREFLIGHTED`).
- When a usage limit stops a schema-4 worker and its agent has another pool the run has not seen
  exhausted, the task now runs again at once on that pool instead of waiting for the reset. A
  `credits` or `api-key` pool counts for this only while the agent lists no other kind of pool,
  so a usage limit never moves a run from an included pool to a paid one.
- A schema-4 run whose remaining tasks are deferred on a usage limit now waits until two minutes
  past the reset Claude Code reported, if that is at most 5 h 15 min away.
- A schema-4 run now records `pool_exhausted` when a usage limit stops an attempt, with the reset
  Claude Code reported, as a resumed older run already did.
- `upstroke answer` now refuses a second answer to a question that already has one published,
  however the two are timed (`PR381-ANSWER-PUBLISH-RACE`).
- The startup census reclaims a marker-less run directory only on a complete listing, and
  `upstroke status <run-id>` reports one it cannot list (`SWEEP-CLASSIFY-009`, `SWEEP-NAMES-005`).
- A `[routing.strategy]` table with an unknown key is now refused at load, naming the key and the
  accepted `mode` and `spend_down_after`; an unknown `mode` still loads (`SWEEP-CONFIG-PARSE-008`).
- `upstroke run` creates schema-4 runs on the execution topology (`max_parallel`, `max_per_agent`,
  `max_per_pool`); still unreleased, no longer inert, superseding the entries below (`design/17`).
- The container runner now gives a worker or reviewer its own permission-settings file, read-only,
  where its CLI was handed a host path the container withholds. On Unix every container runs as the
  coordinator's effective uid and gid, so the image and any credential volume must be usable by that
  user, and a command's stdin now reaches its container.
- `[runner] mounts` now takes effect on Unix and Windows, as part of the run's recorded execution
  identity; a config accepted while mounts were inert may now be refused. On Windows a source must
  be on a drive letter, and a link, junction or other reparse point is refused.
- If your own `~/.upstroke/upstroke.toml` sets up a container, a repository's `upstroke.toml` can no
  longer add a mount or a credential volume to it, or change one: a new run is refused, and the
  message names both files and the key. Before, the repository's mounts simply took the place of
  yours. The repository may still repeat or drop your mounts and name another image. If a repository
  of yours needs a mount, add it to your own file. A resumed run keeps what it started with.
- A decline, or a lineage member's failed settlement, meeting an open verification of its lineage
  now cancels it instead of releasing it, ending in `merge_verification_interrupted` (INV-07, L13).
- A schema-4 integration verification that ends with no terminal carrying the review passes it paid
  for, now records those passes in a new `merge_verification_charged` event (`DESIGN.md` §26).
- The four endings that give up on a Unix helper, and the end of a cleanup reaper that did not
  acknowledge CLEANUP, now bound their wait: a two-second `WNOHANG` poll, `waitpid(pid, …,
  WNOHANG)` by number where it passed `0`, and with `UPSTROKE_HELPER_IDENTITY=1` `waitid(P_PIDFD,
  fd, WEXITED | WNOHANG)` where it passed `WEXITED`, so a syscall policy for the identity path must
  permit both sets of `waitid` options. The wait after an acknowledged CLEANUP or CANCEL is
  deliberately still unbounded (`DESIGN.md` §15, `PR125-CLOSE-UNBOUNDED-KILL-AND-WAIT-AT-FIVE-SITES`).
- Ending a Unix job-control guard the launch gives up on now reports what `kill` and `waitpid`
  answered, instead of discarding both answers (`PR125-CLOSE-DISCARDED-KILL-RESULT`).
- A schema-4 integration verification that ends unavailable now records the review passes it paid
  for, in a new required `reviews` field of `merge_verification_unavailable` (`DESIGN.md` §26).
- A Unix private helper can be ended through a name the kernel cannot re-issue instead of its pid:
  **opt-in, Linux 5.4+, off by default**, with `UPSTROKE_HELPER_IDENTITY=1` (`DESIGN.md` §15).
- Relicensed to Apache-2.0 with a NOTICE file; earlier releases keep the terms recorded in their
  own tagged metadata and source notices (decided 2026-09-01).
- The G2 checkpoint: the v0.2 parallel-execution machinery merged to master inert by default. The
  v0.1 sequential path is unchanged; no `0.2.0` tag (2026-08-31).
- Retired the App-signed `upstroke-frontier-review` attestation gate: the default-branch ruleset
  requires `upstroke-ci` and `upstroke-pr-policy` only; the review obligation stands (2026-08-23).
- Renamed project from `tactus` to `upstroke`. Binary, crate, env-var prefix (`UPSTROKE_*`), user
  directory (`~/.upstroke`) and run directory (`.upstroke/`) all change; no aliases.
- `upstroke run` and `upstroke resume` now need a home folder: `HOME`, on Windows `USERPROFILE`,
  must hold an absolute path. With neither set, they kept a run's worktrees and logs in `upstroke`
  under the system's temporary folder, which on a shared machine another local user can create
  first. `upstroke resume` also goes on only when the folder the run recorded is the one today's
  home folder gives, so a run started under another home folder needs that one set. A run started
  without a home folder cannot be resumed; start it again.
- An empty or relative home folder no longer counts. `HOME`, on Windows `USERPROFILE`, still
  decides whenever it is set, and the other of the two only when it isn't. Upstroke used to look
  for `.upstroke` in the current directory then, and could take a repository's files for your own
  pools file and machine settings. A command that needs the home folder, such as `upstroke connect`
  without `--pools` or `upstroke capacity serve` without `--dir`, now refuses without a home
  folder.
- For users of the library: given no private root, `engine::resume_with` and
  `engine::resume_harness` now also go on only in the folder today's home folder gives. They used
  to go on wherever the run's log says. An explicit private root must match the recorded root as
  supplied or after resolving the supplied path. Library callers now receive an error from
  `RunPaths::new` and `Workspace::recorded_objects_scope(None)` when no absolute home exists; use
  the explicit-root forms. Configured container mounts also refuse when the default host credential
  exclusions cannot be established.
- `upstroke plan --dry-run` and `upstroke status` no longer look in that temporary folder when no
  home folder is set.
- `upstroke export-decisions <run-id>`: a local, read-only JSONL/CSV projection of a finished run's
  plan and attempt log (`DESIGN.md` §25).
- `upstroke skill install --agent <agent>` writes the skill that ships with Upstroke into the skill
  folder of Claude Code, Codex, GitHub Copilot or Antigravity. `upstroke skill status` shows where
  it is installed, and `upstroke skill uninstall --agent <agent>` deletes it. Nothing is installed
  unless you ask, and a copy that differs from the built-in text is replaced or deleted only with
  `--force`.
- `upstroke validate`, `upstroke run --dry-run`, `upstroke capacity`, `upstroke capacity --refresh`
  and `upstroke connect` now show control characters from a plan, a settings file, a run's log, an
  agent program or a provider as text, as `upstroke status` does. Such text can no longer add a line
  to a report, change its colors or clear the screen: a line feed, carriage return or tab is printed
  as a space, and any other control character as its `\u{..}` escape. In the library,
  `validate::Report`'s `capacity` and the `id` and `deps` of `validate::Row` now hold this text as
  it is shown. When `upstroke connect` refuses to overwrite your pools file, the text it proposes
  shows a tab or carriage return as an escape too; an agent's notes keep their line breaks, and
  every other control character in them stays a space. The files these commands write are unchanged.
  `upstroke export-decisions` prints its warnings the same way, and its JSON, the JSON columns of
  its CSV included, now has U+007F to U+009F as `\u00XX` escapes, which give a JSON reader the same
  values. When its CSV goes to a terminal, each control character of a cell is shown as an escape;
  in a file or a pipe only the JSON columns change.

## 0.1.0 — 2026-08-10

- The sequential conductor, end to end: plan ingestion, routing, the Claude Code and Copilot
  adapters, the engine with git ownership, gates, cross-family review, the verification ladder,
  the event log with resume and status, and the read-only capacity engine. The acceptance
  write-up, kept in the repository history, is the evidence.
