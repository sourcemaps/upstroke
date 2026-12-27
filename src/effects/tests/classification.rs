#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

#[cfg(test)]
pub(super) mod checks {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;

    use crate::effects::tests::records::{WindowsSysClassification, WindowsSysUndeniedEffect};
    use crate::effects::tests::{
        ClippyToml, ModuleClassification, WindowsSysEffect, Wrappers, denylist, denylist_from,
        repo_root, scanned_sources, wrappers, wrappers_from,
    };
    use crate::effects::{
        CLASSIFIED_MODULES, CLIPPY_TOML, OwnerHeader, OwnerScope, RUSTC_WHITESPACE, WRAPPERS_TOML,
        blank_comments_and_strings, externally_reachable_fns, is_rustc_whitespace,
        past_comments_and_whitespace, production_code, reachable_fn_multiplicity,
        reachable_fn_owners,
    };

    pub(in crate::effects::tests) fn reachable_fns_are_classified() {
        let record = wrappers();
        let recorded: BTreeMap<&str, &ModuleClassification> = record
            .module
            .iter()
            .map(|module| (module.path.as_str(), module))
            .collect();
        assert_eq!(
            recorded.len(),
            record.module.len(),
            "a module is recorded twice"
        );
        assert_eq!(
            recorded.keys().copied().collect::<BTreeSet<_>>(),
            CLASSIFIED_MODULES.iter().copied().collect::<BTreeSet<_>>(),
            "the record and CLASSIFIED_MODULES disagree about the domain"
        );

        let mut total = 0;
        let mut disagreements: Vec<String> = Vec::new();
        for path in CLASSIFIED_MODULES {
            let source = fs::read_to_string(repo_root().join(path))
                .unwrap_or_else(|_| panic!("{path} is in CLASSIFIED_MODULES and not in the tree"));
            let module = recorded[path];
            let (unclassified, invented, derived) = classification_disagreement(module, &source);
            if !unclassified.is_empty() || !invented.is_empty() {
                disagreements.push(format!(
                    "{path}\n    unclassified: {unclassified:?}\n    invented:     {invented:?}"
                ));
            }
            total += derived;
        }
        assert!(
            disagreements.is_empty(),
            "the classification and the modules disagree:\n{}",
            disagreements.join("\n")
        );
        assert!(
            total > 300,
            "only {total} functions were classified; the derivation is finding nothing"
        );
    }

    fn classification_disagreement(
        module: &ModuleClassification,
        source: &str,
    ) -> (Vec<String>, Vec<String>, usize) {
        let path = &module.path;
        let derived: BTreeSet<String> = externally_reachable_fns(source).into_iter().collect();
        let classified: Vec<&str> = module
            .funnel
            .iter()
            .chain(&module.effectful)
            .chain(&module.effectful_unnameable)
            .chain(&module.effect_free)
            .map(|name| name.rsplit("::").next().expect("a name"))
            .collect();
        let unique: BTreeSet<&str> = classified.iter().copied().collect();
        assert_eq!(
            names_in_two_classes(module),
            Vec::<String>::new(),
            "{path}: a name is in two classes"
        );
        let derived_refs: BTreeSet<&str> = derived.iter().map(String::as_str).collect();
        (
            derived_refs
                .difference(&unique)
                .map(|name| (*name).to_owned())
                .collect(),
            unique
                .difference(&derived_refs)
                .map(|name| (*name).to_owned())
                .collect(),
            derived.len(),
        )
    }

    fn names_in_two_classes(module: &ModuleClassification) -> Vec<String> {
        let mut seen = BTreeSet::new();
        module
            .funnel
            .iter()
            .chain(&module.effectful)
            .chain(&module.effectful_unnameable)
            .chain(&module.effect_free)
            .map(|name| name.rsplit("::").next().expect("a name"))
            .filter(|name| !seen.insert(*name))
            .map(str::to_owned)
            .collect()
    }

    fn bearers_of_one_path(borne: usize, owners: &[Vec<OwnerScope>]) -> bool {
        let Some((first, others)) = owners.split_first() else {
            return false;
        };
        if owners.len() != borne {
            return false;
        }
        let reached_through_modules_alone = |chain: &Vec<OwnerScope>| {
            chain.split_last().is_none_or(|(_, above)| {
                above
                    .iter()
                    .all(|scope| matches!(scope.header, OwnerHeader::Module(_)))
            })
        };
        if !owners.iter().all(reached_through_modules_alone) {
            return false;
        }

        let declared_in = |chain: &Vec<OwnerScope>| chain.last().map(|scope| scope.opened_at);
        let placed = first
            .last()
            .is_none_or(|scope| scope.header != OwnerHeader::Unread);
        if placed
            && others
                .iter()
                .all(|chain| declared_in(chain) == declared_in(first))
        {
            return true;
        }

        let dispatched: Option<Vec<(Option<usize>, &str, bool)>> = owners
            .iter()
            .map(|chain| {
                let (last, above) = chain.split_last()?;
                let beside = above.last().map(|scope| scope.opened_at);
                match &last.header {
                    OwnerHeader::Trait(name) => Some((beside, name.as_str(), true)),
                    OwnerHeader::TraitImpl(name) => Some((beside, name.as_str(), false)),
                    _ => None,
                }
            })
            .collect();
        dispatched.is_some_and(|through| {
            through.iter().any(|(_, _, declares)| *declares)
                && through.windows(2).all(|pair| {
                    matches!(pair, [(beside, name, _), (other_beside, other_name, _)]
                        if beside == other_beside && name == other_name)
                })
        })
    }

    fn effectful_names_shared_across_paths(
        module: &ModuleClassification,
        source: &str,
    ) -> Vec<String> {
        let borne = reachable_fn_multiplicity(source);
        let owners = reachable_fn_owners(source);
        let mut complaints = Vec::new();
        for row in &module.effectful {
            let name = row.rsplit("::").next().expect("a name");
            let count = borne.get(name).copied().unwrap_or_default();
            if count < 2 {
                continue;
            }
            let bearers = owners.get(name).map_or(&[][..], Vec::as_slice);
            if !bearers_of_one_path(count, bearers) {
                complaints.push(format!(
                    "{}: `{name}` is classified effectful, {count} callables bear it, and \
                     where they are declared does not show them to be one path ({bearers:?}: a \
                     scope is the byte its brace opens at, the file's top level the empty \
                     chain). A denial names one path and a row is a bare name, so no record can \
                     classify and deny a second path: a denial for it needs a row, and a row \
                     for it is a name in two classes \
                     (`PR309-SHARED-EFFECTFUL-PIN-CANNOT-RECORD-ITS-DENIAL`). An effectful name \
                     is shared in two shapes only, each told by where its braces are and not by \
                     what a header spells: every bearer written directly in one and the same \
                     braces, reached through inline modules alone (`cfg` twins); or one \
                     trait's declaration and the impls written under its own name beside it. \
                     Anything else -- a second `impl`, a block, a header this reading cannot \
                     place -- is refused, so give the other callable a name of its own",
                    module.path,
                ));
            }
        }
        complaints
    }

    fn unpinned_shared_names(module: &ModuleClassification, source: &str) -> Vec<String> {
        let path = &module.path;
        let borne: BTreeMap<String, usize> = reachable_fn_multiplicity(source)
            .into_iter()
            .filter(|(_, bearers)| *bearers > 1)
            .collect();
        let mut complaints = Vec::new();
        for (name, bearers) in &borne {
            if module.shared.get(name) != Some(bearers) {
                complaints.push(format!(
                    "{path}: {bearers} callables bear the name `{name}` and the record pins {}. The \
                     record classifies by bare name and a denial names one path, so a second \
                     callable under a classified name is answered for by a row that was never \
                     written for it (`PR309-INLINE-WRAPPER-NAME-COLLISION`). Give it a name of \
                     its own, or pin the count in `shared` once every bearer is what the row says; \
                     an effectful name cannot be shared across paths at all",
                    module
                        .shared
                        .get(name)
                        .map_or("nothing, which means one".to_owned(), usize::to_string)
                ));
            }
        }
        for (name, pinned) in &module.shared {
            if !borne.contains_key(name) {
                complaints.push(format!(
                    "{path}: the record pins {pinned} callables named `{name}` and the file holds \
                     fewer than two; a pin that outlives its callables admits the next one unseen"
                ));
            }
        }
        complaints
    }

    pub(in crate::effects::tests) fn shared_names_are_pinned() {
        let record = wrappers();
        let mut complaints = Vec::new();
        let mut pinned = 0;
        for module in &record.module {
            let source = fs::read_to_string(repo_root().join(&module.path))
                .unwrap_or_else(|_| panic!("{} is recorded and not in the tree", module.path));
            complaints.extend(unpinned_shared_names(module, &source));
            complaints.extend(effectful_names_shared_across_paths(module, &source));
            pinned += module.shared.len();
        }
        assert!(
            complaints.is_empty(),
            "a bare name does not say which callable it classifies:\n{}",
            complaints.join("\n")
        );
        assert!(
            pinned > 40,
            "only {pinned} shared names are pinned; the multiplicity reading is finding nothing"
        );
    }

    pub(in crate::effects::tests) fn the_collision_witness_and_its_renamed_control() {
        const COORDINATOR: &str = "src/engine/coordinator.rs";
        const WITNESS: &str = "\npub(super) mod rf_inline_collision {\n\
             \x20   pub(crate) fn run(path: &std::path::Path) -> std::io::Result<()> {\n\
             \x20       std::fs::write(path, b\"rf duplicate-name effect\")\n\
             \x20   }\n\
             }\n";
        let record = wrappers();
        let module = record
            .module
            .iter()
            .find(|module| module.path == COORDINATOR)
            .expect("the coordinator is a classified module");
        let source = fs::read_to_string(repo_root().join(COORDINATOR)).expect(COORDINATOR);

        let (unclassified, invented, _) = classification_disagreement(module, &source);
        assert!(
            unclassified.is_empty()
                && invented.is_empty()
                && unpinned_shared_names(module, &source).is_empty(),
            "{COORDINATOR} is not clean at this head, so nothing below is evidence of anything"
        );
        assert!(
            module.effectful.iter().any(|name| name == "run") && !module.shared.contains_key("run"),
            "`run` is the classified name the witness hides behind, borne by one callable"
        );

        let collided = format!("{source}{WITNESS}");
        let (unclassified, _, _) = classification_disagreement(module, &collided);
        assert!(
            unclassified.is_empty(),
            "the witness is meant to be invisible to the name census, and it found {unclassified:?}"
        );
        let complaints = unpinned_shared_names(module, &collided);
        assert!(
            complaints.len() == 1
                && complaints
                    .iter()
                    .all(|complaint| complaint.contains("2 callables bear the name `run`")),
            "a second `run`, in an inline module of {COORDINATOR}, calling `std::fs::write` and \
             visible to every module under `engine::topology`, was not refused: {complaints:#?}"
        );

        let renamed = format!(
            "{source}{}",
            WITNESS.replace("fn run(", "fn rf_unique_effect(")
        );
        let (unclassified, _, _) = classification_disagreement(module, &renamed);
        assert_eq!(
            unclassified,
            vec!["rf_unique_effect".to_owned()],
            "under a name nothing else bears, the same function is what the name census exists \
             to find"
        );
        assert!(unpinned_shared_names(module, &renamed).is_empty());
    }

