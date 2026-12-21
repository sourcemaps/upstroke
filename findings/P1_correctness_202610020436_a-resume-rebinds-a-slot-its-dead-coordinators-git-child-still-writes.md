---
id: PR329-A-RESUME-REBINDS-A-SLOT-ITS-DEAD-COORDINATORS-GIT-CHILD-STILL-WRITES
severity: P1
disposition: deferred
category: correctness
pr: 329
reviewed_sha: 8dd2214cff10edb777e842c181b66357e0c72012
location: src/workspace_manager/refs.rs:352
provenance: pre_existing
first_bad: predates PR11, and the engine's own Git children have never been killed with their coordinator on Unix; prior ID PR136-REMOVE-WORKTREE-VS-A-GIT-CHILD-NOTHING-KILLED (the same class, its liveness face)
guard: PR330-A-DEAD-COORDINATORS-WINDOWS-REF-WRITE-CAN-LAND-AFTER-ITS-RESUME-RECLAIMED-THE-LOCK, the one residual left, closed or accepted by the owner; the change that does so deletes this file
---

## What is still open

One residual, R-REF, on Windows only. A coordinator dies while its `git update-ref` is publishing a ref. The job that
ends its children does so asynchronously, so the write can still be pending when the resume reclaims the ref's lock.
If that write lands afterwards, the ref moves back. This is reasoned and has not been executed.

It is tracked in full, with its failure sequence, its evidence and what would settle it, in
`PR330-A-DEAD-COORDINATORS-WINDOWS-REF-WRITE-CAN-LAND-AFTER-ITS-RESUME-RECLAIMED-THE-LOCK`
(`findings/P2_crash-consistency_202610021249_*`). That record is `deferred`. Its acceptance as decision D5(b) was an
agent's decision under the owner's delegation of 2026-10-11, and not the owner's own selection. Work on it there.
This file has nothing further to repair and stays only because the residual belongs to its class.

The severity is the one this finding was filed with. An applicable open high finding fails G6. Keeping this file open
is not a waiver.

## What was filed, and what closed it

A coordinator was killed inside a Git write. On Unix nothing ended that write's processes. The resume recreated the
slot at the same path and under the same registration name, and a late `reset --hard`, junk removal or `HEAD` write
then acted on the new slot and destroyed paid edits.

#330 closed this by giving each coordinator incarnation its own slot instance. No resume recreates or verifies a slot
at a path or name an earlier incarnation used, so a late write lands on the dead incarnation's own instance.

Each closure below was checked at `56820b0dbb4f6531c70298a3f34949bc4c93cc82` on 2026-12-21, on Linux. The tests passed
there, and each named mutation made its test fail. Test names are in the module given.

| Part | State | Test | Mutation that makes it fail |
|---|---|---|---|
| Slot reuse, a dead add's junk removal | closed by #330 | `desc_filter_route_a_dead_adds_junk_removal_cannot_reach_the_successors_slot` (`workspace_manager::tests::incarnations_and_scrub_helpers`) | every incarnation renders one tag |
| Slot reuse, a dead filter's late helper | closed by #330 | `desc_helper_route_a_dead_filters_late_helper_cannot_reach_the_successors_slot` (same module) | the same |
| `FUC-D5-GITINDEXFILE`, an inherited `GIT_INDEX_FILE` | fixed by #345 | `the_managers_slot_add_and_reads_shed_the_work_tree_context_and_its_base_keeps_it` (`workspace_manager::tests`) | a slot's Git child keeps `GIT_INDEX_FILE` |
| R-UR, an instance created after the last sweep | accounted for, `FUC-D5-ACCOUNT` closed in `b8d14931` | `a_late_instance_added_after_the_sweeps_scan_is_accounted_resumably_open_in_its_slots_row` (`engine::topology::ledger::tests::late_instances`) | the ledger ignores late instances |
| R-G2, maintenance started by a legacy run | fixed by #331 | `every_git_child_of_this_module_runs_with_automatic_maintenance_off` (`workspace::tests::replacements_and_census`) | a legacy Git child starts maintenance |
| R-GU, a prune no engine process starts | accepted by the owner (RULING X-1, 2026-10-15) | recorded in `PR329-AN-EXTERNAL-PRUNE-DELETES-AN-ENGINE-WORKTREES-REGISTRATION` | |

The full record as it stood before this change, with the remedies that failed and why, is at
`56820b0d:findings/P1_correctness_202610020436_a-resume-rebinds-a-slot-its-dead-coordinators-git-child-still-writes.md`.

## What the change that takes this up should do

Nothing in this file. Close the record named above, or have the owner accept it, and delete this file in the same
change.
