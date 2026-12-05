# `src/agent/proc/input.rs`

Extended notes for [`src/agent/proc/input.rs`](../../../../src/agent/proc/input.rs).

## `const INTERRUPTED_RETRIES: usize = 64;`

Consecutive interruptions retried before a signal storm is a failure.

## `pub(super) enum FeedError {`

Why stdin supervision failed, with the operation retained in the error.

## `struct Published;`

Proof that the loop already published its failure before pipe teardown.

## `publish_failure` › `*verdict.lock().unwrap_or_else(PoisonError::into_inner) = Some(Err(error));`

The worker is the only publisher. Poison means it panicked while
publishing, and collection still needs to observe its defined failure.

## `pub(super) struct Feeder {`

One stdin writer whose post-exit wait is bounded even if a descendant kept
the read end open. Dropping this value releases the worker too.

## `fn write_input<W: PollWrite>(`

The write loop. Before every write it checks release and the hold: once
`hold` is over it writes nothing more and returns `Ok`, as a release does,
and the worker drops the pipe. Bytes already written stand and the rest of
the input is abandoned; an ended hold is not a failure
(`a_hold_that_ends_mid_write_stops_writing_and_drops_the_pipe`). A hold
ends while input remains only when the child has already answered on
stdout, or when the supervisor has begun collection after the child
exited or was terminated. With `Hold::none()` the hold is never over, so
the check is the release check it was.

## `pub(super) fn start<W: PollWrite>(`

Move the input and pipe to a writer thread. A broken pipe accepts the
child's refusal of unread input; other published failures are returned
by [`Self::collect`].

`hold` is the funnel's `Hold` on this pipe: `Hold::held()` when the call
has an input marker, `Hold::none()` when it has none. The worker keeps a
clone and reads it (`write_input`, and the wait after the last byte); the
feeder keeps the other, which [`Self::collect`] ends. With `Hold::none()`
the feeder is exactly what it was before the hold: no write stops for it,
there is no wait after the last byte, and the pipe closes as soon as the
input is written.

### Errors

[`FeedError::Start`] when the OS refuses the thread. The closure and
pipe are dropped on that path, so the caller can settle the child tree.

## `start` › `let outcome = catch_unwind(AssertUnwindSafe(|| {`

Keep the shared verdict outside the caught region so it
survives both a write panic and a panic closing the pipe.

## `start` › `while worker_hold.keeps_open() && !released.load(Ordering::SeqCst) {`

The wait after the last byte. Once `write_input` returns `Ok` (every byte
written, the child's broken pipe, an ended hold or a release), the worker
keeps the pipe open while the hold keeps it open and the worker has not
been released, then drops it, so the child reads end of input only once
the hold has ended. A published failure skips the wait and closes the
pipe at once.

The wait is finite parking on the feeder's own thread, `POLL_INTERVAL`
at a time: no other thread blocks for it, and no wake-up is needed for
it to end. A hold the stdout drain ends is seen within one interval;
a release is seen at once, because `Worker::settle` unparks the worker
after setting the flag. Release ends the wait without ending the hold
(`a_dropped_held_feeder_is_released_without_the_signal`).

## `pub(super) fn failure_report(&self) -> FailureReport {`

Retain the invocation's observer before another pipe setup can fail.

## `pub(super) fn collect(mut self, grace: Duration) -> Result<(), FeedError> {`

Wait for a verdict up to the post-exit grace, then release the writer.
A still-pending write belongs to an escaped reader after the child has
exited; delivery of that remaining input is best-effort. Any verdict
published before collection is inspected even during pipe teardown.

It ends the hold before it waits: by the time the supervisor collects,
the child has exited or been terminated, so the hold has nothing left to
wait for. A held worker still waiting after its last byte sees the ended
hold within one poll interval, closes its pipe and publishes its
verdict, so collection does not spend its grace on the hold. With
`Hold::none()` ending it does nothing.

### Errors

A published write failure other than `BrokenPipe`, excessive consecutive
interruptions, an invalid write count, or a worker panic. A known
failure is never discarded merely because the thread is not finished.

## Module

Bounded stdin delivery with a joined nonblocking pipe worker.

The worker owns its endpoint and input bytes. Supervisor and worker share
a verdict because collection may inspect progress before the worker ends.
No mutex spans a pipe operation. Failure is published at its decision;
success follows pipe close, and write/teardown panics become typed failures.
WouldBlock uses finite parking, with release plus unpark before every join.

BrokenPipe means the child declined remaining input. Other write failures
and excessive consecutive interruptions are supervision errors. At the
post-exit grace, release ends further attempts and collection joins before
returning. Delivery of remaining input is best-effort after child exit.
Dropping an uncollected feeder joins and records its failure for the
invocation's retained FailureReport, including early supervisor returns.
