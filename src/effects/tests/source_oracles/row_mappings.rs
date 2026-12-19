#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

#[cfg(test)]
pub(super) mod oracles {
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::{Path, PathBuf};

    use crate::effects::blank_comments_and_strings;
    use crate::effects::census_domain::{candidates_for, scan_module_declarations, sole_present};
    use crate::effects::tests::{crate_roots, repo_root};

    use super::super::panic_message;

    fn declared_production_children(
        declared_in: &Path,
        source: &str,
    ) -> Vec<(String, [PathBuf; 2])> {
        declared_children(declared_in, source)
            .into_iter()
            .filter(|(_, _, test_only)| !test_only)
            .map(|(name, candidates, _)| (name, candidates))
            .collect()
    }

    fn declared_children(declared_in: &Path, source: &str) -> Vec<(String, [PathBuf; 2], bool)> {
        refuse_unclassifiable_cfg_attr(declared_in, source);
        scan_module_declarations(source)
            .unwrap_or_else(|refusal| panic!("{}: {refusal}", declared_in.display()))
            .into_iter()
            .map(|declaration| {
                let candidates = candidates_for(
                    crate_roots(),
                    declared_in,
                    &declaration.inline_path,
                    &declaration.name,
                )
                .unwrap_or_else(|refusal| panic!("{refusal}"));
                (declaration.name, candidates, declaration.test_only)
            })
            .collect()
    }

    fn refuse_unclassifiable_cfg_attr(declared_in: &Path, source: &str) {
        let blanked = blank_comments_and_strings(source);
        let mut rest = blanked.as_str();
        while let Some(at) = rest.find("cfg_attr") {
            rest = &rest[at + "cfg_attr".len()..];
            let applied = &rest[..rest.find(']').unwrap_or(rest.len())];
            assert!(
                !applied.contains("cfg"),
                "`{}` writes `cfg_attr{applied}]`, which rustc can apply as a `cfg` that \
                 `scan_module_declarations` does not decide. A walk that cannot classify a \
                 declaration production or test-only must not classify it",
                declared_in.display()
            );
        }
    }

    mod domain {
        use std::collections::BTreeSet;
        use std::fs;
        use std::path::{Path, PathBuf};

        use crate::effects::census_domain::sole_present;
        use crate::effects::{blank_comments_and_strings, production_region};

        use super::declared_children;

        pub(super) struct ProductionModule {
            sources: Vec<(PathBuf, String)>,
        }

        impl ProductionModule {
            pub(super) fn walk(root: &Path) -> Self {
                let mut queue = vec![root.to_path_buf()];
                let mut seen = BTreeSet::new();
                let mut sources: Vec<(PathBuf, String)> = Vec::new();
                let mut accounted: BTreeSet<PathBuf> = BTreeSet::new();
                let mut test_owned: BTreeSet<PathBuf> = BTreeSet::new();
                while let Some(path) = queue.pop() {
                    if !seen.insert(path.clone()) {
                        continue;
                    }
                    let source = fs::read_to_string(&path).expect("a declared module file");
                    for (name, candidates, test_only) in declared_children(&path, &source) {
                        let resolved = sole_present(&candidates, &|candidate| candidate.is_file())
                            .unwrap_or_else(|present| {
                                panic!(
                                    "`{}` declares `mod {name};` and {present} of {candidates:?} \
                                     exist. A census domain that cannot name the file a \
                                     declaration resolves to is not a domain",
                                    path.display()
                                )
                            })
                            .clone();
                        accounted.insert(resolved.clone());
                        if test_only {
                            test_owned.insert(module_dir(&resolved));
                        } else {
                            queue.push(resolved);
                        }
                    }
                    sources.push((path, source));
                }
                sources.sort_by(|(left, _), (right, _)| left.cmp(right));
                assert!(
                    sources.len() > 1 && sources.iter().any(|(path, _)| path == root),
                    "the walk of `{}` returned {:?}: a module domain is the root plus what it \
                     declares",
                    root.display(),
                    sources.iter().map(|(path, _)| path).collect::<Vec<_>>()
                );
                refuse_unaccounted_files(root, &accounted, &test_owned);
                refuse_macro_declared_modules(&sources);
                Self { sources }
            }

