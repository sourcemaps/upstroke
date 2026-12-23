# Standards sweep

§6 (shared ownership, locks, clones) and §7 (the `?` operator) were tightened on 2026-09-03, and
§7's panic surface (indexing, slicing, `unreachable!`) on 2026-09-04. They bind new and materially
changed code immediately. The older tree is brought up to them one file at a time: one session
gives one file a deep review by a frontier model, then a pull request lands the cleanup and adds the
file to the swept table. Since 2026-09-04 a sweep also asks for correctness defects, for a better
implementation where the current shape is clumsier than it needs to be, and for tests that would not
survive the obvious mutation.

**Activation rule.** In a file not listed in the swept table, §6 and §7 apply to the code a change
adds or rewrites: every line inside a hunk the change introduces or modifies, and the whole body of
any function the change modifies. A pure formatting, renaming or comment change activates nothing.
An existing `Rc`, `Arc`, `Mutex`, `RwLock`, `clone()`, `?`, `v[i]`, `&v[a..b]` or `unreachable!`
outside that scope is not a review finding. Once a file is listed, §6 and §7 apply to it in full,
and a reviewer may cite them against any line.

**When the rule ends.** When every Rust file the standards govern (§1: today `src/` and
`examples/probe.rs`) is in the swept table, one pull request does two things:

- It removes the transitional wording everywhere. A search for `SWEEP.md` finds each place; §7's
  sentences that call the two lints owed go with it.
- It adds the outstanding lints, `clippy::indexing_slicing` and `clippy::unreachable`, to `[lints]`,
  with `allow-indexing-slicing-in-tests` and no allowance for `unreachable!`, which has none to take.

After that §6 and §7 bind the whole tree. The lints catch only those two constructs, so what else
may panic (`assert!`, `split_at`, arithmetic overflow, a local macro that expands to `unreachable!`)
stays a review duty.

## Review queue

Any file not in the swept table is unswept. These are named, and are swept in this order. The row
numbers are fixed, because code and findings cite them. Other files join when the owner names them.

- row 9: `src/workspace_manager/fixture.rs`
- row 11: `src/workspace_manager.rs`
- row 12: `src/rundir/classify.rs`
- row 13: `src/rundir/discovery.rs`
- row 15: `src/rundir/ownership.rs`
- row 16: `src/rundir/retention.rs`
- row 17: `src/rundir/scratch_tree.rs`
- row 18: `src/rundir/tests.rs`
- row 19: `src/rundir.rs`
- row 43: `src/runner/host/probe.rs`
- row 44: `src/runner/host/tests.rs`
- row 45: `src/runner/host.rs`
- row 48: `src/agent/proc/hooks.rs`
- row 49: `src/agent/proc/test_support/readiness.rs`
- row 50: `src/agent/proc/tests.rs`
- row 51: `src/agent/proc.rs`
- row 54: `src/config.rs`
- row 59: `src/validate/render.rs`
- row 60: `src/validate.rs`
- row 57: `src/status.rs`
- row 62: `src/connect.rs`
- row 65: `src/plan/markdown/drafts.rs`
- row 66: `src/plan/markdown/hints.rs`
- row 67: `src/plan/markdown/sections.rs`
- row 68: `src/plan/markdown.rs`

Queue row 11 is `src/workspace_manager.rs` and the primitives split from it since. Its session reads
every call site of that file's children, records improvements it notices in them under "Second pass
owed", and takes what earlier sweeps left to it:

- the open findings whose file names queue row 11 anywhere, in the guard or in the text;
- one type for `ObjectId`, the ref primitives and the engine's `CommitSha`;
- typed object ids and a typed tree difference for `Quiescence` and `VerifyFailure`;
- a record of why a region became repo-wide, and the lossy `branch` attribute that
  `assert_publishable` compares with a refname;
- whether refusals flatten to strings, which decides how the tests assert them.

Row 12 has had two passes and is not swept: the I/O failures it still folds into `Husk` are owed.

## Swept files

The notes on each sweep, with what it deferred to other files, are in this file's history:
`git show 7af5db59:standards/SWEEP.md`.

