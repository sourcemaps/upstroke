#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::fs;

use super::super::{blank_comments_and_strings, governed_allows, normalize_lint};
use super::denylist::includes_a_file;
use super::repo_root;

pub(super) fn every_separator_rustc_reads_is_one_every_reader_here_reads() {
    use crate::effects::census_domain::{ScanRefusal, scan_modules};
    use crate::effects::lint_levels::file_level_lint_state;

    const ATTEMPT: &str = "src/engine/attempt.rs";
    let hex = |separator: char| format!("U+{:04X}", u32::from(separator));

    assert_eq!(
        super::super::RUSTC_WHITESPACE.map(u32::from),
        [
            0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x20, 0x85, 0x200E, 0x200F, 0x2028, 0x2029
        ],
        "the one definition is rustc's eleven, by value: compiled once, outside the suite, in the \
         round's evidence, because a fixture compiled here is a long-lived child of the test \
         process"
    );

    let attempt = fs::read_to_string(repo_root().join(ATTEMPT)).expect(ATTEMPT);
    for separator in super::super::RUSTC_WHITESPACE {
        let at = hex(separator);

        let source =
            format!("mod{separator}a; // c{separator}\nconst S: &str = \"{separator}\";\n");
        let blanked = blank_comments_and_strings(&source);
        assert_eq!(blanked.len(), source.len(), "{at}: byte offsets moved");
        assert_eq!(
            blanked.matches('\n').count(),
            source.matches('\n').count(),
            "{at}: line numbers moved"
        );
        assert!(
            blanked
                .chars()
                .all(|read| !super::super::is_rustc_whitespace(read) || read.is_ascii_whitespace()),
            "{at}: the tokenizer hands its readers a separator they do not read: {blanked:?}"
        );

        let declaring =
            format!("{attempt}\n#[rustfmt::skip]\npub(super) mod{separator}rf4_child;\n");
        let declared = scan_modules(&declaring)
            .unwrap_or_else(|refusal| panic!("{at}: {ATTEMPT}: {refusal}"))
            .declared;
        assert_eq!(
            declared
                .iter()
                .filter(|declaration| declaration.name == "rf4_child")
                .count(),
            1,
            "{at}: `mod`, the separator, `rf4_child;` in {ATTEMPT} is a child rustc compiles \
             under that file's recorded allow, and the walk from the facade did not read it"
        );

        assert!(
            includes_a_file(&format!("include{separator}!(\"x.inc\");\n")),
            "{at}: `include`, the separator, `!` includes a file"
        );
        assert_eq!(
            file_level_lint_state(
                &format!("{separator}#![deny({separator}clippy::disallowed_methods)]\n"),
                "clippy::disallowed_methods"
            ),
            Some("deny"),
            "{at}: a file-level deny behind the separator is a deny"
        );
        assert!(
            matches!(
                scan_modules(&format!(
                    "#[{separator}path = \"elsewhere.rs\"]\nmod{separator}elsewhere;\n"
                )),
                Err(ScanRefusal::UnsupportedPathAttribute { .. })
            ),
            "{at}: a `path` attribute behind the separator sends the walk to the wrong file"
        );
        let allowed = governed_allows(&format!(
            "#![allow({separator}clippy::disallowed_methods)]\n"
        ));
        assert_eq!(
            allowed
                .iter()
                .flat_map(|allow| allow.lints.iter().map(String::as_str))
                .collect::<Vec<_>>(),
            vec!["disallowed_methods"],
            "{at}: an allow whose lint follows the separator is an allow of that lint"
        );
    }
}

pub(super) fn what_rustc_reads_between_tokens() -> Vec<(String, String)> {
    super::super::RUSTC_WHITESPACE
        .iter()
        .map(|separator| {
            (
                format!("U+{:04X}", u32::from(*separator)),
                separator.to_string(),
            )
        })
        .chain(
            [
                ("a block comment", "/* c */"),
                ("a nested block comment", "/* a /* b */ c */"),
                ("a block comment holding `/**`", "/* /** */ */"),
                ("a line comment", " // c\n"),
                ("a run of separators", " \u{200E}\n\t\u{2029} "),
            ]
            .map(|(what, gap)| (what.to_owned(), gap.to_owned())),
        )
        .collect()
}

type ReadAllow = (
    bool,
    bool,
    Vec<String>,
    Vec<String>,
    Vec<&'static str>,
    bool,
);

fn allows_as_read(source: &str) -> Vec<ReadAllow> {
    governed_allows(source)
        .into_iter()
        .map(|allow| {
            (
                allow.inner,
                allow.module_level,
                allow.lints,
                allow.written,
                allow.keywords,
                allow.reasoned,
            )
        })
        .collect()
}

