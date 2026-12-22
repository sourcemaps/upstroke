#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod intent_durability;
#[cfg(test)]
mod ref_updates;
#[cfg(test)]
mod root_and_slot_guards;
#[cfg(test)]
mod wait_hooks;
#[cfg(test)]
mod worktree_repair;

/// The two commit-tree funnels had no [`Primitive`] variant, so no in-funnel
/// walk ran for them: `revalidate` proved the managed base a real directory
/// *before* the `Before` hook and nothing proved it again, and a base
/// exchanged for a link at the hook was followed — the commit landing in the
/// repository the link named. They are in the table now, and the walk they
/// inherit refuses the exchange.
///
/// Witnessed against the unrepaired code: with the `revalidate_acted_through`
/// call removed from `commit_tree`, `snapshot_commit_tree` returns `Ok` and
/// the object it names is one the victim holds and the managed repository
/// does not.
///
/// **The base is named in the spelling the manager holds, not the fixture's.**
/// `derive` stores `canonical_prefix(base)` and the walk refuses `&self.base`,
/// so the canonical spelling is the one the refusal carries, while the
/// fixture's is whatever `std::env::temp_dir()` answered. The two differ
/// wherever the temporary directory is spelled through something
/// canonicalization resolves, and there a comparison with the fixture's
/// spelling fails however right the refusal is. The hosted `windows-latest`
/// lane's `TEMP` is `C:\Users\RUNNER~1\…`, an 8.3 alias, and this test failed
/// on that lane in merge-queue run 36173430383, whose log ends before any
/// panic text; `a_base_derived_from_its_8dot3_spelling_is_refused_under_the_spelling_the_manager_holds`
/// builds that case on a lane whose `TEMP` is spelled long.
#[test]
fn the_commit_tree_funnels_refuse_a_base_exchanged_at_the_before_hook() {
    root_and_slot_guards::run_the_commit_tree_funnels_refuse_a_base_exchanged_at_the_before_hook();
}

/// The staging name carries no part of the record's name, so a slot at the
/// old maximum still lands: a 207-byte task key gives a 224-byte intent name,
/// and the previous `.<intent>.<ULID>.tmp` staging name was 256 bytes, one
/// over `NAME_MAX`.
#[test]
fn a_slot_name_at_the_old_maximum_still_lands_its_intent() {
    intent_durability::run_a_slot_name_at_the_old_maximum_still_lands_its_intent();
}

#[test]
fn a_root_inside_a_repository_worktree_refuses() {
    root_and_slot_guards::run_a_root_inside_a_repository_worktree_refuses();
}

#[test]
fn a_foreign_repository_worktree_inside_the_root_refuses() {
    root_and_slot_guards::run_a_foreign_repository_worktree_inside_the_root_refuses();
}

/// The census's own positive control (§12: "every census … carries a positive
/// control that injects one violation and sees the expected failure").
///
/// The violation is the thing `every_slot_taking_primitive_refuses_a_hostile_slot_name`
/// in `tests.rs` exists to catch: a slot-taking
/// fallible `pub fn` that no arm names. The two negative cases are the two
/// shapes that reach the split needle without being code — a block comment
/// and a raw string literal, both of which can carry a real newline followed
/// by four spaces — and they are why the scan blanks before counting.
#[test]
fn the_slot_primitive_scan_reads_code_and_never_prose() {
    root_and_slot_guards::run_the_slot_primitive_scan_reads_code_and_never_prose();
}

/// `slice_contract.invariants_introduced[1]`: "worktree and snapshot
/// intents **synced before** the add".
///
/// `WriteIntent` and `Add` are separate sites — each carries its own hooks
/// and the cancellation clause is stated per clause — so no single funnel
/// body can order them. That makes the ordering a *caller's* obligation,
/// and an unchecked obligation is one the first schema-4 caller in PR7–PR10
/// can drop silently: the add succeeds, and the worktree it created is
/// invisible to `reclaim_intents`, which walks intents. The second half of
/// this test is the consequence the refusal exists to prevent.
#[test]
fn an_add_without_a_durable_intent_refuses_and_leaves_nothing_registered() {
    intent_durability::run_an_add_without_a_durable_intent_refuses_and_leaves_nothing_registered();
}