            pub(super) fn sources_for_witness(&self) -> Vec<(PathBuf, String)> {
                self.sources.clone()
            }

            pub(super) fn files(&self) -> Vec<PathBuf> {
                self.sources.iter().map(|(path, _)| path.clone()).collect()
            }

            pub(super) fn row_mapping_wildcards(&self) -> RowMappingScan {
                let mut scan = RowMappingScan {
                    scanned: Vec::new(),
                    offenders: Vec::new(),
                };
                for (path, source) in &self.sources {
                    let mut mappings = 0_usize;
                    let production = blank_comments_and_strings(&production_region(source));
                    let mut rest = production.as_str();
                    while let Some(at) = rest.find("fn row(") {
                        rest = &rest[at + "fn row(".len()..];
                        let body_end = rest.find("\n    }").unwrap_or(rest.len());
                        let body = &rest[..body_end];
                        mappings += 1;
                        for wildcard in ["_ =>", "_=>"] {
                            if body.contains(wildcard) {
                                scan.offenders.push(format!(
                                    "`{}`: a `row()` mapping falls back through `{wildcard}`, \
                                     so a site added later compiles with no declared row: …{}",
                                    path.display(),
                                    &body[..body.len().min(160)]
                                ));
                            }
                        }
                    }
                    scan.scanned.push((path.clone(), mappings));
                }
                scan
            }
        }

        pub(super) fn module_dir(file: &Path) -> PathBuf {
            if file.file_stem().is_some_and(|stem| stem == "mod") {
                file.parent().unwrap_or(file).to_path_buf()
            } else {
                file.with_extension("")
            }
        }

        pub(super) fn refuse_unaccounted_files(
            root: &Path,
            accounted: &BTreeSet<PathBuf>,
            test_owned: &BTreeSet<PathBuf>,
        ) {
            let owned = module_dir(root);
            if !owned.is_dir() {
                return;
            }
            let mut stack = vec![owned];
            let mut unaccounted: Vec<PathBuf> = Vec::new();
            while let Some(current) = stack.pop() {
                let entries = fs::read_dir(&current).unwrap_or_else(|error| {
                    panic!("`{}` is not readable: {error}", current.display())
                });
                for entry in entries {
                    let path = entry.expect("a directory entry").path();
                    if path.is_dir() {
                        if !test_owned.contains(&path) {
                            stack.push(path);
                        }
                    } else if path.extension().is_some_and(|ext| ext == "rs")
                        && !accounted.contains(&path)
                    {
                        unaccounted.push(path);
                    }
                }
            }
            unaccounted.sort();
            assert!(
                unaccounted.is_empty(),
                "no declaration in the module rooted at `{}` accounts for {unaccounted:?}. A \
                 census domain derived from declarations is only the module when the \
                 declarations account for every file of it; a macro at item position expands to \
                 a declaration this scan cannot read, and the file it declares would otherwise \
                 be scanned by nothing",
                root.display()
            );
        }

        fn item_position_macros(blanked: &str) -> Vec<(usize, String)> {
            let bytes = blanked.as_bytes();
            let mut depth = 0_usize;
            let mut found = Vec::new();
            for (at, byte) in bytes.iter().enumerate() {
                match byte {
                    b'{' | b'(' | b'[' => depth += 1,
                    b'}' | b')' | b']' => depth = depth.saturating_sub(1),
                    b'!' if depth == 0 => {
                        let mut after = at + 1;
                        while bytes.get(after).is_some_and(|b| b.is_ascii_whitespace()) {
                            after += 1;
                        }
                        if !matches!(bytes.get(after), Some(b'(' | b'[' | b'{')) {
                            continue;
                        }
                        let mut start = at;
                        while start > 0
                            && (bytes[start - 1].is_ascii_alphanumeric()
                                || bytes[start - 1] == b'_')
                        {
                            start -= 1;
                        }
                        if start == at {
                            continue;
                        }
                        let mut before = start;
                        while before > 0 && bytes[before - 1].is_ascii_whitespace() {
                            before -= 1;
                        }
                        let item = before == 0 || matches!(bytes[before - 1], b';' | b'}' | b']');
                        if item {
                            let name = blanked[start..at].to_owned();
                            let line = blanked[..start].matches('\n').count() + 1;
                            found.push((line, name));
                        }
                    }
                    _ => {}
                }
            }
            found
        }

