#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

/// Direct-hook adapter unit tests across the three excluded modules that record
/// into `HookHarness` without executing a production containment funnel.
const REQUIRED_EXCLUDED_ADAPTER_TESTS: &[&str] = &[
    "harness_hooks_consult_every_mode_a_point_declares",
    "every_family_of_the_harness_bundle_records_into_the_same_harness",
    "a_point_consults_every_mode_and_applies_the_refusal_at_the_mode_that_answered",
    "a_poisoned_harness_refuses_rather_than_recording_into_it",
    "a_harness_poisoned_mid_funnel_proceeds_at_a_kill_only_point_and_refuses_where_it_may",
    "a_forwarding_observer_reports_the_inner_poison_as_poison",
    "clearing_the_poison_does_not_reopen_recording",
    "a_clone_shares_the_harness_and_the_ledger_and_the_harness_outlives_every_observer",
];

/// Valid `<qualified::name>: test` entries from libtest's `--list --format=terse`.
fn listed_tests(listing: &str) -> Vec<&str> {
    listing
        .lines()
        .filter_map(|line| line.strip_suffix(": test"))
        .filter(|name| {
            !name.is_empty()
                && name
                    .split("::")
                    .all(|segment| !segment.is_empty() && !segment.contains(char::is_whitespace))
        })
        .collect()
}

/// Libtest's terse listing emits one `<qualified name>: test` record per test.
/// The trailing module separator prevents a similarly named sibling matching.
fn lists_test_under(listing: &str, prefix: &str) -> bool {
    !prefix.is_empty()
        && prefix.ends_with("::")
        && listed_tests(listing)
            .into_iter()
            .any(|name| name.starts_with(prefix))
}

fn check_adapter_exclusions_cover_listing(listing: &str) -> Result<(), String> {
    if ADAPTER_UNIT_TEST_MODULES.is_empty() {
        return Err("ADAPTER_UNIT_TEST_MODULES is empty".to_owned());
    }
    for prefix in ADAPTER_UNIT_TEST_MODULES {
        if !lists_test_under(listing, prefix) {
            return Err(format!(
                "{prefix}: no registered test under this excluded module in the compiled suite"
            ));
        }
    }
    let registered = listed_tests(listing);
    for test_fn in REQUIRED_EXCLUDED_ADAPTER_TESTS {
        let matches: Vec<&str> = registered
            .iter()
            .copied()
            .filter(|name| name.rsplit("::").next() == Some(*test_fn))
            .collect();
        if matches.is_empty() {
            return Err(format!(
                "{test_fn}: named adapter unit test is missing from the compiled suite"
            ));
        }
        for full_name in matches {
            if is_funnel_execution(full_name) {
                return Err(format!(
                    "{full_name}: adapter unit test is no longer covered by ADAPTER_UNIT_TEST_MODULES"
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn registered_test_matching_accepts_direct_and_nested_tests() {
    for name in ["adapter::tests::direct", "adapter::tests::nested::test"] {
        assert!(
            lists_test_under(&format!("{name}: test\n"), "adapter::tests::"),
            "{name}: a registered test under the exact module is evidence"
        );
    }
}

pub(super) fn registered_test_matching_rejects_siblings_empty_modules_and_source_text() {
    for listing in [
        "",
        "0 tests, 0 benchmarks\n",
        "adapter::sibling::test: test\n",
        "adapter::tests_extra::test: test\n",
        "other::adapter::tests::test: test\n",
        "adapter::tests: test\n",
        "adapter::tests::: test\n",
        "adapter::tests::nested::: test\n",
        "adapter::tests::test: benchmark\n",
        "adapter::tests::test\n",
        "// adapter::tests::test: test\n",
        "adapter::tests::not a name: test\n",
        "mod tests {}\nmod sibling { #[test] fn test() {} }\n",
        "src/adapter/tests.rs: #[test] fn test() {}\n",
    ] {
        assert!(
            !lists_test_under(listing, "adapter::tests::"),
            "an empty module has no registered test of its own: {listing:?}"
        );
    }
    for prefix in ["", "adapter::tests", "adapter::test"] {
        assert!(
            !lists_test_under("adapter::tests::test: test\n", prefix),
            "{prefix:?}: a prefix must end at a module boundary"
        );
    }
}

pub(super) fn adapter_exclusion_guard_rejects_moved_adapter_test_even_when_old_prefix_has_unrelated_tests()
 {
    let listing = "\
workspace_manager::hooks::tests::a_point_consults_every_mode_and_applies_the_refusal_at_the_mode_that_answered: test
workspace_manager::hooks::tests::a_poisoned_harness_refuses_rather_than_recording_into_it: test
workspace_manager::hooks::tests::a_harness_poisoned_mid_funnel_proceeds_at_a_kill_only_point_and_refuses_where_it_may: test
workspace_manager::hooks::tests::a_forwarding_observer_reports_the_inner_poison_as_poison: test
workspace_manager::hooks::tests::clearing_the_poison_does_not_reopen_recording: test
workspace_manager::hooks::tests::a_clone_shares_the_harness_and_the_ledger_and_the_harness_outlives_every_observer: test
engine::topology::seams::tests::every_family_of_the_harness_bundle_records_into_the_same_harness: test
runner::contract::tests::unrelated_contract_test: test
runner::contract::other_tests::harness_hooks_consult_every_mode_a_point_declares: test
";
    let err = check_adapter_exclusions_cover_listing(listing)
        .expect_err("moving the named adapter test out of the excluded prefix must fail");
    assert!(
        err.contains(
            "runner::contract::other_tests::harness_hooks_consult_every_mode_a_point_declares"
        ),
        "unexpected error: {err}"
    );
}

pub(super) fn every_adapter_exclusion_names_a_module_that_holds_a_test_and_covers_adapter_unit_tests()
 {
    let output = crate::workspace_manager::fixture::list_current_tests();
    assert!(
        output.status.success(),
        "libtest listing must exit 0: status={:?} stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let listing = String::from_utf8(output.stdout).expect("libtest listing is UTF-8");
    check_adapter_exclusions_cover_listing(&listing).unwrap_or_else(|err| panic!("{err}"));
}
