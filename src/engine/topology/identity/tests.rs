use super::*;
use crate::engine::topology::select::Standing;
use crate::error::ProcessFate;

const KEY: TaskKey = TaskKey(3);
const OTHER: TaskKey = TaskKey(4);
const GEN: GenerationId = GenerationId(2);

fn ids(attempt: u32) -> AttemptIdentities {
    AttemptIdentities::new(KEY, GEN, AttemptNumber(attempt))
}

fn pair(agent: &str) -> SlotPair {
    SlotPair {
        agent: agent.to_owned(),
        pool: None,
    }
}

#[test]
fn every_invocation_of_an_attempt_is_distinct_and_a_retry_reuses_none_of_them() {
    let first = ids(1);
    let retry = ids(2);

    let of = |a: &AttemptIdentities| {
        let mut v = vec![a.worker()];
        for n in 0..3 {
            v.push(a.gate(n, 0));
            v.push(a.gate(n, 1));
            v.push(a.review_pass(n, 0));
            v.push(a.review_reask(n, 0));
        }
        v.into_iter().map(|id| id.render()).collect::<Vec<_>>()
    };

    let a = of(&first);
    let b = of(&retry);
    let unique: std::collections::BTreeSet<&String> = a.iter().chain(b.iter()).collect();
    assert_eq!(
        unique.len(),
        a.len() + b.len(),
        "two invocations share an identity: {a:?} {b:?}"
    );

    assert_ne!(first.gate(0, 0), first.gate(0, 1));
    assert_ne!(first.gate(0, 1), first.gate(1, 0));
}

#[test]
fn an_identity_is_a_pure_function_of_its_tuple() {
    assert_eq!(ids(1).worker(), ids(1).worker());
    assert_eq!(ids(1).gate(2, 3), ids(1).gate(2, 3));
    assert_eq!(
        PreflightIdentities::shell(0).expect("the shell probe"),
        PreflightIdentities::shell(0).expect("the shell probe")
    );
    assert_eq!(
        PreflightIdentities::agent("claude", 0).expect("an agent probe"),
        PreflightIdentities::agent("claude", 0).expect("an agent probe")
    );
}

#[test]
fn a_sequence_has_no_worker_and_shares_no_identity_with_an_attempt() {
    let seq = SequenceIdentities::new(SequenceId(1));
    let attempt = ids(1);
    let rendered: std::collections::BTreeSet<String> = [
        seq.gate(0, 0).render(),
        seq.review_pass(0, 0).render(),
        seq.review_reask(0, 0).render(),
        attempt.gate(0, 0).render(),
        attempt.review_pass(0, 0).render(),
        attempt.review_reask(0, 0).render(),
    ]
    .into_iter()
    .collect();
    assert_eq!(
        rendered.len(),
        6,
        "a sequence identity collided with an attempt's"
    );
}

#[test]
fn a_probe_identity_carries_no_epoch_and_therefore_repeats_across_incarnations() {
    let first = PreflightIdentities::agent("claude", 0).expect("an agent probe");
    let second = PreflightIdentities::agent("claude", 0).expect("an agent probe");
    assert_eq!(
        first, second,
        "probe identities repeat by construction; the container name's \
             incarnation component is what separates two epochs' probes"
    );
    assert!(!first.render().contains("01KZT"), "{}", first.render());
}

#[test]
fn an_agent_probe_refuses_a_name_that_is_not_a_safe_component() {
    for hostile in ["../escape", "has space", "semi;colon", ""] {
        assert!(
            PreflightIdentities::agent(hostile, 0).is_err(),
            "`{hostile}` was accepted as an agent probe target"
        );
    }
    assert!(PreflightIdentities::agent("claude-code_1", 0).is_ok());
}

