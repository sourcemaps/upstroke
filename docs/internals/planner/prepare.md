# `src/planner/prepare.rs`

Extended notes for [`src/planner/prepare.rs`](../../../src/planner/prepare.rs).

[Source on GitHub](https://github.com/sourcemaps/upstroke/blob/master/src/planner/prepare.rs).

## Module

`crate::planner::prepare` holds the checks `upstroke plan` makes before it would
ask an agent, and the dry run's text. `prepare` checks `--out`, reads the brief,
loads the configuration and finds the agent, model, effort and pool the planner
would ask; `render_dry_run` writes what it found as the lines
`upstroke plan --dry-run` prints.

It reads the brief, the configuration files and the pools file, and looks at
`--out` and its directory. It creates, writes and removes nothing, starts no
process and probes no adapter: of the agent's adapter it asks only whether this
build has one.

Every refusal is `UpstrokeError::Refused`, its message made by `refused`, which
ends it with a full stop and the sentence `Nothing was asked or spent`, with no
full stop after that. Every path a refusal or the dry run prints goes through
`shown`, the path's `display()` through `crate::planner::visible`, so a line
feed or another control character in a path is spelled out and never breaks a
line.

## `out_target`

`out_target` turns `--out` and the working directory into an `OutTarget`: the
resolved directory and the file name, which `OutTarget::path` joins. Its five
steps run in this order, and it refuses at the first that fails:

1. The given path is `--out` when it is absolute, else the working directory
   joined with `--out`. Every refusal prints `--out` as the given path.
2. A given path with no file name (`Path::file_name` gives none, as for a last
   component `..`) or no parent is refused: `--out <path> names no file`.
3. `std::fs::symlink_metadata` looks at the given path, and the private `absent`
   alone decides from its result. A path that is found is refused: `--out <path>
   exists; upstroke plan never replaces a file`. An error of the kind `NotFound`
   is the one result taken for absent. Any other error is refused: `--out <path>
   could not be looked at: <cause>`, the cause being the error's `Display`.
4. `std::fs::canonicalize` resolves the parent. When that fails, or what it
   gives is not a directory, the refusal is `--out <path>: its directory <dir>
   could not be resolved: <cause>; upstroke plan creates no directory`, where
   `<dir>` is the parent as the given path has it and `<cause>` the error's
   `Display` or `it is not a directory`. A path in a directory that does not
   exist is not found at step 3 and refused here.
5. If any component of the resolved directory, or the file name, is `.upstroke`
   in any ASCII case, it refuses: `--out <path> is under a .upstroke directory,
   where runs and this machine's records are kept; upstroke plan writes no plan
   there`.

Step 3 asks `symlink_metadata` and not `Path::exists`. `Path::exists` follows a
link, so it answers `false` for a link that points nowhere, and it answers
`false` for any error too. `symlink_metadata` looks at the name itself and not
at what a link points to, and a link to nothing is a name that exists: it is
refused as a file or a directory is.
`an_existing_out_is_refused_before_the_brief_is_read` gives such a link on Unix.

Only `NotFound` counts as absent, because only it says that nothing has the
name. Any other error, a permission refused or a component of the path that is a
file, says only that the look failed, so it is refused with its cause and never
taken for absence. The tests give `absent` each of the three answers, and on
Unix an `--out` under a regular file, which `symlink_metadata` answers with an
error that is not `NotFound`.

Step 5 tests the resolved directory and not the path as given. `canonicalize`
follows every link on the way, so an `--out` given through a link to a directory
under `.upstroke` is refused too, though the path as given holds no `.upstroke`.
The comparison is `eq_ignore_ascii_case(b".upstroke")` on each component's
encoded bytes, so `.UPSTROKE` and every other mix of case is refused as well: on
a file system that ignores case, that is the same directory.

## `read_brief`

Both sources of the brief go through `read_brief`: `BriefSource::Text` hands it
the string's bytes, and `BriefSource::File` the file `std::fs::File::open`
opened. It reads them in one bounded read, so it takes at most one byte past the
limit whatever the source holds: `reader.take(MAX_BRIEF_BYTES as u64 + 1)` and
`read_to_end`. A longer file is never read whole, and that one byte tells a
brief of exactly `MAX_BRIEF_BYTES` from a longer one. `MAX_BRIEF_BYTES` is the
parent module's constant, 65,536. `a_brief_is_read_through_one_bounded_read`
hands it a reader of its own that would give 100 KiB, and finds that it handed
out at most `MAX_BRIEF_BYTES + 1` bytes.

Its refusals, in the order they are met:

- opening the file or reading fails: `the brief could not be read: <cause>`, the
  cause being the error's `Display`, as `unread` writes it;
- more than `MAX_BRIEF_BYTES` bytes were read: `the brief is longer than 65536
  bytes`, the number written from the constant;
- the bytes are not UTF-8 (`String::from_utf8`): `the brief is not UTF-8 text`;
- the text is empty once trimmed: `the brief is empty`.

None of them names the brief's path: each text is fixed but for the error's own
text, and `a_brief_that_is_not_utf8_or_is_only_whitespace_is_refused` checks
that neither of its two refusals holds the path. A brief that passes is kept as
read, untrimmed, and its length in bytes is `brief_bytes`.

## `prepare`

`prepare` takes five steps in this order. A refusal returns at once, through `?`
or an early `return`, so a later step never runs when an earlier one refuses.

1. `out_target(&options.out, &options.cwd)`: `--out` is checked before the brief
   is read. `an_existing_out_is_refused_before_the_brief_is_read` gives a brief
   file that does not exist, so a check made after the read would show the
   read's refusal instead.
2. The brief, read by `read_brief` from the text or from the opened file.
3. The configuration: `crate::config::load` with `--config`, the working
   directory and the pools file, and a fresh list of warnings. A configuration
   whose runner kind is `RunnerKind::Container` is refused.
4. The model: `crate::review::primary_binding(&cfg)`, then the effort,
   `cfg.review_effort()`, and the name of the pool `crate::capacity::pool_for`
   finds for the agent, or none. If `crate::agent::adapter::by_id` gives no
   adapter for the agent, it refuses: `the configuration gives the reviewer
   <agent>/<model>, and this build has no adapter for <agent>`, both written
   through `visible`. Only the adapter's presence is asked: nothing is started.
5. The prompt: `crate::planner::request::prompt(&brief)`.

It returns a `Prepared` with the binding, the effort, the pool, the prompt, the
brief's length in bytes, the `OutTarget` and the configuration's warnings.

The container refusal is `this configuration runs its agents in a container;
upstroke plan starts its agent on the host, with the host's sign-in and not the
container's`. It is there because the planner's call would be made on the host,
with the host's sign-in, and not in the container this configuration runs its
agents in. `a_container_configuration_is_refused` holds the whole text.

The model is `review::primary_binding`'s: the pin for the review tier (the
frontier tier when none is set), else the catalog's example binding for that
tier. That function does not look at whether review is enabled, so the planner
asks the review plan's primary binding whether or not review is enabled.
`the_dry_run_names_the_review_plans_primary_binding_its_effort_and_its_pool`
names the same binding with `review = { enabled = false }`, and no pool when the
pools file names none for the agent.

