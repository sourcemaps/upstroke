#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

#[cfg(test)]
mod above_the_cut;
#[cfg(test)]
mod configured_items;
#[cfg(test)]
mod module_domains;
#[cfg(test)]
mod reachability;
#[cfg(test)]
mod row_mappings;

#[cfg(test)]
fn panic_message(body: impl FnOnce()) -> Option<String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(body))
        .err()
        .map(|payload| {
            payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| {
                    payload
                        .downcast_ref::<&str>()
                        .map(|text| (*text).to_owned())
                })
                .unwrap_or_else(|| "<non-string panic payload>".to_owned())
        })
}

#[cfg(test)]
pub(super) mod oracles {
    use std::fs;

    use crate::effects::tests::repo_root;
    use crate::effects::{blank_comments, blank_comments_and_strings, production_code};

    pub(in crate::effects::tests) use super::above_the_cut::oracles::{
        every_early_stop_is_at_a_module, the_whole_region_contains_the_truncated_one,
    };
    pub(in crate::effects::tests) use super::configured_items::oracles::{
        a_configured_attribute_in_prose_is_inert,
        a_test_only_element_is_removed_to_where_rustc_ends_it,
        an_unfindable_item_end_blanks_the_attribute,
        the_configured_item_is_removed_and_the_rest_kept,
        typed_test_functions_are_removed_and_later_code_is_kept,
    };
    pub(in crate::effects::tests) use super::module_domains::oracles::{
        the_whole_file_modules_are_read_from_the_declarations, topology_production_names_no_funnel,
    };
    pub(in crate::effects::tests) use super::reachability::oracles::{
        every_classified_module_that_declares_a_visible_fn_has_a_domain,
        the_domain_reaches_past_a_configured_item, the_reachable_fn_parser_finds_every_shape,
    };
    pub(in crate::effects::tests) use super::row_mappings::oracles::{
        site_row_mappings_have_no_wildcard_arm,
        the_row_mapping_census_domain_is_the_declared_module,
    };