#[test]
fn a_further_pools_probes_take_a_block_of_ordinals_of_their_own() {
    let stride = PreflightIdentities::FURTHER_POOL_STRIDE;
    let own: Vec<InvocationId> = (0..stride)
        .map(|ordinal| PreflightIdentities::agent("claude-code", ordinal).expect("own"))
        .collect();
    let mut seen: std::collections::BTreeSet<String> =
        own.iter().map(InvocationId::render).collect();
    for further in 1..=3 {
        for ordinal in 0..stride {
            let id = PreflightIdentities::further_pool("claude-code", further, ordinal)
                .unwrap_or_else(|error| panic!("pool {further}, ordinal {ordinal}: {error}"));
            assert_eq!(
                id,
                PreflightIdentities::agent("claude-code", further * stride + ordinal)
                    .expect("the shifted probe"),
                "a further pool's probe is the same agent's probe, at a shifted ordinal"
            );
            assert!(is_slotted(&id), "and slotted, as every agent probe is");
            assert!(
                seen.insert(id.render()),
                "`{id}` collides with an identity already minted"
            );
        }
    }
    assert_eq!(
        PreflightIdentities::further_pool("claude-code", 1, 2)
            .expect("Claude Code's discovery, under the first further pool")
            .render(),
        "p.agent-claude-code.o18"
    );

    for (further, ordinal) in [(0, 2), (1, stride), (u32::MAX, 0)] {
        assert!(
            PreflightIdentities::further_pool("claude-code", further, ordinal).is_err(),
            "further pool {further}, ordinal {ordinal} was given an identity"
        );
    }
}

fn probe(agent: &str, ordinal: u32) -> InvocationId {
    PreflightIdentities::agent(agent, ordinal).expect("an agent probe")
}

fn pooled(agent: &str, pool: &str) -> SlotPair {
    SlotPair {
        agent: agent.to_owned(),
        pool: Some(pool.to_owned()),
    }
}

fn limits(per_agent: u32, per_pool: u32) -> SlotLimits {
    SlotLimits::new(per_agent, per_pool).expect("limits of at least one")
}

fn slotted(ledger: &mut InvocationLedger, id: &InvocationId, pair: SlotPair) -> Admission {
    ledger
        .register_slotted(id, pair, &Standing::preflight())
        .unwrap_or_else(|error| panic!("`{id}` registers with its pair: {error}"))
}

fn settled(ledger: &mut InvocationLedger, id: &InvocationId) -> Vec<InvocationId> {
    ledger
        .complete(id)
        .unwrap_or_else(|error| panic!("`{id}` completes: {error}"))
}

#[test]
fn the_synchronous_substrate_refuses_a_pair_it_cannot_grant_at_once() {
    let mut ledger = InvocationLedger::new();
    assert!(
        ledger.slots().is_empty(),
        "a process starts with an empty slot table"
    );
    let holder = probe("claude", 0);
    let later = probe("claude", 1);
    ledger
        .register_at_once(&holder, Some((pair("claude"), &Standing::preflight())))
        .expect("the first pair");
    assert!(ledger.slots().holds(&holder));

    let refused = ledger
        .register_at_once(&later, Some((pair("claude"), &Standing::preflight())))
        .expect_err("a pair a leaked hold keeps cannot be granted at once");
    let message = refused.to_string();
    assert!(
        message.contains(
            "The coordinator never blocks on an entitlement, provisional reservation, or slot"
        ),
        "the refusal carries INV-18's sentence: {message}"
    );
    assert!(
        message.contains(&holder.render()),
        "and names the hold: {message}"
    );
    assert!(
        ledger.slots().holds(&holder),
        "the refusal must not disturb the held pair"
    );
    assert!(
        ledger.slots().pending().is_empty(),
        "the refused request was withdrawn rather than left waiting"
    );
    assert_eq!(
        (ledger.cancelled(), ledger.duplicates()),
        (1, 0),
        "registered and withdrawn exactly once"
    );

    settled(&mut ledger, &holder);
    let next = probe("claude", 2);
    ledger
        .register_at_once(&next, Some((pair("claude"), &Standing::preflight())))
        .expect("once the hold is released the next pair is granted at once");
    settled(&mut ledger, &next);
    assert!(ledger.balances());
}