pub(super) fn the_placement_census_reads_an_attribute_whatever_rustc_reads_between_its_tokens() {
    type Shape = fn(&str, &str, &str, &str) -> String;
    let shapes: [(&str, Shape, ReadAllow); 6] = [
        (
            "an inner allow in the prologue",
            |h, b, k, p| {
                format!("#{h}!{b}[allow{k}(clippy{p}::{p}disallowed_methods)]\nfn go() {{}}\n")
            },
            (
                true,
                true,
                vec!["disallowed_methods".to_owned()],
                vec!["clippy::disallowed_methods".to_owned()],
                vec!["allow"],
                false,
            ),
        ),
        (
            "an outer allow on a module",
            |h, _, k, p| format!("#{h}[allow{k}(clippy{p}::{p}disallowed_types)]\nmod m {{}}\n"),
            (
                false,
                true,
                vec!["disallowed_types".to_owned()],
                vec!["clippy::disallowed_types".to_owned()],
                vec!["allow"],
                false,
            ),
        ),
        (
            "an outer expect with a reason on a statement",
            |h, _, k, p| {
                format!(
                    "fn go() {{\n    #{h}[expect{k}(clippy{p}::{p}disallowed_macros, reason = \
                     \"r\")]\n    let _ = 1;\n}}\n"
                )
            },
            (
                false,
                false,
                vec!["disallowed_macros".to_owned()],
                vec!["clippy::disallowed_macros".to_owned()],
                vec!["expect"],
                true,
            ),
        ),
        (
            "an allow a `cfg_attr` applies to a declared module",
            |h, _, k, p| {
                format!(
                    "#{h}[cfg_attr(not(test), allow{k}(clippy{p}::{p}disallowed_methods))]\n\
                     pub(crate) mod m;\n"
                )
            },
            (
                false,
                true,
                vec!["disallowed_methods".to_owned()],
                vec!["clippy::disallowed_methods".to_owned()],
                vec!["allow"],
                false,
            ),
        ),
        (
            "the second of two inner attributes",
            |h, b, k, p| {
                format!(
                    "#{h}!{b}[deny(clippy::disallowed_types)]\n\
                     #{h}!{b}[allow{k}(clippy{p}::{p}disallowed_methods)]\n"
                )
            },
            (
                true,
                true,
                vec!["disallowed_methods".to_owned()],
                vec!["clippy::disallowed_methods".to_owned()],
                vec!["allow"],
                false,
            ),
        ),
        (
            "an inner allow inside an inline module's braces",
            |h, b, k, p| {
                format!("mod m {{\n    #{h}!{b}[allow{k}(clippy{p}::{p}disallowed_methods)]\n}}\n")
            },
            (
                true,
                false,
                vec!["disallowed_methods".to_owned()],
                vec!["clippy::disallowed_methods".to_owned()],
                vec!["allow"],
                false,
            ),
        ),
    ];
    let gaps = what_rustc_reads_between_tokens();
    for (what, shape, expected) in &shapes {
        let joined = shape("", "", "", "");
        assert_eq!(
            allows_as_read(&joined),
            std::slice::from_ref(expected),
            "{what}, joined: the control reads as it always has: {joined:?}"
        );
        for (between, gap) in &gaps {
            for (position, spelled) in [
                ("after `#`", shape(gap, "", "", "")),
                ("after `!`", shape("", gap, "", "")),
                ("after the keyword", shape("", "", gap, "")),
                ("around `::`", shape("", "", "", gap)),
                ("everywhere", shape(gap, gap, gap, gap)),
            ] {
                assert_eq!(
                    allows_as_read(&spelled),
                    std::slice::from_ref(expected),
                    "{what}, {between} {position}: rustc applies this attribute exactly as it \
                     applies the joined one, and the placement census read something else: \
                     {spelled:?}"
                );
            }
        }
    }

    for (between, gap) in &gaps {
        for item in [
            format!("pub{gap}({gap}crate{gap}){gap}mod{gap}m {{}}"),
            format!("pub{gap}(in{gap}crate::a){gap}mod{gap}m;"),
            format!("pub{gap}(self){gap}mod{gap}m;"),
            format!("pub{gap}mod{gap}m;"),
            format!("mod{gap}m {{}}"),
        ] {
            let source = format!("#[allow(clippy::disallowed_methods)]{gap}{item}\n");
            assert!(
                allows_as_read(&source)
                    .iter()
                    .all(|(_, module_level, ..)| *module_level),
                "{between}: an allow on a module is module-level however the module's visibility \
                 and keyword are spaced: {source:?}"
            );
            assert_eq!(allows_as_read(&source).len(), 1, "{between}: {source:?}");
        }
    }

    for (what, source) in [
        (
            "an allow on a function",
            "#[allow(clippy::disallowed_methods)]\nfn go() {}\n",
        ),
        (
            "an item whose name begins with `mod`",
            "#[allow(clippy::disallowed_methods)]\nfn module() {}\n",
        ),
        (
            "an inner allow after the first item",
            "fn go() {}\n# ![allow(clippy::disallowed_methods)]\n",
        ),
    ] {
        assert!(
            allows_as_read(source)
                .iter()
                .all(|(_, module_level, ..)| !*module_level),
            "{what} is below module level: {source:?}"
        );
    }

    let read_as_an_allowance: Vec<(&str, Vec<ReadAllow>)> = [
        (
            "a doc comment between `#` and `[`, which rustc refuses",
            "#/** d */[allow(clippy::disallowed_methods)]\nmod m {}\n",
        ),
        (
            "an outer line doc comment between `#` and `[`",
            "#/// d\n[allow(clippy::disallowed_methods)]\nmod m {}\n",
        ),
        (
            "an inner doc comment between `!` and `[`",
            "#!/*! d */[allow(clippy::disallowed_methods)]\n",
        ),
        (
            "a doc comment between the keyword and its list",
            "#[allow/** d */(clippy::disallowed_methods)]\nmod m {}\n",
        ),
        (
            "a keyword that is only the start of a longer word",
            "#[allowed (clippy::disallowed_methods)]\nmod m {}\n",
        ),
        (
            "the attribute inside a string literal",
            "const S: &str = \"# [allow (clippy::disallowed_methods)]\";\n",
        ),
        (
            "the attribute inside a comment",
            "// # ! [allow (clippy::disallowed_methods)]\n/* # [allow(clippy::disallowed_types)] */\n",
        ),
        (
            "a `#` and a `[` with a literal between them",
            "const S: &str = stringify!(# \"x\" [allow(clippy::disallowed_methods)]);\n",
        ),
    ]
    .into_iter()
    .map(|(what, source)| (what, allows_as_read(source)))
    .filter(|(_, read)| !read.is_empty())
    .collect();
    assert!(
        read_as_an_allowance.is_empty(),
        "each is no allowance rustc applies, and the placement census read one: \
         {read_as_an_allowance:#?}"
    );
}