    pub(in crate::effects::tests) fn the_separator_and_escape_witnesses_and_their_controls() {
        const COORDINATOR: &str = "src/engine/coordinator.rs";
        const RESUME: &str = "src/engine/resume.rs";
        const LONG_ESCAPE: &str = "'\\u{7b____________________}'";
        const BALANCED: &str = "\npub(super) struct Rf4First;\n\
             pub(super) struct Rf4Second;\n\
             impl Rf4First {\n\
             \x20   const NOISE: &str = stringify! {'\\u{7b____________________}','}'};\n\
             \x20   pub(super) fn rf4_write(path: &std::path::Path) -> std::io::Result<()> {\n\
             \x20       std::fs::write(path, b\"rf4 unicode owner first\")\n\
             \x20   }\n\
             \x20   const RESTORE: &str = stringify! {'\\u{7b____________________}','{'};\n\
             }\n\
             impl Rf4Second {\n\
             \x20   const NOISE: &str = stringify! {'\\u{7b____________________}','}'};\n\
             \x20   pub(super) fn rf4_write(path: &std::path::Path) -> std::io::Result<()> {\n\
             \x20       std::fs::write(path, b\"rf4 unicode owner second\")\n\
             \x20   }\n\
             \x20   const RESTORE: &str = stringify! {'\\u{7b____________________}','{'};\n\
             }\n";

        let record = wrappers();
        let module = record
            .module
            .iter()
            .find(|module| module.path == COORDINATOR)
            .expect("the coordinator is a classified module");
        let source = fs::read_to_string(repo_root().join(COORDINATOR)).expect(COORDINATOR);
        let (unclassified, invented, _) = classification_disagreement(module, &source);
        assert!(
            unclassified.is_empty() && invented.is_empty(),
            "{COORDINATOR} is not clean at this head, so nothing below is evidence of anything"
        );
        for separator in RUSTC_WHITESPACE {
            let hidden = format!(
                "{source}\n#[rustfmt::skip]\n\
                 pub(crate) fn{separator}rf4_coord_write(path: &std::path::Path) -> std::io::Result<()> {{\n\
                 \x20   std::fs::write(path, b\"rf4 effect\")\n\
                 }}\n"
            );
            let (unclassified, _, _) = classification_disagreement(module, &hidden);
            assert_eq!(
                unclassified,
                vec!["rf4_coord_write".to_owned()],
                "U+{:04X} separates `fn` from a name for rustc, and a `pub(crate) fn` written so \
                 in {COORDINATOR} -- calling `std::fs::write`, visible to every module under \
                 `engine::topology`, under an allow that is already recorded -- was no \
                 classification obligation and no count (the review of 84123789)",
                u32::from(separator)
            );
            assert_eq!(
                reachable_fn_multiplicity(&hidden).get("rf4_coord_write"),
                Some(&1)
            );
        }

        let source = fs::read_to_string(repo_root().join(RESUME)).expect(RESUME);
        assert_eq!(BALANCED.matches(LONG_ESCAPE).count(), 4);
        for (what, shape) in [
            ("the balanced witness", BALANCED.to_owned()),
            (
                "its control, the escape without its underscores",
                BALANCED.replace(LONG_ESCAPE, "'\\u{7b}'"),
            ),
        ] {
            let collided = format!("{source}{shape}");
            let mut pinned = wrappers();
            let module = pinned
                .module
                .iter_mut()
                .find(|module| module.path == RESUME)
                .expect("the resume conductor is a classified module");
            module.shared.insert("rf4_write".to_owned(), 2);
            module.effectful.push("Rf4First::rf4_write".to_owned());
            let module = &*module;
            let (unclassified, invented, _) = classification_disagreement(module, &collided);
            assert!(
                unclassified.is_empty()
                    && invented.is_empty()
                    && unpinned_shared_names(module, &collided).is_empty(),
                "{what}: the record is meant to satisfy the name census and the count, which is \
                 what made it silent: {unclassified:?} {invented:?}"
            );
            let owners = reachable_fn_owners(&collided);
            let chains = owners.get("rf4_write").map_or(&[][..], Vec::as_slice);
            assert!(
                matches!(chains, [first, second]
                    if headers(first) == vec![OwnerHeader::InherentImpl]
                        && headers(second) == vec![OwnerHeader::InherentImpl]
                        && first != second),
                "{what}: each `rf4_write` is declared in its own `impl`, and the reading placed \
                 them at {chains:?}"
            );
            let complaints = effectful_names_shared_across_paths(module, &collided);
            assert!(
                complaints.len() == 1
                    && complaints
                        .iter()
                        .all(|complaint| complaint.contains("`rf4_write` is classified effectful")),
                "{what}: two inherent impls bear an effectful `rf4_write`, the record can deny \
                 one path, and the sharing was not refused: {complaints:#?}"
            );
        }
    }

    fn denials_no_row_classifies(record: &Wrappers, denied: &ClippyToml) -> Vec<String> {
        let classified: BTreeSet<String> = record
            .module
            .iter()
            .flat_map(|module| {
                module
                    .effectful
                    .iter()
                    .map(move |name| format!("{}::{name}", module.crate_path))
            })
            .collect();
        denied
            .all()
            .filter(|entry| entry.path.starts_with("upstroke::"))
            .filter(|entry| !classified.contains(&entry.path))
            .map(|entry| entry.path.clone())
            .collect()
    }

    pub(in crate::effects::tests) fn the_shared_effectful_pin_witness_and_its_controls() {
        const COORDINATOR: &str = "src/engine/coordinator.rs";
        const WITNESS: &str = "\npub(super) mod rf2_shared {\n\
             \x20   pub(crate) fn run_with(path: &std::path::Path) -> std::io::Result<()> {\n\
             \x20       std::fs::write(path, b\"rf2 shared effectful name\")\n\
             \x20   }\n\
             }\n";
        const SECOND_PATH: &str = "upstroke::engine::coordinator::rf2_shared::run_with";
        let of = |record: &Wrappers| -> usize {
            record
                .module
                .iter()
                .position(|module| module.path == COORDINATOR)
                .expect("the coordinator is a classified module")
        };
        let read = |path: &str| -> String {
            fs::read_to_string(repo_root().join(path))
                .unwrap_or_else(|_| panic!("{path} is read by this test and not in the tree"))
                .replace("\r\n", "\n")
        };
        let record_text = read(WRAPPERS_TOML);
        let denied_text = read(CLIPPY_TOML);
        let source = read(COORDINATOR);
        let collided = format!("{source}{WITNESS}");

        let record = wrappers_from(&record_text);
        let module = &record.module[of(&record)];
        assert!(
            effectful_names_shared_across_paths(module, &source).is_empty()
                && unpinned_shared_names(module, &source).is_empty(),
            "{COORDINATOR} is not clean at this head, so nothing below is evidence of anything"
        );

        let unpinned = unpinned_shared_names(module, &collided);
        assert!(
            unpinned.len() == 1 && unpinned[0].contains("2 callables bear the name `run_with`"),
            "{unpinned:#?}"
        );

        let anchor = "crate_path = \"upstroke::engine::coordinator\"\n";
        assert_eq!(record_text.matches(anchor).count(), 1);
        let pinned_text =
            record_text.replace(anchor, &format!("{anchor}shared = {{ run_with = 2 }}\n"));
        let pinned = wrappers_from(&pinned_text);
        let module = &pinned.module[of(&pinned)];
        assert!(
            unpinned_shared_names(module, &collided).is_empty(),
            "the pin is meant to satisfy the count; that is the witness"
        );
        let across = effectful_names_shared_across_paths(module, &collided);
        assert!(
            across.len() == 1 && across[0].contains("`run_with` is classified effectful"),
            "an effectful name pinned across two paths was admitted: {across:#?}"
        );

        let denial = format!(
            "disallowed-methods = [\n    {{ path = \"{SECOND_PATH}\", reason = \"UPSTROKE-WRAPPER: control\" }},"
        );
        assert_eq!(denied_text.matches("disallowed-methods = [").count(), 1);
        let with_denial = denylist_from(&denied_text.replace("disallowed-methods = [", &denial));
        assert_eq!(
            denials_no_row_classifies(&pinned, &with_denial),
            vec![SECOND_PATH.to_owned()]
        );
        let rows = "    \"run_harness_on\",\n    \"run_with\",\n]";
        assert_eq!(pinned_text.matches(rows).count(), 1);
        let with_row = wrappers_from(&pinned_text.replace(
            rows,
            "    \"run_harness_on\",\n    \"rf2_shared::run_with\",\n    \"run_with\",\n]",
        ));
        assert!(denials_no_row_classifies(&with_row, &with_denial).is_empty());
        assert_eq!(
            names_in_two_classes(&with_row.module[of(&with_row)]),
            vec!["run_with".to_owned()]
        );

        let mut shared_effectful = Vec::new();
        for module in &record.module {
            let source = fs::read_to_string(repo_root().join(&module.path)).expect("a module");
            assert_eq!(
                effectful_names_shared_across_paths(module, &source),
                Vec::<String>::new()
            );
            shared_effectful.extend(
                module
                    .effectful
                    .iter()
                    .map(|row| row.rsplit("::").next().expect("a name"))
                    .filter(|name| module.shared.contains_key(*name))
                    .map(|name| format!("{}::{name}", module.path)),
            );
        }
        assert!(
            shared_effectful.len() > 2,
            "only {shared_effectful:?} are effectful and shared, so the one-path rule judged \
             nothing the tree holds"
        );
    }

    fn one_path(source: &str, name: &str) -> bool {
        let owners = reachable_fn_owners(source);
        let bearers = owners.get(name).map_or(&[][..], Vec::as_slice);
        assert!(
            bearers.len() > 1,
            "`{name}` is meant to be borne more than once in {source:?}, and the reading found \
             {bearers:?}"
        );
        bearers_of_one_path(bearers.len(), bearers)
    }

    fn headers(chain: &[OwnerScope]) -> Vec<OwnerHeader> {
        chain.iter().map(|scope| scope.header.clone()).collect()
    }

    pub(in crate::effects::tests) fn the_spelling_defeats_and_their_controls() {
        const RESUME: &str = "src/engine/resume.rs";
        const CONST_HEADERS: &str = "\npub(crate) struct RfFirst<const N: usize>;\n\
             pub(crate) struct RfSecond<const N: usize>;\n\
             \n\
             impl RfFirst<{ 1 + 1 }> {\n\
             \x20   pub(crate) fn rf3_shared(path: &std::path::Path) -> std::io::Result<()> {\n\
             \x20       std::fs::write(path, b\"rf3 effect\")\n\
             \x20   }\n\
             }\n\
             \n\
             impl RfSecond<{ 1 + 1 }> {\n\
             \x20   pub(crate) fn rf3_shared(path: &std::path::Path) -> std::io::Result<()> {\n\
             \x20       let _rf3_first = RfFirst::<2>::rf3_shared;\n\
             \x20       std::fs::write(path, b\"rf3 effect\")\n\
             \x20   }\n\
             }\n";
        const ALIASED: &str = "\npub(super) struct Rf3First;\n\
             pub(super) struct Rf3Second;\n\
             const _: () = {\n\
             \x20   use Rf3First as Rf3Target;\n\
             \x20   impl Rf3Target {\n\
             \x20       pub(super) fn rf3_write(path: &std::path::Path) -> std::io::Result<()> {\n\
             \x20           std::fs::write(path, b\"rf3 lexical owner first\")\n\
             \x20       }\n\
             \x20   }\n\
             };\n\
             const _: () = {\n\
             \x20   use Rf3Second as Rf3Target;\n\
             \x20   impl Rf3Target {\n\
             \x20       pub(super) fn rf3_write(path: &std::path::Path) -> std::io::Result<()> {\n\
             \x20           std::fs::write(path, b\"rf3 lexical owner second\")\n\
             \x20       }\n\
             \x20   }\n\
             };\n";
        const SECOND_ALIAS: &str = "use Rf3Second as Rf3Target;\n    impl Rf3Target";
        let source = fs::read_to_string(repo_root().join(RESUME)).expect(RESUME);
        assert_eq!(CONST_HEADERS.matches("{ 1 + 1 }").count(), 2);
        assert_eq!(ALIASED.matches(SECOND_ALIAS).count(), 1);

        let unspelled = vec![OwnerHeader::Unread];
        let in_a_block = vec![OwnerHeader::Unread, OwnerHeader::InherentImpl];
        let shapes = [
            (
                "the main lens's defeat: const-generic braces in both headers",
                CONST_HEADERS.to_owned(),
                "rf3_shared",
                "RfFirst::rf3_shared",
                &unspelled,
            ),
            (
                "its control: the same two impls with `2` written for `{ 1 + 1 }`",
                CONST_HEADERS.replace("{ 1 + 1 }", "2"),
                "rf3_shared",
                "RfFirst::rf3_shared",
                &vec![OwnerHeader::InherentImpl],
            ),
            (
                "the regression lens's defeat: two blocks, two receivers, one alias",
                ALIASED.to_owned(),
                "rf3_write",
                "Rf3First::rf3_write",
                &in_a_block,
            ),
            (
                "its control: the second alias renamed and nothing else",
                ALIASED.replace(
                    SECOND_ALIAS,
                    "use Rf3Second as Rf3OtherTarget;\n    impl Rf3OtherTarget",
                ),
                "rf3_write",
                "Rf3First::rf3_write",
                &in_a_block,
            ),
        ];
        for (what, shape, name, row, spelled) in shapes {
            let collided = format!("{source}{shape}");
            let mut pinned = wrappers();
            let module = pinned
                .module
                .iter_mut()
                .find(|module| module.path == RESUME)
                .expect("the resume conductor is a classified module");
            assert!(
                effectful_names_shared_across_paths(module, &source).is_empty()
                    && unpinned_shared_names(module, &source).is_empty(),
                "{RESUME} is not clean at this head, so nothing below is evidence of anything"
            );
            module.shared.insert(name.to_owned(), 2);
            module.effectful.push(row.to_owned());
            let module = &*module;
            let (unclassified, invented, _) = classification_disagreement(module, &collided);
            assert!(
                unclassified.is_empty()
                    && invented.is_empty()
                    && unpinned_shared_names(module, &collided).is_empty(),
                "{what}: the record is meant to satisfy the name census and the count, which is \
                 what made it a witness"
            );

            let owners = reachable_fn_owners(&collided);
            let bearers = owners.get(name).expect("both bearers are read");
            let [first, second] = bearers.as_slice() else {
                panic!("{what}: two callables bear `{name}` and the reading found {bearers:?}");
            };
            assert!(
                headers(first) == *spelled && headers(second) == *spelled,
                "{what}: what the headers spell is the same for both bearers -- that equality \
                 is what the rule used to accept -- and the reading moved: {bearers:?}"
            );
            assert_ne!(
                first.last().map(|scope| scope.opened_at),
                second.last().map(|scope| scope.opened_at),
                "{what}: the two bearers are written in different braces"
            );

            let refused = effectful_names_shared_across_paths(module, &collided);
            assert!(
                matches!(refused.as_slice(), [only]
                    if only.contains(&format!("`{name}` is classified effectful"))),
                "{what}: two callable paths under one effectful name, the second undenied, were \
                 admitted: {refused:#?}"
            );
        }

        let one_scope = [
            "#[cfg(unix)]\npub fn held() {}\n#[cfg(not(unix))]\npub fn held() {}\n",
            "pub mod inner {\n    #[cfg(unix)]\n    pub fn held() {}\n    #[cfg(not(unix))]\n    \
             pub fn held() {}\n}\n",
            "pub struct Lease;\nimpl Lease {\n    #[cfg(unix)]\n    pub fn held(&self) {}\n    \
             #[cfg(not(unix))]\n    pub fn held(&self) {}\n}\n",
        ];
        let one_trait = [
            "pub trait View<T>: Send + Sync {\n    fn held(&self, item: T);\n}\n\
             #[derive(Debug)]\npub struct A;\npub struct B;\n\
             impl<T> View<T> for A\nwhere\n    T: Send,\n{\n    fn held(&self, _: T) {}\n}\n\
             impl<T: Fn() -> u8> View<T> for B {\n    fn held(&self, _: T) {}\n}\n",
            "pub(in crate::effects) unsafe trait Raw {\n    fn held(&self);\n}\npub struct A;\n\
             #[cfg(unix)]\nunsafe impl Raw for A {\n    fn held(&self) {}\n}\n",
            "pub mod inner {\n    pub trait View {\n        fn held(&self);\n    }\n    \
             pub struct A;\n    impl View for A {\n        fn held(&self) {}\n    }\n}\n",
            "pub trait View {\n    fn held(&self);\n}\nimpl View for [u8; 4] {\n    \
             fn held(&self) {}\n}\n",
        ];
        for source in one_scope.iter().chain(&one_trait) {
            assert!(
                one_path(source, "held"),
                "a legitimate sharing was refused: {source}"
            );
        }

        let refused = [
            (
                "two impls are two scopes, whatever their headers spell",
                "pub struct A;\npub struct B;\nimpl A {\n    pub fn held() {}\n}\n\
                 impl B {\n    pub fn held() {}\n}\n",
            ),
            (
                "two blocks of one spelling are two scopes: a spelling is what an alias changes",
                "pub struct A;\n#[cfg(unix)]\nimpl A {\n    pub fn held() {}\n}\n\
                 #[cfg(not(unix))]\nimpl A {\n    pub fn held() {}\n}\n",
            ),
            (
                "one impl, reached through a block the reading cannot place",
                "pub struct A;\nconst _: () = {\n    impl A {\n        #[cfg(unix)]\n        \
                 pub fn held() {}\n        #[cfg(not(unix))]\n        pub fn held() {}\n    }\n};\n",
            ),
            (
                "one scope, and its own header is one the reading cannot place",
                "pub struct Wide<const N: usize>;\nimpl Wide<{ 1 + 1 }> {\n    #[cfg(unix)]\n    \
                 pub fn held() {}\n    #[cfg(not(unix))]\n    pub fn held() {}\n}\n",
            ),
            (
                "a trait's impl written away from its declaration",
                "pub trait View {\n    fn held(&self);\n}\npub mod inner {\n    use super::View;\n    \
                 pub struct A;\n    impl View for A {\n        fn held(&self) {}\n    }\n}\n",
            ),
            (
                "impls of a trait this file does not declare beside them",
                "use other::View;\npub struct A;\npub struct B;\nimpl View for A {\n    \
                 fn held(&self) {}\n}\nimpl View for B {\n    fn held(&self) {}\n}\n",
            ),
            (
                "a declaration and the impl of another trait",
                "pub trait View {\n    fn held(&self);\n}\npub struct A;\nimpl Other for A {\n    \
                 fn held(&self) {}\n}\n",
            ),
            (
                "an impl that names its trait by a path",
                "pub trait View {\n    fn held(&self);\n}\npub struct A;\n\
                 impl self::View for A {\n    fn held(&self) {}\n}\n",
            ),
            (
                "a free function and a method",
                "pub struct A;\npub fn held() {}\nimpl A {\n    pub fn held() {}\n}\n",
            ),
            (
                "a trait's method and an inherent one beside it",
                "pub trait View {\n    fn held(&self);\n}\npub struct A;\nimpl View for A {\n    \
                 fn held(&self) {}\n}\nimpl A {\n    pub fn held() {}\n}\n",
            ),
            (
                "a bearer a macro body holds",
                "macro_rules! twice {\n    () => {\n        pub fn held() {}\n    };\n}\n\
                 pub fn held() {}\n",
            ),
            (
                "twins in the braces of a macro invocation, which can put them anywhere",
                "spread! {\n    pub fn held() {}\n    pub fn held() {}\n}\n",
            ),
            (
                "twins in the parentheses of one",
                "spread!(\n    pub fn held() {}\n    pub fn held() {}\n);\n",
            ),
            (
                "a free function, and a bearer in the brackets of one",
                "pub fn held() {}\nhide![pub fn held() {}];\n",
            ),
            (
                "a bearer nested in a method of the impl",
                "pub trait View {\n    fn held(&self);\n}\npub struct A;\nimpl View for A {\n    \
                 fn other(&self) {\n        pub fn held() {}\n    }\n}\n",
            ),
        ];
        for (what, source) in refused {
            assert!(!one_path(source, "held"), "{what}: admitted as one path");
        }
        assert!(
            !bearers_of_one_path(0, &[]) && !bearers_of_one_path(2, &[]),
            "a name with no bearer read is not one path; it is a reading that went quiet"
        );
        assert!(
            bearers_of_one_path(2, &[Vec::new(), Vec::new()])
                && !bearers_of_one_path(2, &[Vec::new()])
                && !bearers_of_one_path(2, &[Vec::new(), Vec::new(), Vec::new()]),
            "the places read have to be as many as the callables counted: one of two bearers, \
             alone, is one scope"
        );
    }