#[test]
fn a_symbolic_ref_is_refused_without_touching_the_victim() {
    ref_updates::run_a_symbolic_ref_is_refused_without_touching_the_victim();
}

#[test]
fn a_checked_out_ref_is_refused_before_any_publication() {
    ref_updates::run_a_checked_out_ref_is_refused_before_any_publication();
}

/// A compare-and-swap honours the **caller's recorded** expected-old, not
/// a fresh reading of the ref (`PR5-WORKSPACE-030`).
///
/// `invariants[16].recovery`: "symbolic or **substituted** refs refuse".
/// The suite owns a "wrong expected-old refuses" assertion but drives it
/// through `delete_ref_expected_old`, never through the CAS; and the CAS's
/// two production callers both pass the true current value, so a body that
/// replaced the caller's recorded SHA with a fresh reread produced the
/// identical argument every time it ran. The distinguishing manipulation is
/// a **third** SHA substituted between the caller recording expected-old
/// and the swap — under it, a self-oracle sees its own reading as current
/// and overwrites another writer's value.
#[test]
fn a_compare_and_swap_refuses_a_ref_substituted_since_the_caller_recorded_it() {
    ref_updates::run_a_compare_and_swap_refuses_a_ref_substituted_since_the_caller_recorded_it();
}

/// CAS-1 (the follow-up B record, `48f2af7a:reviews/2026-10-01-pr11-follow-up-b-record.md`,
/// §9.21): a compare-and-swap's publishability re-check
/// waits through the call's own hooks. `integrate::publish` hands the swap the
/// topology coordinator's hooks, whose wait answers the coordinator's messages
/// (§9.13, R1). At `4253b2ca` the re-check asked the hook-less
/// `assert_publishable`, so its waits slept on the calling thread, and the
/// tear, which only a wait made through the hooks mends here, held the swap to
/// its deadline. The re-check waits to the production deadline (the record's
/// §9.31, B14), so it asks for the wait after its first failed attempt only
/// if time remains when it reads its clock after that attempt's veto and
/// count. If the deadline has passed by then, wherever the time went (the
/// attempt, its veto, the count, or its thread descheduled), it asks for no
/// wait: it makes its final attempt, or refuses if the failed attempt was
/// already its final one (the record's §9.32 and §9.34).
#[test]
fn a_swaps_publishability_recheck_waits_through_the_calls_hooks() {
    wait_hooks::run_a_swaps_publishability_recheck_waits_through_the_calls_hooks();
}

/// CAS-1, the stop: a wait of the re-check that ends its access ends the swap
/// there, with the wait's own error, before the swap's funnel opens, so the
/// ref is not moved. The topology coordinator's wait ends so once a shutdown
/// it answered has ended its command (§9.16, I2-1). At `4253b2ca` the
/// re-check never reached the hooks, and the swap refused at the access's
/// deadline with the registry's error instead. The re-check waits to the
/// production deadline (the record's §9.31, B14), so it reaches the wait that
/// ends it only if time remains when it reads its clock after its first failed
/// attempt's veto and count. If the deadline has passed by then, wherever the
/// time went (the attempt, its veto, the count, or its thread descheduled), no
/// wait is asked for: the final attempt is made, or was the failed one, and if
/// it fails the access refuses without the wait (the record's §9.32 and §9.34).
#[test]
fn a_wait_that_ends_a_swaps_publishability_recheck_moves_no_ref() {
    wait_hooks::run_a_wait_that_ends_a_swaps_publishability_recheck_moves_no_ref();
}

