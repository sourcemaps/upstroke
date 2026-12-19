#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::denies_the_production_build_could_forbid;

pub(in crate::effects::tests) fn the_production_fence_rule_names_a_deny_only_test_code_excuses_and_excuses_one_production_code_does()
 {
    fn tree(files: &[(&str, &str)]) -> Vec<(String, String)> {
        files
            .iter()
            .map(|(path, source)| ((*path).to_owned(), (*source).to_owned()))
            .collect()
    }
    fn named(files: &[(&str, &str)], test_modules: &[&str]) -> Vec<String> {
        denies_the_production_build_could_forbid(&tree(files), &|path| test_modules.contains(&path))
    }
    const DENY: &str = "#![deny(clippy::disallowed_methods)]\nfn go() {}\n";
    const ALLOW: &str = "#![allow(clippy::disallowed_methods)]\nfn go() {}\n";
    const INLINE_TEST_ALLOW: &str =
        "#[cfg(test)]\n#[allow(clippy::disallowed_methods)]\nmod tests {\n    fn t() {}\n}\n";

    for (what, files, test_modules) in [
        (
            "the shape src/agent/bin.rs carried at e851b676: the file's only allowance is an outer \
             attribute on its inline `#[cfg(test)]` module",
            vec![("src/a.rs", &*format!("{DENY}{INLINE_TEST_ALLOW}"))],
            vec![],
        ),
        (
            "the attributes of the inline test module in the other order",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[allow(clippy::disallowed_methods)]\n#[cfg(test)]\nmod tests {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "an inner allowance written inside the `#[cfg(test)]` module's braces",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(test)]\nmod tests {{\n    #![allow(clippy::disallowed_methods)]\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "the only allowance below is a whole-file test module",
            vec![("src/a.rs", DENY), ("src/a/tests.rs", ALLOW)],
            vec!["src/a/tests.rs"],
        ),
        (
            "no allowance below at all",
            vec![("src/a.rs", DENY)],
            vec![],
        ),
        (
            "a sibling's allowance is not below the fence",
            vec![("src/a.rs", DENY), ("src/b.rs", ALLOW)],
            vec![],
        ),
        (
            "the file's own allowance is of another lint",
            vec![(
                "src/a.rs",
                "#![deny(clippy::disallowed_methods)]\n#![allow(clippy::disallowed_types)]\n",
            )],
            vec![],
        ),
        (
            "the inline test module is gated by `cfg(all(test))`",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(all(test))]\n#[allow(clippy::disallowed_methods)]\nmod tests {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "`cfg(all(test))` written after the allowance",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[allow(clippy::disallowed_methods)]\n#[cfg(all(test))]\nmod tests {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "`cfg(all(test, unix))`: a test module on one platform, a production module on none",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(all(test, unix))]\n#[allow(clippy::disallowed_methods)]\nmod tests {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "`cfg(any(test))`",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(any(test))]\n#[allow(clippy::disallowed_methods)]\nmod tests {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "two `cfg` attributes on the module, `cfg(test)` and `cfg(unix)`",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(test)]\n#[cfg(unix)]\n#[allow(clippy::disallowed_methods)]\nmod tests {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "the allowance itself is applied only under `cfg_attr(test, ..)`",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg_attr(test, allow(clippy::disallowed_methods))]\nmod tests {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "a per-site expectation applied only under `cfg_attr(test, ..)`",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg_attr(test, expect(clippy::disallowed_methods))]\nfn t() {{}}\n"
                ),
            )],
            vec![],
        ),
        (
            "an item no build compiles, `cfg(any())`",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(any())]\n#[allow(clippy::disallowed_methods)]\nmod never {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "an inner allowance inside a module gated by `cfg(all(test, unix))`",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(all(test, unix))]\nmod tests {{\n    #![allow(clippy::disallowed_methods)]\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "an inner allowance in a module nested inside one gated by `cfg(all(test, unix))`",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(all(test, unix))]\npub(crate) mod tests {{\n    mod deeper {{\n        \
                     #![allow(clippy::disallowed_methods)]\n    }}\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "a `cfg(not(not(test)))` module is a test module however it is spelled",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(not(not(test)))]\n#[allow(clippy::disallowed_methods)]\nmod tests {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "a feature no CI valuation sets establishes no production build",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(feature = \"x\")]\n#[allow(clippy::disallowed_methods)]\nmod m {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "an allowance only a macro's expansion writes, which the placement census does not \
             read",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}macro_rules! lower {{\n    ($level:ident) => {{\n        \
                     #[$level(clippy::disallowed_methods)]\n        mod m {{}}\n    }};\n}}\n\
                     lower!(allow);\n"
                ),
            )],
            vec![],
        ),
    ] {
        let found = named(&files, &test_modules);
        assert_eq!(found.len(), 1, "{what}: {found:#?}");
        assert!(
            found.iter().all(|line| line.starts_with("src/a.rs: ")),
            "{what}: {found:#?}"
        );
    }

    for (what, files, test_modules) in [
        (
            "the repair: `forbid` in the production build, the inline test allowance kept",
            vec![(
                "src/a.rs",
                &*format!(
                    "#![cfg_attr(not(test), forbid(clippy::disallowed_methods))]\n{INLINE_TEST_ALLOW}"
                ),
            )],
            vec![],
        ),
        (
            "every fence forbids",
            vec![(
                "src/a.rs",
                "#![forbid(clippy::disallowed_methods)]\nfn go() {}\n",
            )],
            vec![],
        ),
        (
            "a production child allows the lint, so `forbid` is E0453 in every build",
            vec![("src/a.rs", DENY), ("src/a/b.rs", ALLOW)],
            vec![],
        ),
        (
            "the file's own production region allows the lint",
            vec![(
                "src/a.rs",
                "#![deny(clippy::disallowed_methods)]\n#[allow(clippy::disallowed_methods)]\nfn go() {}\n",
            )],
            vec![],
        ),
        (
            "an allowance whose tokens are written apart, which rustc applies and the placement \
             census reads",
            vec![(
                "src/a.rs",
                &*format!("{DENY}# [allow (clippy::disallowed_methods)]\nmod m {{\n}}\n"),
            )],
            vec![],
        ),
        (
            "a platform-gated allowance is production code on that platform",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(windows)]\n#[allow(clippy::disallowed_methods)]\nmod win {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "a whole-file test module that fences has no production region to forbid in",
            vec![("src/a/tests.rs", DENY)],
            vec!["src/a/tests.rs"],
        ),
        (
            "a `deny` the file-level reader does not read is the sweep's, not this rule's",
            vec![(
                "src/a.rs",
                "fn go() {}\n#[deny(clippy::disallowed_methods)]\nfn late() {}\n",
            )],
            vec![],
        ),
        (
            "a `cfg(not(test))` module is production code",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(not(test))]\n#[allow(clippy::disallowed_methods)]\nmod production {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "an allowance applied under `cfg_attr(not(test), ..)` is a production allowance",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg_attr(not(test), allow(clippy::disallowed_methods))]\nmod m {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "`cfg(all())` holds in every build",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(all())]\n#[allow(clippy::disallowed_methods)]\nmod m {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "`cfg(any(test, unix))` holds in a production build on one platform",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(any(test, unix))]\n#[allow(clippy::disallowed_methods)]\nmod m {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "an inner allowance inside a `cfg(unix)` module",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(unix)]\nmod m {{\n    #![allow(clippy::disallowed_methods)]\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "a raw attribute name is the attribute",
            vec![(
                "src/a.rs",
                &*format!("{DENY}#[r#allow(clippy::disallowed_methods)]\nmod m {{\n}}\n"),
            )],
            vec![],
        ),
    ] {
        let found = named(&files, &test_modules);
        assert!(found.is_empty(), "{what}: {found:#?}");
    }
}
