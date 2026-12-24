## 8. Trait surface

| Trait | Where | What it does |
|---|---|---|
| `PlanAdapter` | `src/plan/mod.rs` | Recognizes a raw plan and parses it, with warnings. |
| `AgentAdapter` | `src/agent/adapter.rs` | `probe` asks the CLI what it can do, through the runner that will execute it. `build` turns a task run into a `CommandSpec`. `parse` turns the process output into an outcome. |
| `Runner` | `src/runner/contract.rs` | `run` runs one request. `composed_common_dir` says which common directory the request composes: unknown, absent or present. |
| `Gate` | `src/gates.rs` | Runs one configured check through the runner, and passes or fails with its log. |
| `Notifier` | `src/interaction.rs` | Delivers a question. Delivery only: answers arrive as events. |

A `CommandSpec` is data: a program, arguments, an environment overlay and stdin. A `RunnerRequest` adds the workspace, the role (probe, implement, gate or review), the timeout and the agent.

`Runner::run` returns a boxed `Send` future, and so must every async trait used behind `dyn`, so that the surface stays object-safe.

`CommandSpec` also records `settings_file`: the permission-settings file the
engine materialized for this one invocation, which its arguments name. The host
runner ignores it; the container runner binds exactly that file, read-only, into
a worker's or reviewer's container (§15, §26), and an argument naming any other
file grants nothing.

A `RunnerCall` may carry an input marker. With one, the runner writes the
request's stdin and then holds the command's input open until a complete line of
its standard output holds the marker, the child ends, or the timeout, the output
limit or a stop ends the call. Only the request's timeout bounds that wait, and
standard error closes nothing. The hold can end before the last byte is written,
when the marker line appears or the child or the call ends first: the runner
then writes nothing more and closes the command's input, the rest of the
request's stdin is not written, and the call does not fail for that. So a
command that needs all of its input reads it before it prints the marker line.
The host runner honours the marker; the container runner refuses a call that
carries one before it starts anything (§26).

`CommandSpec.env` overlays a runner-owned base rather than replacing it. The
host runner starts from the Upstroke environment and the container runner from the
image environment; each supplies role-scoped `HOME`, `PATH`, and credential
locations. Adapter overrides may select profiles or CLI behavior but may not
conflict with runner-reserved keys. Probe and execution compose the same base,
mounts, reserved values, and overlay, so pre-flight certifies the environment
that will actually spend; on the host, an execution in a work tree the engine
made then sheds the inherited values of the four Git work-tree selectors, and is
given a relative inherited `GIT_COMMON_DIR` as the absolute path it names at the
started checkout, unless its overlay sets them (§26, "Runner and concurrency
contracts"), and none of them selects a program, credential or version a probe
certifies.

`Runner::composed_common_dir` reports the `GIT_COMMON_DIR` a runner composes for
the process it starts for a request: `Present` with the value exactly as
composed, `Absent` when the composition carries none, and the provided default,
`Unknown`, when the runner reports nothing or cannot compose. It is the evidence
§15's registration check reads for a gate, a reviewer and a worker. It describes
what the process is started with, not every Git command the process later runs.
The host runner answers from the one composition that gives its child its
environment. `Unknown` makes no claim that a runner's processes lack the
variable; the container runner keeps it, and the check keeps its original rule
for every runner that does.

Deliberate omissions: no `Router` trait (config-evaluating struct until a second policy exists) and no `Executor` trait beyond `AgentAdapter` (a native agentic loop remains explicitly out of scope; the seam exists if that ever changes).