#[test]
fn a_gate_and_the_shell_probe_are_refused_a_slot_pair() {
    let attempt = ids(1);
    let seq = SequenceIdentities::new(SequenceId(1));

    for (label, id) in [
        ("an attempt's gate", attempt.gate(0, 0)),
        ("a sequence's gate", seq.gate(0, 0)),
        (
            "the shell probe",
            PreflightIdentities::shell(0).expect("the shell probe"),
        ),
    ] {
        assert!(!is_slotted(&id), "{label} was classified as slotted");
        let mut ledger = InvocationLedger::new();
        let refused = ledger
            .register_slotted(&id, pair("claude"), &Standing::preflight())
            .expect_err("{label} was given a slot pair");
        assert!(
            refused.to_string().contains("acquires no slot"),
            "{label}: {refused}"
        );
        assert!(ledger.slots().is_empty(), "{label} left a pair held");
        ledger.register(&id).expect("and registers without one");
        assert_eq!(ledger.slots().granted(), 0, "{label} took a pair");
        settled(&mut ledger, &id);
        assert!(ledger.balances());
    }

    for (label, id) in [
        ("the worker", attempt.worker()),
        ("a review pass", attempt.review_pass(0, 0)),
        ("a re-ask", attempt.review_reask(0, 0)),
        ("an agent probe", probe("claude", 0)),
    ] {
        assert!(is_slotted(&id), "{label} was classified as non-slotted");
        let mut ledger = InvocationLedger::new();
        let refused = ledger
            .register(&id)
            .expect_err("{label} registered without its pair");
        assert!(
            refused.to_string().contains("registers with its pair"),
            "{label}: {refused}"
        );
        assert_eq!(ledger.registered(), 0, "{label}'s refusal registered it");
    }

    let agent_probe = probe("claude", 0);
    let mut ledger = InvocationLedger::new();
    assert_eq!(
        slotted(&mut ledger, &agent_probe, pair("claude")),
        Admission::Granted
    );
    assert_eq!(
        ledger
            .slots()
            .pair_of(&agent_probe)
            .map(|p| p.agent.as_str()),
        Some("claude"),
        "the agent probe held a pair the table cannot name"
    );
    settled(&mut ledger, &agent_probe);
    assert!(ledger.balances());
}

#[test]
fn waiting_pairs_are_granted_in_arrival_order_as_their_slots_are_released() {
    let mut ledger = InvocationLedger::new();
    let (first, second, third) = (probe("claude", 0), probe("claude", 1), probe("claude", 2));
    assert_eq!(
        slotted(&mut ledger, &first, pair("claude")),
        Admission::Granted
    );
    assert_eq!(
        slotted(&mut ledger, &second, pair("claude")),
        Admission::Pending
    );
    assert_eq!(
        slotted(&mut ledger, &third, pair("claude")),
        Admission::Pending
    );
    assert_eq!(ledger.slots().head(), Some(&second));
    assert_eq!(ledger.slots().pending(), vec![&second, &third]);

    assert_eq!(
        settled(&mut ledger, &first),
        vec![second.clone()],
        "the release grants the head, not a later arrival"
    );
    assert_eq!(ledger.running(), vec![second.render()]);
    assert_eq!(ledger.slots().head(), Some(&third));
    assert_eq!(settled(&mut ledger, &second), vec![third.clone()]);
    assert_eq!(settled(&mut ledger, &third), Vec::new());
    assert!(ledger.balances());
    assert_eq!(
        (ledger.slots().granted(), ledger.slots().released()),
        (3, 3)
    );
}

