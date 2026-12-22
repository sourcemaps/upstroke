#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::time::Duration;

use crate::agent::proc::termination::{BackstopHold, EndingRest, arm_container_reaper};
use crate::agent::proc::test_support::Isolated;
use crate::topology::effects::ProcessSite;

pub(in crate::agent::proc) const CONTAINER_REAPER_CHILD_BOUND: Duration = Duration::from_secs(120);

pub(in crate::agent::proc) const CONTAINER_REAPER_PROGRAM: &str =
    "UPSTROKE_TEST_CONTAINER_REAPER_PROGRAM";

pub(in crate::agent::proc) const CONTAINER_REAPER_RUN_DIR: &str =
    "UPSTROKE_TEST_CONTAINER_REAPER_RUN_DIR";

pub(in crate::agent::proc) fn run_isolated(
    child: &str,
    vars: &[(&str, &std::ffi::OsStr)],
    bound: Duration,
) -> Isolated {
    crate::agent::proc::test_support::run_test_isolated(
        &format!("agent::proc::termination::tests::{child}"),
        vars,
        bound,
    )
}

pub(in crate::agent::proc) fn a_container_scope(
    program: &std::path::Path,
) -> crate::runner::container::census::ReaperContainerScope {
    crate::runner::container::census::ReaperContainerScope::new(
        program,
        std::path::Path::new("/nonexistent/upstroke-container-reaper/private"),
        "01KZFUACONTAINERREAPER0001",
    )
    .expect("a well-formed scope")
}

#[test]
fn a_container_reaper_is_armed_only_at_the_terminate_site() {
    let refused = arm_container_reaper(
        ProcessSite::Spawn,
        &a_container_scope(std::path::Path::new("/usr/bin/true")),
        BackstopHold::Unleased,
    );
    assert!(
        refused
            .as_ref()
            .err()
            .is_some_and(|error| error.to_string().contains("requires Process.Terminate")),
        "a container reaper is forked only at Process.Terminate: {:?}",
        refused.err()
    );
}

#[test]
fn a_container_reaper_rests_once_between_its_ending_polls_and_a_host_reaper_as_before() {
    let ended = run_isolated(
        "container_and_host_reaper_rests_child",
        &[],
        CONTAINER_REAPER_CHILD_BOUND,
    );
    assert!(
        ended.status.is_some_and(|status| status.success())
            && ended.stdout.contains("the host reaper is cancelled"),
        "the isolated caller armed and dropped a container reaper, and spawned and \
         cancelled a host reaper: {ended}"
    );
    assert!(
        ended.stdout.contains(&format!(
            "rests: container {:?}, host {:?}",
            Some(EndingRest::SingleAttempt),
            EndingRest::Resuming
        )),
        "a container reaper's bounded endings rest once between their polls, so an \
         interrupted rest goes back to the deadline; a host reaper's rest as they did: \
         {ended}"
    );
}

#[test]
fn a_container_reapers_failed_cancellation_ends_its_caller_through_the_signal_monitor() {
    use std::os::unix::process::ExitStatusExt;
    let ended = run_isolated(
        "container_reaper_whose_cancellation_fails_child",
        &[],
        CONTAINER_REAPER_CHILD_BOUND,
    );
    assert_eq!(
        ended.status.and_then(|status| status.signal()),
        Some(libc::SIGTERM),
        "the container-only caller went on after its reaper's CANCEL failed: {ended}"
    );
    assert!(
        ended
            .stdout
            .contains("signal monitor installed by arming: true"),
        "arming the container reaper is what installed the monitor: {ended}"
    );
    assert!(
        ended.stdout.contains("the killed reaper was collected"),
        "the isolated caller collected the reaper it killed before it dropped the guard: \
         {ended}"
    );
}