    pub(in crate::effects::tests) fn the_owner_reading_places_each_header_or_leaves_it_unread() {
        let module = |name: &str| OwnerHeader::Module(name.to_owned());
        let shapes = [
            ("pub mod a {\n    pub fn f() {}\n}\n", vec![module("a")]),
            (
                "pub(crate) mod a {\n    pub(in crate::a) mod b {\n        pub fn f() {}\n    }\n}\n",
                vec![module("a"), module("b")],
            ),
            (
                "impl A {\n    pub fn f() {}\n}\n",
                vec![OwnerHeader::InherentImpl],
            ),
            (
                "impl<T: Fn() -> u8> Wrapper<T> {\n    pub fn f() {}\n}\n",
                vec![OwnerHeader::InherentImpl],
            ),
            (
                "#[cfg(unix)]\n#[allow(dead_code)]\nunsafe impl<T> View<T> for A<T>\nwhere\n    \
                 T: Send,\n{\n    fn f(&self) {}\n}\n",
                vec![OwnerHeader::TraitImpl("View".to_owned())],
            ),
            (
                "pub unsafe trait View<T>: Send {\n    fn f(&self) {}\n}\n",
                vec![OwnerHeader::Trait("View".to_owned())],
            ),
            (
                "pub trait View: Send {\n    fn f(&self) {}\n}\n",
                vec![OwnerHeader::Trait("View".to_owned())],
            ),
            (
                "impl fmt::Display for A {\n    fn f(&self) {}\n}\n",
                vec![OwnerHeader::Unread],
            ),
            (
                "impl const View for A {\n    fn f(&self) {}\n}\n",
                vec![OwnerHeader::Unread],
            ),
            (
                "impl Wide<{ 1 + 1 }> {\n    pub fn f() {}\n}\n",
                vec![OwnerHeader::Unread],
            ),
            (
                "impl View for [u8; 4] {\n    fn f(&self) {}\n}\n",
                vec![OwnerHeader::TraitImpl("View".to_owned())],
            ),
            (
                "place!(\n    pub fn f() {}\n);\n",
                vec![OwnerHeader::Unread],
            ),
            ("place![pub fn f() {}];\n", vec![OwnerHeader::Unread]),
            (
                "const _: () = {\n    impl A {\n        pub fn f() {}\n    }\n};\n",
                vec![OwnerHeader::Unread, OwnerHeader::InherentImpl],
            ),
            (
                "pub fn host(value: impl Sized) {\n    pub fn f() {}\n}\n",
                vec![OwnerHeader::Unread],
            ),
            (
                "macro_rules! m {\n    () => {\n        pub fn f() {}\n    };\n}\n",
                vec![OwnerHeader::Unread, OwnerHeader::Unread],
            ),
            (
                "unsafe extern \"C\" {\n    pub fn f();\n}\n",
                vec![OwnerHeader::Unread],
            ),
            ("pub fn f() {}\n", Vec::new()),
            (
                "pub mod a {\n    )\n    ]\n    pub fn f() {}\n}\n",
                vec![module("a")],
            ),
        ];
        for (source, expected) in shapes {
            let owners = reachable_fn_owners(source);
            let read: Vec<Vec<OwnerHeader>> = owners
                .get("f")
                .map(|bearers| bearers.iter().map(|chain| headers(chain)).collect())
                .unwrap_or_default();
            assert_eq!(read, vec![expected], "{source}");
        }
    }

    pub(in crate::effects::tests) fn effectful_wrappers_are_denied() {
        let record = wrappers();
        let denied = denylist()
            .paths()
            .iter()
            .map(|s| (*s).to_owned())
            .collect::<BTreeSet<String>>();
        let mut named = 0;
        for module in &record.module {
            if module.effectful.is_empty() {
                continue;
            }
            assert!(
                !module.crate_path.is_empty(),
                "{} records effectful wrappers and no crate path to name them by; an \
                 unreachable module's wrappers belong in `effectful_unnameable`",
                module.path
            );
            for name in &module.effectful {
                let path = format!("{}::{name}", module.crate_path);
                assert!(
                    denied.contains(&path),
                    "{} classifies `{name}` effectful and `{path}` is not in {CLIPPY_TOML}",
                    module.path
                );
                named += 1;
            }
        }
        assert!(named >= 10, "only {named} wrappers were checked");

        let unclassified = denials_no_row_classifies(&record, &denylist());
        assert!(
            unclassified.is_empty(),
            "{CLIPPY_TOML} denies {unclassified:?} and no module classifies them effectful"
        );
    }

    pub(in crate::effects::tests) fn crate_paths_name_the_modules() {
        // `crate_path = ""` is the record's escape hatch: the check above
        // refuses an effectful row it cannot path, so an empty path pushes
        // every effectful body of that module into `effectful_unnameable`,
        // the class the denial check skips. #306 found three private `mod`s
        // of `engine` using it on the claim that a private module has no
        // clippy path. It has: a `pub(super)` fn there is visible to every
        // module under `engine::topology`, and a reference to
        // `crate::engine::attempt::run_attempt` from
        // `engine::topology::integrate` passed clippy undenied and was refused
        // once the path was listed. The hatch is legitimate for exactly one
        // module, the binary crate root, which has no `upstroke::` path at all.
        let record = wrappers();
        let empty: Vec<&str> = record
            .module
            .iter()
            .filter(|module| module.crate_path.is_empty())
            .map(|module| module.path.as_str())
            .collect();
        assert_eq!(
            empty,
            vec!["src/main.rs"],
            "a library module records no crate path, so an effectful name in it cannot \
             be denied and would be filed `effectful_unnameable` on a claim clippy does \
             not honour (`PR7-WRAPPERS-EMPTY-DOMAIN`)"
        );
        let mut checked = 0;
        for module in &record.module {
            if module.crate_path.is_empty() {
                continue;
            }
            let expected = format!(
                "upstroke::{}",
                module
                    .path
                    .trim_start_matches("src/")
                    .trim_end_matches(".rs")
                    .trim_end_matches("/mod")
                    .replace('/', "::")
            );
            assert_eq!(
                module.crate_path, expected,
                "{}: the crate path does not name the module the file declares, so a \
                 denial built from it would resolve to nothing",
                module.path
            );
            checked += 1;
        }
        assert!(checked > 50, "only {checked} crate paths were checked");
    }

    pub(in crate::effects::tests) fn funnel_rows_name_a_site() {
        let record = wrappers();
        let mut checked = 0;
        for module in &record.module {
            if module.funnel.is_empty() {
                continue;
            }
            let source = fs::read_to_string(repo_root().join(&module.path)).expect("read module");
            let production = production_code(&source);
            assert!(
                production.contains("EffectSiteId") || production.contains("Site"),
                "{} classifies funnels and never names a site",
                module.path
            );
            for name in &module.funnel {
                let bare = name.rsplit("::").next().expect("a name");
                assert!(
                    production.contains(&format!("fn {bare}")),
                    "{} classifies `{name}` a funnel and declares no such fn",
                    module.path
                );
                let path = format!("{}::{name}", module.crate_path);
                assert!(
                    !denylist().paths().contains(path.as_str()),
                    "`{path}` is classified a funnel and is also denied"
                );
                checked += 1;
            }
        }
        assert!(checked >= 15, "only {checked} funnels were checked");
    }

    pub(in crate::effects::tests) fn libc_items_are_classified_and_denied() {
        let record = wrappers();
        let mut used: BTreeSet<String> = BTreeSet::new();
        for (_, source) in scanned_sources() {
            let text = blank_comments_and_strings(&source);
            let mut at = 0;
            while let Some(hit) = text[at..].find("libc::") {
                let start = at + hit + "libc::".len();
                let item: String = text[start..]
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                at = start.max(at + 1);
                if !item.is_empty() {
                    used.insert(item);
                }
            }
        }
        assert!(used.len() > 60, "only {} libc items found", used.len());

        let classified: BTreeSet<&str> = record
            .libc
            .effect
            .iter()
            .chain(&record.libc.not_an_effect)
            .map(String::as_str)
            .collect();
        let unclassified: Vec<&String> = used
            .iter()
            .filter(|item| !classified.contains(item.as_str()))
            .collect();
        assert!(
            unclassified.is_empty(),
            "these `libc::` items are used and unclassified: {unclassified:?}"
        );
        let overlap: Vec<&String> = record
            .libc
            .effect
            .iter()
            .filter(|item| record.libc.not_an_effect.contains(item))
            .collect();
        assert!(overlap.is_empty(), "classified both ways: {overlap:?}");

        let denied_toml = denylist();
        let denied = denied_toml.paths();
        for item in &record.libc.effect {
            let path = format!("libc::{item}");
            assert!(
                denied.contains(path.as_str()),
                "`{path}` is classified an effect and is not denied"
            );
        }
        let effects: BTreeSet<&str> = record.libc.effect.iter().map(String::as_str).collect();
        for path in &denied {
            let Some(item) = path.strip_prefix("libc::") else {
                continue;
            };
            assert!(
                effects.contains(item),
                "{CLIPPY_TOML} denies `{path}` and {WRAPPERS_TOML} does not classify \
                 `{item}` an effect"
            );
        }
    }

