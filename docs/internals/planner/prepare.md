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

Every error `prepare` returns is a refusal, `UpstrokeError::Refused`, its
message made by `refused`, which ends it with a full stop and the sentence
`Nothing was asked or spent`, with no full stop after that; an error of the
configuration loader's is made into one by `unloaded`. Every path a refusal of
its own or the dry run prints goes through `shown`, which writes each byte that
is not UTF-8 as a mark such as `<0xFF>` and the rest of the path through
`crate::planner::visible`, and the loader's error goes through `visible` whole,
the path it names included, so a line feed or another control character in a
path is spelled out and never breaks a line.

## `out_target`

`out_target` turns `--out` and the working directory into an `OutTarget`: the
resolved directory and the file name, which `OutTarget::path` joins. Its five
steps run in this order, and it refuses at the first that fails:

1. The given path is `--out` when it is absolute, else the working directory
   joined with `--out`. Every refusal prints `--out` as the given path.
2. A path that names no file is refused before anything on disk is looked at:
   `--out <path> names no file`. `--out` as written names no file when it is
   empty, when it ends in a path separator, or when its last part is `.` or
   `..`; the given path names none when `Path::file_name` or `Path::parent`
   gives none for it.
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
5. If any component of `--out` as written, of the given path or of the
   resolved directory, or the file name, is `.upstroke` in any ASCII case, it
   refuses: `--out <path> is under a .upstroke directory, where runs and this
   machine's records are kept; upstroke plan writes no plan there`.

