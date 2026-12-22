use super::*;

pub(super) fn run_the_registry_digest_does_not_widen_when_a_repair_is_registered() {
    let mut fold = started();
    merge_task(&mut fold, ALPHA, 0, 0);
    let before = fold.registry().expect("started").digest();
    let before_bytes = fold.registry().expect("started").canonical_bytes();
    assert_eq!(before, run_started().registry_digest);

    let spawn = repair_spawn(TaskKey(3), ALPHA, ALPHA);
    let registered = spawn.entry.clone();
    apply(&mut fold, &spawn_event(spawn));
    let registry = fold.registry().expect("started");
    assert_eq!(registry.len(), 4, "the repair joined the registry");
    assert_eq!(registry.originals_len(), 3);
    assert_eq!(
        registry.digest(),
        before,
        "registering a repair moved the value that authenticates the frozen plan"
    );

    let bytes = registry.canonical_bytes();
    assert_ne!(
        bytes, before_bytes,
        "a registered repair left the canonical serialization unchanged"
    );
    assert!(
        bytes.len() > before_bytes.len(),
        "the encoding did not grow by an entry"
    );
    let text = String::from_utf8_lossy(&bytes).into_owned();
    assert!(text.contains(registered.display_id.as_str()));
    assert!(text.contains("Repair the alpha rejection"));
    for agent in &registered.allowed_agents {
        assert!(
            text.contains(agent.as_str()),
            "the stored allow-list entry `{agent}` is not in the canonical encoding"
        );
    }

    assert_eq!(
        registry.get(TaskKey(3)),
        Some(&registered),
        "the registry stored something other than what the event carried"
    );
    assert_eq!(
        registry.get(TaskKey(3)).expect("the repair").allowed_agents,
        run_started().probed_agents,
        "the stored allow-list is the run's probe list"
    );
    let rung_agents: Vec<String> = registered
        .ladder
        .rungs
        .iter()
        .map(|rung| rung.agent.clone())
        .collect();
    assert_ne!(
        registry.get(TaskKey(3)).expect("the repair").allowed_agents,
        rung_agents,
        "the fixture's rung agents must differ from the probe list, or this proves nothing"
    );
    assert_eq!(
        registry.key_of(
            registry
                .get(TaskKey(3))
                .expect("the repair")
                .display_id
                .as_str()
        ),
        Some(TaskKey(3))
    );
}
