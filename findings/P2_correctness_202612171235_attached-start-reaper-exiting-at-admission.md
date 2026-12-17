---
id: CI-FLAKE-ATTACHED-START-REAPER-EXITING-AT-ADMISSION
severity: P2
disposition: deferred
category: correctness
pr: 595
reviewed_sha: dc0f0fdf48a3b3fef943eb3f4922ab135191e5b9
location: src/runner/container/exec/tests.rs:11071
provenance: pre_existing
first_bad:
guard: a_covered_process_is_exiting_not_live_once_linux_do_exit_releases_its_mm
---

## Failure sequence

`a_killed_coordinators_paused_attached_start_keeps_run_admission_refused_until_it_is_settled` kills the coordinator while `docker start --attach` is paused -> the attached-start reaper (`upstroke-attach`, which holds `flock(LOCK_SH)` on `cleanup.lock` and never closes or unlocks that descriptor before `_exit(0)`) completes its 3000 ms settlement delay, confirms the helper's process group empty, reaps its anchor, and calls `libc::_exit(0)` -> inside Linux `kernel/exit.c:do_exit()`, `exit_mm()` detaches `tsk->mm` (`vsize == 0`) and `exit_files()` closes the `cleanup.lock` descriptor and releases the shared `flock` strictly before `exit_notify()` transitions `/proc/<pid>/stat` state to `'Z'` -> `lease_kill_harness_child` polls `WorktreeLock::acquire_in` + `RunLock::acquire` inside that `exit_files()`-to-`exit_notify()` teardown window, succeeds immediately, calls `observed()` once, reads a non-`'Z'`/`'X'` `/proc/<pid>/stat` state, classifies the irreversibly exiting kernel task as `Observed::Live`, and panics at `src/runner/container/exec/tests.rs:11071`, after which `OwnedCollection::drop` immediately collects the same reaper with clean exit status `0x0` (`collected at the drop: 1`).

Observed three times on hosted Linux `merge_group` CI runs (`ubuntu-26.04`):
- PR #595: run `49934886626`, job `153909087035` (`[(93117, "upstroke-attach", Live)]`, collected at drop `93117:upstroke-attach:0x0`)
- PR #597: run `49943089124`, job `153937217912` (`[(88458, "upstroke-attach", Live)]`, collected at drop `88458:upstroke-attach:0x0`)
- PR #610: run `49978502230`, job `154054590554` (`[(87752, "upstroke-attach", Live)]`, collected at drop `87752:upstroke-attach:0x0`)

## What the change that takes this up should do

Distinguish a live user-space process (`vsize > 0` in `/proc/<pid>/stat`, field 23) from a task already inside Linux `do_exit()` past `exit_mm()` (`vsize == 0`, not yet `'Z'`/`'X'`) without adding sleeps or weakening the regression guard: keep `Observed::Live` strict (`vsize > 0`), keep `handoff_harness_child`'s `ended()` waiting for `Observed::Ended` (`'Z'`/`'X'` or collected), accept `Observed::Ended(_) | Observed::Exiting(_)` at `lease_kill_harness_child`'s immediate post-admission snapshot, and assert after `settle_naturally_within` that every covered process was collected with its exact `(pid, start)` identity.
