---
id: RESUME-KEEPS-AN-OLDER-CTRL-Z
severity: P2
disposition: deferred
category: liveness
pr: TBD
reviewed_sha: 2b7a8d163c3bc26aa8f8c78ddbdc6368e80a8716
location: src/agent/proc.rs:2359
provenance: pre_existing
first_bad: 8e6723e0146641bb53ebe5720a090966d7c2a1ad
guard: deferred: a resume has to drop a stop request that is older than it, as the kernel drops a pending stop signal
---

## Failure sequence

1. An operator presses Ctrl-Z. The signal handler sets a flag, and the monitor thread clears the flag and starts to stop the
   agents and then the run.
2. A second Ctrl-Z, or any other SIGTSTP, arrives while the run is not stopped yet, or while the job-control guard has woken
   it for a moment. The handler sets the flag again.
3. The operator resumes the job with `fg`. The kernel drops a stop signal that is still pending, but this one was already
   delivered, and its flag stays set.
4. The monitor sees the flag after the resume and stops the run and its agents again. The operator sees a resumed run go
   back to being stopped, and has to resume it once more.

## How it was found

By reading, in a review of a plan for `STOPPED-PARENT-DEFERS-TERMINATION`, on 2026-12-22, and confirmed in the code. It has
not been seen in use. A change that keeps the run awake for longer at each wake-up makes the second step likelier.

## What the change that takes this up should do

In the handler of a real SIGCONT, clear the stop request first and set the resume request after it. If the monitor has
already taken the older request, it sees the resume request before it stops the run and gives the stop up.