/// CAS-1's census (the record's §9.21): no function of this module that takes
/// hooks reaches a registry wait that sleeps by default. Every wait of a
/// registry access a call makes goes through the hooks the caller passed,
/// which the topology coordinator makes answer its messages (§9.13, R1). At
/// `4253b2ca` it named one function, `compare_and_swap_ref`, whose
/// publishability re-check asked the hook-less `assert_publishable`.
#[test]
fn no_function_that_takes_hooks_reaches_a_registry_wait_that_sleeps_by_default() {
    wait_hooks::run_no_function_that_takes_hooks_reaches_a_registry_wait_that_sleeps_by_default();
}

/// The census's own positive control (§12): the violation it exists for, put
/// back into the live source, and two more shapes; and the same violation as
/// prose, which it does not count.
#[test]
fn the_hooks_routing_census_reports_a_swap_that_drops_its_hooks() {
    wait_hooks::run_the_hooks_routing_census_reports_a_swap_that_drops_its_hooks();
}

/// The direct-ref reader refuses a **symbolic ref that resolves to the
/// expected object** (`PR5-WORKSPACE-031`).
///
/// `ref_rules`: "all refs **direct** … symbolic refs refused". Every call
/// of `direct_ref_target` in this file is on a ref the fixture created with
/// `create_ref_zero_old`, so the reader was never once pointed at a
/// symbolic ref; the one test that builds a symbolic ref reads its victim
/// back through a raw `git symbolic-ref` helper instead. The case that
/// separates a non-dereferencing `show-ref --verify` from a dereferencing
/// `rev-parse --verify` is exactly the one never constructed: an indirection
/// that yields the **right** object, and so hides itself.
#[test]
fn a_symbolic_ref_that_resolves_to_the_expected_object_is_still_refused() {
    ref_updates::run_a_symbolic_ref_that_resolves_to_the_expected_object_is_still_refused();
}

#[test]
fn refs_are_created_zero_old_and_moved_or_deleted_only_expected_old() {
    ref_updates::run_refs_are_created_zero_old_and_moved_or_deleted_only_expected_old();
}

/// The trap this project's guard exists for: a fix that introduces a
/// defect. `git update-ref -d <ref> 0{40}` **succeeds and deletes**,
/// because the null id means "must not exist"; a primitive that passed it
/// through would perform an unconditional delete under a name that
/// promises expected-old.
#[test]
fn the_null_object_id_is_never_an_expected_old_value() {
    ref_updates::run_the_null_object_id_is_never_an_expected_old_value();
}

/// The other side of the same trap (`PR126-OBJECT-NEW-SIDE-ACCEPTS-NULL-ID`):
/// a null **new** value means "must not exist afterwards", so raw Git turns a
/// compare-and-swap whose expected-old matches into a delete, and a create of
/// an absent ref into a success that creates nothing. Both primitives refuse
/// it before the mutating `update-ref`, at both hash lengths whatever the
/// repository's format (the refusal is on the value, and the symbolic-ref
/// and checked-out checks that run before it read Git without mutating), and
/// the raw measurement is executed in a repository of each format, with the
/// null id spelt at that format's length, so the refusal guards a live hazard
/// and not a hypothetical one.
#[test]
fn the_null_object_id_is_never_a_new_value_through_create_or_compare_and_swap() {
    ref_updates::run_the_null_object_id_is_never_a_new_value_through_create_or_compare_and_swap();
}

#[test]
fn a_malformed_object_id_never_reaches_the_ref_command() {
    ref_updates::run_a_malformed_object_id_never_reaches_the_ref_command();
}

/// The integration ref checked out in a **second linked worktree** refuses
/// (`PR5-WORKSPACE-032`).
///
/// `integration_ref`: "never checked out; `assert_publishable()` before
/// every prepare/CAS/recovery". The one test of the refusal asks about
/// `refs/heads/main`, which is checked out in the *primary* worktree — so
/// truncating the scan to the first worktree record still refused it, and
/// the negative case is a ref checked out nowhere. A linked worktree is
/// exactly the shape this manager creates for its own work, so it is the
/// one that had to be built.
#[test]
fn an_integration_ref_checked_out_in_a_second_worktree_is_refused() {
    ref_updates::run_an_integration_ref_checked_out_in_a_second_worktree_is_refused();
}

