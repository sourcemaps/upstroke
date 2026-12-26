#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

pub(super) fn run_prop_23_production_code_contains_no_floats_clocks_or_tracker_identifier() {
    use crate::effects::production_code;

    for (name, source) in [
        ("calibrate.rs", include_str!("../../calibrate.rs")),
        ("handler.rs", include_str!("../../handler.rs")),
        ("protocol/parse.rs", include_str!("../../protocol/parse.rs")),
        (
            "protocol/encode.rs",
            include_str!("../../protocol/encode.rs"),
        ),
        (
            "capacity_serve/client.rs",
            include_str!("../../../capacity_serve/client.rs"),
        ),
    ] {
        let production = production_code(source);
        assert!(
            production.contains("fn "),
            "{name} production scan has no functions"
        );
        assert_eq!(forbidden_capacity_token(&production), None, "{name}");
    }
    // `protocol/types.rs` intentionally converts boundary `f64` USD inputs via `from_usd`,
    // so assert it still touches no ambient clocks or `tracker`.
    let types_prod = production_code(include_str!("../../protocol/types.rs"));
    assert!(
        types_prod.contains("fn "),
        "protocol/types.rs production scan has no functions"
    );
    for forbidden in ["SystemTime", "Instant", "unix_seconds_now", "tracker"] {
        assert!(
            !types_prod.contains(forbidden),
            "protocol/types.rs must not reference `{forbidden}`"
        );
    }
    for (source, token) in [
        ("let x = 1.0f64;", "1.0f64"),
        ("let x = 2.5_f32;", "2.5_f32"),
        ("let x = 1.5;", "1.5"),
        ("let x = 1e5;", "1e5"),
        ("let x = 1.0e-3;", "1.0e-3"),
        ("let x = 1.;", "1."),
        ("let x = 1f32;", "1f32"),
        ("take!(tag . 1.5);", "1.5"),
        ("take!(tag . 1e5);", "1e5"),
        ("take!(tag\u{85}.\u{85}1.5);", "1.5"),
        ("take!(tag\u{85}.\u{85}1e5);", "1e5"),
        ("let x = id\u{85}as\u{85}f64;", "f64"),
        ("let x: f32;", "f32"),
        ("use crate::tracker;", "tracker"),
        ("let x = SystemTime::now();", "SystemTime"),
        ("let x = Instant::now();", "Instant"),
        ("let x = unix_seconds_now();", "unix_seconds_now"),
        ("let x = 0..1.5;", "1.5"),
        ("let x = 0..1e5;", "1e5"),
    ] {
        assert_eq!(
            forbidden_capacity_token(&production_code(source)),
            Some(token),
            "{source}"
        );
    }
    let integers = r##"
            // tracker f64 1.5
            const MSG: &str = r#"Instant and 1e5"#;
            fn keep() {
                let x = tuple.0;
                let y = tuple.0.1;
                let z = tuple . 0;
                let integer = 12_u64 + 0x1e5 + 0x1f64 + 0b11 + 0o12;
                let range = 0..1;
                let inclusive = 0..=10;
                let _ = integer.max(1_u64);
                let _ = 1.max(2);
                let _ = my_tracker + f64_count;
            }
            #[cfg(test)]
            mod tests { fn ignored() { let x = 1.5; } }
        "##;
    assert_eq!(forbidden_capacity_token(&production_code(integers)), None);
}

fn forbidden_capacity_token(code: &str) -> Option<&str> {
    let mut rest = code;
    while let Some(first) = rest.chars().next() {
        let len = if first.is_ascii_digit() {
            let prefix = code.get(..code.len() - rest.len())?;
            let joint_field = prefix
                .strip_suffix('.')
                .and_then(|owner| owner.chars().next_back())
                .is_some_and(|c| capacity_ident_part(c) || matches!(c, ')' | ']' | '}'));
            let (len, is_float) = capacity_number_token(rest, joint_field);
            if is_float {
                return rest.get(..len);
            }
            len
        } else if capacity_ident_part(first) {
            let len = rest.find(|c| !capacity_ident_part(c)).unwrap_or(rest.len());
            let token = rest.get(..len)?;
            if matches!(
                token,
                "f32" | "f64" | "SystemTime" | "Instant" | "unix_seconds_now" | "tracker"
            ) {
                return Some(token);
            }
            len
        } else {
            first.len_utf8()
        };
        rest = rest.get(len..)?;
    }
    None
}

fn capacity_ident_part(c: char) -> bool {
    c == '_'
        || c.is_ascii_alphanumeric()
        || (!c.is_ascii() && !crate::effects::is_rustc_whitespace(c))
}

fn capacity_number_token(source: &str, joint_field: bool) -> (usize, bool) {
    let ident_end = |text: &str| text.find(|c| !capacity_ident_part(c)).unwrap_or(text.len());
    if ["0x", "0o", "0b"]
        .into_iter()
        .any(|prefix| source.starts_with(prefix))
    {
        return (ident_end(source), false);
    }
    let decimal_end = |text: &str| {
        text.find(|c: char| !c.is_ascii_digit() && c != '_')
            .unwrap_or(text.len())
    };
    let whole = decimal_end(source);
    let mut tail = source.get(whole..).unwrap_or_default();
    let mut fraction = None;
    if let Some(after_dot) = tail.strip_prefix('.').filter(|after| {
        // Rust excludes ranges, method calls and field names from trailing-dot literals.
        !after.starts_with(|c: char| c == '.' || (!c.is_ascii_digit() && capacity_ident_part(c)))
    }) {
        let end = decimal_end(after_dot);
        fraction = after_dot.get(..end);
        tail = after_dot.get(end..).unwrap_or_default();
    }
    let mut has_exponent = false;
    if let Some(after_e) = tail.strip_prefix(['e', 'E']) {
        let digits = after_e.strip_prefix(['+', '-']).unwrap_or(after_e);
        let end = decimal_end(digits);
        if digits
            .get(..end)
            .is_some_and(|text| text.bytes().any(|b| b.is_ascii_digit()))
        {
            has_exponent = true;
            tail = digits.get(end..).unwrap_or_default();
        }
    }
    let suffix_len = ident_end(tail);
    let suffix = tail.get(..suffix_len).unwrap_or_default();
    let float_suffix = matches!(suffix, "f32" | "f64");
    // Contiguous tuple projections such as t.0.1 are ambiguous at the
    // decimal point. A separate dot in a token tree, or an exponent or
    // suffix, leaves the following numeric token visible to this guard.
    if joint_field
        && !has_exponent
        && suffix.is_empty()
        && fraction.is_some_and(|text| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
        && source
            .get(..whole)
            .is_some_and(|text| text.bytes().all(|b| b.is_ascii_digit()))
    {
        return (whole, false);
    }
    (
        source.len() - tail.len() + suffix_len,
        fraction.is_some() || has_exponent || float_suffix,
    )
}