#[test]
fn a_waiting_head_reserves_every_slot_it_needs_so_no_later_request_starves_it() {
    let mut ledger = InvocationLedger::with_limits(limits(1, 1));
    let agent_holder = probe("claude", 0);
    let pool_holder = probe("codex", 0);
    assert_eq!(
        slotted(&mut ledger, &agent_holder, pooled("claude", "own")),
        Admission::Granted
    );
    assert_eq!(
        slotted(&mut ledger, &pool_holder, pooled("codex", "shared")),
        Admission::Granted
    );

    let head = probe("claude", 1);
    let later = probe("copilot", 0);
    assert_eq!(
        slotted(&mut ledger, &head, pooled("claude", "shared")),
        Admission::Pending,
        "the head waits for its agent and its pool"
    );
    assert_eq!(
        slotted(&mut ledger, &later, pooled("copilot", "shared")),
        Admission::Pending
    );
    assert_eq!(ledger.slots().reserved(), Some(&pooled("claude", "shared")));

    assert_eq!(
        settled(&mut ledger, &pool_holder),
        Vec::new(),
        "the pool slot the head waits for is reserved, so the later request that fits it now \
             is not granted it"
    );
    assert!(ledger.slots().is_pending(&later));

    assert_eq!(
        settled(&mut ledger, &agent_holder),
        vec![head.clone()],
        "once its agent frees the head takes both slots"
    );
    assert_eq!(ledger.slots().head(), Some(&later));
    assert_eq!(settled(&mut ledger, &head), vec![later.clone()]);
    assert_eq!(settled(&mut ledger, &later), Vec::new());
    assert!(ledger.balances());
}

#[test]
fn a_later_request_runs_past_a_waiting_head_only_when_it_takes_nothing_the_head_needs() {
    let mut ledger = InvocationLedger::with_limits(limits(1, 2));
    let running = probe("claude", 0);
    assert_eq!(
        slotted(&mut ledger, &running, pooled("claude", "shared")),
        Admission::Granted
    );
    let head = probe("claude", 1);
    assert_eq!(
        slotted(&mut ledger, &head, pooled("claude", "shared")),
        Admission::Pending,
        "the head waits for its agent"
    );

    let wants_the_heads_pool = probe("codex", 0);
    assert_eq!(
        slotted(
            &mut ledger,
            &wants_the_heads_pool,
            pooled("codex", "shared")
        ),
        Admission::Pending,
        "one of the pool's two slots is free and the head reserves it"
    );
    let wants_the_heads_agent = probe("claude", 2);
    assert_eq!(
        slotted(&mut ledger, &wants_the_heads_agent, pair("claude")),
        Admission::Pending
    );
    let disjoint = probe("copilot", 0);
    assert_eq!(
        slotted(&mut ledger, &disjoint, pooled("copilot", "own")),
        Admission::Granted,
        "a request taking nothing the head needs is backfilled past it"
    );
    let unpooled = probe("gemini", 0);
    assert_eq!(
        slotted(&mut ledger, &unpooled, pair("gemini")),
        Admission::Granted,
        "an agent without a pool takes its agent slot only"
    );
    assert_eq!(ledger.slots().held_by_pool("shared"), 1);

    assert_eq!(
        settled(&mut ledger, &running),
        vec![head.clone(), wants_the_heads_pool.clone()],
        "the release grants the head first, then the next arrival that now fits"
    );
    assert_eq!(ledger.slots().head(), Some(&wants_the_heads_agent));
    assert_eq!(
        settled(&mut ledger, &head),
        vec![wants_the_heads_agent.clone()]
    );
    for id in [
        &wants_the_heads_pool,
        &wants_the_heads_agent,
        &disjoint,
        &unpooled,
    ] {
        settled(&mut ledger, id);
    }
    assert!(ledger.balances());
}

