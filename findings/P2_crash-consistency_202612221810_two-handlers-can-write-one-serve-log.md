---
id: PR605-SERVE-LOG-IS-NOT-LOCKED
severity: P2
disposition: deferred
category: crash-consistency
pr: 605
reviewed_sha: 9bdb7b74eb64e0c6a61d52bea8789528eb6845a6
location: src/capacity_serve.rs:1788
provenance: pre_existing
first_bad: 5d6eadcd416e7e4e9bc0ccc591138cb76f7fbb91
guard: the pull request that adds the machine policy to `upstroke capacity serve`; if v0.2.0 would be tagged before it, a pull request of its own before the tag
---

# Two capacity handlers can write one `serve.log`

Found by reading the code. Nothing was run.

## Failure sequence

`upstroke capacity serve` locks `serve.lock`, but not `serve.log`.

1. Handler A runs. Its last grant is `g-0004`. Somebody deletes `serve.lock` in the serve directory.
2. Handler B starts on the same directory. `acquire_serve_lock` (`src/capacity_serve.rs:1635`) makes
   a new `serve.lock` and locks it. `open_and_replay_log` (`:1788`) replays the same `serve.log`, and
   cuts its last line if that has no line feed yet. Then B replaces A's socket (`:1340`).
3. A still answers clients until B has replaced the socket, and after that on connections that were
   already open. Neither handler sees the other's records, so each names its next grant `g-0005`
   (`src/capacity/handler.rs:657`).
4. The log now holds two different grants named `g-0005`. Replay expects `g-0006` for the second one
   and refuses it (`src/capacity/handler.rs:755-761`).
5. No handler can start on this log any more. The open grants, the places of sessions and the holds
   in it are lost to the next handler.

Two closes of one grant in different seconds do the same, even with equal contents: the time in the
two answers differs, and replay compares it (`src/capacity/handler.rs:739-741`).

P2 and not P1: it takes a deletion by hand while a handler runs, and no run asks the handler yet.

## What the change that takes this up should do

- Lock `serve.log` itself before it is replayed or cut, and hold the lock until the handler ends. A
  second handler refuses to start before it touches the socket.
- Open the log once. On Unix, closing any other descriptor of the file in the same process ends the
  lock.
- Test it: a handler gives a grant and keeps a connection, and `serve.lock` is deleted. A second
  handler in the same process and one in a child process are both refused, and the first one's
  socket is still there. The first handler accepts the close, and the log replays afterwards.
