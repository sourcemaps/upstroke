#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

#[cfg(test)]
pub(super) mod oracles {
    use std::fs;

    use crate::effects::tests::cfg::WHOLE_FILE_TEST_MODULES;
    use crate::effects::tests::{is_the_literal_mod_tests_form, repo_root, scanned_sources};
    use crate::effects::{TOPOLOGY_MODULES, blank_comments_and_strings, production_region};

    pub(in crate::effects::tests) fn topology_production_names_no_funnel() {
        const FUNNELS: &[&str] = &[
            "workspace_manager::",
            "rundir::",
            "EventLog::",
            "establish_stable_prefix",
            "util::write_json",
            "util::write_text",
        ];
        let mut topology = 0;
        let mut callers = Vec::new();
        for (path, source) in scanned_sources() {
            let is_topology = TOPOLOGY_MODULES
                .iter()
                .any(|banned| path.starts_with(banned) || path == *banned);
            if !is_topology || !path.starts_with("src/topology/") {
                continue;
            }
            if path.strip_prefix("src/").is_some_and(|rel| {
                WHOLE_FILE_TEST_MODULES
                    .iter()
                    .any(|module| module.as_path() == std::path::Path::new(rel))
            }) {
                continue;
            }
            topology += 1;
            let production = blank_comments_and_strings(&production_region(&source));
            for funnel in FUNNELS {
                if production.contains(funnel) {
                    callers.push(format!("{path} names `{funnel}` in production"));
                }
            }
        }
        assert!(topology >= 8, "only {topology} topology modules scanned");
        assert!(callers.is_empty(), "{callers:#?}");

        let vocab = fs::read_to_string(repo_root().join("src/topology/effects/vocab.rs"))
            .expect("src/topology/effects/vocab.rs");
        let vocab_production = production_region(&vocab);
        assert!(
            !vocab_production.contains("workspace_manager::"),
            "the production region names a funnel"
        );
        assert!(
            vocab.contains("workspace_manager::fixture::scratch"),
            "the control: vocab's inline TEST region acquires its scratch tree through the \
             workspace-manager funnel, so a production/test split that had collapsed \
             would fail here instead of reporting silence"
        );
        assert!(
            vocab_production.len() < vocab.len(),
            "the production region is the whole file, so the split did nothing"
        );

        let registry = fs::read_to_string(repo_root().join("src/topology/registry.rs"))
            .expect("src/topology/registry.rs");
        let registry_production = production_region(&registry);
        assert!(
            !registry_production.contains("rundir::"),
            "the production region names a funnel"
        );
        assert!(
            registry_production.len() < registry.len(),
            "the production region is the whole file, so the split did nothing"
        );
        let registry_projections =
            fs::read_to_string(repo_root().join("src/topology/registry/tests/projections.rs"))
                .expect("src/topology/registry/tests/projections.rs");
        assert!(
            registry_projections.contains("rundir::create_public_dir"),
            "the control: the extracted registry projections test module still builds its \
             fixture through the run-directory funnel and is excluded from the scan only via \
             WHOLE_FILE_TEST_MODULES"
        );
    }

