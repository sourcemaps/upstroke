#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_r_o1_a_cross_kind_scrub_leaves_no_instance_of_either_slot_registered() {
    for earlier in [false, true] {
        let fixture = Fixture::created(&format!("r-o1-{earlier}"));
        let instances = CrossKindInstances::build(&fixture, earlier);
        assert_eq!(
            scrub_kind(&fixture.manager, &mut NoHooks, tasks_only)
                .expect("a torn snapshot registration does not wedge the task scrub"),
            1
        );
        assert_eq!(
            scrub_kind(&fixture.manager, &mut NoHooks, snapshots_only)
                .expect("the snapshot scrub converges"),
            1
        );
        instances.assert_converged(&fixture);
    }
}

pub(super) fn run_r_o2_a_cross_kind_scrub_stopped_at_any_phase_converges_with_no_instance_registered_with_one_instance_of_alpha()
 {
    stop_a_cross_kind_scrub_at_every_phase(false);
}

pub(super) fn run_r_o2_a_cross_kind_scrub_stopped_at_any_phase_converges_with_no_instance_registered_with_an_earlier_incarnations_instance()
 {
    stop_a_cross_kind_scrub_at_every_phase(true);
}

pub(super) fn run_r_o3_a_task_scrub_past_a_torn_registration_leaves_no_instance_registered() {
    for earlier in [false, true] {
        let fixture = Fixture::created(&format!("r-o3-{earlier}"));
        let alpha = fixture.task("alpha", 1);
        let bravo = fixture.task("bravo", 1);
        let mut tracked = vec![add_tracked(&fixture, &fixture.manager, &alpha)];
        if earlier {
            let earlier = of_incarnation(&fixture, "inc-0");
            tracked.push(add_tracked(&fixture, &earlier, &alpha));
        }
        let mut torn = add_tracked(&fixture, &fixture.manager, &bravo);
        torn.admin = tear_registration(&fixture.manager, &torn.checkout);
        assert_enumeration_dies_on(&fixture, &torn.admin);
        tracked.push(torn);
        assert_eq!(
            fixture.manager.intents().expect("intents"),
            vec![alpha.clone(), bravo.clone()],
            "the torn slot sorts second, behind an intent the scrub reaches first"
        );

        assert_eq!(
            scrub_kind(&fixture.manager, &mut NoHooks, tasks_only)
                .expect("one torn registration does not wedge the scrub of the others"),
            2
        );
        assert!(fixture.manager.intents().expect("intents").is_empty());
        for tracked in &tracked {
            assert!(
                !tracked.checkout.exists() && !tracked.admin.exists() && !tracked.intent.exists(),
                "{} is reclaimed with its registration and its intent",
                tracked.checkout.display()
            );
        }
        for slot in [&alpha, &bravo] {
            assert!(
                registered_instances_of(&fixture.manager, slot).is_empty(),
                "Git lists no instance of {slot:?}"
            );
        }
    }
}