#[test]
fn a_cancelled_head_recomputes_the_reservation_and_a_duplicate_cancel_is_counted() {
    let mut ledger = InvocationLedger::with_limits(limits(1, 1));
    let agent_holder = probe("claude", 0);
    let pool_holder = probe("codex", 0);
    slotted(&mut ledger, &agent_holder, pooled("claude", "own"));
    slotted(&mut ledger, &pool_holder, pooled("codex", "shared"));
    let head = probe("claude", 1);
    let later = probe("copilot", 0);
    slotted(&mut ledger, &head, pooled("claude", "shared"));
    slotted(&mut ledger, &later, pooled("copilot", "shared"));
    settled(&mut ledger, &pool_holder);
    assert!(
        ledger.slots().is_pending(&later),
        "the head's reservation holds the freed pool slot"
    );

    assert_eq!(
        ledger.cancel(&head).expect("the head is withdrawn"),
        vec![later.clone()],
        "withdrawing the head moves the reservation, and the new head fits"
    );
    assert_eq!(ledger.slots().head(), None);
    assert!(ledger.slots().holds(&later));

    assert_eq!(
        ledger.cancel(&head).expect("a duplicate is not an error"),
        Vec::new(),
        "a duplicate cancel grants nothing"
    );
    assert_eq!(ledger.duplicates(), 1, "and is counted");
    assert!(
        ledger.slots().holds(&later) && ledger.slots().holds(&agent_holder),
        "and releases nothing"
    );
    assert_eq!(ledger.slots().held_by_pool("shared"), 1);

    settled(&mut ledger, &agent_holder);
    settled(&mut ledger, &later);
    assert!(ledger.balances());
}

#[test]
fn a_pending_invocation_cannot_complete_and_cancelling_it_withdraws_it() {
    let mut ledger = InvocationLedger::new();
    let holder = probe("claude", 0);
    let waiting = probe("claude", 1);
    slotted(&mut ledger, &holder, pair("claude"));
    assert_eq!(
        slotted(&mut ledger, &waiting, pair("claude")),
        Admission::Pending
    );
    assert_eq!(ledger.pending(), vec![waiting.render()]);

    let refused = ledger
        .complete(&waiting)
        .expect_err("no process of a waiting request ran");
    assert!(
        refused
            .to_string()
            .contains("still waiting for its slot pair"),
        "{refused}"
    );
    assert!(
        ledger.slots().is_pending(&waiting),
        "the refusal withdrew it"
    );

    assert_eq!(ledger.cancel(&waiting).expect("withdrawn"), Vec::new());
    assert!(!ledger.slots().is_pending(&waiting));
    settled(&mut ledger, &holder);
    assert!(ledger.balances());
    assert_eq!(
        (ledger.completed(), ledger.cancelled()),
        (1, 1),
        "one ran, one was withdrawn before it was granted"
    );
}

#[test]
fn a_duplicate_settlement_releases_no_pair_twice_and_no_count_goes_negative() {
    let mut ledger = InvocationLedger::with_limits(limits(2, 2));
    let first = probe("claude", 0);
    let second = probe("claude", 1);
    slotted(&mut ledger, &first, pooled("claude", "shared"));
    slotted(&mut ledger, &second, pooled("claude", "shared"));
    assert_eq!(ledger.slots().held_by_agent("claude"), 2);

    settled(&mut ledger, &first);
    for duplicate in 0..3 {
        assert_eq!(
            ledger.complete(&first).expect("a duplicate completion"),
            Vec::new()
        );
        assert_eq!(ledger.cancel(&first).expect("a late cancel"), Vec::new());
        assert_eq!(
            ledger.slots().held_by_agent("claude"),
            1,
            "duplicate {duplicate} released the second invocation's slot"
        );
        assert!(ledger.slots().holds(&second));
    }
    assert_eq!(ledger.duplicates(), 6);
    assert_eq!(ledger.slots().released(), 1, "released exactly once");

    settled(&mut ledger, &second);
    assert_eq!(
        (
            ledger.slots().held_by_agent("claude"),
            ledger.slots().held_by_pool("shared")
        ),
        (0, 0)
    );
    assert!(ledger.balances());
}

#[test]
fn slot_limits_of_zero_are_refused_and_the_default_follows_max_parallel() {
    assert!(SlotLimits::new(0, 1).is_err());
    assert!(SlotLimits::new(1, 0).is_err());
    let three = SlotLimits::defaulted(3);
    assert_eq!((three.per_agent(), three.per_pool()), (3, 3));
    assert_eq!(SlotLimits::defaulted(1), SlotLimits::WIDTH_ONE);
    assert_eq!(
        SlotLimits::defaulted(0),
        SlotLimits::WIDTH_ONE,
        "the fold refuses max_parallel = 0 at run_started, so the floor never binds a run"
    );
    assert_eq!(SlotTable::new().limits(), SlotLimits::WIDTH_ONE);
}