    pub(in crate::effects::tests) fn the_whole_file_modules_are_read_from_the_declarations() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        let mut stack = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).expect("src is readable") {
                let path = entry.expect("a directory entry").path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    files.push(path);
                }
            }
        }

        let modules = crate::effects::census_domain::whole_file_test_modules(&root, &files, 13);
        fn relative<'a>(root: &std::path::Path, path: &'a std::path::Path) -> &'a std::path::Path {
            path.strip_prefix(root).unwrap_or(path)
        }
        fn sorted(mut paths: Vec<&std::path::Path>) -> Vec<&std::path::Path> {
            paths.sort_unstable();
            paths
        }
        let expected = sorted(
            WHOLE_FILE_TEST_MODULES
                .iter()
                .map(std::path::PathBuf::as_path)
                .collect(),
        );
        let stem_is_tests =
            |path: &std::path::Path| path.file_stem().is_some_and(|stem| stem == "tests");
        let expected_named_tests: Vec<&std::path::Path> = expected
            .iter()
            .copied()
            .filter(|path| stem_is_tests(path))
            .collect();
        let expected_not_named_tests: Vec<&std::path::Path> = expected
            .iter()
            .copied()
            .filter(|path| !stem_is_tests(path))
            .collect();

        let named = sorted(
            modules
                .iter()
                .filter(|path| path.file_stem().is_none_or(|stem| stem != "tests"))
                .map(|path| relative(&root, path))
                .collect(),
        );
        assert_eq!(
            named, expected_not_named_tests,
            "these are the whole-file test modules a `file_stem == \"tests\"` rule does not see, and \
             a census that uses that rule reads them as production"
        );
        let resolved = sorted(modules.iter().map(|path| relative(&root, path)).collect());
        assert_eq!(
            resolved, expected,
            "the crate's whole-file test modules are not what `WHOLE_FILE_TEST_MODULES` lists; a \
             census skipping only the ones named `tests.rs` by file name leaves the rest inside \
             its domain"
        );

        let declarations =
            crate::effects::census_domain::declared_whole_file_test_modules(&root, &files);
        fn declared_file<'a>(
            root: &std::path::Path,
            declaration: &'a crate::effects::census_domain::TestModuleDeclaration,
        ) -> &'a std::path::Path {
            let resolved =
                crate::effects::census_domain::sole_present(&declaration.candidates, &|path| {
                    path.is_file()
                })
                .expect("a derived declaration resolves to exactly one file");
            relative(root, resolved)
        }
        let declared = sorted(
            declarations
                .iter()
                .map(|declaration| declared_file(&root, declaration))
                .collect(),
        );
        assert_eq!(
            declared, expected,
            "reading the declarations resolves a different population than \
             `WHOLE_FILE_TEST_MODULES` lists"
        );
        let is_literal = |declaration: &crate::effects::census_domain::TestModuleDeclaration| {
            is_the_literal_mod_tests_form(
                &declaration.name,
                &declaration.inline_path,
                &declaration.guard,
            )
        };
        let literal = sorted(
            declarations
                .iter()
                .filter(|declaration| is_literal(declaration))
                .map(|declaration| declared_file(&root, declaration))
                .collect(),
        );
        let declaring: Vec<String> = declarations
            .iter()
            .filter(|declaration| is_literal(declaration))
            .map(|declaration| {
                relative(&root, &declaration.declared_in)
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        assert_eq!(
            literal, expected_named_tests,
            "these are the whole-file test modules declared by a literal `#[cfg(test)] mod \
             tests;` -- that name, that guard, at their parent's own top level -- and the \
             file-name rule finds exactly them. A declaration narrowed to `all(test, <platform>)` \
             resolves to a `tests.rs` and is missing from the left side only: it is still a \
             whole-file test module, it is not this form, and what a file-name census should do \
             about a module that exists on only some platforms is the question this failure \
             asks. The declarations were read in {declaring:?}"
        );
        let mut inherited: Vec<(&std::path::Path, String, Vec<String>, String)> = declarations
            .iter()
            .filter(|declaration| !declaration.inline_path.is_empty())
            .map(|declaration| {
                (
                    relative(&root, &declaration.declared_in),
                    declaration.name.clone(),
                    declaration.inline_path.clone(),
                    declaration.guard.clone(),
                )
            })
            .collect();
        inherited.sort();
        assert_eq!(
            inherited,
            vec![
                (
                    std::path::Path::new("agent/proc.rs"),
                    "readiness".to_owned(),
                    vec!["test_support".to_owned()],
                    "test".to_owned(),
                ),
                (
                    std::path::Path::new("config.rs"),
                    "engine_and_runner".to_owned(),
                    vec!["tests".to_owned()],
                    "test".to_owned(),
                ),
                (
                    std::path::Path::new("config.rs"),
                    "layers".to_owned(),
                    vec!["tests".to_owned()],
                    "test".to_owned(),
                ),
                (
                    std::path::Path::new("config.rs"),
                    "pools_and_gates".to_owned(),
                    vec!["tests".to_owned()],
                    "test".to_owned(),
                ),
                (
                    std::path::Path::new("config.rs"),
                    "routing".to_owned(),
                    vec!["tests".to_owned()],
                    "test".to_owned(),
                ),
            ],
            "the declarations reached only through an inline `cfg(test)` ancestor are not what \
             this tree contains"
        );
    }
}