#[test]
fn an_armed_container_reaper_holds_no_cleanup_lease() {
    let parent = std::env::temp_dir();
    let tree = crate::rundir::scratch_tree::acquire(&parent, "container-reaper-lease")
        .unwrap_or_else(|refusal| panic!("a scratch tree under {}: {refusal:?}", parent.display()));
    let public = tree.path().join("run");
    crate::workspace_manager::fixture::create_dir(&public);
    let ended = run_isolated(
        "container_reaper_lease_child",
        &[(CONTAINER_REAPER_RUN_DIR, public.as_os_str())],
        CONTAINER_REAPER_CHILD_BOUND,
    );
    assert!(
        ended.status.is_some_and(|status| status.success()),
        "the isolated caller ended: {ended}"
    );
    assert!(
        ended.stdout.contains(
            "a host reaper held the lease: true; released after it: true; not held \
             while the container reaper is armed: true"
        ),
        "a host reaper forked inside the run's cleanup scope holds R28, and a container \
         reaper armed inside it holds none: {ended}"
    );
}

#[test]
fn a_container_reaper_stopped_after_acknowledging_its_cancel_does_not_wedge_its_caller() {
    let ended = run_isolated(
        "container_reaper_stopped_after_its_acknowledgement_child",
        &[],
        Duration::from_secs(60),
    );
    assert!(
        ended.status.is_some_and(|status| status.success())
            && ended
                .stdout
                .contains("the stopped stand-in was collected: true"),
        "a container reaper stopped between its CANCEL acknowledgement and its exit held \
         its caller's drop: {ended}"
    );
}

#[cfg(target_os = "linux")]
pub(in crate::agent::proc) const CONTAINER_REAPER_WAIT: &str =
    "UPSTROKE_TEST_CONTAINER_REAPER_WAIT";

#[cfg(target_os = "linux")]
#[test]
fn a_container_reaper_stopped_after_acknowledging_its_cancel_ends_its_caller_with_every_rest_refused()
 {
    let mut held = Vec::new();
    for through in ["number", "identity"] {
        let ended = run_isolated(
            "container_reaper_stopped_after_its_acknowledgement_with_its_rests_refused_child",
            &[(CONTAINER_REAPER_WAIT, std::ffi::OsStr::new(through))],
            Duration::from_secs(30),
        );
        let returned = ended.status.is_some_and(|status| status.success())
            && ended.stdout.contains(&format!(
                "through the {through}, every rest refused, the drop returned after"
            ))
            && ended
                .stdout
                .contains("the stopped stand-in was collected: true")
            && ended
                .stdout
                .contains("the harness's bounded wait came back after");
        if !returned {
            held.push(format!("through the {through}: {ended}"));
        }
    }
    assert!(
        held.is_empty(),
        "a container reaper stopped between its CANCEL acknowledgement and its exit held \
         its caller's drop while every rest of the caller's thread was refused: {held:#?}"
    );
}

#[cfg(target_os = "linux")]
pub(in crate::agent::proc) const CHILD_THAT_OUTLIVES_ITS_KILL_LIFE: Duration =
    Duration::from_secs(60);

#[cfg(target_os = "linux")]
#[test]
fn the_watchdog_fails_its_test_rather_than_wait_for_a_child_its_kill_did_not_end() {
    let ended = run_isolated(
        "watchdog_whose_kill_is_refused_child",
        &[],
        CONTAINER_REAPER_CHILD_BOUND,
    );
    let took = ended
        .stdout
        .split("the watchdog ended its run after ")
        .nth(1)
        .and_then(|rest| rest.split(" ms").next())
        .and_then(|ms| ms.parse::<u64>().ok())
        .map(Duration::from_millis);
    assert!(
        ended.status.is_some_and(|status| status.success()) && took.is_some(),
        "the isolated caller ended and said when its watchdog did: {ended}"
    );
    assert!(
        took.is_some_and(|took| took < CHILD_THAT_OUTLIVES_ITS_KILL_LIFE / 2)
            && ended.stdout.contains("still not collectable"),
        "a watchdog whose SIGKILL did not end its child waited for the child to end by \
         itself instead of failing its test once its collection bound had passed: {ended}"
    );
}