#[test]
fn a_reservation_is_asserted_singly_and_settles_exactly_once() {
    let mut r = Reservations::new();
    assert!(r.is_empty(), "a process starts with no reservation");
    assert!(r.balances());

    r.take(KEY, ReservationKind::Dispatch).expect("the first");
    assert_eq!(r.entitlements_held(), 1, "dispatch holds {{pipeline}}");
    assert!(
        r.take(OTHER, ReservationKind::Dispatch).is_err(),
        "the sequential form took a second reservation"
    );
    assert!(!r.balances(), "an outstanding reservation cannot balance");

    r.convert(KEY, ReservationKind::Dispatch)
        .expect("converted at its append");
    assert!(r.balances());
    r.convert(KEY, ReservationKind::Dispatch)
        .expect("a duplicate conversion is ignored, not refused");
    r.cancel(KEY, ReservationKind::Dispatch)
        .expect("and so is a stale cancel");
    assert_eq!(
        (r.converted(), r.cancelled(), r.duplicates()),
        (1, 0, 2),
        "settled once; the two later operations were counted and released nothing"
    );
    assert!(r.balances());
}

#[test]
fn a_reservation_settled_under_the_wrong_name_is_refused() {
    let mut r = Reservations::new();
    r.take(KEY, ReservationKind::Retry)
        .expect("a retry reservation");

    assert!(
        r.convert(OTHER, ReservationKind::Retry).is_err(),
        "a task that never reserved"
    );
    assert!(
        r.convert(KEY, ReservationKind::Dispatch).is_err(),
        "wrong kind"
    );
    assert!(
        !r.is_empty(),
        "a refused settlement must not release the hold"
    );
    assert_eq!(r.duplicates(), 0, "a refusal is not a duplicate");

    r.cancel(KEY, ReservationKind::Retry)
        .expect("the right name");
    assert!(r.balances());
}

#[test]
fn cancel_any_releases_an_unnamed_reservation_and_reports_whether_there_was_one() {
    let mut r = Reservations::new();
    assert!(!r.cancel_any(), "nothing was held");

    r.take(KEY, ReservationKind::Integration)
        .expect("an integration reservation");
    assert_eq!(
        r.entitlements_held(),
        2,
        "integration holds {{pipeline, merge}}, not {{pipeline}}"
    );
    assert!(
        r.cancel_any(),
        "the poisoned-fold path cancels what it holds"
    );
    assert!(r.balances());
    assert!(!r.cancel_any());
}

#[test]
fn the_invocation_ledger_refuses_aliasing_and_counts_duplicate_settlements() {
    let mut ledger = InvocationLedger::new();
    let gate = ids(1).gate(0, 0);

    assert!(ledger.balances(), "an empty ledger balances");
    ledger.register(&gate).expect("the first registration");
    assert!(!ledger.balances(), "a running invocation is unsettled");
    assert_eq!(ledger.running(), vec![gate.render()]);

    assert!(
        ledger.register(&gate).is_err(),
        "two processes were given one identity"
    );

    ledger.complete(&gate).expect("settled");
    assert!(ledger.balances());
    assert_eq!(ledger.duplicates(), 0);

    ledger.complete(&gate).expect("a duplicate is not an error");
    ledger.cancel(&gate).expect("nor is a late cancel");
    assert_eq!(ledger.duplicates(), 2);
    assert!(ledger.balances());
}

#[test]
fn settling_an_unregistered_invocation_is_refused() {
    let mut ledger = InvocationLedger::new();
    let gate = ids(1).gate(0, 0);
    assert!(ledger.complete(&gate).is_err());
    assert!(ledger.cancel(&gate).is_err());
    assert_eq!(ledger.duplicates(), 0);
}

