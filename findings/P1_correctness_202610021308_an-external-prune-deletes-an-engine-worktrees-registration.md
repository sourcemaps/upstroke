---
id: PR329-AN-EXTERNAL-PRUNE-DELETES-AN-ENGINE-WORKTREES-REGISTRATION
severity: P1
disposition: accepted-risk
category: correctness
pr: 329
reviewed_sha: 85f5b09b5fbb2436acd092fa77388d1bea750aef
location: src/workspace_manager/worktree_ops.rs:66
provenance: pre_existing
first_bad: predates PR11: Git's prune decides on an entry before its `locked` exists and deletes it later without looking again, on 2.43.0, 2.50.1 and 2.55.0, so every engine `git worktree add` has both faces; executed at master 5c222ff2's add argv by PR #329's design rounds 7 to 9; prior IDs FUB-D6-PRUNE (face 1) and FUB-D7-R13 (face 2), from PR #329's design reviews 6 and 7, face 2's boundary corrected by FUB-D8-DURINGADD (review 8), and the host-agent subset PR11-HOST-AGENT-PRUNE-RACES-AN-ENGINE-ADD
guard: accepted by the owner's RULING X-1 of 2026-10-15, verbatim and whole, as an explicit ruling on its scope per face and per starter, with closures 1 (with C1-4), 2 (O2(a), RULING P-1) and 3 (Choice A) implemented and validated in #333, F's merging change, where it takes effect (the acceptance below), closure 1's integration correction for a worktrees store linked into another repository, its reads and its removal (2cec7594), included, by the dated precisions of 2026-10-27 and 2026-10-28; G6's report cites it and states where it narrows Q1, Q2, Q4 and Q6; re-triaged at each tech-debt sweep (MAINTAINING.md)
---

## Failure sequence

**Git's mechanism.** `git worktree prune` decides on each entry of `<common git dir>/worktrees/` and then deletes
it, with nothing in between that reads the entry again (`prune_worktrees`, `builtin/worktree.c` 2.43.0 `:215-216`,
2.50.1 and 2.55.0 `:229-230`). An entry with neither `locked` nor `gitdir` is pruned whatever the expiry
(`should_prune_worktree`, `worktree.c` 2.43.0 `:735`, 2.50.1 `:930`, 2.55.0 `:959`). `git worktree add` creates its
entry and writes that entry's `locked` in two steps (2.43.0 `:458` and `:483`, 2.50.1 `:473` and `:498`, 2.55.0 `:507`
and `:532`). A prune that decides between the two deletes the entry at a later moment of its own. The deletion removes
the entry's names one at a time, in the filesystem's directory order, and then the directory (`dir.c`
`remove_dir_recurse`). Git's line citations are PR #329's record §6.2 and `~/orch-pr11/logs/pr11_fub_design9/git-src/citations-d9.txt`.

**Who starts the prune: never an engine process once #329, #330 and #331 land.**
- #329 deletes the engine's explicit prunes (its record §3.5).
- #330's and #331's Git builders turn off the automatic maintenance of the engine's own commands.

The starters left:
- **A host-runner agent's Git** in its task worktree: `git worktree prune`, `git gc`, or the automatic maintenance
  its own commits run. `PR11-HOST-AGENT-PRUNE-RACES-AN-ENGINE-ADD` (P2, guarded by PR12) is this subset; its
  reconciliation says what it keeps.
- **The user's or an IDE's Git** in any checkout of the repository: an explicit `git worktree prune` or `git gc`.
  PR #329's record calls this R3′, #330's R-GU and #331's R-D9.
- **Git's automatic maintenance** after a `git commit`, `git fetch` or `git merge` in any checkout. It reaches the
  prune two ways:
  - through gc, when gc is due, on every version;
  - on 2.55.0, through the default geometric strategy's `worktree-prune` task. That task runs whenever one entry looks
    prunable (`builtin/gc.c` 2.55.0 `:391-427`, `:1916`, `:1974`), and an add in its window is such an entry.
