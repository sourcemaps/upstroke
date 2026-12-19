#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

#[cfg(test)]
pub(super) mod oracles {
    use std::collections::{BTreeMap, BTreeSet};

    use crate::effects::tests::scanned_sources;
    use crate::effects::{
        Predicate, attribute_open, blank_comments_and_strings, gate_predicate,
        next_test_only_attribute, parse_predicate, past_outer_attributes, production_code,
        production_region,
    };

    use super::super::panic_message;

    const CUT: &str = "#[cfg(test)]";

    struct AboveTheCut {
        truncated: String,
        whole: String,
        gates: usize,
        crossing: Option<usize>,
    }

    fn read_above_the_cut(path: &str, source: &str) -> AboveTheCut {
        let region = production_region(source);
        let whole = production_code(source);
        let with_its_gate =
            production_code(source.get(..region.len() + CUT.len()).unwrap_or(source));
        let (gates, crossing) = compare_above_the_cut(path, &region, &whole, &with_its_gate);
        AboveTheCut {
            truncated: blank_comments_and_strings(&region),
            whole,
            gates,
            crossing,
        }
    }

    fn compare_above_the_cut(
        path: &str,
        region: &str,
        whole: &str,
        with_its_gate: &str,
    ) -> (usize, Option<usize>) {
        let truncated = blank_comments_and_strings(region);
        let prefix = whole.get(..truncated.len()).unwrap_or(whole);
        let above_the_cut = with_its_gate
            .get(..truncated.len())
            .unwrap_or(with_its_gate);
        let closed = production_code(&format!(
            "{region}{CUT}{}",
            closers_after_the_cut(&truncated)
        ));
        let closed_above_the_cut = closed.get(..truncated.len()).unwrap_or(closed.as_str());
        let removed_from = |reading: &str, at: usize| {
            reading
                .as_bytes()
                .get(at..)
                .is_some_and(|rest| rest.iter().all(u8::is_ascii_whitespace))
        };
        let mut gates = 0_usize;
        let mut crossing = None;
        let mut from = 0;
        while let Some((hash, close)) = next_test_only_attribute(region, &truncated, from) {
            let predicate = attribute_open(region, truncated.as_bytes(), hash)
                .and_then(|(_, open)| gate_predicate(region, &truncated, open));
            assert!(
                predicate.as_ref().is_some_and(is_false_wherever_test_is),
                "{path}: above the truncating cut, this region removes the element under `{}` as \
                 test-only, and its predicate holds under some assignment of its names with \
                 `test` false",
                region.get(hash..=close).unwrap_or_default()
            );
            let element = past_outer_attributes(region, truncated.as_bytes(), close + 1);
            let left_open = above_the_cut
                .as_bytes()
                .get(element)
                .is_some_and(|byte| !byte.is_ascii_whitespace());
            let cut_short =
                !removed_from(above_the_cut, hash) && removed_from(closed_above_the_cut, hash);
            let removed_to_the_cut = removed_from(prefix, hash);
            if crossing.is_none() && (left_open || cut_short) && removed_to_the_cut {
                crossing = Some(hash);
            }
            gates += 1;
            from = close + 1;
        }
        let compared = crossing.unwrap_or(truncated.len());
        assert_eq!(
            prefix.get(..compared).unwrap_or(prefix).replace(' ', ""),
            above_the_cut
                .get(..compared)
                .unwrap_or(above_the_cut)
                .replace(' ', ""),
            "{path}: above the truncating cut, this region reads the whole file differently \
             from the text above the cut read with the gate that makes the cut"
        );
        assert!(
            above_the_cut.len() == truncated.len()
                && above_the_cut
                    .bytes()
                    .zip(truncated.bytes())
                    .all(|(kept, cut)| kept == cut || kept == b' '),
            "{path}: the truncating region keeps code this one does not, other than code this \
             one removes as test-only"
        );
        (gates, crossing)
    }

    fn closers_after_the_cut(truncated: &str) -> String {
        let mut open = Vec::new();
        for byte in truncated.bytes() {
            match byte {
                b'(' | b'[' | b'{' => open.push(byte),
                b')' | b']' | b'}' => {
                    let opener = match byte {
                        b')' => b'(',
                        b']' => b'[',
                        _ => b'{',
                    };
                    if open.last() == Some(&opener) {
                        open.pop();
                    }
                }
                _ => {}
            }
        }
        open.iter()
            .rev()
            .map(|opener| match opener {
                b'(' => "){}",
                b'[' => "]{}",
                _ => "}",
            })
            .collect()
    }

