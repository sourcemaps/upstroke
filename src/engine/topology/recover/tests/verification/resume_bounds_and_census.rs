#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(target_os = "linux")]
pub(super) fn run_a_later_resume_through_resume_as_certified_by_whose_every_rest_is_refused_reaches_production_at_its_bound()
 {
    assert_a_later_resume_whose_every_rest_is_refused_reaches_production("resume_as_certified_by");
}

#[cfg(target_os = "linux")]
pub(super) fn run_a_later_resume_through_resume_holding_manager_whose_every_rest_is_refused_reaches_production_at_its_bound()
 {
    assert_a_later_resume_whose_every_rest_is_refused_reaches_production("resume_holding_manager");
}

pub(super) fn run_every_packet_named_recovery_action_has_a_production_caller() {
    const CLAUSES: &[(&str, crate::effects::census_domain::Call, &str)] = &[
        (
            "prune_orphan_pin",
            crate::effects::census_domain::Call::Free,
            "transaction_fault_matrix[T-CAND-OBJ].resume_action (b): delete the exact orphan pin \
             expected-old",
        ),
        (
            "refuse_unexpected_refs",
            crate::effects::census_domain::Call::Method,
            "transaction_fault_matrix[T-CAND-OBJ].refusal_condition: an unexpected ref under the \
             run namespace",
        ),
        (
            "expected_refs",
            crate::effects::census_domain::Call::Free,
            "the entitlement `refuse_unexpected_refs` refuses against, derived from the fold",
        ),
        (
            "finish_promotions",
            crate::effects::census_domain::Call::Free,
            "transaction_fault_matrix[T-CAND-REF].resume_action: verify, create the ref, append \
             task_candidate_created, prune the pin",
        ),
        (
            "recreate_open_no_attempt",
            crate::effects::census_domain::Call::Free,
            "transaction_fault_matrix[T-DISPATCH].resume_action: verify the worktree or recreate it",
        ),
        (
            "settle_interrupted",
            crate::effects::census_domain::Call::Free,
            "transaction_fault_matrix[T-ATTEMPT].resume_action: append attempt_interrupted",
        ),
        (
            "close_retained_idle",
            crate::effects::census_domain::Call::Free,
            "transaction_fault_matrix[T-RETAINED].resume_action: a fresh process closes it in \
             recovery",
        ),
        (
            "ensure_recorded_integration_ref",
            crate::effects::census_domain::Call::Free,
            "transaction_fault_matrix[T-RUNSTART].resume_action: P7/P8 create the ref zero-old at \
             the recorded base",
        ),
        (
            "finish_integration",
            crate::effects::census_domain::Call::Free,
            "transaction_fault_matrix[T-FAST/T-PREPARED/T-VERIFY].resume_action: complete an \
             authorized publication after the barrier, or settle a verification interrupted",
        ),
        (
            "resume_open_no_attempt",
            crate::effects::census_domain::Call::Free,
            "transaction_fault_matrix[T-DISPATCH].resume_action: continue attempt (no spend \
             repeats)",
        ),
    ];

    let mut skipped_rel: std::collections::BTreeSet<PathBuf> = std::collections::BTreeSet::new();
    let sources: Vec<(PathBuf, String)> = {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut all = Vec::new();
        let mut stack = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).expect("src is readable") {
                let path = entry.expect("a directory entry").path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    all.push(path);
                }
            }
        }
        let test_modules = crate::effects::census_domain::whole_file_test_modules(&root, &all, 13);
        let mut out = Vec::new();
        {
            for path in all {
                let relative = path.strip_prefix(&root).unwrap_or(&path).to_path_buf();
                if test_modules.contains(&path) {
                    skipped_rel.insert(relative);
                    continue;
                }
                let source = std::fs::read_to_string(&path).expect("a source file");
                out.push((relative, crate::effects::production_code(&source)));
            }
        }
        out
    };
    assert!(
        sources.len() > 20,
        "the walk found {} sources, so its zero counts would prove nothing",
        sources.len()
    );
    let expected_skipped: std::collections::BTreeSet<PathBuf> =
        crate::effects::tests::cfg::WHOLE_FILE_TEST_MODULES
            .iter()
            .map(|p| p.components().collect::<PathBuf>())
            .collect();
    assert_eq!(
        skipped_rel, expected_skipped,
        "the skipped out-of-line test modules must match `WHOLE_FILE_TEST_MODULES` by exact \
         relative `PathBuf`, so no registered whole-file test module can enter the production \
         scan and no registered path can be silently substituted"
    );
    let test_only_suffixes: [&[u8]; 7] = [
        b"tests.rs",
        b"scaffold.rs",
        b"premove.rs",
        b"fake.rs",
        b"fixture.rs",
        b"scratch_tree.rs",
        b"readiness.rs",
    ];
    let recover_tests_dir = Path::new("engine")
        .join("topology")
        .join("recover")
        .join("tests");
    assert!(
        sources.iter().all(|(rel, _)| {
            !expected_skipped.contains(rel)
                && !rel.starts_with(&recover_tests_dir)
                && rel.file_name().is_none_or(|name| {
                    let bytes = name.as_encoded_bytes();
                    !test_only_suffixes
                        .iter()
                        .any(|suffix| bytes.ends_with(suffix))
                })
        }),
        "a registered `WHOLE_FILE_TEST_MODULES` file, an `engine/topology/recover/tests/*` \
         submodule, or a file matching the seven test-only filename suffixes entered the \
         production scan"
    );

    let mut uncalled: Vec<String> = Vec::new();
    let mut undefined: Vec<String> = Vec::new();
    for (name, form, clause) in CLAUSES {
        let defined: usize = sources
            .iter()
            .map(|(_, code)| code.matches(&format!("fn {name}(")).count())
            .sum();
        if defined == 0 {
            undefined.push((*name).to_owned());
        }
        let calls: usize = sources
            .iter()
            .map(|(_, code)| crate::effects::census_domain::production_calls(code, name, *form))
            .sum();
        if calls == 0 {
            uncalled.push(format!("`{name}` performs `{clause}`"));
        }
    }

    assert!(
        undefined.is_empty(),
        "these are named as performing a packet clause and no production item of that name \
         exists, so the row below cannot fail for the right reason and has been passing on \
         somebody else's call sites: {undefined:?}"
    );

    assert!(
        uncalled.is_empty(),
        "these implement a packet clause and nothing in production calls them, so the clause is \
         not performed by any run — which is how this slice shipped a converged promotion that \
         stalled forever and a resumed run that forgot its spend:\n  {}",
        uncalled.join("\n  ")
    );
}