/// **The hook-order assertion this test used to end with is gone,
/// deliberately.** It read `HookHarness::coverage()` — a *first-observation*
/// log — for the index of `Worktree.WriteIntent/After` and of
/// `Worktree.Add/Before`, and asserted the first came earlier. `write_intent` and `add_worktree` are two
/// separate calls this test makes in that order, so the log records them in
/// that order whatever either funnel does, and no edit to either could have
/// moved it: the assertion restated the test's own script. It is the
/// `PR5-WORKSPACE-022` shape, recorded on
/// `snapshots_and_diffs::an_ephemeral_snapshot_commit_created_before_the_intent_is_left_to_git`,
/// where a *fresh* harness fixed it because there both events happen inside
/// one `add_snapshot` call. Here nothing does, so the claim lives where it is
/// enforced rather than merely performed:
/// `an_add_without_a_durable_intent_refuses_and_leaves_nothing_registered` for
/// the ordering, and `the_intent_and_its_directory_are_synced_before_the_add_begins`
/// for what "durable" means at the moment the add begins. What stays here is
/// what this fixture can still witness: the intent is a durable file while no
/// worktree exists — the interrupted-add prefix the name is about — and
/// reclaim removes it.
#[test]
fn the_intent_is_durable_before_the_add_and_reclaim_removes_it() {
    intent_durability::run_the_intent_is_durable_before_the_add_and_reclaim_removes_it();
}

/// The intent is **synced** — file and containing directory — before the
/// add's first hook (`PR5-WORKSPACE-015`, `PR5-WORKSPACE-016`).
///
/// `invariants_introduced[1]` is "worktree and snapshot intents **synced**
/// before add": `the_intent_is_durable_before_the_add_and_reclaim_removes_it`
/// above checks only that a written intent exists and is reclaimed without
/// calling `add_worktree`, whereas `LedgerAtAdd` in this test observes the
/// durability ledger at `Worktree.Add`'s `Before` hook (and
/// `super::a_refusal_at_the_adds_before_hook_leaves_the_filesystem_untouched`
/// exercises a refused `Worktree.Add` `Before` hook). Existence and sync are
/// different claims, and an unsynced file satisfies an existence-only check as
/// well as a synced one: with both `sync_all` calls deleted from
/// `write_synced`, every assertion in this file still passed. The observer
/// below crosses the two axes the lane had separately — the hook order, and
/// the durability ledger — by reading the ledger *at* the add's `Before` hook
/// rather than afterwards.
#[test]
fn the_intent_and_its_directory_are_synced_before_the_add_begins() {
    intent_durability::run_the_intent_and_its_directory_are_synced_before_the_add_begins();
}

/// `snapshots`: "an interrupted add leaves a registered-but-unpopulated
/// worktree that the intent-based reclaim removes and prunes".
///
/// The residue is constructed the way `git worktree add` leaves it — the
/// registration plus the `initializing` lock Git itself holds for the whole
/// of the add — because measured, `git worktree prune` **skips** a locked
/// entry and `git worktree remove --force` refuses one. A reclaim that did
/// not clear the lock would leave exactly the residue `cleanup` promises
/// never blocks it.
#[test]
fn reclaim_removes_a_registered_but_unpopulated_worktree() {
    worktree_repair::run_reclaim_removes_a_registered_but_unpopulated_worktree();
}

