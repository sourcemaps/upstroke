---
id: CTRL-Z-STOPS-A-RUN-NO-SHELL-CAN-RESUME
severity: P2
disposition: deferred
category: liveness
pr: TBD
reviewed_sha: 9bdb7b74eb64e0c6a61d52bea8789528eb6845a6
location: src/agent/proc.rs:3776
provenance: pre_existing
first_bad: 8e6723e0146641bb53ebe5720a090966d7c2a1ad
guard: deferred: the guard has to know, before it stops the run, whether anybody could resume it
---

## Failure sequence

A run is the only program of its terminal, as with `ssh -t host upstroke run plan.md`, and somebody presses Ctrl-Z. No shell
is there that could resume it. For an ordinary program the kernel discards the stop in such an orphaned process group.
Upstroke has a handler of its own for the signal, and its guard helper then sends SIGSTOP, which the kernel always obeys.
The run and its agents stand still and nothing is printed. A second Ctrl-Z does nothing. Ctrl-C, closing the terminal and
`kill -CONT` from another terminal are the ways out.

## What was measured

Ubuntu, 2026-12-22, unmodified commit 6689b076, a run started in a session and on a terminal of its own with no shell: it
was stopped after Ctrl-Z in both of two runs. `sleep 30`, started the same way, kept running.

## What the change that takes this up should do

Ask, before the run is stopped, whether anybody could resume its process group, and ignore the request when nobody could.
The parent process alone does not answer that: it can be a `sh -c` in the same group.

The repair is planned.