| File | Swept at (commit) | Date |
|---|---|---|
| `examples/probe.rs` | `a0ba69b3` | 2026-09-06 |
| `src/agent/proc/ambient.rs` | `d3f224c` | 2026-09-05 |
| `src/agent/proc/drain.rs` | `94c2343c7431f9fb901e3ee0d20bfe7145837060` | 2026-09-05 |
| `src/config/parse.rs` | `1755431` | 2026-09-04 |
| `src/config/read.rs` | `730519a` | 2026-09-06 |
| `src/connect/render.rs` | `6ae3f20` | 2026-09-05 |
| `src/plan/markdown/annotation.rs` | `28627ca` | 2026-09-05 |
| `src/plan/markdown/assemble.rs` | `2b511e0d` | 2026-09-06 |
| `src/rundir/names.rs` | `7724ed1` | 2026-09-04 |
| `src/runner/host/environment.rs` | `b1e25b58` | 2026-09-06 |
| `src/runner/host/naming.rs` | `7a95c651` | 2026-09-06 |
| `src/status/render.rs` | candidate pending independent review | 2026-09-05 |
| `src/topology/effects.rs` | `828e711e` | 2026-09-06 |
| `src/topology/effects/bijection.rs` | `4a4a9bd3` | 2026-09-05 |
| `src/topology/effects/export.rs` | `990b838e` | 2026-09-06 |
| `src/topology/effects/harness.rs` | `e26f526b` | 2026-09-06 |
| `src/topology/effects/registry.rs` | `4210613d` | 2026-09-06 |
| `src/topology/effects/residue_authority.rs` | `d7967eb9` | 2026-09-06 |
| `src/topology/effects/sites.rs` | `b2b6f578` | 2026-09-06 |
| `src/topology/effects/tests.rs` | `254bd183` | 2026-09-06 |
| `src/topology/effects/vocab.rs` | `5bb99697` | 2026-09-06 |
| `src/topology/fold.rs` | `f9632aa0` | 2026-09-06 |
| `src/topology/fold/apply.rs` | `8c0ecc35` | 2026-09-06 |
| `src/topology/fold/check_attempt.rs` | `fada7445` | 2026-09-06 |
| `src/topology/fold/check_candidate.rs` | `cf5ea934` | 2026-09-06 |
| `src/topology/fold/check_end.rs` | `8b866a2d` | 2026-09-06 |
| `src/topology/fold/check_integration.rs` | `d83f04de` | 2026-09-06 |
| `src/topology/fold/outcome.rs` | `303a023a` | 2026-09-06 |
| `src/topology/fold/parse.rs` | `2958b1d0` | 2026-09-06 |
| `src/topology/fold/predicates.rs` | `b9262276` | 2026-09-06 |
| `src/topology/fold/region.rs` | `f64737ad` | 2026-09-06 |
| `src/topology/fold/start.rs` | `759f2e61` | 2026-09-06 |
| `src/topology/fold/tests.rs` | `65729872` | 2026-09-06 |
| `src/validate/graph.rs` | `047abff` | 2026-09-05 |
| `src/workspace_manager/containment.rs` | `2dd1350` | 2026-09-03 |
| `src/workspace_manager/hooks.rs` | `f58747a` | 2026-09-03 |
| `src/workspace_manager/naming.rs` | `5a0ae59` | 2026-09-04 |
| `src/workspace_manager/object.rs` | `af382fa` | 2026-09-04 |
| `src/workspace_manager/parsers.rs` | `196f641` | 2026-09-04 |
| `src/workspace_manager/residue.rs` | `a17b8c5` | 2026-09-04 |
| `src/workspace_manager/snapshot_ref.rs` | `dda65ab` | 2026-09-04 |
| `src/workspace_manager/tests.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/containment_and_replay.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/discovery_and_substitution.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/hooks_and_worktree_helpers.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/incarnations_and_scrub_helpers.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/pinned_store_and_context.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/refs_and_intents.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/refs_and_intents/intent_durability.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/refs_and_intents/ref_updates.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/refs_and_intents/root_and_slot_guards.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/refs_and_intents/wait_hooks.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/refs_and_intents/worktree_repair.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/registry_access_and_deadlines.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/registry_cycles.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/replacement_and_probes.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/residue_and_locks.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/sampling_commands_and_budgets.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/sampling_rungs_and_reports.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/snapshots_and_diffs.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/staging_and_scrub.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/staging_and_scrub/git_environment.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/staging_and_scrub/incarnation_recovery.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/staging_and_scrub/registry_guards.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/staging_and_scrub/repository_paths.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/staging_and_scrub/slot_scrub.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/tests/staging_and_scrub/staging_and_materialization.rs` | `31e2e44` | 2026-09-04 |
| `src/workspace_manager/worktree.rs` | `5e60c5e` | 2026-09-04 |

## Second pass owed

The queue comes first. These five were swept for §6 and §7 only, before a sweep also looked for a
better shape.

| File | Swept at | What a second pass is looking for |
|---|---|---|
| `src/workspace_manager/containment.rs` | `2dd1350` | Shape of the walk and the per-primitive re-check; whether the refusal vocabulary is larger than it needs to be |
| `src/workspace_manager/hooks.rs` | `f58747a` | Whether the protocol needs the shared `Arc<Mutex<HookHarness>>` at all |
| `src/workspace_manager/naming.rs` | `5a0ae59` | The hand-written wire reader against the derived one; whether `Slot` and `SlotId` earn being two types |
| `src/workspace_manager/object.rs` | `af382fa` | Whether the two refusal types and the parent's flattening are one concept too many |
| `src/workspace_manager/parsers.rs` | `196f641` | Whether one reader serves both NUL-delimited grammars, which are parsed separately |

Two debts to §7's panic surface, which the pull request that lands the lints can settle:

- Those five files and `residue.rs`, `snapshot_ref.rs` and `worktree.rs` beside them were swept
  before a sweep checked that rule: each `v[i]` and `&v[a..b]` is explained or replaced.
- The one `unreachable!` in `src/workspace_manager/tests.rs` needs an
  `#[expect(clippy::unreachable, reason = "…")]` or a proof that removes it.
