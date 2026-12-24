---
id: WINDOWS-CTRL-C-DROPS-REPORTED-SPEND
severity: P1
disposition: deferred
category: correctness
pr: TBD
reviewed_sha: 694f47816d5a143d50b73e1495cac47b81d9f086
location: src/agent/proc.rs:1673
provenance: pre_existing
first_bad: 5cd8747ab72b0bc2005d0bff0fe3b39313b786bf
guard: deferred: a console handler on Windows that lets the coordinator write the prices already read before the process ends
---

## Failure sequence

A run with a budget is working on Windows. An attempt's worker has returned, and the engine has read the price the worker
reported. The attempt's gates or reviews are still running. The operator presses Ctrl-C or Ctrl-Break, or closes the console
window.

Upstroke installs no console handler on Windows, so the system ends the process before anything is written. After a resume the
attempt is interrupted, its price is in no record, and the run counts nothing for it. The run can then go past its budget by
what the attempts in flight had already cost. The total is marked as a lower bound, so `status` shows that something is
missing, but the budget check cannot see how much.

The same happens to the prices of the reviews that had returned, and to those of a merge check.

## What was seen, and what was not

This is by reading. It was not run. The signal monitor is the module `termination` in `src/agent/proc.rs`, and the
`#[cfg(unix)]` above it, the line in `location`, leaves it out of a Windows build. The source names no console handler.

On Linux and macOS the same loss was `SIGNALLED-STOP-DROPS-REPORTED-SPEND`. The change that files this record repairs it
there. The commit in `first_bad` is the one that record named: where a resumed run first stands without the price.

## What the change that takes this up should do

Install a console handler that asks the coordinator to shut down, as the signal monitor does on Unix, and waits a short, fixed
time for the charges to be written before the process ends.

It needs:

- new Win32 calls with unsafe code;
- lines in `effects/` and `clippy.toml`, which need the owner's yes by number;
- a test on a Windows console: the worker has returned its price, a gate is held, and Ctrl-C arrives. The log holds the charge
  once, and a resume counts it against the ceiling.