    pub(in crate::effects::tests) fn windows_sys_items_are_classified_and_denied() {
        let record = wrappers();
        let mut used: BTreeSet<String> = BTreeSet::new();
        let mut unread: Vec<String> = Vec::new();
        let texts: Vec<(String, String)> = scanned_sources()
            .into_iter()
            .map(|(file, source)| (file, win32_text(&source)))
            .collect();
        for (file, text) in &texts {
            match windows_sys_paths(text) {
                Ok(paths) => used.extend(paths),
                Err(error) => unread.push(format!("{file}:\n{error}")),
            }
        }
        assert!(
            unread.is_empty(),
            "the `windows_sys` paths these files name cannot be read:\n{}",
            unread.join("\n")
        );
        assert!(
            used.len() >= 75,
            "only {} `windows_sys` paths were found",
            used.len()
        );

        assert_each_win32_class_fault_is_found();
        let faults = win32_class_faults(&record.windows, &used, &denylist().paths());
        assert!(
            faults.is_empty(),
            "the classes of the `[windows_sys]` table do not hold:\n{}",
            faults.join("\n")
        );

        let faults = win32_effect_faults(&record.windows, &texts);
        assert!(
            faults.is_empty(),
            "the `files` of the `[[windows_sys.effect]]` and `[[windows_sys.undenied_effect]]` \
             rows and the tree disagree:\n{}",
            faults.join("\n")
        );

        let faults = extern_block_faults(&EXTERN_BLOCK_FILES, &texts);
        assert!(
            faults.is_empty(),
            "`EXTERN_BLOCK_FILES` and the tree disagree:\n{}",
            faults.join("\n")
        );
    }

    /// The scanned sources that hold an `extern` block. Such a block can declare
    /// a Win32 function under another name, with `link_name` or by its number,
    /// which neither [`win32_effect_faults`] nor a Clippy denial sees. The one
    /// here declares a function of macOS.
    const EXTERN_BLOCK_FILES: [&str; 1] = ["src/agent/proc/termination/helper_ack.rs"];

    /// Where the `listed` files and those of `texts`, each a file and its
    /// [`win32_text`], that hold an `extern` block are not the same, one entry
    /// for each file.
    fn extern_block_faults(listed: &[&str], texts: &[(String, String)]) -> Vec<String> {
        const WHY: &str = "The list is there because an `extern` block can declare a Win32 \
                           function under another name, with `link_name` or by its number, which \
                           no other check of the policy sees";
        let listed: BTreeSet<&str> = listed.iter().copied().collect();
        let holders: BTreeSet<&str> = texts
            .iter()
            .filter(|(_, text)| holds_an_extern_block(text))
            .map(|(file, _)| file.as_str())
            .collect();
        let unlisted = holders.difference(&listed).map(|file| {
            format!("{file} holds an `extern` block, and `EXTERN_BLOCK_FILES` lacks it. {WHY}")
        });
        let without_one = listed.difference(&holders).map(|file| {
            format!("{file} holds no `extern` block, and `EXTERN_BLOCK_FILES` has it. {WHY}")
        });
        unlisted.chain(without_one).collect()
    }

    /// Whether the whole word `extern` stands in `text` before anything but the
    /// whole word `fn` or `crate`. The ABI is a string, which is blanked, or a
    /// macro's variable, which is neither word.
    fn holds_an_extern_block(text: &str) -> bool {
        const EXTERN: &str = "extern";
        word_starts(text, EXTERN).any(|at| {
            let mut cursor = Cursor {
                text,
                at: at + EXTERN.len(),
            };
            !cursor.eat_word("fn") && !cursor.eat_word("crate")
        })
    }

    /// Where the classes of `windows` do not hold, one entry for each fault.
    /// `used` has the paths below `windows_sys::` that the tree names, and
    /// `denied` every path `clippy.toml` denies.
    ///
    /// A path is in one class, and once in it, and one that the tree names is in
    /// a class. The class `effect` and the denials below `windows_sys::` are one
    /// set, so no path of another class is denied. An `undenied_effect` row
    /// lists a file and gives a reason. A `not_an_effect` path is one the tree
    /// names.
    fn win32_class_faults(
        windows: &WindowsSysClassification,
        used: &BTreeSet<String>,
        denied: &BTreeSet<&str>,
    ) -> Vec<String> {
        const EFFECT: &str = "effect";
        const UNDENIED_EFFECT: &str = "undenied_effect";
        const NOT_AN_EFFECT: &str = "not_an_effect";

        let effect = windows.effect.iter().map(|row| (&row.path, EFFECT));
        let undenied_effect = windows
            .undenied_effect
            .iter()
            .map(|row| (&row.path, UNDENIED_EFFECT));
        let not_an_effect = windows
            .not_an_effect
            .iter()
            .map(|path| (path, NOT_AN_EFFECT));
        let mut classes: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (path, class) in effect.chain(undenied_effect).chain(not_an_effect) {
            classes.entry(path).or_default().push(class);
        }
        let denied: BTreeSet<&str> = denied
            .iter()
            .filter_map(|path| path.strip_prefix("windows_sys::"))
            .collect();

        let mut faults = Vec::new();
        for path in used {
            if !classes.contains_key(path.as_str()) {
                faults.push(format!(
                    "the tree names `{path}`, and {WRAPPERS_TOML} does not classify it"
                ));
            }
        }
        for (path, classes) in &classes {
            if classes.len() > 1 {
                faults.push(format!(
                    "{WRAPPERS_TOML} classifies `{path}` more than once: {}",
                    classes.join(", ")
                ));
            }
            if classes.contains(&EFFECT) && !denied.contains(path) {
                faults.push(format!(
                    "{WRAPPERS_TOML} classifies `{path}` as `{EFFECT}`, and {CLIPPY_TOML} does \
                     not deny it"
                ));
            }
            if classes.contains(&NOT_AN_EFFECT) && !used.contains(*path) {
                faults.push(format!(
                    "{WRAPPERS_TOML} classifies `{path}` as `{NOT_AN_EFFECT}`, and the tree does \
                     not name it"
                ));
            }
        }
        for path in &denied {
            let given = classes.get(path).map(Vec::as_slice).unwrap_or_default();
            if !given.contains(&EFFECT) {
                faults.push(format!(
                    "{CLIPPY_TOML} denies `{path}`, and its classes in {WRAPPERS_TOML} are \
                     {given:?}, without `{EFFECT}`"
                ));
            }
        }
        for row in &windows.undenied_effect {
            let path = &row.path;
            if row.files.is_empty() {
                faults.push(format!(
                    "the `{UNDENIED_EFFECT}` row of `{path}` in {WRAPPERS_TOML} lists no file"
                ));
            }
            if row.why_not_denied.trim().is_empty() {
                faults.push(format!(
                    "the `{UNDENIED_EFFECT}` row of `{path}` in {WRAPPERS_TOML} gives no reason"
                ));
            }
        }
        faults
    }

    /// Shows [`win32_class_faults`] a table that holds, then the same table with
    /// one change at a time, and compares every fault it finds.
    fn assert_each_win32_class_fault_is_found() {
        const DENIED: &str = "Win32::System::Pipes::ConnectNamedPipe";
        const UNDENIED: &str = "Win32::System::Pipes::CreatePipe";
        const PLAIN: &str = "Win32::System::Pipes::PIPE_WAIT";
        const LISTED: &str = "src/listed.rs";

        let used = BTreeSet::from([DENIED, UNDENIED, PLAIN].map(str::to_owned));
        let connect_denial = format!("windows_sys::{DENIED}");
        let pipe_denial = format!("windows_sys::{UNDENIED}");
        let denials = BTreeSet::from(["libc::kill", connect_denial.as_str()]);
        let denied_row = || WindowsSysEffect {
            path: DENIED.to_owned(),
            files: vec![LISTED.to_owned()],
        };
        let undenied_row = || WindowsSysUndeniedEffect {
            path: UNDENIED.to_owned(),
            files: vec![LISTED.to_owned()],
            why_not_denied: "The pipe has no name.".to_owned(),
        };
        let table = || WindowsSysClassification {
            effect: vec![denied_row()],
            undenied_effect: vec![undenied_row()],
            not_an_effect: vec![PLAIN.to_owned()],
        };
        let faults_after = |change: fn(&mut WindowsSysClassification)| {
            let mut windows = table();
            change(&mut windows);
            win32_class_faults(&windows, &used, &denials)
        };
        let twice = |path: &str, classes: &str| {
            format!("{WRAPPERS_TOML} classifies `{path}` more than once: {classes}")
        };
        let unclassified = |path: &str| {
            format!("the tree names `{path}`, and {WRAPPERS_TOML} does not classify it")
        };
        let denied_as = |path: &str, classes: &str| {
            format!(
                "{CLIPPY_TOML} denies `{path}`, and its classes in {WRAPPERS_TOML} are {classes}, \
                 without `effect`"
            )
        };

        assert_eq!(faults_after(|_| {}), Vec::<String>::new());

        assert_eq!(
            faults_after(|windows| windows.undenied_effect.clear()),
            [unclassified(UNDENIED)]
        );
        assert_eq!(
            faults_after(|windows| windows.not_an_effect.clear()),
            [unclassified(PLAIN)]
        );
        assert_eq!(
            faults_after(|windows| windows.effect.clear()),
            [unclassified(DENIED), denied_as(DENIED, "[]")]
        );

        let mut windows = table();
        windows.effect.push(denied_row());
        windows.undenied_effect.push(undenied_row());
        windows.not_an_effect.push(PLAIN.to_owned());
        assert_eq!(
            win32_class_faults(&windows, &used, &denials),
            [
                twice(DENIED, "effect, effect"),
                twice(UNDENIED, "undenied_effect, undenied_effect"),
                twice(PLAIN, "not_an_effect, not_an_effect"),
            ]
        );
        assert_eq!(
            faults_after(|windows| windows.not_an_effect.push(UNDENIED.to_owned())),
            [twice(UNDENIED, "undenied_effect, not_an_effect")]
        );
        assert_eq!(
            faults_after(|windows| windows.not_an_effect.push(DENIED.to_owned())),
            [twice(DENIED, "effect, not_an_effect")]
        );

        assert_eq!(
            win32_class_faults(&table(), &used, &BTreeSet::from(["libc::kill"])),
            [format!(
                "{WRAPPERS_TOML} classifies `{DENIED}` as `effect`, and {CLIPPY_TOML} does not \
                 deny it"
            )]
        );
        assert_eq!(
            win32_class_faults(
                &table(),
                &used,
                &BTreeSet::from([connect_denial.as_str(), pipe_denial.as_str()])
            ),
            [denied_as(UNDENIED, "[\"undenied_effect\"]")]
        );
        assert_eq!(
            faults_after(|windows| windows.not_an_effect.push("Win32::Gone".to_owned())),
            [format!(
                "{WRAPPERS_TOML} classifies `Win32::Gone` as `not_an_effect`, and the tree does \
                 not name it"
            )]
        );

        assert_eq!(
            faults_after(|windows| windows
                .undenied_effect
                .iter_mut()
                .for_each(|row| row.files.clear())),
            [format!(
                "the `undenied_effect` row of `{UNDENIED}` in {WRAPPERS_TOML} lists no file"
            )]
        );
        assert_eq!(
            faults_after(|windows| windows
                .undenied_effect
                .iter_mut()
                .for_each(|row| row.why_not_denied = " \n".to_owned())),
            [format!(
                "the `undenied_effect` row of `{UNDENIED}` in {WRAPPERS_TOML} gives no reason"
            )]
        );
    }

