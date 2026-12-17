---
id: MACOS-MID-EXIT-GETPGID-ESRCH
severity: P2
disposition: deferred
category: correctness
pr: 615
reviewed_sha: dc0f0fdf48a3b3fef943eb3f4922ab135191e5b9
location: src/agent/proc.rs:719
provenance: fix_regression
first_bad: 694386792067af9b69beb2397467f895a5b393fb
guard: repaired by accepting Darwin PROC_FLAG_INEXIT (0x4) mid-exit records pinned by both waitid brackets after getpgid ESRCH without weakening containment or PID-reuse guards
---

## Failure sequence

On `macos-26-arm64` (image `20261207.0551.1`), short-lived contained children intermittently fail Unix process-group leadership assertions with `getpgid` returning `ESRCH` while `waitid` still reports the child as running and `proc_pidinfo(PROC_PIDT_SHORTBSDINFO, 1)` reports `pbsi_pgid == pid` and `pbsi_status == 2` (`SRUN`):

- PR #600 (run `49950658221`, job `153964450534`, `runner::host::tests::every_role_reaches_the_containment_points_of_this_platform`, role `implement`): `pid 37121: before the look running; getpgid failed: No such process (os error 3); proc_pidinfo(PROC_PIDT_SHORTBSDINFO, zombie) answered pgid 37121 status 2; after the look running`.
- PR #615 (run `49984886967`, job `154076898124`, `runner::host::tests::every_role_reaches_the_containment_points_of_this_platform`, role `probe(claude-code)`): `pid 36470: before the look running; getpgid failed: No such process (os error 3); proc_pidinfo(PROC_PIDT_SHORTBSDINFO, zombie) answered pgid 36470 status 2; after the look running`.
- PR #613 (run `49981331865`, job `154065623826`, `agent::proc::tests::every_unix_containment_point_is_measured_against_its_own_operation`): `PreExecPgidAndRegister` observed `leads_own_group: Some(true)` and then `Exec` and `Registered` observed `leads_own_group: Some(false)` while the child exited.

Cause in XNU (`apple-oss-distributions/xnu`): `exit_with_reason()` (`bsd/kern/kern_exit.c:1626`) / `proc_exit()` (`kern_exit.c:2181`) sets `p->p_lflag |= P_LEXIT` (exposed by `proc_pidshortbsdinfo()` in `bsd/kern/proc_info.c:838` as `pbsi_flags |= PROC_FLAG_INEXIT`, `0x4`), then `proc_prepareexit()` (`kern_exit.c:2126-2129`) moves the process onto `zombproc` and sets `P_REF_DEAD` on `p->p_refcount` while `p->p_stat` remains `SRUN` (`2`) through `task_terminate_internal()` and `proc_exit()` teardown (`proc_refdrain`, `_aio_exit`, `fdt_invalidate`, `workq_exit`, `fixjobc`, ...) until `kern_exit.c:2631` finally writes `p->p_stat = SZOMB` (`5`). During this teardown window, `waitid(P_PID, pid, WEXITED | WNOHANG | WNOWAIT)` finds the unreaped direct child on `p_children` with `p_stat != SZOMB` (`Ok(false)`), `getpgid(pid)` calls `proc_find(pid)` which rejects `P_REF_DEAD` (`ESRCH`), and `proc_pidinfo(PROC_PIDT_SHORTBSDINFO, 1)` falls back to `proc_find_zombref(pid)` and returns `pbsi_pgid == pid`, `pbsi_status == SRUN`, and `PROC_FLAG_INEXIT` set. Commit `694386792067af9b69beb2397467f895a5b393fb` (PR #184) required `exited_before == Ok(true)` and `pbsi_status == SZOMB`, rejecting this mid-exit state. Per `W2-MACOS-HOST-CONTAINMENT-ROLE-GROUP-FINGERPRINT`'s guard, a post-#173 red printing `GroupObservation` beside `[false]` is a new row rather than that finding.

## What the change that takes this up should do

Keep every containment assertion and every PID-reuse guard intact (reaped/stranger PIDs returning `ECHILD`, non-exiting live `SRUN` records without `PROC_FLAG_INEXIT`, processes in another group, and non-`ESRCH` `getpgid` errors must all stay `false`). Capture `pbsi_flags` in `ZombieGroupAnswer` and `GroupObservation::Display`, require direct unreaped ownership across both `exited_before` and `exited_after` `waitid` brackets (rejecting `ECHILD` and non-monotonic `(Ok(true), Ok(false))`), accept an `ESRCH` fall-through record for our own unreaped child when `pgid == pid` and either `status == SZOMB` or `(flags & PROC_FLAG_INEXIT) != 0`, and add regression tests witnessing every positive case and every guard independently.