    pub(in crate::effects::tests) fn the_comment_blanker_models_raw_strings() {
        let exploit = r####"const A: &str = r#"x" //"#; const B: &str = "docker";"####;
        let blanked = blank_comments(exploit);
        assert!(
            blanked.contains("\"docker\""),
            "a raw string erased the literal after it: {blanked}"
        );

        for (label, source) in [
            ("raw, no hashes", r###"let a = r"//"; let b = "docker";"###),
            ("byte raw", r###"let a = br#""//"#; let b = "docker";"###),
            ("byte string", r#"let a = b"\"//"; let b = "docker";"#),
            ("char literal", "let a = '\"'; let b = \"docker\";"),
            ("escaped quote", "let a = \"\\\" //\"; let b = \"docker\";"),
            ("block comment", "/* // */ let b = \"docker\";"),
            ("nested block", "/* /* // */ */ let b = \"docker\";"),
        ] {
            assert!(
                blank_comments(source).contains("\"docker\""),
                "{label}: the needle after it was erased: {}",
                blank_comments(source)
            );
        }

        for source in [
            "// let b = \"docker\";\nlet c = 1;",
            "/* let b = \"docker\"; */ let c = 1;",
            "//! names \"docker\" in prose\nlet c = 1;",
            "/// names \"docker\" in prose\nlet c = 1;",
        ] {
            assert!(
                !blank_comments(source).contains("\"docker\""),
                "a comment naming the needle survived: {}",
                blank_comments(source)
            );
        }

        let counted = "// one\n/* two\nthree */\nlet b = 1;\n";
        assert_eq!(
            blank_comments(counted).lines().count(),
            counted.lines().count(),
            "the blanker lost a line"
        );
    }

    fn item_doc(source: &str, signature: &str) -> String {
        let before = source
            .split_once(signature)
            .map(|(prefix, _)| prefix)
            .unwrap_or_else(|| panic!("{signature} is not in src/effects.rs"));
        let mut docs: Vec<&str> = Vec::new();
        for line in before.lines().rev() {
            let trimmed = line.trim_start();
            if let Some(rest) = trimmed.strip_prefix("///") {
                docs.push(rest.strip_prefix(' ').unwrap_or(rest));
            } else if trimmed.starts_with("#[") && docs.is_empty() {
                continue;
            } else {
                break;
            }
        }
        assert!(
            !docs.is_empty(),
            "{signature} carries no `///` rustdoc in src/effects.rs"
        );
        docs.reverse();
        docs.join("\n")
    }

    fn worked_example(section: &str, heading: &str) -> (String, String) {
        let fenced = section
            .split_once("```text\n")
            .map(|(_, rest)| rest)
            .unwrap_or_else(|| panic!("{heading} carries no ```text worked example"));
        let fenced = fenced
            .split_once("\n```")
            .map_or(fenced, |(block, _)| block);
        let mut input = None;
        let mut output = None;
        for line in fenced.lines() {
            if let Some(rest) = line.strip_prefix("in: ") {
                input = Some(rest.to_owned());
            } else if let Some(rest) = line.strip_prefix("out: ") {
                output = Some(rest.to_owned());
            }
        }
        match (input, output) {
            (Some(input), Some(output)) => (input, output),
            _ => panic!("{heading}'s worked example needs an `in: ` line and an `out: ` line"),
        }
    }

    pub(in crate::effects::tests) fn the_notes_give_each_blanker_its_own_contract() {
        const SOURCE: &str = "src/effects.rs";
        const DELETING: &str = "pub fn blank_comments(source: &str) -> String {";
        const BLANKING: &str = "pub fn blank_comments_and_strings(source: &str) -> String {";
        const LENGTH_CLAIMS: [&str; 2] = [
            "replaced by spaces of the same length",
            "keeps every byte offset",
        ];

        let source = fs::read_to_string(repo_root().join(SOURCE))
            .expect("src/effects.rs")
            .replace("\r\n", "\n");
        let deleting = item_doc(&source, DELETING);
        let blanking = item_doc(&source, BLANKING);
        let (deleting_in, deleting_out) = worked_example(&deleting, DELETING);
        let (blanking_in, blanking_out) = worked_example(&blanking, BLANKING);

        assert_eq!(
            blank_comments(&deleting_in),
            deleting_out,
            "{DELETING}'s worked example is not what `blank_comments` returns for {deleting_in:?}"
        );
        assert_eq!(
            blank_comments_and_strings(&blanking_in),
            blanking_out,
            "{BLANKING}'s worked example is not what `blank_comments_and_strings` returns for \
             {blanking_in:?}"
        );
        assert!(
            deleting_out.contains("\"docker\"") && !deleting_out.contains("/*"),
            "{DELETING}'s example has to show a comment gone and a literal kept: {deleting_out:?}"
        );
        assert!(
            !blanking_out.contains("docker") && !blanking_out.contains("/*"),
            "{BLANKING}'s example has to show both blanked: {blanking_out:?}"
        );

        for (heading, section, preserves_length) in [
            (
                DELETING,
                &deleting,
                blank_comments(&deleting_in).len() == deleting_in.len(),
            ),
            (
                BLANKING,
                &blanking,
                blank_comments_and_strings(&blanking_in).len() == blanking_in.len(),
            ),
        ] {
            let flattened = section.split_whitespace().collect::<Vec<&str>>().join(" ");
            for claim in LENGTH_CLAIMS {
                assert_eq!(
                    flattened.contains(claim),
                    preserves_length,
                    "{heading}: the inline docs stating \"{claim}\" is {}, while the helper preserving \
                     its input's length is {preserves_length}",
                    flattened.contains(claim)
                );
            }
        }
    }

    pub(in crate::effects::tests) fn a_multi_byte_char_literal_keeps_the_blankers_phase() {
        for (label, source, leaked) in [
            (
                "the reviewer's pair",
                "const P: (char, char) = ('é','{');\n",
                "{",
            ),
            (
                "a closing brace",
                "const P: (char, char) = ('é','}');\n",
                "}",
            ),
            ("a cascade", "const P: [char; 3] = ['é','{','{'];\n", "{"),
            (
                "four-byte scalar",
                "const P: (char, char) = ('😀','{');\n",
                "{",
            ),
            (
                "three-byte scalar",
                "const P: (char, char) = ('—','{');\n",
                "{",
            ),
            (
                "ascii, the shape that already worked",
                "const P: char = '{';\n",
                "{",
            ),
            (
                "an escape beside it",
                "const P: (char, char) = ('\\u{7f}','{');\n",
                "{",
            ),
            (
                "a Unicode escape as long as its underscores make it",
                "const P: (char, char) = ('\\u{7b____________________}','{');\n",
                "{",
            ),
            (
                "a Unicode escape of six digits",
                "const P: (char, char) = ('\\u{00_00_7b}','{');\n",
                "{",
            ),
            (
                "a byte escape",
                "const P: (u8, char) = (b'\\x7b','{');\n",
                "{",
            ),
            (
                "an escaped quote",
                "const P: (char, char) = ('\\'','{');\n",
                "{",
            ),
            (
                "an escaped backslash",
                "const P: (char, char) = ('\\\\','{');\n",
                "{",
            ),
        ] {
            let blanked = blank_comments_and_strings(source);
            assert!(
                !blanked.contains(leaked),
                "{label}: a `{leaked}` inside a char literal survived as code: {blanked:?}"
            );
            assert_eq!(
                blanked.len(),
                source.len(),
                "{label}: the blanking moved byte offsets, which callers map to lines"
            );
            assert!(
                blanked.contains("const P"),
                "{label}: the blanking ate the code around the literal: {blanked:?}"
            );
        }

        for lifetime in [
            "fn f<'a>(x: &'a str) -> &'a str { x }\n",
            "fn g<'a,'b>(x: &'a str, y: &'b str) -> usize { x.len() + y.len() }\n",
            "fn h(x: &'_ str) -> &'static str { \"k\" }\n",
        ] {
            let blanked = blank_comments_and_strings(lifetime);
            assert!(
                blanked.contains("str") && blanked.contains('{'),
                "a lifetime was read as a char literal and swallowed the code after \
                 it: {lifetime:?} -> {blanked:?}"
            );
        }
        let kept = "const P: (char, char) = ('é','{');\nlet q = '😀';\nlet r = '—';\n";
        assert_eq!(
            blank_comments(kept),
            kept,
            "the sibling blanker altered a source that holds no comment at all"
        );
        let commented = blank_comments("const P: char = 'é'; // names \"docker\"\n");
        assert!(
            commented.starts_with("const P: char = 'é';"),
            "the sibling blanker lost the literal: {commented:?}"
        );
        assert!(
            !commented.contains("docker"),
            "the comment after a multi-byte char literal survived: {commented:?}"
        );

        let attacked = "fn above() {}\n\
                        #[cfg(test)]\n\
                        mod tests {\n\
                            const P: (char, char) = ('é','{');\n\
                        }\n\
                        fn forged_below() {}\n";
        let region = production_code(attacked);
        assert!(region.contains("fn above()"), "{region:?}");
        assert!(
            region.contains("fn forged_below()"),
            "the desync blanked from the test module to end of file, so every \
             production item below it is invisible to every census: {region:?}"
        );
        assert!(
            !region.contains("const P"),
            "the test module itself must still be removed: {region:?}"
        );
    }
}

#[cfg(test)]
mod token_starts {
    use crate::effects::census_domain::macro_invocations_outside_function_bodies;
    use crate::effects::lint_levels::file_level_lint_state;
    use crate::effects::{
        blank_comments, blank_comments_and_strings, externally_reachable_fns, governed_allows,
        with_literal_identity,
    };

    type Row = (&'static str, &'static str, &'static str);

    // A row spells only the text between the brackets, because that is where the
    // rows differ; the constants hold the whole line.
    macro_rules! row {
        ($label:literal, $source:literal, $blanked:literal) => {
            (
                $label,
                concat!("take!(", $source, "); call();"),
                concat!("take!(", $blanked, "); call();"),
            )
        };
    }

    const AFTER_A_WORD: &[Row] = &[
        row!("lifetime r", r#"'r"\"""#, "'r    "),
        row!("lifetime br", r#"'br"\"""#, "'br    "),
        row!("lifetime cr", r#"'cr"\"""#, "'cr    "),
        row!("raw lifetime", r#"'r#r"\"""#, "'r#r    "),
        row!("integer suffix r", r#"1r"\"""#, "1r    "),
        row!("integer suffix br", r#"1br"\"""#, "1br    "),
        row!("word after a point", r#"1.0r"\"""#, "1.0r    "),
        row!("non-ASCII suffix", r#"1ér"\"""#, "1ér    "),
        row!("string suffix r", r#""x"r"\"""#, "   r    "),
        row!("string suffix cr", r#""x"cr"\"""#, "   cr    "),
        row!("character suffix", r#"'x'r"\"""#, "   r    "),
        row!("byte suffix", r#"b'x'r"\"""#, "b   r    "),
        row!("raw string suffix", r##"r#"x"#r"\"""##, "      r    "),
        row!("raw identifier", r#"r#r"\"""#, "r#r    "),
    ];

    const AT_A_TOKEN_START: &[Row] = &[
        row!("raw", r#"r"\""#, "    "),
        row!("raw, one hash", r##"r#"\"#"##, "      "),
        row!("raw byte", r#"br"\""#, "     "),
        row!("raw byte, one hash", r##"br#"\"#"##, "       "),
        row!("byte string", r#"b"\"""#, "     "),
        row!("byte, its b is code", r#"b'"'"#, "b   "),
        row!("C string", r#"c"\"""#, "c    "),
        row!("raw C string", r#"cr"\""#, "c    "),
        row!("raw C, one hash", r##"cr#"\"#"##, "c      "),
        row!("after r#type", r#"r#type "\"""#, "r#type     "),
        row!("after an equals sign", r#"=r"\""#, "=    "),
        row!("after a hash", r#"#r"\""#, "#    "),
        row!("after a point", r#"1.r"\""#, "1.    "),
        row!("after a suffix and hash", r#"1r#r"\""#, "1r#    "),
        row!("after lifetime q", r#"'q"\"""#, "'q    "),
        row!("lifetime, space", r#"'r '"'"#, "'r    "),
        row!("lifetime, colon", r#"'r:'"'"#, "'r:   "),
        row!("character suffix b", r#"'r'b'"'"#, "   b   "),
        row!("after a line break", "\nr\"\\\"", "\n    "),
        row!("after U+2028", "\u{2028}r\"\\\"", "       "),
    ];

    fn no_row_is_wrong(tables: &[&[Row]], misread: impl Fn(&str, &str) -> Option<String>) {
        let mut wrong = Vec::new();
        for &(label, source, blanked) in tables.iter().copied().flatten() {
            if let Some(read) = misread(source, blanked) {
                wrong.push(format!("{label}: {source:?} was read as {read:?}"));
            }
        }
        assert!(wrong.is_empty(), "misread rows:\n{}", wrong.join("\n"));
    }

    fn blanked_otherwise(source: &str, blanked: &str) -> Option<String> {
        let read = blank_comments_and_strings(source);
        (read != blanked).then_some(read)
    }

    #[test]
    fn the_code_after_a_string_that_follows_a_word_stays_visible() {
        no_row_is_wrong(&[AFTER_A_WORD], blanked_otherwise);
    }

    #[test]
    fn a_literal_still_starts_at_every_token_start() {
        no_row_is_wrong(&[AT_A_TOKEN_START], blanked_otherwise);
    }

    #[test]
    fn a_comment_after_any_of_these_literals_is_removed() {
        no_row_is_wrong(&[AFTER_A_WORD, AT_A_TOKEN_START], |source, _| {
            let kept = format!("{source} ");
            let read = blank_comments(&format!("{kept}// gone"));
            (read != kept).then_some(read)
        });
    }

    #[test]
    fn a_predicate_reads_these_literals_as_the_blanking_does() {
        no_row_is_wrong(&[AFTER_A_WORD, AT_A_TOKEN_START], |source, _| {
            let shape = blank_comments_and_strings(source);
            match with_literal_identity(source, &shape) {
                Some(read) => (!read.ends_with("); call();")).then_some(read),
                None => Some("nothing".to_owned()),
            }
        });
    }

    type HeadRow = (&'static str, &'static str, &'static str, &'static str);
    type Answer = (&'static str, Option<String>, bool);

    const RAW_LITERALS: &[Row] = &[
        ("raw", r#"r"\""#, "    "),
        ("raw, one hash", r##"r#"\"#"##, "      "),
        ("raw byte", r#"br"\""#, "     "),
        ("raw byte, one hash", r##"br#"\"#"##, "       "),
        ("raw C string", r#"cr"\""#, "c    "),
        ("raw C, one hash", r##"cr#"\"#"##, "c      "),
    ];

    const SHEBANG_LINES: &[HeadRow] = &[
        ("comment", "", "#!/run x /*", "\ncall();"),
        ("mark, comment", "", "\u{feff}#!/run x /*", "\ncall();"),
        ("quote", "", "#!/run x \"", "\ncall();"),
        ("mark, quote", "", "\u{feff}#!/run x \"", "\ncall();"),
        ("raw string", "", "#!/run x r#\"", "\ncall();"),
        ("Windows line end", "", "#!/run x /*\r", "\ncall();"),
        ("doc comment, bracket", "", "#!/** d */[x] \"", "\ncall();"),
        ("end of the file", "", "#!/run x \"", ""),
    ];

    const INNER_ATTRIBUTES: &[HeadRow] = &[
        ("attribute", "#![allow(dead_code)]", "", "\ncall();"),
        ("mark", "", "\u{feff}", "#![allow(dead_code)]\ncall();"),
        ("line", "#!", "// c \"", "\n[allow(dead_code)]\ncall();"),
        ("block", "#!", "/* \" */", "[allow(dead_code)]\ncall();"),
    ];

    fn exactly(reader: &'static str, read: Option<String>, expected: &str) -> Answer {
        let right = read.as_deref() == Some(expected);
        (reader, read, right)
    }

    fn no_answer_is_wrong(rows: impl Iterator<Item = (&'static str, [Answer; 3])>) {
        let mut wrong = Vec::new();
        for (label, answers) in rows {
            for (reader, read, right) in answers {
                if !right {
                    wrong.push(format!("{label}: {reader} read {read:?}"));
                }
            }
        }
        assert!(wrong.is_empty(), "misread rows:\n{}", wrong.join("\n"));
    }

    fn no_head_is_misread(rows: &[HeadRow]) {
        no_answer_is_wrong(rows.iter().map(|&(label, kept, hidden, rest)| {
            let source = format!("{kept}{hidden}{rest}");
            let blanked = format!("{kept}{}{rest}", " ".repeat(hidden.len()));
            let space = if hidden.is_empty() { "" } else { " " };
            let answers = [
                exactly(
                    "blank_comments_and_strings",
                    Some(blank_comments_and_strings(&source)),
                    &blanked,
                ),
                exactly(
                    "blank_comments",
                    Some(blank_comments(&source)),
                    &format!("{kept}{rest}"),
                ),
                exactly(
                    "with_literal_identity",
                    with_literal_identity(&source, &blanked),
                    &format!("{kept}{space}{rest}"),
                ),
            ];
            (label, answers)
        }));
    }

    #[test]
    fn a_raw_string_right_after_a_byte_order_mark_is_a_literal() {
        no_answer_is_wrong(RAW_LITERALS.iter().map(|&(label, literal, spaces)| {
            let source = format!("\u{feff}{literal}; call();");
            let blanked = format!("   {spaces}; call();");
            let kept = format!("{literal}; call(); ");
            let identified = with_literal_identity(&source, &blanked);
            let right = identified
                .as_deref()
                .is_some_and(|read| read.starts_with(' ') && read.ends_with("; call();"));
            let answers = [
                exactly(
                    "blank_comments_and_strings",
                    Some(blank_comments_and_strings(&source)),
                    &blanked,
                ),
                exactly(
                    "blank_comments",
                    Some(blank_comments(&format!("{source} // gone"))),
                    &kept,
                ),
                ("with_literal_identity", identified, right),
            ];
            (label, answers)
        }));
    }

    #[test]
    fn a_shebang_line_hides_no_code_after_it() {
        no_head_is_misread(SHEBANG_LINES);
    }

    #[test]
    fn an_inner_attribute_at_the_head_stays_code() {
        no_head_is_misread(INNER_ATTRIBUTES);
    }

    type ReadRow = (&'static str, &'static str, fn(&str) -> (String, bool));

    const HEADS: &[&str] = &["\u{feff}", "\u{feff}#!/run x \"\n", "#!/run x \"\n"];

    const ALLOW: &str = "#![allow(clippy::disallowed_methods)]";

    const FIRST_ITEMS: &[ReadRow] = &[
        (
            "trait impl",
            "impl Trait for Thing { fn hidden() {} }",
            |source| {
                let read = externally_reachable_fns(source);
                (format!("{read:?}"), read == ["hidden"])
            },
        ),
        ("inner allow", ALLOW, |source| {
            let state = |text: &str| file_level_lint_state(text, "clippy::disallowed_methods");
            let allows = governed_allows(source);
            let placed = allows.len() == 1 && allows.iter().all(|allow| allow.module_level);
            let right = placed && state(source) == state(ALLOW);
            (format!("{allows:?} and {:?}", state(source)), right)
        }),
        ("macro call", "fn first() { call!(); }", |source| {
            let read = macro_invocations_outside_function_bodies(source);
            (format!("{read:?}"), read.is_empty())
        }),
        // Other text checks take a `use` for a declaration only with nothing but
        // whitespace before it.
        ("use", "use a::b;", |source| {
            let read = blank_comments(source);
            let right = read.trim_start().starts_with("use a::b;");
            (format!("{read:?}"), right)
        }),
    ];

    #[test]
    fn a_file_with_a_head_gives_the_answers_of_the_same_file_without_it() {
        let mut wrong = Vec::new();
        for head in HEADS {
            for (label, text, reader) in FIRST_ITEMS {
                let (read, right) = reader(&format!("{head}{text}"));
                if !right {
                    wrong.push(format!("{label} after {head:?}: read {read}"));
                }
            }
        }
        assert!(wrong.is_empty(), "misread files:\n{}", wrong.join("\n"));
    }
}