        pub(super) fn refuse_macro_declared_modules(sources: &[(PathBuf, String)]) {
            let blanked: Vec<(PathBuf, String)> = sources
                .iter()
                .map(|(path, source)| (path.clone(), blank_comments_and_strings(source)))
                .collect();
            let mut defined: BTreeSet<String> = BTreeSet::new();
            for (_, source) in &blanked {
                let mut rest = source.as_str();
                while let Some(at) = rest.find("macro_rules!") {
                    rest = &rest[at + "macro_rules!".len()..];
                    let name: String = rest
                        .trim_start()
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect();
                    if !name.is_empty() {
                        defined.insert(name);
                    }
                }
            }
            let mut offenders = Vec::new();
            for (path, source) in &blanked {
                for (line, name) in item_position_macros(source) {
                    if !defined.contains(&name) {
                        offenders.push(format!("`{}:{line}` invokes `{name}!`", path.display()));
                    }
                }
            }
            assert!(
                offenders.is_empty(),
                "an item-position macro whose `macro_rules!` is not in this module expands to \
                 items the declaration scan cannot read, so it can declare a module -- with a \
                 `#[path]` even one outside the module's own directory, where the directory \
                 reconciliation cannot find it either: {offenders:?}"
            );
        }

        pub(super) struct RowMappingScan {
            scanned: Vec<(PathBuf, usize)>,
            offenders: Vec<String>,
        }

        impl RowMappingScan {
            pub(super) fn paths(&self) -> Vec<PathBuf> {
                self.scanned.iter().map(|(path, _)| path.clone()).collect()
            }

            pub(super) fn mappings(&self) -> usize {
                self.scanned.iter().map(|(_, found)| found).sum()
            }

            pub(super) fn read_without_a_mapping(&self) -> Vec<&PathBuf> {
                self.scanned
                    .iter()
                    .filter(|(_, found)| *found == 0)
                    .map(|(path, _)| path)
                    .collect()
            }

            pub(super) fn offenders(&self) -> &[String] {
                &self.offenders
            }
        }
    }

    use domain::{ProductionModule, refuse_macro_declared_modules, refuse_unaccounted_files};

