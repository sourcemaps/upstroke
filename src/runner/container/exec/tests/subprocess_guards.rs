#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]
#[cfg(unix)]
use super::helpers::FIXTURE_CHILD_BOUND;
#[cfg(target_os = "linux")]
use super::helpers::LEASE_KILL_ROOT;
use super::helpers::gate_id;
use crate::runner::container::view::fixtures as repo;
use crate::runner::{Runner as _, gate_request, host};
use std::time::Duration;

#[cfg(unix)]
pub(super) const UNRESOLVED_REMOVAL_PATH: &str = "UPSTROKE_TEST_UNRESOLVED_REMOVAL_PATH";

#[cfg(unix)]
pub(super) const UNRESOLVED_REMOVAL_ENDING: &str = "UPSTROKE_TEST_UNRESOLVED_REMOVAL_ENDING";

#[cfg(unix)]
pub(super) fn unresolved_removal_in_an_owned_helper(cancelled: bool) {
    let path = if cancelled { "cancelled" } else { "completed" };
    for ending in ["return", "unwind"] {
        let ended = crate::agent::proc::test_support::run_test_isolated(
            "runner::container::exec::tests::unresolved_removal_child",
            &[
                (UNRESOLVED_REMOVAL_PATH, std::ffi::OsStr::new(path)),
                (UNRESOLVED_REMOVAL_ENDING, std::ffi::OsStr::new(ending)),
            ],
            FIXTURE_CHILD_BOUND,
        );
        assert!(
            ended.status.is_some_and(|status| status.success())
                && ended.stdout.contains("1 passed")
                && ended
                    .stderr
                    .matches("collected retained mock reaper ")
                    .count()
                    == 1
                && ended
                    .stderr
                    .matches("collected isolated job-control guard ")
                    .count()
                    == 1
                && ended
                    .stderr
                    .matches("isolated helper has no direct children (ECHILD)")
                    .count()
                    == 1,
            "{path}/{ending}: the owned helper must prove the unresolved fate and collect its \
             retained reaper before succeeding: {ended}"
        );
        crate::workspace_manager::fixture::say(&format!("removal {path}/{ending}: {ended}"));
    }
}

#[cfg(unix)]
pub(super) const UNRESOLVED_PROCESS_CASE: &str = "UPSTROKE_TEST_UNRESOLVED_PROCESS_CASE";

#[cfg(unix)]
pub(super) const UNRESOLVED_PROCESS_ENDING: &str = "UPSTROKE_TEST_UNRESOLVED_PROCESS_ENDING";

#[cfg(unix)]
pub(super) fn unresolved_process_in_an_owned_helper(case: &str) {
    for ending in ["return", "unwind"] {
        let ended = crate::agent::proc::test_support::run_test_isolated(
            "runner::container::exec::tests::unresolved_process_child",
            &[
                (UNRESOLVED_PROCESS_CASE, std::ffi::OsStr::new(case)),
                (UNRESOLVED_PROCESS_ENDING, std::ffi::OsStr::new(ending)),
            ],
            FIXTURE_CHILD_BOUND,
        );
        assert!(
            ended.status.is_some_and(|status| status.success())
                && ended.stdout.contains("1 passed")
                && ended
                    .stderr
                    .matches("collected retained mock reaper ")
                    .count()
                    == 1
                && ended
                    .stderr
                    .matches("collected isolated job-control guard ")
                    .count()
                    == 1
                && ended
                    .stderr
                    .matches("isolated helper has no direct children (ECHILD)")
                    .count()
                    == 1,
            "{case}/{ending}: the owned helper must prove the fate and collect its retained \
             reaper before succeeding: {ended}"
        );
        crate::workspace_manager::fixture::say(&format!("{case}/{ending}: {ended}"));
    }
}

pub(super) fn review_timeouts_obey_the_platform_deadline_range() {
    let tree = repo::scratch("review-deadline-helper");
    let executable = std::env::current_exe().expect("the test binary");
    let command = crate::runner::CommandSpec::new(
        executable
            .to_str()
            .expect("the test binary has a UTF-8 path"),
    )
    .arg("runner::container::exec::tests::review_deadline_child")
    .arg("--exact")
    .arg("--ignored")
    .arg("--nocapture")
    .arg("--test-threads=1");
    let request = gate_request(
        command,
        tree.path().to_path_buf(),
        Duration::from_secs(120),
        gate_id(0),
    );
    let output = host::HostRunner::new()
        .run_blocking(&request)
        .expect("supervise the review deadline helper");
    assert!(
        !output.timed_out,
        "the review deadline helper exceeded its bound: {output:?}"
    );
    assert_eq!(output.code, Some(0), "{output:?}");
    assert!(
        output.stdout.contains("1 passed"),
        "the helper ran its assertions: {output:?}"
    );
}

/// A child that ends at once, for the focused ownership check of
/// [`RunningTestChild`]'s cleanup.
#[cfg(target_os = "linux")]
pub(super) fn a_child_that_ends_at_once() {}

/// [`RunningTestChild`] fails closed: with its child's status already taken by
/// another waiter, ending the handle signals nothing -- its own `try_wait`
/// answers `ECHILD`, so the group it would have signalled is not known to be
/// its own -- records that collection is not established, and answers `None`,
/// which the harnesses in `exec/tests.rs` (`lease_kill_harness_child`,
/// `handoff_harness_child`, and `running_test_child_ownership_harness_child`)
/// report as no collection.
#[cfg(target_os = "linux")]
pub(super) fn a_running_test_child_whose_status_another_waiter_took_is_neither_signalled_nor_credited()
 {
    let tree = repo::scratch("running-test-child-ownership");
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "runner::container::exec::tests::running_test_child_ownership_harness_child",
        &[(LEASE_KILL_ROOT, tree.path().as_os_str())],
        Duration::from_secs(120),
    );
    assert!(
        ended.status.is_some_and(|status| status.success()) && ended.stdout.contains("1 passed"),
        "the isolated harness ended: {ended}"
    );
    let said = format!("{}{}", ended.stdout, ended.stderr);
    for line in [
        "running test child collection: not established for ",
        "its own wait failed before any signal",
        "a handle whose child another waiter collected credited nothing: true",
    ] {
        assert!(said.contains(line), "missing `{line}`: {ended}");
    }
}