pub(super) fn the_placement_census_names_a_lint_as_clippy_does_and_no_further() {
    for (entry, named) in [
        ("clippy::disallowed_methods", Some("disallowed_methods")),
        ("clippy :: disallowed_methods", Some("disallowed_methods")),
        ("disallowed_types", Some("disallowed_types")),
        ("clippy::r#disallowed_methods", Some("disallowed_methods")),
        ("r#clippy::disallowed_types", Some("disallowed_types")),
        ("r#clippy::r#disallowed_macros", Some("disallowed_macros")),
        ("clippy::disallowed_method", Some("disallowed_methods")),
        ("clippy::disallowed_type", Some("disallowed_types")),
        ("clippy::r#disallowed_method", Some("disallowed_methods")),
        ("clippy_all", Some("all")),
        ("clippy_style", Some("style")),
        ("r#clippy_all", Some("all")),
        ("clippy::r#all", Some("all")),
        ("clippy::r#style", Some("style")),
        ("disallowed_method", None),
        ("clippy::clippy_all", None),
        ("clippy::DISALLOWED_METHODS", None),
        ("clippy::disallowed_methods::x", None),
        ("r# disallowed_methods", None),
        ("clippy::too_many_arguments", None),
    ] {
        assert_eq!(normalize_lint(entry), named, "`{entry}`");
        let read: Vec<String> = governed_allows(&format!("#[allow({entry})]\nmod m {{}}\n"))
            .into_iter()
            .flat_map(|allow| allow.lints)
            .collect();
        assert_eq!(
            read,
            named.map(str::to_owned).into_iter().collect::<Vec<_>>(),
            "`{entry}`: the placement census names what `normalize_lint` names"
        );
    }
}