    fn is_false_wherever_test_is(predicate: &Predicate) -> bool {
        fn value<'a>(
            predicate: &'a Predicate,
            assigned: &BTreeMap<&'a str, bool>,
        ) -> Result<bool, &'a str> {
            match predicate {
                Predicate::Test => Ok(false),
                Predicate::Other(name) => assigned.get(name.as_str()).copied().ok_or(name.as_str()),
                Predicate::Not(inner) => value(inner, assigned).map(|held| !held),
                Predicate::All(parts) => {
                    let mut open = None;
                    for part in parts {
                        match value(part, assigned) {
                            Ok(false) => return Ok(false),
                            Ok(true) => {}
                            Err(name) => open = open.or(Some(name)),
                        }
                    }
                    open.map_or(Ok(true), Err)
                }
                Predicate::Any(parts) => {
                    let mut open = None;
                    for part in parts {
                        match value(part, assigned) {
                            Ok(true) => return Ok(true),
                            Ok(false) => {}
                            Err(name) => open = open.or(Some(name)),
                        }
                    }
                    open.map_or(Ok(false), Err)
                }
            }
        }
        fn holds_somewhere<'a>(
            predicate: &'a Predicate,
            assigned: &mut BTreeMap<&'a str, bool>,
        ) -> bool {
            match value(predicate, assigned) {
                Ok(held) => held,
                Err(name) => [true, false].into_iter().any(|each| {
                    assigned.insert(name, each);
                    let held = holds_somewhere(predicate, assigned);
                    assigned.remove(name);
                    held
                }),
            }
        }
        !holds_somewhere(predicate, &mut BTreeMap::new())
    }

    pub(in crate::effects::tests) fn the_whole_region_contains_the_truncated_one() {
        let mut compared = 0_usize;
        let mut strictly_larger = 0_usize;
        let mut gained: BTreeSet<String> = BTreeSet::new();
        for (path, source) in scanned_sources() {
            let AboveTheCut {
                truncated, whole, ..
            } = read_above_the_cut(&path, &source);
            compared += 1;
            if whole.trim().len() > truncated.trim().len() {
                strictly_larger += 1;
                gained.insert(path);
            }
        }
        assert!(compared > 40, "only {compared} files were compared");
        assert!(
            strictly_larger >= 8,
            "only {strictly_larger} files gained anything, so the two regions are the same \
             function and this comparison proves nothing"
        );
        assert!(
            gained.contains("src/engine/coordinator.rs"),
            "the legacy coordinator — 35 of 1599 lines under the truncating region — must be one \
             of the files that gains, or the census that adopted this helper still cannot see it"
        );

        const SAME_PATH: &str =
            "pub(crate) fn same_path(left: &Path, right: &Path) -> bool {\n    left == right\n}\n";
        const TARGETS: &str = "target_os = \"linux\", target_os = \"macos\", \
             target_os = \"windows\", target_os = \"ios\", target_os = \"android\", \
             target_os = \"freebsd\", target_os = \"dragonfly\", target_os = \"openbsd\", \
             target_os = \"netbsd\", target_os = \"solaris\", target_os = \"illumos\", \
             target_os = \"fuchsia\", target_os = \"redox\", target_os = \"haiku\", \
             target_os = \"hermit\", target_os = \"wasi\", target_os = \"emscripten\", \
             target_os = \"vxworks\", target_os = \"espidf\", target_os = \"horizon\", \
             target_os = \"aix\"";
        let many_targets =
            format!("#[cfg(all(test, any({TARGETS})))]\nconst _: () = ();\n#[cfg(test)]\n");
        for (what, above, gates, crosses, kept) in [
            ("the gate alone", "#[cfg(test)]\n", 0, false, ""),
            (
                "an attribute above the gate that makes the cut",
                "#[allow(dead_code)]\n#[cfg(test)]\n",
                0,
                false,
                "",
            ),
            (
                "attributes and a comment above the gate that makes the cut",
                "#[inline]\n// a note\n#[allow(dead_code)]\n#[cfg(test)]\n",
                0,
                false,
                "",
            ),
            (
                "a spelling of the gate other than the one that cuts",
                "#[cfg(all(test))]\n",
                1,
                false,
                "",
            ),
            (
                "an attribute above a compound gate",
                "#[allow(dead_code)]\n#[cfg(all(unix, test))]\n",
                1,
                false,
                "",
            ),
            (
                "a gate that no build satisfies",
                "#[cfg(any())]\n",
                1,
                false,
                "",
            ),
            (
                "a gate naming twenty-one configuration names",
                many_targets.as_str(),
                1,
                false,
                "",
            ),
            (
                "a test-only function enclosing the cut",
                "#[cfg(all(unix, test))]\npub fn reviewer_nested_test_helper() {\n    \
                 #[cfg(test)]\n    let _ = 0;\n}\n#[cfg(test)]\n",
                1,
                true,
                "",
            ),
            (
                "a test-only constant enclosing the cut",
                "#[cfg(all(unix, test))]\nconst _: () = {\n    #[cfg(test)]\n    \
                 const _: () = ();\n};\n#[cfg(test)]\n",
                1,
                true,
                "",
            ),
            (
                "an attribute between the gate and the function enclosing the cut",
                "#[cfg(all(unix, test))]\n#[allow(dead_code)]\nfn helper() {\n    \
                 #[cfg(test)]\n    let _ = 0;\n}\n#[cfg(test)]\n",
                1,
                true,
                "",
            ),
            (
                "a test-only module and a test-only function in it enclosing the cut",
                "#[cfg(all(unix, test))]\nmod enclosing {\n    #[cfg(all(windows, test))]\n    \
                 pub fn helper() {\n        #[cfg(test)]\n        let _ = 0;\n    }\n}\n\
                 #[cfg(test)]\n",
                2,
                true,
                "",
            ),
            (
                "a test-only function ended above the cut, then one enclosing it",
                "#[cfg(all(unix, test))]\nfn ended() {}\n#[cfg(all(unix, test))]\n\
                 fn helper() {\n    #[cfg(test)]\n    let _ = 0;\n}\n#[cfg(test)]\n",
                2,
                true,
                "",
            ),
            (
                "a production function enclosing the cut",
                "pub fn production() {\n    #[cfg(test)]\n    let _ = 0;\n}\n#[cfg(test)]\n",
                0,
                false,
                "pub fn production() { }",
            ),
            (
                "a test-only if statement starting a production function, the cut in its else block",
                "pub fn existing(days: i64) -> i64 {\n    #[cfg(all(unix, test))]\n    \
                 if days < 0 {\n        assert!(days < 0);\n    } else {\n        #[cfg(test)]\n        \
                 assert!(days >= 0);\n    }\n    days + 1\n}\n#[cfg(test)]\n",
                1,
                true,
                "pub fn existing(days: i64) -> i64 { days + 1 }",
            ),
            (
                "the same statement with the cut in the block of an else-if",
                "pub fn existing(days: i64) -> i64 {\n    #[cfg(all(unix, test))]\n    \
                 if days < 0 {\n        assert!(days < 0);\n    } else if days == 0 {\n        \
                 #[cfg(test)]\n        assert!(days == 0);\n    }\n    days + 1\n}\n#[cfg(test)]\n",
                1,
                true,
                "pub fn existing(days: i64) -> i64 { days + 1 }",
            ),
            (
                "the same statement with the cut in a call in the condition of an else-if",
                "pub fn existing(days: i64) -> i64 {\n    #[cfg(all(unix, test))]\n    \
                 if days < 0 {\n        assert!(days < 0);\n    } else if i64::abs(#[cfg(test)] days) \
                 > 0 {\n        assert!(days > 0);\n    }\n    days + 1\n}\n#[cfg(test)]\n",
                1,
                true,
                "pub fn existing(days: i64) -> i64 { days + 1 }",
            ),
            (
                "the same statement with the cut in a macro's arguments in the condition of an else-if",
                "pub fn existing(days: i64) -> i64 {\n    #[cfg(all(unix, test))]\n    \
                 if days < 0 {\n        assert!(days < 0);\n    } else if \
                 stringify!(#[cfg(test)]).is_empty() {\n        assert!(days > 0);\n    }\n    \
                 days + 1\n}\n#[cfg(test)]\n",
                1,
                true,
                "pub fn existing(days: i64) -> i64 { days + 1 }",
            ),
        ] {
            let source = format!(
                "fn before() {{}}\n{above}{SAME_PATH}fn after() {{}}\n#[cfg(test)]\nmod tests {{}}\n"
            );
            let read = read_above_the_cut(what, &source);
            assert_eq!(read.gates, gates, "{what}: {source:?}");
            assert_eq!(read.crossing.is_some(), crosses, "{what}: {source:?}");
            assert!(
                !read.whole.contains("same_path") && read.whole.contains("fn after()"),
                "{what}: the element is not what the region removed: {:?}",
                read.whole
            );
            let between = read
                .whole
                .split("fn before() {}")
                .nth(1)
                .and_then(|rest| rest.split("fn after()").next())
                .unwrap_or_default();
            assert_eq!(
                between.split_whitespace().collect::<Vec<_>>().join(" "),
                kept,
                "{what}: {:?}",
                read.whole
            );
        }

        fn blanked(text: &str, from: usize, to: usize) -> String {
            let bytes: Vec<u8> = text
                .bytes()
                .enumerate()
                .map(|(at, byte)| {
                    if (from..to).contains(&at) && byte != b'\n' {
                        b' '
                    } else {
                        byte
                    }
                })
                .collect();
            String::from_utf8_lossy(&bytes).into_owned()
        }
        for (what, region, misread, to_the_cut) in [
            (
                "an element the text above the cut ends, read to past the cut",
                "fn before() {}\n#[cfg(all(unix, test))]\nstatic S: u8 = 1;\nfn production() {}\n",
                "#[cfg(all(unix, test))]",
                true,
            ),
            (
                "an element left open at the cut and kept, with code in it removed",
                "fn before() {}\n#[cfg(all(unix, test))]\npub fn helper() {\n    let kept = 0;\n    ",
                "let kept = 0;",
                false,
            ),
            (
                "an if statement the text above the cut ends, in a function it leaves open, read to \
                 past the cut",
                "fn before() {}\npub fn existing(days: i64) -> i64 {\n    #[cfg(all(unix, test))]\n    \
                 if days < 0 {\n        assert!(days < 0);\n    } else {\n        \
                 assert!(days >= 0);\n    }\n    let kept = days + 1;\n    ",
                "#[cfg(all(unix, test))]",
                true,
            ),
            (
                "an if statement cut short in its else block and kept there, with code in it removed",
                "fn before() {}\npub fn existing(days: i64) -> i64 {\n    #[cfg(all(unix, test))]\n    \
                 if days < 0 {\n        assert!(days < 0);\n    } else {\n        \
                 let kept = days + 1;\n        ",
                "let kept = days + 1;",
                false,
            ),
        ] {
            let with_its_gate = production_code(&format!("{region}#[cfg(test)]"));
            let agreed = compare_above_the_cut(what, region, &with_its_gate, &with_its_gate);
            assert_eq!(agreed, (1, None), "{what}");
            let from = region
                .find(misread)
                .unwrap_or_else(|| panic!("{what}: the row names its own text"));
            let removed = if to_the_cut {
                blanked(&blank_comments_and_strings(region), from, region.len())
            } else {
                blanked(&with_its_gate, from, from + misread.len())
            };
            let refusal = panic_message(|| {
                compare_above_the_cut(what, region, &removed, &with_its_gate);
            });
            assert!(
                refusal
                    .as_deref()
                    .is_some_and(|message| message.contains("reads the whole file differently")),
                "{what}: a whole-file reading that removes code the text above the cut keeps, \
                 other than an element that text leaves open or cuts short and the whole reading \
                 removes to the cut, passed: {refusal:?}"
            );
        }
        let all_targets = format!("all(test, any({TARGETS}))");
        let any_target = format!("any({TARGETS})");
        for (predicate, entails) in [
            ("test", true),
            ("all(unix, test)", true),
            ("not(not(test))", true),
            ("any()", true),
            ("all(unix, not(unix))", true),
            ("any(unix, test)", false),
            ("not(test)", false),
            ("all()", false),
            ("unix", false),
            ("test = \"x\"", false),
            (all_targets.as_str(), true),
            (any_target.as_str(), false),
        ] {
            let parsed = parse_predicate(predicate).unwrap_or_else(|refusal| panic!("{refusal}"));
            assert_eq!(is_false_wherever_test_is(&parsed), entails, "{predicate}");
        }
        let names: Vec<String> = (0..1000).map(|at| format!("name_{at}")).collect();
        let listed = names.join(", ");
        let negated: Vec<String> = names.iter().map(|name| format!("not({name})")).collect();
        let negated = negated.join(", ");
        for (predicate, entails) in [
            (format!("all(test, any({listed}))"), true),
            (format!("any({listed}, test)"), false),
            (format!("all(any({listed}), not(any({listed})))"), true),
            (format!("all(any({listed}), any({negated}))"), false),
        ] {
            let parsed = parse_predicate(&predicate).unwrap_or_else(|refusal| panic!("{refusal}"));
            assert_eq!(
                is_false_wherever_test_is(&parsed),
                entails,
                "a predicate naming {} configuration names",
                names.len()
            );
        }

        const SENTINEL: &str = "\npub fn sentinel_below_every_configured_item() {}\n";
        let mut carried = 0_usize;
        for (path, source) in scanned_sources() {
            let region = production_code(&format!("{source}{SENTINEL}"));
            assert!(
                region.contains("fn sentinel_below_every_configured_item()"),
                "{path}: an item appended below the whole file is not in its region, so the \
                 region ends somewhere earlier than the file does and everything past that \
                 point is invisible to every census that counts over it"
            );
            carried += 1;
        }
        assert_eq!(
            carried, compared,
            "the sentinel pass and the prefix pass walked different trees"
        );
    }

    pub(in crate::effects::tests) fn every_early_stop_is_at_a_module() {
        fn cut_shape(source: &str) -> Option<String> {
            let blanked = blank_comments_and_strings(source);
            let cut = blanked.find("#[cfg(test)]")?;
            let after = blanked[cut + "#[cfg(test)]".len()..].trim_start();
            Some(
                after
                    .split_whitespace()
                    .take(3)
                    .collect::<Vec<_>>()
                    .join(" "),
            )
        }

        fn is_module(shape: &str) -> bool {
            shape
                .split_whitespace()
                .next()
                .is_some_and(|first| first == "mod" || first.starts_with("pub"))
                && shape.contains("mod ")
        }

        let mut offenders = BTreeMap::new();
        let mut at_a_module = 0usize;
        for (path, source) in scanned_sources() {
            let Some(shape) = cut_shape(&source) else {
                continue;
            };
            if is_module(&shape) {
                at_a_module += 1;
                continue;
            }
            offenders.insert(path, shape);
        }

        let named: BTreeSet<&str> = offenders.keys().map(String::as_str).collect();
        assert_eq!(
            named,
            BTreeSet::from([
                "src/agent/bin.rs",
                "src/agent/claude.rs",
                "src/agent/codex.rs",
                "src/agent/copilot.rs",
                "src/agent/proc.rs",
                "src/engine/attempt.rs",
                "src/engine/coordinator.rs",
                "src/engine/options.rs",
                "src/engine/resume.rs",
                "src/util.rs",
            ]),
            "the set of files whose `effects::production_region` stops at something \
             other than a module moved. Everything below such a cut is invisible to \
             every census that consults that region, silently. Shapes found: \
             {offenders:#?}"
        );

        assert!(is_module("mod tests {"));
        assert!(is_module("mod fake; #[cfg(test)]"));
        assert!(is_module("pub(crate) mod fixtures"));
        assert!(!is_module("use super::X;"));
        assert!(!is_module("pub const ALL:"));
        assert!(!is_module("pub(super) fn resume_harness_inner("));
        assert_eq!(cut_shape("fn a() {}\n").as_deref(), None);
        assert_eq!(
            cut_shape("//! prose naming #[cfg(test)]\nfn a() {}\n").as_deref(),
            None,
            "a `#[cfg(test)]` in a comment classifies, so this census reads prose"
        );

        assert!(
            at_a_module > 20,
            "only {at_a_module} file(s) cut at a module; the scan is not reading the tree"
        );

        let definitions: usize = scanned_sources()
            .iter()
            .map(|(_, source)| {
                blank_comments_and_strings(source)
                    .matches("fn production_region(")
                    .count()
            })
            .sum();
        assert_eq!(
            definitions, 2,
            "this crate no longer has exactly two `production_region` \
             implementations; the divergence table in this test's doc comment \
             describes a tree that no longer exists"
        );
        let shared: usize = scanned_sources()
            .iter()
            .map(|(_, source)| {
                blank_comments_and_strings(source)
                    .matches("fn production_code(")
                    .count()
            })
            .sum();
        assert_eq!(
            shared, 1,
            "`production_code` is the one region every whole-tree prohibition census \
             shares; a second definition is the divergence this table exists to count"
        );
    }
}