/// **One torn registration does not wedge the reclaim of the intents that
/// sort before it** (`PR5-RD-002`, fixture V8).
///
/// Every `remove_intent` revalidates through Git's enumeration, and at
/// `db523cd3` only the torn slot's own forced removal repaired what makes that
/// enumeration die. Reclaimed slot by slot, `alpha`'s intent was removed before
/// `bravo`'s worktree, so the reclaim refused there on every attempt — the
/// intents stayed `[alpha, bravo]` and `bravo` untouched — and never reached
/// the removal that would have repaired the store. The single-slot torn-registration tests
/// in `tests.rs` build one slot each, which a reclaim reaches first in either order,
/// so none of them could see it. The intent removal's own repair
/// (`PR5-RD-002-ENGINE-RECLAIM-LOOPS`) is pinned by
/// `an_intents_removal_repairs_a_torn_registration_another_intent_names`; this
/// reclaim reaches every torn registration through its slot's own removal
/// first, as the phase order below pins.
#[test]
fn a_torn_registration_behind_another_intent_does_not_wedge_the_reclaim() {
    worktree_repair::run_a_torn_registration_behind_another_intent_does_not_wedge_the_reclaim();
}

/// A reclaim of fixture V8 stopped at any phase of any of its funnels leaves no
/// checkout or registration without its intent, and the next reclaim converges
/// from it.
///
/// The stop is an error return at the phase, which leaves on disk what a kill
/// at that phase leaves: `Before` is consulted before the primitive runs and
/// `After` once it has returned, and nothing between the stop and the
/// reclaim's return writes. What it does not model is a power loss, which the
/// removal funnel's own barrier answers for the checkout. The phase log of the
/// reclaim that ran to the end pins the order that reaches the torn
/// registration before any enumeration: every worktree's removal, then every
/// intent's.
#[test]
fn a_torn_reclaim_stopped_at_any_phase_converges_on_the_next() {
    worktree_repair::run_a_torn_reclaim_stopped_at_any_phase_converges_on_the_next();
}

/// **An intent's removal repairs a torn registration another intent names**
/// (`PR5-RD-002-ENGINE-RECLAIM-LOOPS`): fixture V8 removed slot by slot, the
/// order every reclaim loop of the engine takes — `alpha`'s worktree, then
/// `alpha`'s intent, then `bravo`'s pair.
///
/// At `dfab458b` `alpha`'s intent removal refused on Git's enumeration dying
/// on `bravo`'s `commondir`, on every attempt, and nothing reached `bravo`'s
/// forced removal. Now it runs that forced removal itself and asks Git again:
/// `bravo`'s checkout and registration go, and `bravo`'s intent is left for
/// `bravo`'s own step, whose forced removal then finds nothing to remove and
/// converges — the state the repair leaves, taken up.
#[test]
fn an_intents_removal_repairs_a_torn_registration_another_intent_names() {
    worktree_repair::run_an_intents_removal_repairs_a_torn_registration_another_intent_names();
}

/// **The repair never takes the registration of the slot whose intent is
/// being removed.** That intent goes next, so a checkout whose registration
/// went with it would be residue no reclaim finds: nothing names it any more.
/// The slot's own torn registration keeps the enumeration's refusal, the
/// checkout keeps the intent that names it, and the slot's forced removal is
/// what repairs it. It holds at `dfab458b` too, where the intent removal
/// repaired nothing.
#[test]
fn an_intents_removal_leaves_its_own_slots_torn_registration_to_its_removal() {
    worktree_repair::run_an_intents_removal_leaves_its_own_slots_torn_registration_to_its_removal();
}

/// **Verifying a slot whose own registration is torn repairs it, and the
/// slot reads as unregistered** (`PR5-RD-002-ENGINE-RECLAIM-LOOPS`). A resume
/// verifies an open generation's worktree before it reuses or recreates it,
/// and the add a killed conductor tore may be that generation's own.
/// At `dfab458b` the verification's revalidation refused on Git's enumeration
/// dying on it, on every attempt. Now the slot's forced removal runs first —
/// its checkout and registration go, its intent stays — the verification
/// reports [`VerifyFailure::NotRegistered`], and the forced removal and fresh
/// add its caller then makes converge on a worktree that verifies.
#[test]
fn verifying_a_slot_whose_own_registration_is_torn_repairs_it_and_reports_it_unregistered() {
    worktree_repair::run_verifying_a_slot_whose_own_registration_is_torn_repairs_it_and_reports_it_unregistered();
}