Step 2 reads `--out` as written, in `ends_in_a_name`: it splits the encoded
bytes at each byte `std::path::is_separator` takes as a character, `/` on Unix
and `/` or `\` on Windows, and looks at the part after the last separator, which
is empty when `--out` is empty or ends in a separator. A spelling whose last part
is empty, `.` or `..` names a directory and no file in it, and `Path::file_name`
does not always show it: `Path::components`, which it reads, drops a trailing
separator and a last `.`, so `Path::file_name` gives `plans` for `plans/` and
for `plans/.`, and the dry run would report a file `plans` that `--out` never
named. Of the spellings that end in a name, `Path::file_name` still gives none
on Windows for a drive or a share given alone, such as `C:` or
`\\server\share`, and those are refused too. Once step 2 has passed, the given
path ends in the name `OutTarget` keeps, so the entry step 3 looks at is the one
`OutTarget::path` names and the dry run reports.

`an_out_that_names_no_file_is_refused` gives an existing directory and an
absent path whose last name holds a line feed, each followed by a separator and
then by nothing, `.` or `..`, once with each separator of the platform (`/`, and
on Windows `\` as well), with a brief file that does not exist. Each is refused
with the whole `names no file` text, the line feed written `<U+000A>`, so
neither step 3's refusal of an existing path, step 4's of a missing directory
nor the brief's came first.

The name checks of steps 2 and 5 read a path's encoded bytes,
`OsStr::as_encoded_bytes`, and never `display()`, which writes a name that is
not UTF-8 with replacement characters: a name that is not UTF-8, which Unix
allows, is judged by its own bytes. Each separator is an ASCII character, and in
the encoded bytes an ASCII byte is always that character, so no byte of a longer
character is taken for a separator.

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

Step 5 tests the path both as given and as resolved. `canonicalize` follows
every link on the way, so the resolved directory catches an `--out` given
through a link to a directory under `.upstroke`, though the path as given holds
no `.upstroke`. The path as given catches the other way round, a link named
`.upstroke` to a directory with another name, which the resolved directory no
longer names: a `.upstroke` directory may itself be such a link. `--out` as
written is tested beside the given path, which for a relative `--out` holds the
working directory's components too. The comparison is
`eq_ignore_ascii_case(b".upstroke")` on each component's encoded bytes, so
`.UPSTROKE` and every other mix of case is refused as well: on a file system
that ignores case, that is the same directory.

`an_out_under_a_dot_upstroke_directory_is_refused_through_a_link_and_in_any_case`
refuses four `--out`s with the whole text: one in a directory under
`.upstroke`, one through a link to that directory, one under `.UPSTROKE`, and
one under a directory link named `.upstroke` to an ordinary directory `state`,
which the test first finds resolves to `state`.

## `read_brief`

Both sources of the brief go through `read_brief`: `BriefSource::Text` hands it
the string's bytes, and `BriefSource::File` the file `std::fs::File::open`
opened. It reads them in one bounded read, so it takes at most one byte past the
limit whatever the source holds: `reader.take(MAX_BRIEF_BYTES as u64 + 1)` and
`read_to_end`. `MAX_BRIEF_BYTES` is the parent module's constant, 65,536, so it
may read 65,537 bytes, and that one byte tells a brief of exactly the limit from
a longer one. A brief of 65,537 bytes is read whole and refused; only a file
over 65,537 bytes has an unread tail. `a_brief_is_read_through_one_bounded_read`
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

Only a brief file can be refused as not UTF-8: `BriefSource::Text` holds a
`String`, which is UTF-8, and on the command line a prompt that is not UTF-8 is
clap's refusal, made before `prepare` is called, as `prepare`'s section says.

## `prepare`

`prepare` takes five steps in this order. A refusal returns at once, through `?`
or an early `return`, so a later step never runs when an earlier one refuses.

1. `out_target(&options.out, &options.cwd)`: `--out` is checked before the brief
   is read. `an_existing_out_is_refused_before_the_brief_is_read` gives a brief
   file that does not exist, so a check made after the read would show the
   read's refusal instead.
2. The brief, read by `read_brief` from the text or from the file opened at
   `options.cwd.join(path)`.
3. The configuration: `crate::config::load` with `--config`, the working
   directory and the pools file, each file joined onto the working directory
   when given, as the brief file is, and a fresh list of warnings. An error the
   loader returns is refused through `unloaded`, and a configuration whose
   runner kind is `RunnerKind::Container` is refused.
4. The model: `crate::review::primary_binding(&cfg)`, then the effort,
   `cfg.review_effort()`, and the name of the pool `crate::capacity::pool_for`
   finds for the agent, or none. If `crate::agent::adapter::by_id` gives no
   adapter for the agent, it refuses: `the configuration gives the reviewer
   <agent>/<model>, and this build has no adapter for <agent>`, both written
   through `visible`. Only the adapter's presence is asked: nothing is started.
5. The prompt: `crate::planner::request::prompt(&brief)`.

That order holds once the command line has been parsed. For `upstroke plan`,
clap parses it before `prepare` is called, and a command line clap refuses ends
there, with exit status 2, before `--out` is checked. The prompt is a `String`
argument, so a prompt that is not UTF-8 is clap's refusal; `--out`, `--brief`
and `--config` are paths, which clap does not ask to be UTF-8 but refuses when
empty. The bytes of a brief file are no argument: they reach `prepare`, and a
brief file that is not UTF-8 is refused at step 2, after `--out` has passed, as
`the brief is not UTF-8 text`.

It returns a `Prepared` with the binding, the effort, the pool, the prompt, the
brief's length in bytes, the `OutTarget` and the configuration's warnings.

Every field of `Prepared` (`binding`, `effort`, `pool`, `prompt`,
`brief_bytes`, `out` and `warnings`) and of `OutTarget` (`dir` and `name`) is
private, and none has an accessor: the one method of `Prepared` is
`render_dry_run`, and the one of `OutTarget` is `path`, which joins its two
fields. Outside this module a `Prepared` is made only by `prepare` and an
`OutTarget` only by `out_target`, and no code outside it can name a field of
either, to read it or to change it. So a caller holds only values the checks
passed, and the dry run reports what was checked: its `out:` line names the
entry `out_target`'s step 3 found absent.

`prepare` joins each name it is given onto the working directory, `options.cwd`,
as `out_target` joins `--out` at its step 1: a `--brief` file is opened at
`options.cwd.join(path)`, and `--config` and the pools file reach the loader as
`options.cwd.join(path)` too, through `Option::map`, so a name that was not
given stays `None`. `Path::join` gives an absolute path back as it is, so a name
such as `brief.md` is taken from the working directory and an absolute name is
used as given. The loader reads each path as it is handed, so a relative
`--config` that does not exist is refused naming the joined path, the working
directory's components included. `upstroke plan` passes the directory it was
started in, which it looks up before it calls `prepare`; a caller that passes
another directory, as the tests do, has its names joined onto that one.
`relative_brief_config_and_pools_names_are_taken_from_the_working_directory`
gives the brief file, the configuration and the pools file as the bare names
`brief.md`, `repo.toml` and `pools.toml`, and as the working directory a scratch
tree it first finds is not the test process's directory. It holds the dry run's
last five lines whole: the model and the effort `repo.toml` gives, the pool
`pools.toml` names and the length of the brief `brief.md` holds.

An error the configuration loader returns is refused through `unloaded`. It
takes the error's whole `Display` text, drops one full stop from its end if
there is one, so that a reason that ends in a full stop is not given a second,
and writes the rest through `visible`; `refused` then adds the full stop and
`Nothing was asked or spent`, once. The loader's reason is kept, any line feed
or other control character in it, a path's included, is spelled out as
`<U+XXXX>`, and the refusal is one line that ends as the planner's other
refusals do. The loader's own error would reach `main` without that ending, and
`main`'s `error_text` starts a new line at each line feed a message holds.
`an_absent_configuration_with_a_line_feed_in_its_name_is_refused_on_one_line`
gives an explicit `--config` that does not exist and whose name holds a line
feed. Its refusal holds no line feed, gives a reason after the path written
visibly, and ends with `. Nothing was asked or spent`; on Unix it is exactly
`config error in <path>: file not found. Nothing was asked or spent`.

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
`the_dry_run_names_the_review_plans_primary_binding_its_effort_and_its_pool`
holds the last five lines of each render it makes to these, and each line before
them to a `warning: ` line.

Every agent, model, pool name and warning goes through `planner::visible` before
it is pushed, and the path through `shown`, so a line feed in a path is written
`<U+000A>` and a byte that is not UTF-8 as a mark such as `<0xFF>`. Every line
goes through `TerminalLines`, one `push` each, and the text is its
`into_string()`: the builder puts each line through `one_line`, which turns a
line feed, a carriage return or a tab into a space and spells out any other
control character, then adds the line feed that ends the line. Nothing a value
holds can start a new line, and a path with a line feed stays on its line.

On Unix, a test of the module gives a directory whose name holds a line feed,
and finds it spelled `<U+000A>` on the `out:` line, with no line feed in the
render but the ends of its lines.

`render_dry_run` returns the text and prints none of it. The `Plan` arm of
`execute` in `src/main.rs` writes it with `write_all` on `std::io::stdout()`,
then calls `flush`, and returns an error from either through `?` with the
context `printing the plan report`, so a write or a flush that fails ends the
command with exit status 1 and `error: printing the plan report: <cause>` on
standard error, where `print!` would panic. The arm prints nothing through
`print!` or `println!`.

`the_plan_arm_writes_its_report_returning_the_write_and_flush_errors` reads the
arm's source and holds it to one `write_all` and one `flush`, each with that
context and `?`, and to no `print!` or `println!`, and finds that its check
refuses each of five changes to the arm: the report printed with `print!`, the
write's or the flush's error dropped, and a second print of the report through
`print!` or `println!`.

## `shown`

`shown` writes a path for a refusal of the module's own or for the dry run's
`out:` line. It reads the path's encoded bytes, `OsStr::as_encoded_bytes`, in
the chunks `utf8_chunks` gives: the valid text of each chunk goes through
`crate::planner::visible`, and then each byte of its invalid part is written on
its own as `format!("<0x{byte:02X}>")` writes it: `<0x`, the byte in two
upper-case hexadecimal digits, and `>`. So the byte 0xFF is written `<0xFF>`,
and the two bytes 0xE2 0x82 of a character cut short are written `<0xE2><0x82>`.
A path that is UTF-8 throughout is written as `visible` writes it, and a name
that is not, which Unix allows, keeps each valid character and shows each other
byte by its value.

`display()` writes bytes that are not UTF-8 as the replacement character U+FFFD,
which `visible` keeps, so a name holding the byte 0xFF and a name holding U+FFFD
itself would print alike, and a person reading a refusal or the `out:` line
could not tell which of the two it names. With the marks the two print apart.

A path the configuration loader's error names is not written by `shown`:
`config error in <path>` writes it with `display()`, and `unloaded` puts that
text through `visible` alone, so there bytes that are not UTF-8 read as U+FFFD.

`an_out_name_with_an_invalid_byte_prints_apart_from_one_with_the_replacement_character`,
on Unix, gives two absent `--out`s beside the test executable, one whose name
holds the byte 0xFF and one whose name holds U+FFFD. It finds that `shown` ends
the first with `-<0xFF>.md` and the second with the character itself, and that
the line `prepare` gives for each, the dry run's `out:` line or, where the file
system will not look such a name up, the refusal, holds that spelling and
differs from the other's.