    /// What the rows of both effect classes of `windows`, each a function and the
    /// files that may name it, and `sources`, each a file and its [`win32_text`],
    /// disagree about, one entry for each fault.
    ///
    /// A file names a function when its text holds the last part of the
    /// function's path as a whole word: in an import, a full path, a path through
    /// `super::`, or a declaration by hand under that name. A raw name counts as
    /// the plain one, which is how the text has it.
    /// The files that name a function have to be exactly those in its row.
    /// Because the comparison goes by the name, a `use` that makes a function
    /// public or renames it is a fault in any file. So is a source whose
    /// `windows_sys` paths cannot be read, since it could hold such a `use`, and a
    /// `use` of the macro `include`: the test that refuses `include!` in every
    /// source knows it by that name alone.
    fn win32_effect_faults(
        windows: &WindowsSysClassification,
        sources: &[(String, String)],
    ) -> Vec<String> {
        let denied = windows.effect.iter().map(|row| (&row.path, &row.files));
        let undenied = windows
            .undenied_effect
            .iter()
            .map(|row| (&row.path, &row.files));
        let rows: Vec<(&String, &Vec<String>)> = denied.chain(undenied).collect();
        let effects: Vec<&str> = rows.iter().map(|(path, _)| path.as_str()).collect();
        let mut faults = Vec::new();
        for (file, text) in sources {
            for (path, files) in &rows {
                let name = last_part(path);
                let names_it = word_starts(text, name).next().is_some();
                let listed = files.contains(file);
                if names_it && !listed {
                    faults.push(format!(
                        "{file} names `{name}`, and the row of `{path}` in {WRAPPERS_TOML} does \
                         not list it"
                    ));
                }
                if listed && !names_it {
                    faults.push(format!(
                        "{file} does not name `{name}`, and the row of `{path}` in \
                         {WRAPPERS_TOML} lists it"
                    ));
                }
            }
            let imports_include = word_starts(text, "include")
                .any(|at| use_around(text.get(..at).unwrap_or_default()).is_some());
            if imports_include {
                faults.push(format!(
                    "{file} imports `include`, which can bring in a file that no check reads"
                ));
            }
            let named = windows_sys_names(text, &effects).unwrap_or_else(|error| {
                faults.push(format!(
                    "{file} names `windows_sys` paths that cannot be read: {error}"
                ));
                Vec::new()
            });
            for Named { path, import } in named {
                let path = path.join("::");
                let Some(import) = import.filter(|_| effects.contains(&path.as_str())) else {
                    continue;
                };
                if import.visibility == Visibility::Public {
                    push_once(
                        &mut faults,
                        format!(
                            "{file} imports `{path}` with a public `use`, which hands it on to \
                             other files"
                        ),
                    );
                }
                if let Some(alias) = import.binding.filter(|name| name != last_part(&path)) {
                    push_once(
                        &mut faults,
                        format!(
                            "{file} renames `{path}` to `{alias}` in a `use`, which hides the \
                             name its row goes by"
                        ),
                    );
                }
            }
        }
        for (path, files) in &rows {
            for file in *files {
                if !sources.iter().any(|(scanned, _)| scanned == file) {
                    faults.push(format!(
                        "{file} is not among the scanned sources, and the row of `{path}` in \
                         {WRAPPERS_TOML} lists it"
                    ));
                }
            }
        }
        faults
    }

    pub(in crate::effects::tests) fn win32_effects_are_named_only_where_their_rows_list() {
        const CONNECT: &str = "Win32::System::Pipes::ConnectNamedPipe";
        const TERMINATE: &str = "Win32::System::Threading::TerminateProcess";
        const LISTED: &str = "src/listed.rs";
        const OTHER: &str = "src/other.rs";
        const IMPORTS_AND_CALLS: &str = "use windows_sys::Win32::System::Pipes::ConnectNamedPipe;\n\
             fn connect() -> i32 { ConnectNamedPipe(pipe, overlapped) }\n";
        const BLOCK: &str = "extern \"system\" {\n\
             \x20   #[link_name = \"ConnectNamedPipe\"]\n\
             \x20   fn connect(pipe: HANDLE, overlapped: *mut OVERLAPPED) -> i32;\n\
             }\n";
        const WHY_LISTED: &str = "The list is there because an `extern` block can declare a Win32 \
                                  function under another name, with `link_name` or by its number, \
                                  which no other check of the policy sees";
        let rows = || {
            [
                (CONNECT.to_owned(), vec![LISTED.to_owned()]),
                (TERMINATE.to_owned(), Vec::new()),
            ]
            .into_iter()
        };
        // The same rows in one effect class and then in the other: the
        // comparison is the same for both.
        let in_effect = WindowsSysClassification {
            effect: rows()
                .map(|(path, files)| WindowsSysEffect { path, files })
                .collect(),
            undenied_effect: Vec::new(),
            not_an_effect: Vec::new(),
        };
        let in_undenied_effect = WindowsSysClassification {
            effect: Vec::new(),
            undenied_effect: rows()
                .map(|(path, files)| WindowsSysUndeniedEffect {
                    path,
                    files,
                    why_not_denied: String::new(),
                })
                .collect(),
            not_an_effect: Vec::new(),
        };
        let unlisted = |name: &str, path: &str| {
            vec![format!(
                "{OTHER} names `{name}`, and the row of `{path}` in {WRAPPERS_TOML} does not list \
                 it"
            )]
        };
        let public = || {
            vec![format!(
                "{LISTED} imports `{CONNECT}` with a public `use`, which hands it on to other files"
            )]
        };
        let renamed = |alias: &str| {
            vec![format!(
                "{LISTED} renames `{CONNECT}` to `{alias}` in a `use`, which hides the name its \
                 row goes by"
            )]
        };
        let cases = [
            (
                "the listed file imports the function and calls it",
                vec![(LISTED, IMPORTS_AND_CALLS)],
                Vec::new(),
            ),
            (
                "another file names it only in a comment and in a string",
                vec![
                    (LISTED, IMPORTS_AND_CALLS),
                    (
                        OTHER,
                        "// `ConnectNamedPipe` waits for a client.\n\
                         const OPERATION: &str = \"ConnectNamedPipe\";\n",
                    ),
                ],
                Vec::new(),
            ),
            (
                "another file has a longer name that begins with the function's",
                vec![
                    (LISTED, IMPORTS_AND_CALLS),
                    (OTHER, "fn wait() { ConnectNamedPipeOrStop(pipe) }\n"),
                ],
                Vec::new(),
            ),
            (
                "a second file names it by its full path",
                vec![
                    (LISTED, IMPORTS_AND_CALLS),
                    (
                        OTHER,
                        "fn connect() -> i32 {\n\
                         \x20   windows_sys::Win32::System::Pipes::ConnectNamedPipe(pipe, overlapped)\n\
                         }\n",
                    ),
                ],
                unlisted("ConnectNamedPipe", CONNECT),
            ),
            (
                "a second file names it by an import",
                vec![
                    (LISTED, IMPORTS_AND_CALLS),
                    (
                        OTHER,
                        "use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, PIPE_WAIT};\n",
                    ),
                ],
                unlisted("ConnectNamedPipe", CONNECT),
            ),
            (
                "a second file names it through `super::`",
                vec![
                    (LISTED, IMPORTS_AND_CALLS),
                    (
                        OTHER,
                        "fn connect() -> i32 { super::ConnectNamedPipe(pipe, overlapped) }\n",
                    ),
                ],
                unlisted("ConnectNamedPipe", CONNECT),
            ),
            (
                "a second file declares it by hand",
                vec![
                    (LISTED, IMPORTS_AND_CALLS),
                    (
                        OTHER,
                        "extern \"system\" {\n\
                         \x20   fn ConnectNamedPipe(pipe: HANDLE, overlapped: *mut OVERLAPPED) -> i32;\n\
                         }\n",
                    ),
                ],
                unlisted("ConnectNamedPipe", CONNECT),
            ),
            (
                "the listed file no longer names it",
                vec![(
                    LISTED,
                    "use windows_sys::Win32::System::Pipes::PIPE_WAIT;\n",
                )],
                vec![format!(
                    "{LISTED} does not name `ConnectNamedPipe`, and the row of `{CONNECT}` in \
                     {WRAPPERS_TOML} lists it"
                )],
            ),
            (
                "the listed file is not among the sources",
                vec![(OTHER, "fn other() {}\n")],
                vec![format!(
                    "{LISTED} is not among the scanned sources, and the row of `{CONNECT}` in \
                     {WRAPPERS_TOML} lists it"
                )],
            ),
            (
                "a file names a function whose list is empty",
                vec![
                    (LISTED, IMPORTS_AND_CALLS),
                    (OTHER, "fn stop() -> i32 { TerminateProcess(process, 1) }\n"),
                ],
                unlisted("TerminateProcess", TERMINATE),
            ),
            (
                "the listed file imports it with `pub(crate) use`",
                vec![(
                    LISTED,
                    "pub(crate) use windows_sys::Win32::System::Pipes::ConnectNamedPipe;\n",
                )],
                public(),
            ),
            (
                "the listed file imports it with `pub use`, inside a nested group",
                vec![(
                    LISTED,
                    "pub use windows_sys::Win32::{\n\
                     \x20   Foundation::HANDLE,\n\
                     \x20   System::{IO::OVERLAPPED, Pipes::{ConnectNamedPipe, PIPE_WAIT}},\n\
                     };\n",
                )],
                public(),
            ),
            (
                "the listed file imports it with `as` and another name",
                vec![(
                    LISTED,
                    "use windows_sys::Win32::System::Pipes::ConnectNamedPipe as connect;\n\
                     fn wait() -> i32 { connect(pipe, overlapped) }\n",
                )],
                renamed("connect"),
            ),
            (
                "the listed file renames its own import, in a second `use`",
                vec![(
                    LISTED,
                    "use windows_sys::Win32::System::Pipes::ConnectNamedPipe;\n\
                     use self::ConnectNamedPipe as connect;\n",
                )],
                renamed("connect"),
            ),
            (
                "the listed file holds a `windows_sys` path that cannot be read",
                vec![(
                    LISTED,
                    "use windows_sys::Win32::System::Pipes::ConnectNamedPipe;\n\
                     use windows_sys::Win32::Foundation::*;\n",
                )],
                vec![format!(
                    "{LISTED} names `windows_sys` paths that cannot be read: \
                     `windows_sys::Win32::Foundation::*` is a glob import, so the items it brings \
                     in cannot be seen"
                )],
            ),
            (
                "the listed file imports the function by its raw name and calls it",
                vec![(
                    LISTED,
                    "use windows_sys::Win32::System::Pipes::r#ConnectNamedPipe;\n\
                     fn connect() -> i32 { r#ConnectNamedPipe(pipe, overlapped) }\n",
                )],
                Vec::new(),
            ),
            (
                "a second file names it by an import, with a raw name",
                vec![
                    (LISTED, IMPORTS_AND_CALLS),
                    (
                        OTHER,
                        "use windows_sys::Win32::System::Pipes::r#ConnectNamedPipe;\n",
                    ),
                ],
                unlisted("ConnectNamedPipe", CONNECT),
            ),
            (
                "a second file names it by its full path, with a raw name",
                vec![
                    (LISTED, IMPORTS_AND_CALLS),
                    (
                        OTHER,
                        "fn connect() -> i32 {\n\
                         \x20   windows_sys::Win32::System::Pipes::r#ConnectNamedPipe(pipe, overlapped)\n\
                         }\n",
                    ),
                ],
                unlisted("ConnectNamedPipe", CONNECT),
            ),
            (
                "the listed file imports it by its raw name, with `as` and another name",
                vec![(
                    LISTED,
                    "use windows_sys::Win32::System::Pipes::r#ConnectNamedPipe as connect;\n",
                )],
                renamed("connect"),
            ),
            (
                "the listed file imports it by its raw name, with a public `use`",
                vec![(
                    LISTED,
                    "pub(crate) use windows_sys::Win32::System::Pipes::r#ConnectNamedPipe;\n",
                )],
                public(),
            ),
            (
                "the listed file renames it, with raw names in the path and a raw crate name",
                vec![(
                    LISTED,
                    "use r#windows_sys::Win32::r#System::r#Pipes::ConnectNamedPipe as connect;\n",
                )],
                renamed("connect"),
            ),
            (
                "the listed file imports it with a macro's `$vis use`",
                vec![(
                    LISTED,
                    "macro_rules! import {\n\
                     \x20   ($vis:vis) => {\n\
                     \x20       $vis use windows_sys::Win32::System::Pipes::ConnectNamedPipe;\n\
                     \x20   };\n\
                     }\n",
                )],
                public(),
            ),
            (
                "the listed file imports it with `$(pub)? use` in a macro",
                vec![(
                    LISTED,
                    "macro_rules! import {\n\
                     \x20   () => {\n\
                     \x20       $(pub)? use windows_sys::Win32::System::Pipes::ConnectNamedPipe;\n\
                     \x20   };\n\
                     }\n",
                )],
                public(),
            ),
            (
                "the listed file renames it through a path whose head is a macro's `$path`",
                vec![(
                    LISTED,
                    "macro_rules! import {\n\
                     \x20   ($path:ident) => {\n\
                     \x20       use $path::ConnectNamedPipe as connect;\n\
                     \x20   };\n\
                     }\n",
                )],
                renamed("connect"),
            ),
            (
                "the listed file renames it through a path whose head a macro repeats",
                vec![(
                    LISTED,
                    "macro_rules! import {\n\
                     \x20   ($($path:ident)::+) => {\n\
                     \x20       use $($path)::+::ConnectNamedPipe as connect;\n\
                     \x20   };\n\
                     }\n",
                )],
                renamed("connect"),
            ),
            (
                "the listed file imports it with an `as` that a macro can leave out",
                vec![(
                    LISTED,
                    "macro_rules! import {\n\
                     \x20   ($($name:ident)?) => {\n\
                     \x20       use windows_sys::Win32::System::Pipes::ConnectNamedPipe $(as $name)?;\n\
                     \x20   };\n\
                     }\n",
                )],
                vec![format!(
                    "{LISTED} names `windows_sys` paths that cannot be read: \
                     `windows_sys::{CONNECT}` is followed by a macro's `$` in a `use`, so the name \
                     it binds cannot be seen"
                )],
            ),
            (
                "the listed file renames it to a name that goes on after `_` outside ASCII",
                vec![(
                    LISTED,
                    "use windows_sys::Win32::System::Pipes::ConnectNamedPipe as _\u{301};\n",
                )],
                renamed("_\u{301}"),
            ),
            (
                "the listed file renames it to a name whose first character is no letter",
                vec![(
                    LISTED,
                    "use windows_sys::Win32::System::Pipes::ConnectNamedPipe as \u{212E};\n",
                )],
                renamed("\u{212E}"),
            ),
            (
                "another file has a name that goes on after the function's outside ASCII",
                vec![
                    (LISTED, IMPORTS_AND_CALLS),
                    (OTHER, "fn wait() { ConnectNamedPipe\u{301}(pipe) }\n"),
                ],
                Vec::new(),
            ),
            (
                "a raw `r#use` is a name, and the call after it stands in no import",
                vec![(
                    LISTED,
                    "use windows_sys::Win32::System::Pipes::ConnectNamedPipe;\n\
                     fn connect(r#use: HANDLE) -> isize { ConnectNamedPipe(r#use, overlapped) as isize }\n",
                )],
                Vec::new(),
            ),
            (
                "a `use<…>` is a type's capture list, and the call after it stands in no import",
                vec![(
                    LISTED,
                    "use windows_sys::Win32::System::Pipes::ConnectNamedPipe;\n\
                     fn connect<'a, T>(pipe: &'a Pipe<T>) -> impl Sized + use<'a, T> {\n\
                     \x20   ConnectNamedPipe(pipe.handle, overlapped) as isize\n\
                     }\n",
                )],
                Vec::new(),
            ),
            (
                "the listed file imports it after an item, in a block and under an attribute",
                vec![(
                    LISTED,
                    "mod first { use super::ConnectNamedPipe; }\n\
                     use windows_sys::Win32::System::Pipes::ConnectNamedPipe;\n\
                     #[cfg(test)]\n\
                     use self::ConnectNamedPipe;\n",
                )],
                Vec::new(),
            ),
            (
                "the last `use` before the function is the keyword, and a macro's matcher holds one",
                vec![(
                    LISTED,
                    "macro_rules! import {\n\
                     \x20   (use) => { use windows_sys::Win32::System::Pipes::ConnectNamedPipe; };\n\
                     }\n",
                )],
                Vec::new(),
            ),
            (
                "another file imports `include` under another name",
                vec![
                    (LISTED, IMPORTS_AND_CALLS),
                    (
                        OTHER,
                        "use std::include as bring;\nbring!(\"other.inc\");\n",
                    ),
                ],
                vec![format!(
                    "{OTHER} imports `include`, which can bring in a file that no check reads"
                )],
            ),
            (
                "the listed file renames it in a `use` right after a byte order mark",
                vec![(
                    LISTED,
                    "\u{FEFF}use windows_sys::Win32::System::Pipes::ConnectNamedPipe as connect;\n",
                )],
                renamed("connect"),
            ),
            (
                "a second file names it after a first line that Rust drops, with a quote in it",
                vec![
                    (LISTED, IMPORTS_AND_CALLS),
                    (
                        OTHER,
                        "#!tool \"\n\
                         use windows_sys::Win32::System::Pipes::ConnectNamedPipe;\n",
                    ),
                ],
                unlisted("ConnectNamedPipe", CONNECT),
            ),
            (
                "a second file names it on a first line that opens an attribute",
                vec![
                    (LISTED, IMPORTS_AND_CALLS),
                    (
                        OTHER,
                        "#! /* on */ [cfg(windows)] use super::ConnectNamedPipe;\n",
                    ),
                ],
                unlisted("ConnectNamedPipe", CONNECT),
            ),
            (
                "the listed file renames it in a group, after a glob and a group that closes",
                vec![(
                    LISTED,
                    "use super::{\n\
                     \x20   io::*,\n\
                     \x20   wait::{Pending},\n\
                     \x20   ConnectNamedPipe as connect,\n\
                     };\n",
                )],
                renamed("connect"),
            ),
            (
                "the listed file's macro renames it behind an optional `$(…)?`",
                vec![(
                    LISTED,
                    "macro_rules! import {\n\
                     \x20   ($($module:ident)?) => { use $($module::)?ConnectNamedPipe as connect; };\n\
                     }\n",
                )],
                renamed("connect"),
            ),
            (
                "a call after a public `use` of another item stands in no import",
                vec![(
                    LISTED,
                    "use windows_sys::Win32::System::Pipes::ConnectNamedPipe;\n\
                     pub use crate::pipe::Listener;\n\
                     fn connect() -> i32 { ConnectNamedPipe(pipe, overlapped) }\n",
                )],
                Vec::new(),
            ),
            (
                "a cast of the function after its import renames nothing",
                vec![(
                    LISTED,
                    "use windows_sys::Win32::System::Pipes::ConnectNamedPipe;\n\
                     fn address() -> usize { ConnectNamedPipe as usize }\n",
                )],
                Vec::new(),
            ),
            (
                "a name that begins with `use` is not the keyword",
                vec![(
                    LISTED,
                    "use windows_sys::Win32::System::Pipes::ConnectNamedPipe;\n\
                     fn connect(user: HANDLE) -> i32 { ConnectNamedPipe(user, overlapped) }\n",
                )],
                Vec::new(),
            ),
            (
                "the listed file imports it with `as _`, which binds no name",
                vec![(
                    LISTED,
                    "use windows_sys::Win32::System::Pipes::ConnectNamedPipe as _;\n",
                )],
                Vec::new(),
            ),
        ];
        let read = |sources: Vec<(&str, &str)>| -> Vec<(String, String)> {
            sources
                .into_iter()
                .map(|(file, source)| (file.to_owned(), win32_text(source)))
                .collect()
        };
        for (what, sources, expected) in cases {
            let sources = read(sources);
            for (class, windows) in [
                ("effect", &in_effect),
                ("undenied_effect", &in_undenied_effect),
            ] {
                assert_eq!(
                    win32_effect_faults(windows, &sources),
                    expected,
                    "{what}, with the rows in `{class}`: {sources:#?}"
                );
            }
        }

        // Declarations by hand under another name, which the comparison above
        // cannot see: `LISTED` is the one file that may hold an `extern` block.
        let block_in = |file: &str| {
            vec![format!(
                "{file} holds an `extern` block, and `EXTERN_BLOCK_FILES` lacks it. {WHY_LISTED}"
            )]
        };
        let no_block_in = |file: &str| {
            vec![format!(
                "{file} holds no `extern` block, and `EXTERN_BLOCK_FILES` has it. {WHY_LISTED}"
            )]
        };
        let cases = [
            (
                "the listed file holds a block",
                vec![(LISTED, BLOCK), (OTHER, "fn other() {}\n")],
                Vec::new(),
            ),
            (
                "a file that is not listed holds a block",
                vec![(LISTED, BLOCK), (OTHER, BLOCK)],
                block_in(OTHER),
            ),
            (
                "the listed file holds no block",
                vec![(LISTED, "fn listed() {}\n")],
                no_block_in(LISTED),
            ),
            (
                "`extern \"system\" fn` is an item and a type, and no block",
                vec![
                    (LISTED, BLOCK),
                    (
                        OTHER,
                        "extern \"system\" fn handler(event: u32) -> i32 { 1 }\n\
                         type Handler = unsafe extern \"system\" fn(u32) -> i32;\n",
                    ),
                ],
                Vec::new(),
            ),
            (
                "`extern crate` is no block",
                vec![(LISTED, BLOCK), (OTHER, "extern crate alloc;\n")],
                Vec::new(),
            ),
            (
                "`unsafe extern` opens a block",
                vec![
                    (LISTED, BLOCK),
                    (OTHER, "unsafe extern \"C\" {\n    safe fn connect();\n}\n"),
                ],
                block_in(OTHER),
            ),
            (
                "a block whose ABI is a macro's `$abi`",
                vec![
                    (LISTED, BLOCK),
                    (
                        OTHER,
                        "macro_rules! declare {\n\
                         \x20   ($abi:literal) => {\n\
                         \x20       extern $abi { fn connect(); }\n\
                         \x20   };\n\
                         }\n",
                    ),
                ],
                block_in(OTHER),
            ),
        ];
        for (what, sources, expected) in cases {
            let sources = read(sources);
            assert_eq!(
                extern_block_faults(&[LISTED], &sources),
                expected,
                "{what}: {sources:#?}"
            );
        }
    }