    fn item_body(source: &str, signature: &str) -> String {
        let blanked = blank_comments_and_strings(source);
        let at = blanked
            .find(signature)
            .unwrap_or_else(|| panic!("`{signature}` is not in this file"));
        let open = at + blanked[at..].find('{').expect("the item has a body");
        let mut depth = 0_usize;
        for (offset, byte) in blanked[open..].bytes().enumerate() {
            match byte {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return blanked[open..=open + offset].to_owned();
                    }
                }
                _ => {}
            }
        }
        panic!("`{signature}` has no closing brace")
    }

    pub(in crate::effects::tests) fn site_row_mappings_have_no_wildcard_arm() {
        let module = ProductionModule::walk(&repo_root().join("src/topology/effects.rs"));
        let walked = module.files();
        let scan = module.row_mapping_wildcards();

        let scanned: Vec<PathBuf> = scan.paths();
        let unwalked: Vec<&PathBuf> = scanned
            .iter()
            .filter(|path| !walked.contains(path))
            .collect();
        let unscanned: Vec<&PathBuf> = walked
            .iter()
            .filter(|path| !scanned.contains(path))
            .collect();
        assert_eq!(
            scanned, walked,
            "this census read a different set of files from the one the walk produced, so its \
             domain is not the declared production module. Read and not walked: {unwalked:?}; \
             walked and not read: {unscanned:?}"
        );

        assert!(
            walked.len() >= 8,
            "only {} file(s) in the `topology::effects` production module, so this census is \
             looking at the wrong module: {walked:?}",
            walked.len()
        );
        let mappings: usize = scan.mappings();
        assert!(
            mappings >= 8,
            "only {mappings} `row()` mappings scanned, so this census is looking at the wrong \
             files"
        );
        assert!(scan.offenders().is_empty(), "{:#?}", scan.offenders());
    }

    pub(in crate::effects::tests) fn the_row_mapping_census_domain_is_the_declared_module() {
        let effects = repo_root().join("src/topology/effects.rs");

        let synthetic =
            "mod vocab;\n#[cfg(test)]\nmod row_cases;\nmod twelfth;\n#[cfg(test)]\nmod tests;\n";
        let declared = declared_production_children(&effects, synthetic);
        let names: Vec<&str> = declared.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            ["vocab", "twelfth"],
            "the domain is read from the declarations. `row_cases` is `#[cfg(test)]` on the \
             declaration, which is exactly what `production_region` cannot cut out of the file \
             it names, and its stem is not `tests`, which is what a file-name rule reads instead"
        );
        assert_eq!(
            declared[1].1,
            [
                repo_root().join("src/topology/effects/twelfth.rs"),
                repo_root().join("src/topology/effects/twelfth/mod.rs"),
            ],
            "a production child in the `<name>/mod.rs` layout has to be a candidate; it is a \
             directory entry, so a `read_dir` filtered to `*.rs` files never sees it"
        );

        let lib = repo_root().join("src/lib.rs");
        let lib_source = fs::read_to_string(&lib).expect("the crate root");
        let topology = declared_production_children(&lib, &lib_source)
            .into_iter()
            .find(|(name, _)| name == "topology")
            .expect("`src/lib.rs` declares `mod topology;`");
        assert_eq!(
            sole_present(&topology.1, &|candidate| candidate.is_file())
                .expect("exactly one candidate for `topology` is on disk"),
            &repo_root().join("src/topology/mod.rs"),
            "the resolution has to name the `<name>/mod.rs` file, not merely list it"
        );

        let module = ProductionModule::walk(&effects);
        let walked = module.files();
        let mut expected: Vec<PathBuf> = [
            "src/topology/effects.rs",
            "src/topology/effects/bijection.rs",
            "src/topology/effects/export.rs",
            "src/topology/effects/harness.rs",
            "src/topology/effects/registry.rs",
            "src/topology/effects/residue_authority.rs",
            "src/topology/effects/sites.rs",
            "src/topology/effects/vocab.rs",
        ]
        .iter()
        .map(|relative| repo_root().join(relative))
        .collect();
        expected.sort();
        assert_eq!(
            walked, expected,
            "the `row()` census reads the root and the seven production children of \
             `topology::effects`, and nothing else"
        );
        assert!(
            !walked.contains(&repo_root().join("src/topology/effects/tests.rs")),
            "`tests.rs` is declared `#[cfg(test)]` and is not production code: {walked:?}"
        );

        let refusal = panic_message(|| {
            declared_production_children(&effects, "#[cfg_attr(all(), cfg(test))]\nmod hidden;\n");
        })
        .expect("a `cfg_attr` that can apply a `cfg` has to stop the walk");
        assert!(
            refusal.contains("cannot classify a declaration"),
            "the walk stopped, but for some other reason: {refusal}"
        );
        assert_eq!(
            declared_production_children(&effects, "mod hidden;\n")
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ["hidden"],
            "control: `mod hidden;` on its own is classified, so (4) measured the `cfg_attr`"
        );

        let scan = module.row_mapping_wildcards();
        assert_eq!(
            scan.paths(),
            walked,
            "the scan's record is not the walk's output, so the equality the census asserts is \
             between something else and something else"
        );
        let barren = scan.read_without_a_mapping();
        assert!(
            barren.len() >= 5,
            "only {} file(s) of the domain hold no `row()` mapping, so this part no longer \
             measures that a file with no hit is still recorded: {barren:?}",
            barren.len()
        );
        assert!(
            scan.mappings() > 0,
            "no file of the domain holds a `row()` mapping at all, so the scan found nothing \
             and the count above is vacuous"
        );

        let owned: BTreeSet<PathBuf> = [repo_root().join("src/topology/effects/tests")]
            .into_iter()
            .collect();
        let mut accounted: BTreeSet<PathBuf> = walked
            .iter()
            .filter(|path| *path != &effects)
            .cloned()
            .collect();
        accounted.insert(repo_root().join("src/topology/effects/tests.rs"));
        refuse_unaccounted_files(&effects, &accounted, &owned);
        let mut short = accounted.clone();
        let dropped = repo_root().join("src/topology/effects/vocab.rs");
        assert!(
            short.remove(&dropped),
            "the accounting did not hold `vocab.rs`"
        );
        let refusal = panic_message(|| {
            refuse_unaccounted_files(&effects, &short, &owned);
        })
        .expect("a file no declaration accounts for has to stop the walk");
        assert!(
            refusal.contains("no declaration in the module rooted at")
                && refusal.contains("vocab.rs"),
            "the walk stopped, but for some other reason: {refusal}"
        );
        let mut without_tests = accounted.clone();
        assert!(without_tests.remove(&repo_root().join("src/topology/effects/tests.rs")));
        let tests_refusal = panic_message(|| {
            refuse_unaccounted_files(&effects, &without_tests, &owned);
        })
        .expect("an unaccounted `tests.rs` has to stop the walk too");
        assert!(
            tests_refusal.contains("tests.rs"),
            "the refusal did not name the test file: {tests_refusal}"
        );

        let hidden = repo_root().join("src/topology/effects.rs");
        let invocation = "mod bijection;\ndeclare_hidden!();\n".to_owned();
        let refusal = panic_message(|| {
            refuse_macro_declared_modules(&[(hidden.clone(), invocation.clone())]);
        })
        .expect("an item-position macro the walk cannot read has to stop it");
        assert!(
            refusal.contains("declare_hidden") && refusal.contains("cannot read"),
            "the walk stopped, but for some other reason: {refusal}"
        );
        refuse_macro_declared_modules(&[
            (hidden.clone(), invocation),
            (
                repo_root().join("src/topology/effects/vocab.rs"),
                "macro_rules! declare_hidden { () => {}; }\n".to_owned(),
            ),
        ]);
        refuse_macro_declared_modules(&[(hidden, "const _: () = assert!(true);\n".to_owned())]);
        refuse_macro_declared_modules(&module.sources_for_witness());

        let this_file = fs::read_to_string(
            repo_root().join("src/effects/tests/source_oracles/row_mappings.rs"),
        )
        .expect("this file");
        let body = item_body(&this_file, "fn site_row_mappings_have_no_wildcard_arm");
        assert!(
            body.contains("offenders") && !body.contains("sole_present"),
            "`item_body` did not isolate the row-mapping census: {body}"
        );
        const READERS: [&str; 6] = [
            "fs",
            "File",
            "read_to_string",
            "read_dir",
            "include_str",
            "include_bytes",
        ];
        for reader in READERS {
            assert!(
                !body.contains(reader),
                "the row-mapping census names `{reader}`, so it obtains source text from \
                 somewhere other than the walk it hands the scan — a second reader beside the \
                 domain equality part (5) describes, which is a defect whether or not that \
                 equality still holds: {body}"
            );
        }
        let own = item_body(
            &this_file,
            "fn the_row_mapping_census_domain_is_the_declared_module",
        );
        assert!(
            READERS.iter().any(|reader| own.contains(reader)),
            "control: the needle set cannot detect a file read even in a body that does one"
        );
    }
}