## `render_dry_run`

`render_dry_run` writes one line `warning: <text>` for each of the configuration's
warnings, then these five lines and nothing else:

```text
planner: would ask <agent> <model> at <effort> effort, pool <name>
prompt: <N> bytes (brief <M> bytes)
out: <path> does not exist; its directory does
limit: 2 calls and one 30-minute budget for the probe and both calls
dry run: nothing was asked, written or spent
```

`<effort>` is the effort's `Display`, and `, pool <name>` is there only when a
pool was found. `<N>` is the prompt's length in bytes and `<M>` the brief's.
`<path>` is `OutTarget::path`, the resolved directory joined with the file name,
so the line shows where the plan would be written and not `--out` as given. The
last two lines are fixed text.

Every agent, model, pool name, warning and path goes through `planner::visible`
before it is pushed, so a line feed in a path is written `<U+000A>`. Every line
goes through `TerminalLines`, one `push` each, and the text is its
`into_string()`: the builder puts each line through `one_line`, which turns a
line feed, a carriage return or a tab into a space and spells out any other
control character, then adds the line feed that ends the line. Nothing a value
holds can start a new line, and a path with a line feed stays on its line.

On Unix, a test of the module gives a directory whose name holds a line feed,
and finds it spelled `<U+000A>` on the `out:` line, with no line feed in the
render but the ends of its lines.