    const WINDOWS_SYS: &str = "windows_sys";

    /// The text the checks of Win32 names read: `source` with its comments and
    /// strings blanked and each name written the plain way, as Rust reads it.
    ///
    /// A raw name loses its `r#`, and `r#use`, `r#as` and `r#pub` get two
    /// underscores in its place, since they would read as the keywords without
    /// it. The Kelvin sign, U+212A, becomes a capital K: it is the one character
    /// outside ASCII that Rust reads as an ASCII letter.
    ///
    /// What Rust drops at the head of a file goes before the blanking: a byte
    /// order mark, which would count as a part of the first name, and a first
    /// line that begins with `#!` and opens no attribute, whose quotes would hide
    /// the code after them.
    fn win32_text(source: &str) -> String {
        const RAW: &str = "r#";
        const KEYWORDS: [&str; 3] = ["use", "as", "pub"];
        const SHEBANG: &str = "#!";
        let source = source.strip_prefix('\u{FEFF}').unwrap_or(source);
        let next = past_comments_and_whitespace(source, SHEBANG.len(), false);
        let code = if source.starts_with(SHEBANG) && source.as_bytes().get(next) != Some(&b'[') {
            source.split_once('\n').map_or("", |(_, code)| code)
        } else {
            source
        };
        let code = blank_comments_and_strings(code);
        let mut text = String::with_capacity(code.len());
        let mut copied = 0;
        for (at, _) in code.match_indices(RAW) {
            let head = code.get(..at).unwrap_or_default();
            let name = leading_name(code.get(at + RAW.len()..).unwrap_or_default());
            if name.is_empty() || head.ends_with(is_ident_char) {
                continue;
            }
            text.push_str(head.get(copied..).unwrap_or_default());
            if KEYWORDS.contains(&name) {
                text.push_str("__");
            }
            copied = at + RAW.len();
        }
        text.push_str(code.get(copied..).unwrap_or_default());
        text.replace('\u{212A}', "K")
    }

    /// Every path below `windows_sys::` that `text`, a source's [`win32_text`],
    /// names, without that prefix: plain paths in code, single imports,
    /// and groups nested to any depth over any white space. `self` in a group
    /// names the module before it, and `X as Y` names `X`.
    ///
    /// The reading refuses where it cannot be sure, naming the path, and one
    /// refusal makes the whole reading one. A path that ends at a namespace is
    /// refused, the items reached through it being out of sight: the crate
    /// itself, `Win32`, `Wdk` and the areas directly under them, a path the text
    /// continues with `::` elsewhere, a name a `use` binds followed by a `::`
    /// that opens neither a turbofish nor a call of `default`, and a `::` or a
    /// group followed by no item. So is a last part without a capital
    /// that the text neither calls nor continues as a path to a function, a glob,
    /// and a group that never closes.
    fn windows_sys_paths(text: &str) -> Result<BTreeSet<String>, String> {
        let named = windows_sys_names(text, &[])?;
        Ok(named.iter().map(|name| name.path.join("::")).collect())
    }

    /// Every path [`windows_sys_paths`] reads in `text`, under the same refusals,
    /// each time it is named and with what the `use` that names it makes of it.
    ///
    /// A `use` can reach an item through another path than the crate's, such as
    /// `self::` or `super::`. One whose name is the last part of a path in
    /// `effects` is read too, as naming that path.
    fn windows_sys_names(text: &str, effects: &[&str]) -> Result<Vec<Named>, String> {
        let mut trees = UseTrees::default();
        for at in word_starts(text, WINDOWS_SYS) {
            let held_by = use_around(text.get(..at).unwrap_or_default());
            let mut cursor = Cursor {
                text,
                at: at + WINDOWS_SYS.len(),
            };
            let read = if cursor.eat("::") {
                trees.tree(&mut cursor, Vec::new(), held_by)
            } else {
                Err(ends_at_a_namespace(&[]))
            };
            if let Err(error) = read {
                push_once(&mut trees.errors, error);
            }
        }
        for effect in effects {
            let name = last_part(effect);
            for at in word_starts(text, name) {
                let held_by = use_around(text.get(..at).unwrap_or_default());
                let mut cursor = Cursor {
                    text,
                    at: at + name.len(),
                };
                if held_by.is_none() || trees.read_to.contains(&cursor.at) {
                    continue;
                }
                let path = effect.split("::").map(str::to_owned).collect();
                if let Err(error) = trees.leaf(&mut cursor, path, held_by) {
                    push_once(&mut trees.errors, error);
                }
            }
        }
        trees.finish(text)
    }

    /// A path a reading named and, in a `use`, what that makes of the item.
    struct Named {
        path: Vec<String>,
        import: Option<Import>,
    }

    struct Import {
        /// The name the `use` binds, which is none for `as _`.
        binding: Option<String>,
        visibility: Visibility,
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Visibility {
        /// Nothing stands between the `use` and the item, the brace or the
        /// attribute before it.
        Private,
        /// Something does: `pub`, `pub(…)` whatever the parentheses hold, or what
        /// a macro can put a `pub` in, such as `$vis`.
        Public,
    }

    #[derive(Default)]
    struct UseTrees {
        named: Vec<Named>,
        namespaces: BTreeSet<Vec<String>>,
        /// Where the last part of each path read ends in the text.
        read_to: BTreeSet<usize>,
        errors: Vec<String>,
    }