#[test]
fn cancel_all_running_settles_every_in_flight_invocation() {
    let mut ledger = InvocationLedger::new();
    let attempt = ids(1);
    let gate = attempt.gate(0, 0);
    let finished = attempt.gate(1, 0);
    let holder = probe("claude", 0);
    let waiting = probe("claude", 1);

    ledger.register(&gate).expect("registered");
    ledger.register(&finished).expect("registered");
    slotted(&mut ledger, &holder, pair("claude"));
    assert_eq!(
        slotted(&mut ledger, &waiting, pair("claude")),
        Admission::Pending
    );
    ledger
        .complete(&finished)
        .expect("one finished before the error");
    assert_eq!(ledger.running().len(), 2);

    assert_eq!(
        ledger.cancel_all_running(),
        3,
        "the two running and the one waiting are cancelled, the finished one is not re-settled"
    );
    assert!(ledger.balances());
    assert!(ledger.running().is_empty() && ledger.pending().is_empty());
    assert!(
        ledger.slots().is_empty(),
        "the held pair was released and the waiting request withdrawn without a grant"
    );
    assert_eq!(
        ledger.slots().granted(),
        1,
        "the waiting request was never granted on the way out"
    );
    assert_eq!(
        ledger.duplicates(),
        0,
        "cancelling a running invocation is not a duplicate settlement"
    );
}

#[test]
fn a_pipelines_ledger_leaves_each_running_invocation_to_the_end_that_establishes_its_process_gone()
{
    let gate = ids(1).gate(0, 0);
    let unresolved = probe("claude", 0);
    let gone = probe("codex", 0);
    let waiting = probe("claude", 1);
    let mut inline = InvocationLedger::with_limits(limits(1, 1));
    let mut piped = InvocationLedger::for_pipelines(limits(1, 1));
    for ledger in [&mut inline, &mut piped] {
        ledger.register(&gate).expect("registered");
        slotted(ledger, &unresolved, pair("claude"));
        slotted(ledger, &gone, pair("codex"));
        assert_eq!(
            slotted(ledger, &waiting, pair("claude")),
            Admission::Pending
        );
    }

    assert_eq!(
        inline.cancel_after_append_error(),
        4,
        "where the ledger's owner ran every invocation itself, nothing it holds is running a \
             process when it appends: the three running and the one waiting are settled at once"
    );
    assert!(inline.balances());

    assert_eq!(
        piped.cancel_after_append_error(),
        1,
        "where pipelines run the invocations, only the waiting request is withdrawn: no process \
             of it ran"
    );
    let names = |ids: &[&InvocationId]| -> Vec<String> {
        let mut names: Vec<String> = ids.iter().map(|id| id.render()).collect();
        names.sort();
        names
    };
    assert_eq!(
        piped.running(),
        names(&[&gate, &unresolved, &gone]),
        "the running ones stay registered until their ends are reported"
    );
    assert!(
        piped.slots().holds(&unresolved)
            && piped.slots().holds(&gone)
            && piped.slots().pending().is_empty()
            && !piped.balances(),
        "and keep their pairs: the ledger reports no release and no balance it has not observed"
    );

    for (id, end) in [
        (&gate, InvocationEnd::Completed),
        (
            &gone,
            InvocationEnd::Failed {
                fate: ProcessFate::Gone,
                detail: "cancelled; the process is gone".to_owned(),
            },
        ),
        (
            &unresolved,
            InvocationEnd::Failed {
                fate: ProcessFate::Unresolved,
                detail: "cancelled; termination not established".to_owned(),
            },
        ),
    ] {
        assert!(
            piped
                .end(id, &end)
                .unwrap_or_else(|error| panic!("`{id}` ends: {error}"))
                .is_empty(),
            "nothing is waiting, so no end grants anything"
        );
    }
    assert_eq!(
        piped.running(),
        names(&[&unresolved]),
        "the end that did not establish its process gone keeps its registration"
    );
    assert!(piped.slots().holds(&unresolved) && !piped.slots().holds(&gone));
    assert_eq!(
        (piped.completed(), piped.cancelled(), piped.duplicates()),
        (1, 2, 0),
        "each was settled once, by its own end or its withdrawal"
    );
    assert!(!piped.balances());
}