- **Git's scheduled maintenance:** the system scheduler's `git maintenance run --schedule=<f>` for each registered
  repository, when its task set includes `gc` or `worktree-prune` (PR #329's record §8.6). No `*.auto` setting stops it.
- **A prune already running,** which read its configuration before any requirement was set or checked.

**Face 1: the deletion fails the add, after Git took its destination over.**

    an engine add creates its entry -> a prune decides on it and is held before deleting
    -> the add writes `locked` and takes its destination over
    -> the prune deletes the entry before the add's last write into it
    -> the add fails writing `gitdir`, `commondir` or `HEAD`, or its checkout's index
    -> Git's junk removal removes the destination: the same end state as a checkout that cannot be made
    -> PR #329 (round 8) refuses that state at once as `RegistryRefused`, a resumable end, never Git state:
       - in an attempt (dispatch's slot add, or the judge's snapshot add), the coordinator's fail path cancels the
         other pipelines and ends the command; the interrupted work runs again on resume, paid again
       - in a verification's snapshot add, `run::verified` does not map it (`src/engine/topology/run.rs:289`),
         so the command ends and the candidate re-verifies under a new sequence; no deferral is spent
       - at integration's staging add (`src/engine/topology/integrate.rs:586`), a coordinator-side resumable end
    -> the same refusal answers a genuine checkout failure there, which no observation tells apart: that cost is
       `PR329-A-GENUINE-CHECKOUT-FAILURE-AFTER-THE-TAKEOVER-REFUSES` (P2)
    -> had #329 returned it as Git state (round 6's answer, option (i) in its record §7.3), a verification would have
       spent a deferral or parked a valid candidate (`src/engine/topology/run.rs:279`, then the frozen
       `src/engine/topology/integrate.rs:871`)

**Face 2: the add returns Ok, and its registration is deleted, wholly or in part, at any time from the prune's
decision onward** (PR #329's R13, its boundary corrected by its record §8.3). That includes a deletion during the add's
tail, before the add returns: after the checkout Git clears its junk flag, unlinks `locked` (a missing file is not an
error), runs `post-checkout` and returns, and nothing on that path reads the entry again.

    the prune decides in the add's window and is held past the add's last write into the entry
    -> the add returns Ok, so no veto runs; the engine uses the checkout: an agent's slot, a judgement's snapshot,
       a verification's staging checkout
    -> the prune deletes the entry, before or after the add returned; when it was the store's last, Git removes the
       store too (`delete_worktrees_dir_if_empty`)
    -> with `HEAD`, `commondir` or the whole entry gone, every Git command in that checkout exits 128, "not a git
       repository"; with only `index` gone, commands succeed and misread the checkout (`git status` reports a clean
       checkout as changed)
    -> (a verification's staging diff) `candidate_diff` (`src/workspace_manager.rs:4793`) returns Git state;
       `src/engine/topology/run.rs:279` maps it to `Verified::Unavailable`; the frozen
       `src/engine/topology/integrate.rs:871` appends `merge_verification_unavailable`, spending a deferral or
       parking a valid candidate
    -> (a verification's gate or review) a gate such as `git rev-parse --verify HEAD` exits 128 in the snapshot;
       `src/engine/topology/attempt.rs:993` builds `GateFailed` inside an `Ok(Judgement)`, `run.rs:258` returns
       `Verified::Judged`, and the frozen `src/engine/topology/integrate.rs:794` appends `MergeRejected` for a valid
       candidate; a review pass's failure (`attempt.rs:1087`) reaches the same judgement
    -> (an attempt's gate or review) the same verdict settles a spent attempt (`src/engine/topology/run.rs:950`)
    -> (an attempt's own slot) the engine's capture in the slot fails, and the command ends resumably.
       The slot's next verification, a resume's recovery or a live run's, answers `NotRegistered`
       (`src/workspace_manager.rs:2769`) or, when the deletion lands after the store was listed, `Missing` (`:2783`).
       `dispatch::verify_or_recreate` then removes and recreates the slot (`src/engine/topology/dispatch.rs:251`),
       deleting the unpinned edits it held
    -> (a retained generation's retry) `settle::retry` verifies the slot with `HoldsTree`
       (`src/engine/topology/settle.rs:285-289`) and answers `NotRegistered`, `Missing` or `TreeMismatch`; the
       generation is closed `WorktreeMissing` (`:297-300`), and the run appends `GenerationClosed` and scrubs the slot
       (`src/engine/topology/run.rs:1459-1466`)
    -> (the store gone) the removal scan refuses a populated target when no store exists
       (`src/workspace_manager.rs:5144-5164`), on every attempt, so the frozen finalization's `scrub_slots`
       (`src/engine/topology/finalize.rs:251`) refuses on every resume and does not converge
    -> (a legacy run in a mixed repository, #331's R-D9) the snapshot's verification fails as Git state, or a gate or
       a review fails and is judged, and the legacy coordinator discards paid output (#331's record §3.4)

## Evidence

**Executed at the Git level, Linux, on upstream 2.43.0, 2.50.1 and 2.55.0.** The logs are under
`~/orch-pr11/logs/pr11_fub_design7/` (`d7/`), `~/orch-pr11/logs/pr11_fub_design8/` (`d8/`) and
`~/orch-pr11/logs/pr11_fub_design9/` (`d9/`); PR #329's record §6.2, §7 and §8 cite them.

Face 1:
- **Interleaved with a pause shim**, the prune held between decision and deletion (`d8/witness/MATRIX.txt`,
  `FIGURES.txt`, three rounds per version):
  - the pruners: `git worktree prune` at four post-takeover points, `git gc`, and `git maintenance run --auto` on
    2.55.0;
  - round 8's access refused every one at once;
  - option (i) returned every one as Git state.
- **Unpaused,** 2,000 adds against four `git worktree prune` loops (`d8/witness/stress-*-r8.json`). Round 8 refused
  15, 5 and 4 adds and returned Git for none; option (i) returned 16, 7 and 7 as Git.

Face 2 after the return (`d8/witness/r13.txt`, `r13-summary.txt`):
- **42 of 42 runs** across the three versions, with `git worktree prune`, `git gc` and (2.55.0) maintenance as
  pruners, and with the store kept and the store emptied. In every run:
  - the access returned Ok and the registration was then deleted;
  - the gate command, the staging diff's argv, `git status` and `git add -A` in the checkout each exited 128;
  - the slot was no longer listed;
  - `git worktree repair` exited 1 and re-registered nothing;
  - `git worktree add` over the checkout exited 128, "already exists";
  - the edits stayed in the checkout.
- **Where the entry was the store's last** (21 runs), the store was gone and the slot populated, which is the removal
  scan's refusing shape.
- **Unpaused,** face 2 was not observed in 18,000 adds (`d8/witness/stress-*.json`,
  `ok_but_registration_gone_later` 0). It needs the pruner held between decision and deletion for the add's whole tail,
  which only scheduling provides.

Face 2 before the return (PR #329's record §8.3):
- **Design review round 8's concurrency lens** executed the prune's decision before `locked` and its deletion before
  the add unlinked `locked`: the add exited 0 and `git status` exited 128 on all three versions
  (`d9/witness/reviewer-d8/pr329-d8-prune-before-return-9o_2jeby.results.json`, hash-checked).
- **Re-executed with Git's own extension point** (`d9/witness/duringadd.jsonl`, 18 of 18): the add's `post-checkout`
  hook ran Git's own `git worktree prune`, which deleted the add's entry; the add exited 0 (trace2), after the prune's
  exit; `git status` and the gate exited 128.

Partial deletion (PR #329's record §8.4; `d9/witness/partial.jsonl`, 9 runs per name): with `HEAD`, `commondir` or
the checkout's `.git` gone, every command exits 128; with `index` gone, every command exits 0 and `git status` prints
`D  tracked` and `?? tracked` for a clean checkout; with `gitdir`, `logs`, `ORIG_HEAD` or `refs` gone, nothing
changes. On this box's ext4 a prune's pass unlinks `HEAD` first among those names. Under `core.splitIndex=true`
(`d9/witness/splitindex.jsonl`, 9 runs): with the entry's `sharedindex.<sha>` gone, `git status` and
`git ls-files --stage` exit 128 while the other four names remain, and that random name came before `HEAD` in 4 of 9
entries. #331's design review round 3 executed a removed `index` written again by `git read-tree HEAD`
(`~/orch-pr11/reviews/331-d3-witnesses/`).

**Reasoned from the code at `5c222ff2`:** the engine consequences above. Design review rounds 7 and 8's three lenses
traced them independently (`~/orch-pr11/reviews/review-329-d7-*-85f5b09b.review.md`,
`review-329-d8-*-f7a9256c.review.md`); the retained retry's close and scrub was found in PR #329's design round 9.

## Grading

**P1.** All three lenses of PR #329's design review round 7 graded face 2 P1, "independently of the host-agent filing's
P2 label" (`~/orch-pr11/reviews/review-329-d7-triage.md`, FUB-D7-R13), and round 8's lenses kept it. Its consequences
are durable and wrong for valid work:
- a valid candidate rejected (`MergeRejected`), deferred or parked;
- an attempt spent;
- unpinned edits deleted by recovery, and a retained generation closed and scrubbed;
- a finalization that never converges.

For a legacy run in a mixed repository it is the discard of paid output, which is MAINTAINING's serious-P1 criterion.

**Face 1** is, under PR #329 round 8, a resumable end of the command: the coordinator's pipeline-error consequence,
nothing durable. It is filed here because its cause is the same, and its closure is the same. Rate does not lower the
grade, as for the legacy race: both faces need a prune whose decision falls inside a window of a few calls, which is
rare, but the starters run in ordinary use, and on 2.55.0 every commit in any checkout can start one.

**G6.** The class applies to G6 through:
- **Q6 and R17**, the parallel checkouts' shared registry: a concurrent prune turns a valid candidate's verification
  into a durable negative outcome;
- **Q1**, recovery's reclaim before reuse;
- **ST-18**, terminal finalization's convergence;
- **INV-22**, accounting of Git's administrative residue with its worktree.

**It blocks G6** until closures are implemented and validated for each applicable consequence, or the owner rules
explicitly on its scope, per face and per starter. Filing is no waiver, and no single closure clears the class
(PR #329's record §8.9).

## Reconciliation

- **`PR11-HOST-AGENT-PRUNE-RACES-AN-ENGINE-ADD`** (P2, PR12) keeps the host agent's access to the shared registry and
  its remedies. Only isolating the agent's Git view (the container runner's, or an equivalent) removes that starter;
  refusing `max_parallel > 1` with the host runner does not, because two width-one runs in two linked checkouts overlap
  (PR #329's record §8.7). This file carries both prune faces for every starter, the agent included, at P1, with its
  G6 disposition.
- **#330 (follow-up C)** and **#331 (follow-up D)** refer to this file for R-GU and R-D9 and file no duplicate.
  - #330 gives the class's analysis from DESC's side.
  - #331 gives the legacy face: in a legacy-only repository it is outside G6; in a mixed one it applies and blocks G6
    as part of this class. D's C-SIDE, evaluated and not adopted there, is closure 1's legacy form.

## What the change that takes this up should do

PR #329 proposes none of these. Its rounds 8 and 9 add no machinery. Each candidate is scoped exactly, with the frozen
status of every file it touches (the PR11 record's R-D). PR #329's record §8.4 to §8.6 and §8.11 give the full text.

1. **Re-check the registration before any durable negative outcome (closure 1). A partial mitigation, not a
   closure** (PR #329's record §8.4, after the PR11 orchestrator's addendum of 2026-10-02T15:20Z).
   - **The check,** read after the failure, before the outcome, from files only: the checkout's `.git` names an entry
     in this repository's store; that entry holds `gitdir`, `commondir`, `HEAD` and `index`, regular files, the first
     three non-empty; `commondir` resolves to the common git dir; `gitdir` names the checkout's `.git`, compared as the
     same file. Not whole: a resumable `RegistryRefused`.
   - **What it catches.** A prune's pass only removes names, and `HEAD` and `commondir` cannot be written again from
     the checkout, since every command there exits 128 without them; nothing writes `gitdir` from it. So every deletion
     that leaves a checked name missing at the check is caught, a complete one included.
   - **R-REWRITE, a residual (P1 where it occurs).** A removed `index` is written again by an index-writing Git command
     in the checkout before the check, and the check then passes a failure the deletion caused. Executed by #331's
     design review round 3 (`git read-tree HEAD` after a gate failed; the four files then whole). No read after the
     fact tells a rewritten file from one never removed.
   - **R-OUTSIDE, a residual (P1 where it occurs).** The checkout needs a file the check does not read: a split
     index's `sharedindex.<sha>` (executed, `d9/witness/splitindex.jsonl`, 9 of 9: `git status` exits 128 while the
     four names remain; on this box's ext4 it came before `HEAD` in 4 of 9 entries), or `config.worktree` and
     `info/sparse-checkout` where the add copied them (reasoned). A Git read of the index in the check
     (`git ls-files --stage`) would cover the split index, at the cost of a Git child and an instrument row.
   - **Both need the owner's ruling to name them;** they keep the class open whatever else is chosen.
   - **Where.**
     - Git errors from the manager's commands in a slot, `WorkspaceManager::candidate_diff` among them
       (`src/workspace_manager.rs:4793`);
     - judgement verdicts, gates and reviews alike, in `Judge::judge` before the snapshot is released
       (`src/engine/topology/attempt.rs:990-1025`, `:1087-1119`), which covers verifications (`run.rs:258`) and
       attempts (`run.rs:950`);
     - an attempt's settlement of a failure assessed in its own slot (`attempt.rs:963`).

     **None is frozen.** The frozen `src/engine/topology/integrate.rs`, `recover.rs` and `finalize.rs` receive a
     refusal through paths that already pass resumable errors on. Private readers, as D's C-SIDE uses, need no
     effect-governance row.
   - **What it mitigates.** Face 2's false verdicts: deferral or park, `MergeRejected`, an attempt spent, wherever a
     checked name is missing at the check.
2. **Preserve a populated slot at the destructive boundary itself (closure 2).**
   - **Where:** immediately before `dispatch::verify_or_recreate` removes the slot
     (`src/engine/topology/dispatch.rs:251`), and before a retained generation's retry closes it and scrubs the slot
     (`src/engine/topology/settle.rs:297-300`, `run.rs:1459-1466`).
   - **When:** the verification answered `NotRegistered`, `Missing` or, under `HoldsTree`, `TreeMismatch`, the three a
     registration loss produces; closure 1's check does not find the registration whole, so a genuine mismatch keeps
     master's behaviour; and the slot's directory holds anything.
   - **What:** nothing is removed. A resumable refusal names the slot and keeps it for the operator, and a retained
     generation is not closed. Git cannot re-register the checkout: `git worktree repair` refuses and
     `git worktree add` refuses the populated directory (executed, `d8/witness/r13-summary.txt`).
   - **Scope.** `dispatch.rs`, `settle.rs`, `run.rs` and `src/workspace_manager.rs`, none frozen. The frozen test
     `a_resume_over_a_torn_open_generation_recreates_its_worktree` stands: the verification's own repair removes that
     checkout, whose `commondir` is empty, before the boundary.
   - **With #330's U,** a fresh-process resume recreates every open generation's slot and reclaims the earlier one, so
     across a resume the first boundary's loss is U's by design; within a live run, and for the retained retry, this
     closure applies.
3. **Let a store-gone reclaim converge (closure 3).**
   - **The rule.** The removal scan's store-absent branch (`src/workspace_manager.rs:5144-5164`, not frozen) would bind
     nothing for a contained target whose `.git` file names an entry in this repository's own absent store, which is
     face 2's exact shape. `remove_bound` then removes it, as it does when the store exists.
   - **What it changes.** The pinned refusal `a_missing_stored_worktree_directory_refuses_before_checkout_deletion`
     (`src/workspace_manager/tests.rs:6952`, not frozen).
   - **What it needs first.** Closure 2, so that no populated slot a recovery should keep is removed.
   - **What it leaves alone.** `finalize.rs` (frozen) is unchanged. It adds no prune, and binds removal to the
     instance's own entry.
4. **Environmental requirements (closure 4).** It reduces the automatic starters, excludes none, and stops no
   explicit prune.
   - **Command-triggered automatic maintenance:** `maintenance.auto=false`, `gc.auto=0`, and
     `maintenance.worktree-prune.auto=0` on 2.50.1 and later (`builtin/gc.c` 2.50.1 `:359-361`, 2.55.0 `:399-401`;
     `d8/git-src/prune-config-lines.txt`), each only where it is the effective value for the command that starts
     maintenance.
   - **Effective configuration is per checkout and per process:** a checkout's `config.worktree` overrides the shared
     configuration, and `-c` or `GIT_CONFIG_*` overrides both. Executed by design review round 8 on 2.55.0: a sibling's
     `config.worktree` re-enabled maintenance, and an ordinary commit there pruned the add's entry. A preflight cannot
     see a later checkout's or a process's own.
   - **Scheduled maintenance** reads no `*.auto` condition (`--auto` and `--schedule` are exclusive). It prunes when
     its task set includes `gc` or `worktree-prune`: on 2.43.0 and 2.50.1 a `maintenance.gc.schedule` is enough; on
     2.55.0 the `geometric` or `gc` strategy, or a task enabled and scheduled. `maintenance.<task>.enabled=false`
     drops the task, where effective. `git maintenance start`'s default strategy, `incremental`, schedules neither.
   - **A prune already running** keeps the configuration it read and deletes (executed by design review round 8).
     `git maintenance run` holds `objects/maintenance.lock` and `git gc` writes `gc.pid`; an explicit
     `git worktree prune` holds neither.
   - **`gc.worktreePruneExpire=never`** stops nothing here: the no-`gitdir` rule ignores the expiry.
   - **How it would be applied:** documentation, and at most a preflight in the non-frozen topology preflight. Writing
     the user's repository configuration is not the engine's (Q6's untouched user checkout).
5. **The owner's ruling on scope (closure 5),** per face and per starter, reflected in `DESIGN.md` and the G6
   assessment. It repairs nothing.

**The recommendation** (PR #329's record §8.11): closures 1, 2 and 3 in one new follow-up before G6, **closure 1 as a
partial mitigation,** closure 4 as documentation, and an owner ruling that a prune no engine process starts may stop a
run resumably or leave a kept slot for the operator (G6's claims for it are safety, not liveness), and that closure 1's
residuals, R-REWRITE and R-OUTSIDE, are accepted by name. No combination of closures clears the class. The alternatives,
and what each leaves open, are in that section: adding a Git read to closure 1 covers the split index at an instrument's
cost; closures 1 and 3 alone also leave recovery's and a retained retry's removal of a populated slot; closure 5 alone
leaves every durable consequence.

**What does not close it:**
- **A retry rule, or any access.** No access can see a deletion that lands after the add's own writes, before or after
  the add returns.
- **`git worktree lock` after the add.** The prune decided before the lock existed.
- **`gc.worktreePruneExpire=never`.**
- **Turning off the engine's own maintenance** (#330, #331): that removes only the engine starters.
- **Refusing width above one with the host runner:** two width-one runs in two checkouts still overlap.
- **A check of the two pointers alone** (round 8's closure 1): a partly deleted entry passes it.
- **Any check of names after the failure, alone:** a removed `index` written again, or a removed file the check does
  not read, passes it (closure 1's residuals).
- **PR #329's round-7 registry-free checkout probe.** It is withdrawn: two executed P1s, FUB-D7-SPLITINDEX and
  FUB-D7-CONFIG.

## At #329's implementation (2026-10-03)

**Face 1's narrowing is in force.** A deletion that fails an engine add after Git took its destination over now refuses
at once, resumably, and never returns as Git state. The suite reproduces the end state with a required filter that fails
the first checkout (`a_failure_after_the_takeover_is_refused_not_returned_and_not_attempted_again`). A deletion before
the takeover is attempted past (`an_add_whose_own_entry_cannot_be_made_once_succeeds_on_a_later_attempt`).

**For follow-up C's R-P.** Every explicit engine `git worktree prune` stays deleted, removal is bound to the instance's
own registration, and there is no global-prune fallback (`no_production_argv_of_the_manager_names_prune`,
`no_removal_prunes_another_processs_registration_and_the_store_goes_only_when_empty`).

**Face 2 is unchanged.** It is open, implements none of the closures above, and blocks G6 as this file says.

**Where the closures' code now is.** The line citations above are `8df42436`'s. #329 changed the removal scan's
store-absent branch that closure 3 would extend: it now also binds nothing for an empty directory at the target, the
destination an add makes before Git runs (`revalidate_removal_proving`, `src/workspace_manager.rs:5548`). A target
whose `.git` file names an entry in the absent store still refuses, as before.

## Design review round 9's findings against these closures (2026-10-02)

Recorded here so that the change that takes this up meets them. PR #329's ledger carries each as deferred to this file.
The source is the round's triage, `~/orch-pr11/reviews/review-329-d9-triage.md`, and the owner's decision appendix, §6.
- **FUB-D9-POLICY (P1):** closure 1 misses the verification's review-input policy. After a complete deletion the
  policy's `Workspace::open` fails its `rev-parse`, and the verification is `Unavailable` before any placement of the
  check is reached.
- **FUB-D9-HEADRECREATE (P1):** a ref transaction already prepared recreates a deleted `HEAD`. Executed on 2.43, 2.50
  and 2.55. The four-file check then passes the gate's failure, so R-REWRITE is not limited to `index`.
- **FUB-D9-RESUMESCRUB (P1):** closure 2's kept slot does not survive the next resume. Frozen recovery closes a
  retained generation and reclaims it before it recreates open ones (`src/engine/topology/recover.rs:1019-1021`).
- **FUB-D9-INFLIGHTSCRUB (P1):** closure 2 misses interrupted-attempt recovery. The resume settles the attempt
  interrupted, closes its generation and scrubs the checkout with its unpinned edits (`recover.rs:1461`).
- **FUB-D9-TASKSEL (P2; P3 in the design lens):** `maintenance.<task>.enabled=false` does not stop an explicit
  `git maintenance run --task=…`. Closure 4 is to be qualified.

The triage reads them together: closures 1 to 3 are partial even combined, and a complete technical closure of face 2
needs a change to G6-frozen recovery, or the owner's ruling on scope.

## The false-success face (FUF-R1-1), the misread faces (F round 2's E5 and E8), and a qualification (FUF-R1-6) (2026-10-05)

Recorded at PR #329's next necessary touch, its B9 round (its record's §9.26.7), as the PR11 orchestrator's triage of
F's design review round 1 directs (`~/orch-pr11/reviews/review-fuf-r1-triage.md`, with its dated correction of
2026-10-04T23:08:15Z). This section adds faces of the class and one qualification. It changes no field above: the
severity, the provenance, the reviewed SHA and the guard stand, no face here is graded apart from the file, and no
closure is implemented. Git-level execution and reasoned engine consequences are kept apart below.

**The false-success face: a deleted staging `index` turns a conflict into a published success (FUF-R1-1).**
- **Executed at the Git level** by both lenses of F's design review round 1, 3 of 3 on Git 2.43.0 and 2.55.0 in each
  (`~/orch-pr11/reviews/review-fuf-r1-regular-05306b18.review.md` F1, `review-fuf-r1-regression-05306b18.review.md` 1):
  the base holds one tracked file, the candidate modifies it, and the integration head deletes it, leaving an empty
  tree; cherry-picking the candidate conflicts (modify/delete); with the staging registration's `index` deleted before
  classification, the classification answers `Empty` where the control answers `Conflict`, and the review-input policy
  returns `Ok(None)`, the index still absent.
- **Reasoned from the code at follow-up C's `66e8a393`, not executed:** `integrate_stale`
  (`src/engine/topology/integrate.rs:605` there) classifies every pick error, so a refusal there is swallowed, and the
  `Empty` answer starts `AlreadyPresent` verification against the unchanged head (`:638`); with passing gates and
  reviews, the integration publishes a success without the candidate applied.
- **At B, by exact source comparison** (the orchestrator's `~/orch-pr11/logs/orch-verify/fuf-r1-1-source/comparison.txt`,
  read-only `git show`, brace-matched extraction): `proposal_state_pausing` is byte-identical at B `17bd5652`
  (`src/workspace_manager.rs:4668-4732`) and C (`:5280-5344`), and absent at master `5c222ff2`; `integrate_stale` is
  byte-identical at B and C (`src/engine/topology/integrate.rs:584-681`) and differs at master (`:576-669`; B's H1
  changes this file). The path the reviewers cited at C is present, unchanged, at B. The comparison makes no claim that
  B introduced it, and does not establish whether master's own path has the same consequence.

**The misread faces: a deleted `index` answered without a failure (F round 2's E5 and E8).**
- **Executed at the Git level** by F's design round 2, 3 of 3 on Git 2.43.0 and 2.55.0 each, in scratch repositories
  that model the manager's reads (`~/orch-pr11/logs/pr11_fuf_design2/experiments/e5_summary.txt`, `e8_summary.txt`,
  hashes in that directory's parent's `SHA256SUMS`). With the slot's `index` deleted (E5): `write-tree` writes the empty
  tree; the promotion's path read reports the base's paths deleted and loses the additions (`M a.txt, A c.txt` becomes
  `D a.txt, D dir/b.txt`); the unresolved-conflict read reports none where the control reports `U a.txt`; the
  resolved-conflict read reports none; a tracked `.upstroke-resolved` reads as the worker's manifest; and a repair's
  materialization observation swaps `Empty` and `Clean` and reads a conflict as no unmerged entry. The review-input
  policy (E8) answers `Ok(None)` where the control answers `Ok(Some(unstaged))`; with only `gitdir` deleted it answers
  as the control does.
- **Reasoned from the code at C, not executed** (F's design, `~/orch-pr11/owner-package/F-DESIGN-PROPOSAL-c0b83c13.md`
  §3.8, its audit of every read an outcome rests on): an attempt judged on a capture whose tree is empty, and, with
  gates and reviews passing, a promotion of a candidate that deletes every file the base holds; an unresolved conflict
  staged as content; a declared deletion not applied; a repository's tracked file read as the worker's manifest and
  deleted by the candidate; a lease region recorded wrong; a judgement where a `review_input_failure` was due; a
  repair's materialization recorded as the wrong kind.
- **At master and B:** that audit's own byte comparison finds `unresolved_conflicts`, `resolved_conflicts`,
  `manifest_name`, `staged_against_head` and `unmerged_records` identical at master, B and C, `repair_materialize`
  identical at B and C, and `proposal_state_pausing` and `changed_paths_pausing` absent at master; it draws no claim
  about master's behaviour, and neither does this section.

**What the faces mean for this file.** Each starts from a deletion of a checkout's `index` alone, a slot's or the
integration's staging checkout's: the partial state this file's evidence already names (with `index` gone, commands
succeed and misread the checkout). Closure 1, as written above, reads after a failure, and these reads do not fail,
so it does not catch them (reasoned). F's design proposes, for them, a refusal on the classification path, an answer
arm on these reads, checks at the two review-input policy reads and a check before `write-tree` (its §3.2, §3.3, §3.6
and §3.8), conditional and not adopted. The guard above stands, and these faces are part of the class it blocks G6
for.

**A qualification of closure 2's text (FUF-R1-6, executed).** "Git cannot re-register the checkout: `git worktree
repair` refuses" holds for the deletion of the whole entry that `d8/witness/r13-summary.txt` executed. After a deletion
of `gitdir` alone, `git worktree repair <checkout>` exits 0 and restores `gitdir` on Git 2.43.0 and 2.55.0 (F's
design review round 1, the regular lens's F5). PR #329's record carries the same correction, dated, at its §8.5.

## At #331's implementation (2026-10-03): the legacy face

Recorded here, and not in a file of its own, because this file is the class's (its "Reconciliation"). Follow-up D's
implementation is on PR #331's branch, a draft; its texts were **adopted on 2026-10-11 with decision O8, as an agent
decision by `pr11_decide_d` under the owner's delegation of 2026-10-11 (babysit's `0194a1e4…`)**, and nothing below
is in force until that pull request merges after this one.

- **Face 1, legacy: its discard is closed by D, once merged.** After a failed snapshot add, D's veto
  (`legacy_add_veto`) attempts again only over an empty destination it can remove; a destination gone — the end state a
  prune after the takeover leaves, with Git's junk removal done — answers `Undecidable`, the access refuses at once, and
  the coordinator keeps and pins the captured candidate. The suite reproduces that end state with a checkout no add can
  make (`a_snapshot_whose_checkout_cannot_be_made_refuses_after_one_attempt_and_leaves_nothing`) and calls the veto on
  each shape (`the_snapshot_add_veto_attempts_again_only_over_an_empty_destination_it_can_remove`); a mutation that
  answers `Return` turns both red. The resumable end — each resume pays one more worker attempt and keeps one more pin
  — stays face 1's here.
- **Face 2, legacy: open, and unchanged by D** (D's R-D9; FUD-D2-RD9 and FUD-D3-DURINGADD in #331's ledger). A deletion
  that leaves the add successful — before the add returns, before the snapshot's verification, or while a gate or a
  review runs — is returned as Git state or judged, and the legacy coordinator discards the paid output. D implements
  no C-SIDE, so these successful-add discards stay stated in D's record and filed here; RULING X-1's item 7, in its
  branch without C-SIDE, accepts them by name (the acceptance below, 2026-10-15). In a mixed repository they apply to
  G6, accepted as that item says.
- **C-SIDE, isolated with O1** (the PR11 decision appendix's O8 option (ii)), not implemented. Its open findings, for
  the change that takes it up:
  - **FUD-D3-CSIDEPROOF** (P1 in the concurrency and regression lenses, P2 in design; executed): C-SIDE is a partial
    mitigation; its residuals R-REWRITE and R-OUTSIDE are P1 where they occur (D's record §4.3).
  - **FUD-D4-HEADRECREATE** (P1; executed at the Git level on Git 2.43.0, 2.50.1 and 2.55.0 by #331's design review
    round 4, concurrency and regression lenses): a ref transaction already prepared when the prune removes `HEAD`
    writes it again, so the four-name check passes a failure the deletion caused. R-REWRITE includes `HEAD`; it is the
    legacy form of FUB-D9-HEADRECREATE above.
  - **FUD-D4-LATERDEP**, C-SIDE's form (P1 in concurrency, P2 in regression and design; executed on the three Gits): a
    list of the registration's files recorded after the verification does not cover a dependency created later — the
    new `sharedindex.<hash>` a gate's `git update-index --split-index` writes — nor one gone before the list was taken.
    D's record now narrows that alternative's claim to the dependencies recorded when the list is taken.
  - **FUD-D4-ENV**'s regression-lens consequence: under an inherited `GIT_INDEX_FILE` a healthy snapshot has no `index`
    of its own, so C-SIDE would false-refuse a genuine gate failure. That finding is filed on its own.

## Accepted by the owner's RULING X-1 (2026-10-15), with closures 1 to 3 in #333

**The disposition is `accepted-risk`, by the owner's ruling, from this change.** On 2026-10-15 the owner adopted RULING
X-1 verbatim and as a whole, as the explicit ruling on this finding's scope per face and per starter that its guard
asked for, together with the package of the external-prune follow-up (F) that implements closures 1 to 3. The owner's
words were "adopt all three recommended packages", answering the request to adopt the three linked recommended
packages, F's among them, with their stated material consequences (the owner's adoption record, recorded
2026-10-15T22:09:21Z). The ruling is residual-risk acceptance, not a repair. It takes effect in F's merging change,
#333, which brings closures 1 to 3 implemented and validated. Its text, whole and with no word changed:

> The owner rules on `PR329-AN-EXTERNAL-PRUNE-DELETES-AN-ENGINE-WORKTREES-REGISTRATION` as follows. A prune that no
> engine process starts, during a run, may end the command resumably or leave a kept slot for the operator: G6's claims
> for it are safety, not liveness. With closures 1 (with C1-4), 2 (with O2's choice) and 3 implemented and validated,
> these consequences stay, are accepted by name, and are not fixes:
>
> **Face 1 — the deletion fails the add (any starter).** The command ends resumably at once, with nothing durable
> appended (B §7.3). Accepted: the liveness cost.
>
> **Face 2 — the add returns Ok and its registration is deleted, wholly or in part, from the prune's decision onward
> (B §8.3).** Accepted where they occur:
> 1. **R-REWRITE-index:** a removed `index` written again by an index-writing Git command in the checkout before the
>    check (executed by #331's review round 3).
> 2. **R-REWRITE-HEAD:** a removed `HEAD` restored by a ref transaction prepared before the deletion (executed, CR-3).
> 3. **R-OUTSIDE:** a file the checkout needs that the check does not read — a split index's `sharedindex.<sha>`
>    (executed), or `config.worktree` or `info/sparse-checkout` where the add copied them (reasoned).
> 4. **Unchecked later dependencies:** a file the checkout comes to depend on after any recorded inventory, such as a new
>    `sharedindex.*` a gate's `update-index --split-index` creates (executed, FUD-D4-LATERDEP); D's optional
>    once-recorded list is one more partial mitigation, not coverage "whatever the configuration" (CR-9).
> 5. **The verification's review-input policy read**, unless C1-4 is implemented.
> 6. **Preservation across a resume**, as O2 decides: under O2(a), run-end closure and terminal finalization still remove
>    a kept slot; under O2(b), recovery removes it (ACCEPTANCE P-B).
> 7. **A legacy run in a mixed repository (#331's R-D9):** without C-SIDE, every successful-add discard of paid output —
>    a deletion before the add returns, before the verification, or while a gate or review runs; the budget discard after
>    an in-session retry (`src/engine/coordinator.rs:460`); the settlement or question write's failure (`:708`, `:719`);
>    with C-SIDE, items 1 to 4 at those discards (D §4.3; the restore lens's table).
> 8. **Kept slots and refusals cost liveness:** each resume stops until the operator acts, and Git cannot register a
>    pruned checkout again.
> 9. **Windows and macOS** are reasoned, not executed, for every face-2 witness.
>
> **Per starter.** Closures 1 to 3 act on consequences, whoever started the prune. What reduces each starter, and what
> stays:
>
> | Starter | What reduces it | What stays (accepted) |
> |---|---|---|
> | the user's or an IDE's explicit `git worktree prune` | nothing | both faces |
> | a host agent's own Git (prune, gc, maintenance) | only an isolated Git view (the container runner's); width one per run does not (B §8.7) | both faces under the host runner |
> | automatic maintenance after a commit, fetch or merge, or `gc --auto`, in any checkout | closure 4's settings, where they are the effective values; a checkout's `config.worktree` and a process's `-c` or `GIT_CONFIG_*` override them, and a preflight sees only existing checkouts (B §8.6) | both faces wherever the settings are not effective |
> | an explicit `git maintenance run --task=<task>` | nothing: an explicitly named task runs whatever its `enabled` setting (FUB-D9-TASKSEL, §6.4) | both faces |
> | scheduled maintenance | `maintenance.<task>.enabled=false` where effective, or a repository not registered for maintenance (B §8.6) | both faces otherwise |
> | a prune or maintenance already running | nothing: it keeps the configuration it read (B §8.6) | both faces |
> | the engine's own prunes and maintenance | B removes every manager prune (B §5.5's note for C); D's four switches stop the legacy engine's maintenance (D §2.5) | none, once B and D are implemented |
>
> This ruling is reflected in `DESIGN.md` and in G6's assessment, and it repairs nothing.

**The closures in force with it** (F's design, round 3, adopted with it; implemented in #333):
- **Closure 1, with C1-4,** as option A with round 2's checks and the implementation review's F-R1 repair. The check
  reads files alone: the checkout's `.git` names an entry of this repository's own store, the entry holds `gitdir`,
  `commondir`, `HEAD` and `index` as regular files, the first three non-empty, `commondir` resolves to the common git
  dir and `gitdir` to the checkout's `.git`. It runs at the manager's slot commands' Git errors; at the answers read
  from a slot's index (the classification of a stale candidate's failed proposal pick, `repair_materialize`,
  `unresolved_conflicts`, `resolved_conflicts`, `manifest_name` and `changed_paths_pausing`); before the capture's
  `write-tree`; at every gate and review verdict, pass or fail, and a gate's run that fails without one, its launch
  included; at an attempt's failure assessed in its own slot; and at both review-input policy reads, on their errors
  and their answers. A registration it does not find whole ends the command as a resumable `RegistryRefused`, and
  nothing is judged, published, deferred, parked or rejected for it.
- **Closure 2, under O2(a) with RULING P-1.** A live reuse (`dispatch::verify_or_recreate`) and a retained
  generation's retry keep a slot that holds anything and fails verification as not registered, missing or not holding
  its retained tree while its registration is not whole, and refuse resumably. RULING P-1's one statement in the frozen
  `reclaim_closed_generations` calls the guard `dispatch::refuse_kept_slot`, which keeps such a slot for the operator
  where recovery's reclaim would remove it; under U the guard reads every instance the removal reaches
  (`WorkspaceManager::kept_instances`). Each slot is kept for as long as each check finds it so: a registration made
  whole again, as `git worktree repair` writes a deleted `gitdir` again, ends the keeping (precisions G-1 and G-2).
- **Closure 3, under Choice A** for `PR5-RD-003-A-PRUNE-STRANDS-A-CHECKOUT-WHOSE-GITDIR-IS-GONE`, adopted the same day.
  The removal scan's store-absent branch binds nothing for a populated checkout whose `.git` names a direct child of
  this repository's own absent store (`names_an_entry_of`), so a removal with the store gone converges and so does
  finalization. That removal deletes the checkout with whatever it holds at every caller except recovery's task
  reclaim, where P-1's guard keeps it: the deletion the owner accepted by name under Choice A. That finding is
  resolved in #333 for its own-store case and its file deleted there, its ledger row recording the decision. X-1 did
  not answer that finding's guard, and it is not read as having done so.
- **Closure 4, as documentation,** in `design/15`'s external-prune paragraph, with FUB-D9-TASKSEL's qualification:
  `maintenance.auto=false`, `gc.auto=0` and, on Git 2.50.1 and later, `maintenance.worktree-prune.auto=0` reduce the
  automatic starters where they are the effective values, and `maintenance.<task>.enabled=false` drops the task only
  from runs that name no task: an explicit `git maintenance run --task=<task>` runs the named task whatever its
  `enabled` value, a starter no setting stops, like an explicit `git worktree prune`. There is no preflight, and the
  engine writes none of these settings.
- **Closure 5** is this ruling, reflected in `design/15`'s external-prune paragraph and in `design/26`'s "A
  verification in a checkout a prune emptied".

**What the ruling knowingly includes.**
- **Under item 1, two consequences its text does not describe** (F's design §9.2). A false successful integration: a
  stale candidate published `AlreadyPresent` at the unchanged head, without its change, when after a deletion another
  process rewrites the engine's private staging index before the classification's check; the same foreign write gives
  the same answer with no deletion at all. And an empty candidate tree: a deletion that lands between the capture's
  pre-check and `write-tree`'s read gives the empty tree with the registration whole after it, so the attempt is
  judged on a diff that deletes every file, a failure spent or, with gates and reviews passing, the candidate promoted.
- **The faces of 2026-10-05 above** (FUF-R1-1's false-success face and the misread faces): closure 1's round-2 checks
  refuse each of them resumably wherever the check finds the registration not whole. What stays of them is items 1 to
  4, the two consequences just named among them.
- **Item 5 is moot:** C1-4 is implemented.
- **Item 6, under O2(a):** run-end closure and terminal finalization still remove a kept slot, and so do a halt's
  closure, an attempt's interruption at width 1, a settlement's close and a live retry that reads its retained slot as
  administrative residue. P-1's guard keeps a slot at recovery's reclaim only.
- **Item 7, in its branch without C-SIDE.** #331 merged on 2026-10-14 (`62bbbb43`) without C-SIDE, so the legacy
  section above is in force, and every successful-add discard of paid output it states for a legacy run in a mixed
  repository is accepted by this item. Its line citations are `5c222ff2`'s. At #333's merge base `62bbbb43`, and
  unchanged by #333, they are `src/engine/coordinator.rs:493`, the budget discard after an in-session retry; `:821`,
  the settlement's failure, now reached only when no commit was prepared, since D keeps and pins a prepared one first
  (`kept_on_error`, `:812-819`); and `:832`, the question write's failure.
- **Item 9, as written:** every face-2 witness is reasoned, not executed, on Windows and macOS. F's face-2
  constructions also run on CI's Windows and macOS legs, which can narrow that in fact without changing the ruling.

**Closure 3's pinned test.** The refusal cited above, in closure 3's candidate, as
`a_missing_stored_worktree_directory_refuses_before_checkout_deletion` is renamed in place to
`a_missing_stored_worktree_directory_converges_removing_only_the_checkout`, and it now converges, removing only the
checkout and touching nothing of the moved store (T-C3-1). The texts above keep the name they were written with.

**A dated precision (2026-10-27): recovery's completion of a promotion.** The fresh regular lens reviewed #333 at
`f1842dcd` and found a P1 in the sentences above that say P-1's guard keeps a populated checkout at recovery's task
reclaim. They covered only the reclaim of a generation recovery has closed (step (e)).

- **The gap.** A crash between `candidate_prepared` and `task_candidate_created` leaves a promotion unfinished.
  Recovery's completion of it (`recover::finish_promotions`, step (f)) removed the task worktree with no check. With
  the store absent, closure 3's arm made that removal succeed. That contradicts P-6′ and Choice A's "except recovery
  task reclaim".
- **The repair, in #333, leaving the frozen file as it is.**
  - `candidate::recovery_for`, recovery's own reading of the classification, refuses resumably and keeps the worktree
    while an instance of it holds anything and its registration is not whole (`dispatch::refuse_kept_promotion`).
  - Run-end closure reads `candidate::owed_for` and removes the worktree as before.
- **The result.** Both of recovery's task reclaims now keep such a checkout, each for as long as each check finds it
  so. For a promotion, "P-1's guard keeps a slot at recovery's reclaim only" in item 6 above reads as the same keeping
  by that check.
- **The witnesses:** `a_resume_keeps_a_promoting_generations_pruned_populated_slot_with_the_store_gone` and
  `a_resume_keeps_a_promoting_generations_pruned_populated_slot_while_the_store_stays`. They are implemented; their
  validation and fresh review are pending.

**A dated precision (2026-10-27): closure 1 under a `worktrees` store linked into another repository.**
env-gate-6's integration map (§2.4) found it. Root's disposition `F-ENV-COMPATIBILITY-DISPOSITION-20261027` bound
#333 to repair it in this round, and `F-RETURN7-RUNNER-EXTENSION-DISPOSITION-20261027` selected the route.

- **The gap.** Closure 1's check, as stated above ("`commondir` resolves to the common git dir"), read every slot and
  snapshot of such a run as not whole. Git writes `commondir` as `../..` through the link, so it names the other
  repository. Under an inherited `GIT_COMMON_DIR` naming the run's common directory (R-C-REGISTRY's part 2, C4's and
  C5's layouts, adopted as working), every guarded read refused, and such a topology run never completed.
- **The correction, in #333.** It is an integration correction to F's original implementation, not the same check.
  - **What condition 3 reads.** The guarded child's own `GIT_COMMON_DIR`, as the code composing that child's
    environment reports it. For the manager's own commands that is its builder. For a gate, a reviewer or a worker it
    is `Runner::composed_common_dir`, a provided method DESIGN §8 now names, which `HostRunner` answers from its one
    composition.
  - **With nothing reported** the check is the original one.
  - **With a value reported** the record must name the repository whose store holds the entry, and the value, from
    the checkout, must name the run's common directory.
- **What stays.** Store membership, the required files, the backpointer and the record's validation.
  - A runner that reports nothing, the container runner among them, is checked by the original rule.
  - Part 2's shared-ref exposure stays as adopted. The correction does not claim that the variable redirects shared
    refs.
- **The sentences above that state the check** read as its original rule, which still applies whenever no value is
  reported. With a reported value, they read as this precision states.
- **Validation is pending:** the C4 and C5 controls under a genuine host runner, their negatives, and fresh review.

**A dated precision (2026-10-28): the removal under a store linked at derivation.** At `cbc0070e` the C4 and C5 runs
over the genuine host runner still did not complete. Each refused its first removal, the gate snapshot's: a removal
walked its registration from the common git dir, and the store's link is on that chain (HF-ENV, 6 passed and 2
failed, kept as observed). Root's `F-RETURN12-IMPLEMENTATION-DISPOSITION-20261028` selected an explicit amendment of
that anchor, made in `2cec7594`.

- **The amendment.** When the store is a link, or another reparse point, to a real directory as the run's manager is
  derived, its target is pinned then, by its canonical path. The pin is unconditional and filesystem-based. Its target
  may be any real directory; a link into another repository's store is part 2's adopted layout.
  - A removal that bound its registration there refuses, before its checkout is touched, unless the store is still
    that link resolving to the target.
  - Otherwise it deletes only that registration, below the target, and never the link or the target.
- **What stays.**
  - The rule against links on the execution root's chain.
  - Capture, the registry reads and their refusals.
  - The removal's order: the checkout first, then the identity re-read, which keeps `locked` and the entry.

  The pin is a path, not the directory's identity.
- **The witnesses.** The C4 and C5 hosted runs, now with the layout, refs and output the run leaves. The manager's
  `a_store_linked_before_derive_removes_only_its_bound_registrations_and_keeps_link_and_target`, and its negatives for a
  store lost, exchanged, linked after derivation or rebound.
- **Validation at the new head is pending**, as is fresh review. Native Windows junction coverage is planned, not
  executed.

**A dated precision (2026-10-28, later): the witnesses' setup and the hosted runs' role count.** At `af1a3dbd` the
focused run was red, 21 passed and 8 failed (HF-PIN, kept as observed).

- **Six manager witnesses failed in their setup, before any removal.** Each added its task worktree through the
  store's link with no `GIT_COMMON_DIR` given. Git's checkout of the new work tree failed: `not a git repository`, or
  `nonexistent object` where the link named another repository's store.
- **The repair is test-only.** Root's `F-EXECUTION4-FIXTURE-REPAIR-DIRECTION-20261028` directed it, and it is made
  with this precision.
  - The fixture's manager makes the registrations while the store is the repository's own directory.
  - The store is then moved with them to the target and linked.
  - The manager under test is derived over that link.

  The production removal is unchanged.
- **The C4 and C5 runs completed,** with the execution root removed, and failed their role count. The log held the
  worker twice, one gate and one review pass. The predicate also asks for the verification's gate and review pass.
- **The hosted reviewer now prints the scaffold's passing verdict,** as directed. The run's adapters supply that verdict
  themselves, so the count is not met by it.
- **Why the count stays unmet.** The run's one task merges by the fast path, which runs no verification:
  `decide_pausing` and `prepare_fast` in `integrate.rs`. That is open and returned on this evidence. The predicate is
  kept.
- **Validation at the new head is pending.**

**A dated precision (2026-10-28, later still): the hosted runs verify an integration.** Root's
`F-HOSTED-VERIFICATION-FIXTURE-PRECISION-20261028` qualified the first diagnosis, and directed a test-only correction.
The first diagnosis held that the reviewer stub's missing stdout verdict explained the missing verification. The run's
adapters supply their own verdict, so it did not.

- **The plan.** The C4 and C5 runs now plan two tasks, alpha and beta, at width two. The coordinator's first admission
  dispatches both before it reads any message, so both take the start head as their base.
- **The merges.** The first to merge is fast, as sequence 0. The second is stale, as sequence 1: its staging cherry-pick,
  and its verification's gate and review, run over the genuine host runner.
- **The evidence is bound to the verification phase.**
  - From the events: one stale-clean `merge_verification_started`, and a stale-clean `merge_prepared` on a passing
    verification record.
  - From the role log: each role's directory, the verification's gate in sequence 1's integration snapshot and its
    review in sequence 1's review snapshot. The attempts' lines are counted at their own placements.
- **Unchanged:** production integration and the pinned store. The linked store and both inherited `GIT_COMMON_DIR`
  forms are kept, as is the equal-depth layout.
- **Validation at the new head is pending.**

**A dated precision (2026-10-28, last): the hosted test's fixture lifetime.** At `d1bfb37a` both hosted children passed:
completion, the stale integration's verification by its events and by every placement (HF-PIN, kept as observed). Each
parent then failed its first end-state assertion, that the run's store is still its link.

- **The static trace.** The parent's fixture owns the scratch tree through its guard. The child adopts the same root with
  `Fixture::adopt_based`, and an adopted fixture's `Drop` reclaims its root. So the child's normal return removes the tree
  the parent goes on to assert on. That is a test defect of this change; no runtime cause is claimed.
- **The correction is test-only.** Root's `F-EXECUTION5-FIXTURE-LIFETIME-DIRECTION-20261028` directed it. After its last
  assertion the child releases the run and the rest of its environment as usual, and forgets only the adopted fixture,
  as P-3's `late_add_child` does.
- **Unchanged:** `Fixture`'s `Drop`, every product teardown and finalization, and every assertion of child and parent.
- **Validation at the new head is pending.**

**A dated precision (2026-10-28, after the second lenses): a review pass that hands its runner no request.** Both
fresh lenses of `a9d91de7` found it from source, as a P2. Root's `F-REGULAR2-REPAIR-DISPOSITION-20261028` requires its
repair, under root's own tracking ID, `F-R2-NO-REQUEST-REGISTRATION`; neither review report uses that ID. Root's joint
triage keeps it one item, with both lenses' triggers.

- **The gap.** A review pass can end before its first request. Its permission file cannot be written, with a directory
  at its path; its command cannot be built; its wall-clock budget is gone; or its first request is refused admission.
  - Its `Registering` boundary then keeps no report. The check after the pass read the empty list as a runner reporting
    nothing, so it applied the original rule.
  - Under C4's and C5's linked store that rule refuses a whole registration. A reviewer's outage became a registry
    refusal: the command failed and every pipeline was cancelled, where the integration's bounded deferral and parking
    should have run.
- **The repair, in `1fa84b06`.** A pass whose boundary admitted no request is checked under the manager's own builder.
  That is the context of the only Git that ran in its snapshot: the manager's, which made it.
  - The predicate is the boundary's history, not the count the pass reports. The count check still runs first.
  - Every structural check still runs. With no `GIT_COMMON_DIR` inherited, the manager reports `Absent`, which is the
    original rule.
  - A request that was admitted keeps its runner's report: `Unknown`, `Absent` and a mismatched value read as before.
- **The witnesses.**
  - The C4 and C5 hosted runs of a review pass whose permission file's path is a directory: the outage is deferred,
    and the run completes.
  - Under C4, the same pass over a damaged registration is refused.
  - Under C4, an admitted review request whose runner reports nothing is refused by the original rule.
- **Validation at the new head is pending,** as is fresh review. Root's tracking item stays open until the repair is
  accepted fresh.
