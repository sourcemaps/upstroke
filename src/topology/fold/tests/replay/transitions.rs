use super::*;

pub(super) fn run_an_attributed_design_defect_folds_to_no_derived_state() {
    let mut fold = started();
    merge_task(&mut fold, ALPHA, 0, 0);
    let before = fold.state().cloned();
    let attributed = [
        DesignDefect::discovered(
            QuestionId::from("q-design"),
            "  the contract is ambiguous  ".to_owned(),
            "  ask the designer  ".to_owned(),
        ),
        DesignDefect::convicted(
            QuestionId::from("q-design"),
            "  the contract is ambiguous  ".to_owned(),
            "  ask the designer  ".to_owned(),
            "design checklist item 2".to_owned(),
        )
        .expect("a cited conviction"),
    ];
    for data in attributed {
        let event = ev(TopologyEventBody::DesignDefect { data });
        let delta = fold
            .plan_transition(&event)
            .unwrap_or_else(|error| panic!("an attributed design_defect must apply: {error}"));
        assert!(
            matches!(delta.derived, Derived::None),
            "the fold derives nothing from the record, attributed or not"
        );
        fold.apply_delta(delta);
        assert_eq!(
            fold.state().cloned(),
            before,
            "the record changes no state, whatever it carries"
        );
    }
}

pub(super) fn run_a_poisoned_fold_refuses_every_transition() {
    let mut fold = started();
    merge_task(&mut fold, ALPHA, 0, 0);
    fold.poison();
    assert!(fold.is_poisoned());
    for event in every_kind() {
        assert_eq!(
            refuse(&fold, &event),
            FoldError::Poisoned,
            "`{}` was folded into a poisoned state",
            event.body.kind()
        );
    }
    let mut clean = started();
    merge_task(&mut clean, ALPHA, 0, 0);
    assert!(
        clean
            .plan_transition(&raised("q-park-Ünicode", ZETA))
            .is_ok(),
        "the same event applies to the same state when it is not poisoned"
    );
}

pub(super) fn run_a_delta_carries_the_exact_event_it_was_checked_against() {
    let base = sha("base");
    let mut fold = TopologyFold::new(inputs());
    for event in [
        run_started_event(),
        dispatch(ZETA, 0, &base),
        raised("q-park-Ünicode", ALPHA),
        ev(TopologyEventBody::CapacitySnapshot {
            data: CapacitySnapshot {
                strategy: "  Least-Loaded  ".to_owned(),
                pools: Vec::new(),
            },
        }),
    ] {
        let delta = fold
            .plan_transition(&event)
            .unwrap_or_else(|error| panic!("`{}` must apply: {error}", event.body.kind()));
        assert_eq!(
            delta.event(),
            &event,
            "`{}` was checked against a copy of itself",
            event.body.kind()
        );
        assert_eq!(
            serde_json::to_string(delta.event()).expect("serialize"),
            serde_json::to_string(&event).expect("serialize"),
            "`{}` would be appended as different bytes from the ones checked",
            event.body.kind()
        );
        fold.apply_delta(delta);
    }
}

const ASK: fn(&TopologyFold, &TopologyEvent) -> Result<TopologyDelta, FoldError> =
    TopologyFold::plan_transition;

pub(super) fn run_a_refused_transition_changes_nothing() {
    let mut fold = started();
    merge_task(&mut fold, ALPHA, 0, 0);
    let before = fold.state().cloned();
    let mut refused = 0_usize;
    for event in every_kind() {
        if ASK(&fold, &event).is_err() {
            refused += 1;
        }
    }
    assert!(
        refused > 1,
        "this state has to refuse more than one kind, or the sweep asked nothing: {refused}"
    );
    assert_eq!(
        fold.state().cloned(),
        before,
        "asking whether an event applies must not apply it"
    );

    let question = raised("q-park-Ünicode", ZETA);
    let delta = ASK(&fold, &question).expect("a question on a pending task applies");
    assert_eq!(
        fold.state().cloned(),
        before,
        "and asking about an event that does apply must not apply it either"
    );
    fold.apply_delta(delta);
    assert_ne!(
        fold.state().cloned(),
        before,
        "applying the delta left the state where asking did, so the two assertions above are \
         satisfied by a comparison that cannot see a change rather than by a reader that does \
         not make one"
    );
}