    impl UseTrees {
        /// Reads on from just after a `::` that follows `path`.
        fn tree(
            &mut self,
            cursor: &mut Cursor<'_>,
            mut path: Vec<String>,
            held_by: Option<Visibility>,
        ) -> Result<(), String> {
            loop {
                self.namespaces.insert(path.clone());
                if cursor.eat("*") {
                    return Err(format!(
                        "`{}::*` is a glob import, so the items it brings in cannot be seen",
                        spelled(&path)
                    ));
                }
                if cursor.eat("{") {
                    return self.group(cursor, &path, held_by);
                }
                let Some(part) = cursor.ident() else {
                    return Err(ends_at_a_namespace(&path));
                };
                path.push(part.to_owned());
                let mut ahead = *cursor;
                if !ahead.eat("::") || ahead.next_is("<") {
                    return self.leaf(cursor, path, held_by);
                }
                *cursor = ahead;
            }
        }

        /// Reads on from just after the `{` that follows `prefix::`.
        fn group(
            &mut self,
            cursor: &mut Cursor<'_>,
            prefix: &[String],
            held_by: Option<Visibility>,
        ) -> Result<(), String> {
            let never_closes =
                || format!("`{}::{{` opens a group that never closes", spelled(prefix));
            let mut empty = true;
            loop {
                if cursor.at_end() || cursor.next_is(";") {
                    return Err(never_closes());
                }
                if cursor.eat("}") {
                    return if empty {
                        Err(ends_at_a_namespace(prefix))
                    } else {
                        Ok(())
                    };
                }
                if cursor.eat_word("self") {
                    let module = prefix.last().map_or(WINDOWS_SYS, String::as_str);
                    let import = imported(cursor, prefix, module, held_by)?;
                    self.named.push(Named {
                        path: prefix.to_vec(),
                        import,
                    });
                } else {
                    self.tree(cursor, prefix.to_vec(), held_by)?;
                }
                empty = false;
                if !cursor.eat(",") && !cursor.next_is("}") {
                    return Err(never_closes());
                }
            }
        }

        /// Reads what follows the last part of `path`.
        fn leaf(
            &mut self,
            cursor: &mut Cursor<'_>,
            path: Vec<String>,
            held_by: Option<Visibility>,
        ) -> Result<(), String> {
            self.read_to.insert(cursor.at);
            let a_function = continues_as_a_function(*cursor);
            let last = path.last().map_or("", String::as_str);
            let capital = last.starts_with(char::is_uppercase);
            let import = imported(cursor, &path, last, held_by)?;
            if capital || a_function {
                self.named.push(Named { path, import });
            } else {
                push_once(
                    &mut self.errors,
                    format!(
                        "`{}` ends at a name in lower case that the text neither calls nor \
                         continues as a path to a function, so it cannot be told from a module",
                        spelled(&path)
                    ),
                );
            }
            Ok(())
        }

        fn finish(self, text: &str) -> Result<Vec<Named>, String> {
            let Self {
                named,
                namespaces,
                read_to: _,
                mut errors,
            } = self;
            for Named { path, import } in &named {
                let binding = import.as_ref().and_then(|import| import.binding.as_ref());
                let a_namespace = path.is_empty()
                    || namespaces.contains(path)
                    || is_an_area(path)
                    || binding.is_some_and(|name| heads_a_path(text, name));
                if a_namespace {
                    push_once(&mut errors, ends_at_a_namespace(path));
                }
            }
            if errors.is_empty() {
                Ok(named)
            } else {
                Err(errors.join("\n"))
            }
        }
    }

    #[derive(Clone, Copy)]
    struct Cursor<'t> {
        text: &'t str,
        at: usize,
    }

    impl<'t> Cursor<'t> {
        fn rest(&self) -> &'t str {
            self.text.get(self.at..).unwrap_or_default()
        }

        fn skip_space(&mut self) {
            let rest = self.rest();
            self.at += rest.len() - rest.trim_start_matches(is_rustc_whitespace).len();
        }

        fn at_end(mut self) -> bool {
            self.skip_space();
            self.rest().is_empty()
        }

        /// After any white space, `token` if it comes next.
        fn eat(&mut self, token: &str) -> bool {
            self.skip_space();
            let found = self.rest().starts_with(token);
            if found {
                self.at += token.len();
            }
            found
        }

        fn next_is(mut self, token: &str) -> bool {
            self.eat(token)
        }