pub(super) fn the_module_walk_reads_an_attribute_whatever_rustc_reads_between_its_tokens() {
    use crate::effects::census_domain::{ScanRefusal, scan_modules};

    const ATTEMPT: &str = "src/engine/attempt.rs";
    let attempt = fs::read_to_string(repo_root().join(ATTEMPT)).expect(ATTEMPT);
    let refuses_the_path = |source: &str| {
        matches!(
            scan_modules(source),
            Err(ScanRefusal::UnsupportedPathAttribute { .. })
        )
    };
    let test_only = |source: &str| {
        scan_modules(source).is_ok_and(|scanned| {
            scanned.declared.len() == 1
                && scanned
                    .declared
                    .iter()
                    .all(|declared| declared.name == "rf_tests" && declared.test_only)
        })
    };
    let refuses_the_inner_cfg = |source: &str| {
        matches!(
            scan_modules(source),
            Err(ScanRefusal::UnsupportedInnerCfg { .. })
        )
    };

    for (spelled, what) in [
        ("#[path = \"elsewhere.rs\"]\nmod rf_child;\n", "joined"),
        (
            "#[r#path = \"elsewhere.rs\"]\nmod rf_child;\n",
            "a raw name",
        ),
    ] {
        assert!(
            refuses_the_path(&format!("{attempt}\n{spelled}")),
            "{what}: a `path` attribute sends rustc to another file than the walk reads, in \
             {ATTEMPT}: {spelled:?}"
        );
    }
    assert!(test_only("#[cfg(test)]\nmod rf_tests;\n"), "joined");
    assert!(test_only("#[r#cfg(test)]\nmod rf_tests;\n"), "a raw name");
    assert!(
        refuses_the_inner_cfg("#![cfg(test)]\nmod rf_tests;\n"),
        "joined"
    );
    assert!(
        refuses_the_inner_cfg("#![r#cfg(test)]\nmod rf_tests;\n"),
        "a raw name"
    );

    for (between, gap) in what_rustc_reads_between_tokens() {
        for spelled in [
            format!("#{gap}[path = \"elsewhere.rs\"]\nmod rf_child;\n"),
            format!("#{gap}[{gap}path{gap}={gap}\"elsewhere.rs\"{gap}]\nmod rf_child;\n"),
            format!("#{gap}[cfg_attr(all(), path = \"elsewhere.rs\")]\nmod rf_child;\n"),
        ] {
            assert!(
                refuses_the_path(&format!("{attempt}\n{spelled}")),
                "{between}: rustc reads this `path` attribute and the walk read a plain \
                 declaration in {ATTEMPT}: {spelled:?}"
            );
        }
        let gated = format!("#{gap}[cfg{gap}(test)]\nmod{gap}rf_tests;\n");
        assert!(
            test_only(&gated),
            "{between}: the walk did not read the gate rustc applies: {gated:?}"
        );
        let inner = format!("#{gap}!{gap}[cfg(test)]\nmod rf_tests;\n");
        assert!(
            refuses_the_inner_cfg(&inner),
            "{between}: an inner `cfg` gates the module it is written in, and the walk read \
             none: {inner:?}"
        );
    }

    let read_as_an_attribute: Vec<(&str, usize)> = [
        (
            "a doc comment between `#` and `[`, which rustc refuses",
            "#/** d */[path = \"elsewhere.rs\"]\nmod rf_child;\n",
        ),
        (
            "a `path` attribute quoted in a string",
            "const S: &str = \"# [path = \\\"elsewhere.rs\\\"]\";\nmod rf_child;\n",
        ),
    ]
    .into_iter()
    .map(|(what, source)| {
        let plainly = scan_modules(source).map_or(0, |scanned| scanned.declared.len());
        (what, plainly)
    })
    .filter(|(_, plainly)| *plainly != 1)
    .collect();
    assert!(
        read_as_an_attribute.is_empty(),
        "each is no attribute rustc applies, and the walk did not read one plain \
         declaration: {read_as_an_attribute:#?}"
    );
}

pub(super) fn the_prologue_readers_read_an_inner_attribute_whatever_rustc_reads_between_its_tokens()
{
    use crate::effects::lint_levels::{
        Resolution, file_level_lint_resolution, leading_inner_attributes,
    };

    const LINT: &str = "clippy::disallowed_methods";
    let allowed = Resolution {
        level: Some("allow"),
        refused_downgrade: false,
        undecided: false,
    };
    let refused = Resolution {
        level: Some("forbid"),
        refused_downgrade: true,
        undecided: false,
    };
    let joined = "#![deny(clippy::disallowed_methods)]\n#![allow(clippy::disallowed_methods)]";
    let source = format!("{joined}\nfn go() {{}}\n");
    assert_eq!(leading_inner_attributes(&source), joined, "joined");
    assert_eq!(file_level_lint_resolution(&source, LINT), allowed, "joined");

    for (between, gap) in what_rustc_reads_between_tokens() {
        for (level, wanted) in [("deny", allowed), ("forbid", refused)] {
            let prologue = format!(
                "#{gap}!{gap}[{level}(clippy::disallowed_methods)]\n\
                 #{gap}!{gap}[allow{gap}(clippy::disallowed_methods)]"
            );
            let source = format!("{prologue}\nfn go() {{}}\n");
            assert_eq!(
                leading_inner_attributes(&source),
                prologue,
                "{between}: the prologue is both attributes"
            );
            assert_eq!(
                file_level_lint_resolution(&source, LINT),
                wanted,
                "{between}: rustc applies the allow under `{level}` as it applies the joined \
                 spelling: {source:?}"
            );
        }
    }
}
