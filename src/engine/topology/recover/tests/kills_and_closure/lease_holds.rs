#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

#[cfg(unix)]
use super::*;

#[cfg(unix)]
pub(super) fn run_a_resume_over_a_creation_prefix_waits_out_a_lease_copy_a_sibling_fork_kept_from_its_ref_write()
 {
    a_resume_over_a_creation_that_stopped_after_its_marker_was_removed_converges(
        true,
        "creation-stopped-at-p8-sibling-copy",
        &|fixture| {
            let parked = crate::workspace_manager::fixture::ParkedFork::holding_the_lease_of(
                &fixture.public(),
            );
            assert!(
                rundir::observe_cleanup_hold(&fixture.public(), &mut NoHooks),
                "the parked fork's copy alone holds the lease the prefix's ref write took"
            );
            fixture.release_once_held.replace(Some(parked));
        },
    );
}

#[cfg(unix)]
pub(super) fn run_a_lease_copy_a_sibling_fork_kept_from_the_first_resume_is_waited_out_before_its_death_is_read()
 {
    use crate::workspace_manager::fixture::ParkedFork;

    let tag = "first-dies-sibling-copy";
    let fixture = Fixture::healthy(tag);
    let (_, handle) = resume_as(
        &fixture,
        FIRST_RESUMER,
        &runtime_holding_the_record(),
        &mut HarnessTopologyHooks::new(harness()),
    )
    .expect("the run's first resume");
    drop(handle);
    let parked = ParkedFork::holding_the_lease_of(&fixture.public());
    let holder = parked.pid();
    assert!(
        rundir::is_running(&fixture.public()),
        "the copy the parked fork {holder} keeps reads the run as held, in one observation"
    );
    fixture.release_once_held.replace(Some(parked));
    assert_no_process_holds_the_run(&fixture, tag);
    let Some((released_at, status)) = fixture.holder_released.get() else {
        panic!(
            "the wait observed the copy held and, from inside that observation, released the \
             fork {holder}: without the wait there is no observation and no release"
        );
    };
    assert_eq!(
        released_at, 1,
        "the wait's first observation read the copy held, and the run was read after the release"
    );
    assert!(
        status.success(),
        "the released fork exited cleanly: {status:?}"
    );
}

#[cfg(unix)]
pub(super) fn run_a_lease_copy_that_outlives_the_bound_still_fails_the_first_incarnations_death() {
    use crate::workspace_manager::fixture::ParkedFork;

    let tag = "first-dies-copy-past-bound";
    let fixture = Fixture::healthy(tag);
    let (_, handle) = resume_as(
        &fixture,
        FIRST_RESUMER,
        &runtime_holding_the_record(),
        &mut HarnessTopologyHooks::new(harness()),
    )
    .expect("the run's first resume");
    drop(handle);
    fixture.release_bound.set(Duration::from_millis(500));
    let parked = ParkedFork::holding_the_lease_of(&fixture.public());
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert_no_process_holds_the_run(&fixture, tag);
    }));
    assert!(
        parked.is_alive(),
        "the copy's holder {} lived through the whole bound",
        parked.pid()
    );
    drop(parked);
    let message = failed
        .expect_err("a copy that outlives the bound fails the observation")
        .downcast::<String>()
        .map(|text| *text)
        .unwrap_or_default();
    assert!(
        message.contains(&format!("{tag}: and no process holds the run"))
            && message.contains("CleanupHoldPastBound")
            && message.contains("cleanup.lock"),
        "the failure names the lease's expired wait and the lease the run lock's acquisition \
         refused on: {message}"
    );
}