        fn ident(&mut self) -> Option<&'t str> {
            self.skip_space();
            let word = leading_name(self.rest());
            if word.is_empty() || word.starts_with(|character: char| character.is_ascii_digit()) {
                return None;
            }
            self.at += word.len();
            Some(word)
        }

        fn eat_word(&mut self, word: &str) -> bool {
            let mut ahead = *self;
            let found = ahead.ident() == Some(word);
            if found {
                *self = ahead;
            }
            found
        }
    }

    /// Whether `character` can stand in a name. In a [`win32_text`] every
    /// character outside ASCII does: the comments, the strings and the white
    /// space that could hold another are blanked.
    fn is_ident_char(character: char) -> bool {
        character.is_ascii_alphanumeric() || character == '_' || !character.is_ascii()
    }

    /// The name characters `text` begins with.
    fn leading_name(text: &str) -> &str {
        text.split(|character| !is_ident_char(character))
            .next()
            .unwrap_or_default()
    }

    /// Where `word` stands in `text` as a whole name, and not as a part of a longer one.
    fn word_starts(text: &str, word: &str) -> impl Iterator<Item = usize> {
        text.match_indices(word)
            .map(|(at, _)| at)
            .filter(move |&at| {
                let before = text.get(..at).and_then(|head| head.chars().next_back());
                let after = text
                    .get(at + word.len()..)
                    .and_then(|tail| tail.chars().next());
                !before.is_some_and(is_ident_char) && !after.is_some_and(is_ident_char)
            })
    }

    /// The visibility of the `use` declaration that the text `before` an
    /// occurrence ends in, if one holds it: no use tree holds a `;`, so the last
    /// whole word `use` after the last `;` is the keyword, whatever stands
    /// between it and the occurrence. A `use` before a `<` is the capture list of
    /// a type. Outside a declaration, `as` is a cast and binds nothing.
    fn use_around(before: &str) -> Option<Visibility> {
        const USE: &str = "use";
        let statement = before.rfind(';').map_or(0, |at| at + 1);
        let keyword = word_starts(before.get(statement..).unwrap_or_default(), USE)
            .map(|at| statement + at)
            .filter(|at| {
                let after = Cursor {
                    text: before,
                    at: at + USE.len(),
                };
                !after.next_is("<")
            })
            .last()?;
        let declared = before.get(..keyword).unwrap_or_default();
        Some(visibility_at_the_end_of(declared))
    }

    /// The visibility of an import whose `use` follows `declared`. It is private
    /// when, white space aside, nothing stands there or the text ends in the `;`
    /// or the `}` of an item, the `{` of a block or the `]` of an attribute. After
    /// anything else it counts as public: after `pub` and `pub(…)`, and after a
    /// macro's `$vis` or `$(pub)?`, which can hold one.
    fn visibility_at_the_end_of(declared: &str) -> Visibility {
        let declared = declared.trim_end_matches(is_rustc_whitespace);
        if declared.is_empty() || declared.ends_with([';', '{', '}', ']']) {
            Visibility::Private
        } else {
            Visibility::Public
        }
    }

    /// What the `use` of visibility `held_by` makes of the item `path` names: it
    /// binds `name`, or what `as` renames it to. A macro's `$` after the item is
    /// refused, since it can hold an `as`. Nothing outside a `use`, where `as` is
    /// a cast the caller does not read.
    fn imported(
        cursor: &mut Cursor<'_>,
        path: &[String],
        name: &str,
        held_by: Option<Visibility>,
    ) -> Result<Option<Import>, String> {
        let Some(visibility) = held_by else {
            return Ok(None);
        };
        let binding = if cursor.eat_word("as") {
            match cursor.ident() {
                Some("_") => None,
                Some(alias) => Some(alias.to_owned()),
                None => {
                    return Err(format!(
                        "`{}` is renamed by an `as` that names nothing",
                        spelled(path)
                    ));
                }
            }
        } else if cursor.next_is("$") {
            return Err(format!(
                "`{}` is followed by a macro's `$` in a `use`, so the name it binds cannot be seen",
                spelled(path)
            ));
        } else {
            Some(name.to_owned())
        };
        Ok(Some(Import {
            binding,
            visibility,
        }))
    }

    /// The last part of a path, which is the name of the item.
    fn last_part(path: &str) -> &str {
        path.rsplit_once("::").map_or(path, |(_, name)| name)
    }

    /// Whether what follows a last part shows a function or a macro, which no
    /// module is: a call, a `!` that is no `!=`, or the `::<` of a path to a
    /// generic function.
    fn continues_as_a_function(cursor: Cursor<'_>) -> bool {
        let rest = cursor.rest().trim_start_matches(is_rustc_whitespace);
        rest.starts_with('(')
            || rest
                .strip_prefix('!')
                .is_some_and(|tail| !tail.starts_with('='))
            || rest.strip_prefix("::").is_some_and(|tail| {
                tail.trim_start_matches(is_rustc_whitespace)
                    .starts_with('<')
            })
    }

    /// Whether `name` is followed anywhere in `text` by a `::` that opens neither
    /// a turbofish nor a call of `default`, as a module a `use` bound would be:
    /// at the head of a path or after `self::`, `super::`, `crate::` or any
    /// other, since a module bound in one place is reached through the paths of
    /// others. A `::` followed by the whole word `default` and then `(`, over any
    /// white space, calls the `Default` of a type: windows-sys gives its types
    /// `Default`, and none of its namespaces holds an item named `default`, so
    /// that call shows no module. Every other `::` after the name does, also
    /// where the text follows the same name with `::default()` elsewhere.
    fn heads_a_path(text: &str, name: &str) -> bool {
        word_starts(text, name).any(|at| {
            let mut cursor = Cursor {
                text,
                at: at + name.len(),
            };
            cursor.eat("::")
                && !cursor.next_is("<")
                && !(cursor.eat_word("default") && cursor.next_is("("))
        })
    }

    /// windows-sys mirrors the metadata namespaces `Windows.Win32.<Area>` and
    /// `Windows.Wdk.<Area>` and declares every item in an area or below one, so
    /// `Win32`, `Wdk` and each path one part below them is a namespace.
    fn is_an_area(path: &[String]) -> bool {
        matches!(path, [root] | [root, _] if root == "Win32" || root == "Wdk")
    }

    fn spelled(path: &[String]) -> String {
        std::iter::once(WINDOWS_SYS)
            .chain(path.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join("::")
    }

    fn ends_at_a_namespace(path: &[String]) -> String {
        format!(
            "`{}` ends at a namespace, so the items reached through it cannot be seen",
            spelled(path)
        )
    }

    fn push_once(errors: &mut Vec<String>, error: String) {
        if !errors.contains(&error) {
            errors.push(error);
        }
    }

    pub(in crate::effects::tests) fn windows_sys_use_trees_are_read() {
        let paths = |names: &[&str]| -> Result<BTreeSet<String>, String> {
            Ok(names.iter().map(|name| (*name).to_owned()).collect())
        };
        let namespace = |path: &str| {
            format!("`{path}` ends at a namespace, so the items reached through it cannot be seen")
        };
        let lower_case = |path: &str| {
            format!(
                "`{path}` ends at a name in lower case that the text neither calls nor continues \
                 as a path to a function, so it cannot be told from a module"
            )
        };
        let glob = |path: &str| {
            format!("`{path}::*` is a glob import, so the items it brings in cannot be seen")
        };
        let never_closes = |path: &str| format!("`{path}::{{` opens a group that never closes");
        let rows = [
            (
                "plain paths in code: constants, a type and a call",
                "let access = windows_sys::Win32::Foundation::GENERIC_READ\n\
                 \x20   | windows_sys::Win32::Foundation::GENERIC_WRITE;\n\
                 let handle: windows_sys::Win32::Foundation::HANDLE = open(access);\n\
                 unsafe { windows_sys::Win32::Foundation::CloseHandle(handle) };\n",
                paths(&[
                    "Win32::Foundation::CloseHandle",
                    "Win32::Foundation::GENERIC_READ",
                    "Win32::Foundation::GENERIC_WRITE",
                    "Win32::Foundation::HANDLE",
                ]),
            ),
            (
                "single imports, one directly under an area and one from `::`",
                "use windows_sys::Win32::System::Threading::OpenProcess;\n\
                 use windows_sys::Win32::Security::ACL;\n\
                 use ::windows_sys::core::PCWSTR;\n",
                paths(&[
                    "Win32::Security::ACL",
                    "Win32::System::Threading::OpenProcess",
                    "core::PCWSTR",
                ]),
            ),
            (
                "a grouped import",
                "use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};\n",
                paths(&[
                    "Win32::Foundation::CloseHandle",
                    "Win32::Foundation::HANDLE",
                ]),
            ),
            (
                "groups nested to any depth",
                "use windows_sys::{\
                 Win32::{Foundation::{CloseHandle, HANDLE}, \
                 Storage::{FileSystem::{CreateFileW, OPEN_EXISTING}}, System::IO::OVERLAPPED}, \
                 core::PCWSTR};\n",
                paths(&[
                    "Win32::Foundation::CloseHandle",
                    "Win32::Foundation::HANDLE",
                    "Win32::Storage::FileSystem::CreateFileW",
                    "Win32::Storage::FileSystem::OPEN_EXISTING",
                    "Win32::System::IO::OVERLAPPED",
                    "core::PCWSTR",
                ]),
            ),
            (
                "groups over several lines, with trailing commas",
                "#[cfg(windows)]\n\
                 use windows_sys::Win32::Storage::FileSystem::{\n\
                 \x20   CreateFileW, FILE_SHARE_READ,\n\
                 \x20   OPEN_EXISTING,\n\
                 };\n\
                 use windows_sys::Win32::{\n\
                 \x20   Foundation::{HANDLE,},\n\
                 \x20   System::IO::OVERLAPPED,\n\
                 };\n",
                paths(&[
                    "Win32::Foundation::HANDLE",
                    "Win32::Storage::FileSystem::CreateFileW",
                    "Win32::Storage::FileSystem::FILE_SHARE_READ",
                    "Win32::Storage::FileSystem::OPEN_EXISTING",
                    "Win32::System::IO::OVERLAPPED",
                ]),
            ),
            (
                "any white space rustc reads, between every token",
                "use windows_sys :: Win32\n\t::  Foundation::\u{000B}{ CloseHandle ,\u{2029}\n \
                 HANDLE , } ;\n\
                 let code = windows_sys\n    ::Win32 ::Foundation:: GetLastError ();\n",
                paths(&[
                    "Win32::Foundation::CloseHandle",
                    "Win32::Foundation::GetLastError",
                    "Win32::Foundation::HANDLE",
                ]),
            ),
            (
                "`self` in a group names the module before it, which is a namespace",
                "use windows_sys::Win32::Storage::FileSystem::{self, CreateFileW};\n",
                Err(namespace("windows_sys::Win32::Storage::FileSystem")),
            ),
            (
                "`self` in a nested group, renamed",
                "use windows_sys::Win32::System::{IO::{self as io}, Threading::OpenProcess};\n",
                Err(namespace("windows_sys::Win32::System::IO")),
            ),
            (
                "`X as Y` names `X`, and `as _` too",
                "use windows_sys::Win32::Foundation::{CloseHandle as close_handle, \
                 HANDLE as RawHandle};\n\
                 use windows_sys::Win32::System::IO::OVERLAPPED as _;\n\
                 let raw: RawHandle = 0 as RawHandle;\n",
                paths(&[
                    "Win32::Foundation::CloseHandle",
                    "Win32::Foundation::HANDLE",
                    "Win32::System::IO::OVERLAPPED",
                ]),
            ),
            (
                "an `as` in code is a cast, and binds no name",
                "let raw = windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE as usize;\n\
                 let limit = usize::MAX;\n",
                paths(&["Win32::Foundation::INVALID_HANDLE_VALUE"]),
            ),
            (
                "an imported type whose `default` is called, alone",
                "use windows_sys::Win32::Foundation::FILETIME;\n\
                 let mut created = FILETIME::default();\n",
                paths(&["Win32::Foundation::FILETIME"]),
            ),
            (
                "an imported type whose `default` is called for the rest of a record",
                "use windows_sys::Win32::System::IO::OVERLAPPED;\n\
                 let mut record = OVERLAPPED {\n\
                 \x20   hEvent: event,\n\
                 \x20   ..OVERLAPPED::default()\n\
                 };\n",
                paths(&["Win32::System::IO::OVERLAPPED"]),
            ),
            (
                "an imported type whose `default` is called, over any white space",
                "use windows_sys::Win32::System::IO::OVERLAPPED;\n\
                 let record = OVERLAPPED\n    ::\u{000B}default\t ();\n",
                paths(&["Win32::System::IO::OVERLAPPED"]),
            ),
            (
                "a path that ends at an area, followed by no item",
                "use windows_sys::Win32::Foundation;\n",
                Err(namespace("windows_sys::Win32::Foundation")),
            ),
            (
                "the crate itself",
                "extern crate windows_sys;\nuse windows_sys as sys;\n",
                Err(namespace("windows_sys")),
            ),
            (
                "a path the text continues elsewhere",
                "use windows_sys::Win32::Storage::FileSystem;\n\
                 let file = unsafe { windows_sys::Win32::Storage::FileSystem::CreateFileW(name) };\n",
                Err(namespace("windows_sys::Win32::Storage::FileSystem")),
            ),
            (
                "a name a `use` binds, heading a path",
                "use windows_sys::Win32::System::Pipes;\n\
                 let connected = unsafe { Pipes::ConnectNamedPipe(pipe, overlapped) };\n",
                Err(namespace("windows_sys::Win32::System::Pipes")),
            ),
            (
                "a name a `use` binds, reached through `super::`",
                "use windows_sys::Win32::System::Pipes;\n\
                 let created = unsafe { super::Pipes::CreateNamedPipeW(name) };\n",
                Err(namespace("windows_sys::Win32::System::Pipes")),
            ),
            (
                "a name a `use` binds, reached through `self::`",
                "use windows_sys::Win32::System::Pipes;\n\
                 let connected = unsafe { self::Pipes::ConnectNamedPipe(pipe, overlapped) };\n",
                Err(namespace("windows_sys::Win32::System::Pipes")),
            ),
            (
                "a name a `use` binds, imported from through `self::`",
                "pub(crate) use windows_sys::Win32::System::Pipes;\n\
                 use self::Pipes::WaitNamedPipeW;\n",
                Err(namespace("windows_sys::Win32::System::Pipes")),
            ),
            (
                "a name a `use` binds, reached through another module's path",
                "pub(crate) use windows_sys::Win32::System::Pipes;\n\
                 let called = unsafe { crate::capacity_serve::Pipes::CallNamedPipeW(name) };\n",
                Err(namespace("windows_sys::Win32::System::Pipes")),
            ),
            (
                "the name an `as` binds, heading a path",
                "use windows_sys::Win32::System::Pipes as pipes;\n\
                 let created = unsafe { pipes::CreateNamedPipeW(name) };\n",
                Err(namespace("windows_sys::Win32::System::Pipes")),
            ),
            (
                "a name a `use` binds, followed once by a call of `default` and once by a path",
                "use windows_sys::Win32::System::Pipes;\n\
                 let defaults = Pipes::default();\n\
                 let created = unsafe { Pipes::CreateNamedPipeW(name) };\n",
                Err(namespace("windows_sys::Win32::System::Pipes")),
            ),
            (
                "a name a `use` binds, followed by a longer name that begins with `default`",
                "use windows_sys::Win32::System::Pipes;\n\
                 let named = unsafe { Pipes::default_name(pipe) };\n",
                Err(namespace("windows_sys::Win32::System::Pipes")),
            ),
            (
                "a name a `use` binds, followed by a `default` that is not called",
                "use windows_sys::Win32::System::Pipes;\n\
                 let made = Pipes::default;\n",
                Err(namespace("windows_sys::Win32::System::Pipes")),
            ),
            (
                "a `::` followed by no item",
                "macro_rules! code {\n\
                 \x20   ($name:ident) => {\n\
                 \x20       windows_sys::Win32::Foundation::$name\n\
                 \x20   };\n\
                 }\n",
                Err(namespace("windows_sys::Win32::Foundation")),
            ),
            (
                "a group that holds no item",
                "use windows_sys::Win32::Foundation::{};\n",
                Err(namespace("windows_sys::Win32::Foundation")),
            ),
            (
                "a last part in lower case, called as a function and as a macro",
                "let closed = unsafe { windows_sys::Win32::Networking::WinSock::closesocket(s) };\n\
                 let name = windows_sys::core::w!(\"pipe\");\n",
                paths(&["Win32::Networking::WinSock::closesocket", "core::w"]),
            ),
            (
                "a last part in lower case, continued as a path to a function",
                "let block = unsafe { windows_sys::Win32::System::Memory::local_block::<u8>(n) };\n",
                paths(&["Win32::System::Memory::local_block"]),
            ),
            (
                "a last part in lower case that a `use` imports",
                "use windows_sys::Win32::Networking::WinSock::closesocket;\n",
                Err(lower_case(
                    "windows_sys::Win32::Networking::WinSock::closesocket",
                )),
            ),
            (
                "a last part in lower case that code names and does not call",
                "let close = windows_sys::Win32::Networking::WinSock::closesocket;\n",
                Err(lower_case(
                    "windows_sys::Win32::Networking::WinSock::closesocket",
                )),
            ),
            (
                "a last part in lower case compared, a `!=` being no macro",
                "let same = windows_sys::Win32::Networking::WinSock::closesocket != close;\n",
                Err(lower_case(
                    "windows_sys::Win32::Networking::WinSock::closesocket",
                )),
            ),
            (
                "a module in lower case",
                "use windows_sys::core;\n",
                Err(lower_case("windows_sys::core")),
            ),
            (
                "a glob import",
                "use windows_sys::Win32::Foundation::*;\n",
                Err(glob("windows_sys::Win32::Foundation")),
            ),
            (
                "a glob in a nested group",
                "use windows_sys::Win32::{Foundation::HANDLE, System::IO::*};\n",
                Err(glob("windows_sys::Win32::System::IO")),
            ),
            (
                "a glob of the crate",
                "use windows_sys::*;\n",
                Err(glob("windows_sys")),
            ),
            (
                "a group that never closes",
                "use windows_sys::Win32::Foundation::{CloseHandle, HANDLE",
                Err(never_closes("windows_sys::Win32::Foundation")),
            ),
            (
                "a group that never closes, after a trailing comma",
                "use windows_sys::Win32::Foundation::{CloseHandle,\n",
                Err(never_closes("windows_sys::Win32::Foundation")),
            ),
            (
                "a group that reaches the end of its `use` unclosed",
                "use windows_sys::Win32::Foundation::{CloseHandle,;\nfn main() {}\n",
                Err(never_closes("windows_sys::Win32::Foundation")),
            ),
            (
                "an outer group that never closes, its inner group closed",
                "use windows_sys::Win32::{Foundation::{CloseHandle, HANDLE};\nfn main() {}\n",
                Err(never_closes("windows_sys::Win32")),
            ),
            (
                "an `as` that names nothing",
                "use windows_sys::Win32::Foundation::HANDLE as;\n",
                Err(
                    "`windows_sys::Win32::Foundation::HANDLE` is renamed by an `as` that names \
                     nothing"
                        .to_owned(),
                ),
            ),
            (
                "each error names its path, and a path read beside one is not returned",
                "use windows_sys::Win32::Foundation::{self, HANDLE};\n\
                 use windows_sys::Win32::System::IO::*;\n\
                 use windows_sys::core;\n",
                Err([
                    glob("windows_sys::Win32::System::IO"),
                    lower_case("windows_sys::core"),
                    namespace("windows_sys::Win32::Foundation"),
                ]
                .join("\n")),
            ),
            (
                "a longer name that only ends in `windows_sys`",
                "use my_windows_sys::Win32::Foundation::{self, HANDLE};\n\
                 let closed = crate::my_windows_sys::Win32::Foundation::CloseHandle(handle);\n",
                paths(&[]),
            ),
            (
                "a longer name that only begins with it",
                "use windows_sys_ext::Win32::*;\nlet value = windows_sys2::core::w;\n",
                paths(&[]),
            ),
            (
                "comments and strings, blanked before the reading",
                "// use windows_sys::Win32::Foundation::*;\n\
                 let doc = \"windows_sys::core\";\n\
                 use windows_sys::Win32::Foundation::HANDLE; /* windows_sys::Win32 */\n",
                paths(&["Win32::Foundation::HANDLE"]),
            ),
            (
                "raw names inside a path",
                "use windows_sys::Win32::r#System::r#Pipes::ConnectNamedPipe;\n",
                paths(&["Win32::System::Pipes::ConnectNamedPipe"]),
            ),
            (
                "a raw crate name, and a raw name at the end of a path",
                "let closed = unsafe { r#windows_sys::Win32::Foundation::r#CloseHandle(handle) };\n",
                paths(&["Win32::Foundation::CloseHandle"]),
            ),
            (
                "a namespace an `as` binds to a raw name, heading a path",
                "use windows_sys::Win32::System::Pipes as r#pipes;\n\
                 let created = unsafe { r#pipes::CreateNamedPipeW(name) };\n",
                Err(namespace("windows_sys::Win32::System::Pipes")),
            ),
            (
                "a raw namespace an `as` binds to a plain name, heading a path",
                "use windows_sys::Win32::System::r#Pipes as pipes;\n\
                 let created = unsafe { pipes::CreateNamedPipeW(name) };\n",
                Err(namespace("windows_sys::Win32::System::Pipes")),
            ),
            (
                "the Kelvin sign, which Rust reads as a capital K",
                "let limit = windows_sys::Win32::System::JobObjects::\
                 JOB_OBJECT_LIMIT_\u{212A}ILL_ON_JOB_CLOSE;\n",
                paths(&["Win32::System::JobObjects::JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE"]),
            ),
            (
                "a cast after an earlier `use` binds no name",
                "use windows_sys::Win32::Foundation::HANDLE;\n\
                 let raw = windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE as usize;\n\
                 let limit = usize::MAX;\n",
                paths(&[
                    "Win32::Foundation::HANDLE",
                    "Win32::Foundation::INVALID_HANDLE_VALUE",
                ]),
            ),
            (
                "an imported function called with a turbofish",
                "use windows_sys::Win32::Foundation::CloseHandle;\n\
                 let closed = CloseHandle::<u8>(handle);\n",
                paths(&["Win32::Foundation::CloseHandle"]),
            ),
        ];
        for (rule, source, expected) in rows {
            assert_eq!(
                windows_sys_paths(&win32_text(source)),
                expected,
                "{rule}:\n{source}"
            );
        }

        // Where the plain name would read as a keyword, and where an `r#` stands
        // before no name or behind a name character.
        assert_eq!(
            win32_text("r#use r#as r#pub r#user r#\u{212A}ill r# use 1r#use"),
            "__use __as __pub user Kill r# use 1r#use"
        );
    }
}