#[cfg(unix)]
pub(super) fn run_a_lease_observation_that_fails_still_fails_the_first_incarnations_death_at_once()
{
    use crate::workspace_manager::fixture::unreadable_until_read_held;

    let tag = "first-dies-lease-unobservable";
    let fixture = Fixture::healthy(tag);
    let (_, handle) = resume_as(
        &fixture,
        FIRST_RESUMER,
        &runtime_holding_the_record(),
        &mut HarnessTopologyHooks::new(harness()),
    )
    .expect("the run's first resume");
    drop(handle);
    let public = fixture.public();
    if let Err(held) = wait_for_cleanup_hold_release_within(&public, RELEASE_BOUND) {
        panic!("this process's own copies of the lease are released first: {held}");
    }
    assert!(
        !rundir::is_running(&public),
        "no process holds the run, and no observation of it fails, before the lease is made \
         unreadable"
    );
    fixture.release_bound.set(Duration::from_millis(500));
    let unreadable = unreadable_until_read_held(&public.join("cleanup.lock"));
    assert!(
        rundir::is_running(&public),
        "production reads a lease it cannot inspect as held, fail-closed"
    );
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert_no_process_holds_the_run(&fixture, tag);
    }));
    assert!(
        unreadable.never_read_held(),
        "no observation read the unreadable lease as a holder: a wait that did put its mode back \
         and passed on the next"
    );
    drop(unreadable);
    let message = failed
        .expect_err("an observation that fails fails the first incarnation's death")
        .downcast::<String>()
        .map(|text| *text)
        .unwrap_or_default();
    assert!(
        message.contains(&format!("{tag}: and no process holds the run")),
        "the failure is the observation's, made at once: {message}"
    );
}

#[cfg(unix)]
pub(super) fn run_a_lease_observation_that_fails_still_fails_a_creation_prefixs_first_resume_at_once()
 {
    use crate::workspace_manager::fixture::{UnreadableUntilReadHeld, unreadable_until_read_held};

    let armed: RefCell<Option<UnreadableUntilReadHeld>> = RefCell::new(None);
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        a_resume_over_a_creation_that_stopped_after_its_marker_was_removed_converges(
            true,
            "creation-stopped-at-p8-lease-unobservable",
            &|fixture| {
                let public = fixture.public();
                if let Err(held) = wait_for_cleanup_hold_release_within(&public, RELEASE_BOUND) {
                    panic!("this process's own copies of P8's lease are released first: {held}");
                }
                assert!(
                    !rundir::observe_cleanup_hold(&public, &mut NoHooks),
                    "the lease is free, and its observation does not fail, before it is made \
                     unreadable"
                );
                fixture.release_bound.set(Duration::from_millis(500));
                armed.replace(Some(unreadable_until_read_held(
                    &public.join("cleanup.lock"),
                )));
                assert!(
                    rundir::observe_cleanup_hold(&public, &mut NoHooks),
                    "production reads a lease it cannot inspect as held, fail-closed"
                );
            },
        );
    }));
    let message = failed.err().map(|payload| {
        payload
            .downcast::<String>()
            .map(|text| *text)
            .unwrap_or_default()
    });
    let Some(unreadable) = armed.into_inner() else {
        panic!("the body reached its resume, having made the lease unreadable: {message:?}");
    };
    assert!(
        unreadable.never_read_held(),
        "no observation read the unreadable lease as a holder: a wait that did put its mode back, \
         and the resume converged"
    );
    drop(unreadable);
    let message =
        message.expect("an observation that fails fails the creation prefix's first resume");
    assert!(
        message.contains("cleanup lease"),
        "the failure is the lease observation's, made at once: {message}"
    );
}

#[cfg(unix)]
pub(super) fn run_a_lease_copy_that_outlives_the_bound_still_refuses_a_creation_prefixs_first_resume()
 {
    use crate::workspace_manager::fixture::ParkedFork;

    let parked: RefCell<Option<ParkedFork>> = RefCell::new(None);
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        a_resume_over_a_creation_that_stopped_after_its_marker_was_removed_converges(
            true,
            "creation-stopped-at-p8-copy-past-bound",
            &|fixture| {
                fixture.release_bound.set(Duration::from_millis(500));
                parked.replace(Some(ParkedFork::holding_the_lease_of(&fixture.public())));
            },
        );
    }));
    let Some(parked) = parked.into_inner() else {
        panic!("the body reached its resume, with a copy of P8's lease parked before it");
    };
    assert!(
        parked.is_alive(),
        "the copy's holder {} lived through the whole bound",
        parked.pid()
    );
    drop(parked);
    let message = failed
        .expect_err("a copy that outlives the bound refuses the resume")
        .downcast::<String>()
        .map(|text| *text)
        .unwrap_or_default();
    assert!(
        message.contains("still has a process of its own alive")
            && message.contains("still held after the full 500ms bound"),
        "the production refusal, with the wait's report that its whole bound ran out: {message}"
    );
}
