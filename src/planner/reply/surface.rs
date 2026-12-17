#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::{counts, listed, problems, refusal};
use crate::planner::{
    CLOSE, MAX_LINE_BYTES, MAX_PLAN_BYTES, OPEN, Problem, Rule, refused_character, visible,
};

const NAMED_REFERENCES: [&str; 3] = ["&NewLine;", "&lrm;", "&rlm;"];
const QUOTED_BYTES: usize = 32;

const CHARACTER_REFUSED: &str =
    "no control, bidirectional or separator character is accepted but the line feed and the tab";

const REFERENCE_REFUSED: &str = concat!(
    "which is not accepted: write no numeric character reference and none of &NewLine;, ",
    "&lrm; and &rlm;",
);

pub(super) fn markers(reply: &str) -> Result<&str, Vec<Problem>> {
    let (mut opens, mut closes) = (0_usize, 0_usize);
    let (mut plan_start, mut plan_end) = (0, 0);
    let mut start = 0;
    for line in reply.split_inclusive('\n') {
        counts::line();
        let text = match line.strip_suffix('\n') {
            Some(ended) => ended.strip_suffix('\r').unwrap_or(ended),
            None => line,
        };
        if text == OPEN {
            opens += 1;
            plan_start = start + line.len();
        } else if text == CLOSE {
            closes += 1;
            plan_end = start;
        }
        start += line.len();
    }
    let mut texts = Vec::new();
    for (line, count) in [(OPEN, opens), (CLOSE, closes)] {
        let text = match count {
            0 => format!("the reply holds no line that is exactly {line}"),
            1 => continue,
            n => format!("the reply holds {n} lines that are exactly {line}; one is accepted"),
        };
        texts.push(text);
    }
    if !texts.is_empty() {
        return Err(problems(Rule::Markers, texts));
    }
    let Some(plan) = reply.get(plan_start..plan_end) else {
        let text = "the closing marker line comes before the opening one";
        return Err(problems(Rule::Markers, vec![text.to_owned()]));
    };
    Ok(plan)
}

pub(super) fn size(plan: &str) -> Result<String, Vec<Problem>> {
    let n = plan.len() - plan.matches("\r\n").count();
    if n > MAX_PLAN_BYTES {
        let most = MAX_PLAN_BYTES;
        let text =
            format!("the plan between the marker lines is {n} bytes; at most {most} are accepted");
        return Err(problems(Rule::Size, vec![text]));
    }
    let plan = fold(plan);
    let long = plan
        .split('\n')
        .enumerate()
        .filter(|(_, line)| line.len() > MAX_LINE_BYTES);
    let texts = listed(long, "lines", |(index, line)| {
        let (n, bytes, most) = (index + 1, line.len(), MAX_LINE_BYTES);
        format!("line {n} of the plan is {bytes} bytes; at most {most} are accepted")
    });
    refusal(Rule::Size, texts)?;
    Ok(plan)
}

fn fold(plan: &str) -> String {
    counts::folded(plan.len());
    plan.replace("\r\n", "\n")
}

pub(super) fn characters(plan: &str) -> Result<(), Vec<Problem>> {
    let (mut refused, mut references) = (Vec::new(), Vec::new());
    let mut line = 1;
    let mut chars = plan.chars();
    loop {
        let rest = chars.as_str();
        let Some(c) = chars.next() else { break };
        if c == '\n' {
            line += 1;
        } else if refused_character(c) {
            refused.push((line, c));
        } else if let Some(reference) = refused_reference(rest) {
            references.push((line, reference));
        }
    }
    let mut texts = listed(refused, "characters", character_problem);
    texts.extend(listed(references, "references", reference_problem));
    refusal(Rule::Characters, texts)
}

fn refused_reference(text: &str) -> Option<&str> {
    for name in NAMED_REFERENCES {
        if text.starts_with(name) {
            return Some(name);
        }
    }
    let (start, rest, is_digit): (usize, &[u8], fn(&u8) -> bool) = match text.as_bytes() {
        [b'&', b'#', b'x' | b'X', rest @ ..] => (3, rest, u8::is_ascii_hexdigit),
        [b'&', b'#', rest @ ..] => (2, rest, u8::is_ascii_digit),
        _ => return None,
    };
    let digits = rest.iter().copied().take_while(is_digit).count();
    if digits == 0 || rest.get(digits) != Some(&b';') {
        return None;
    }
    text.get(..=start + digits)
}

fn character_problem((line, c): (usize, char)) -> String {
    let code = u32::from(c);
    format!("the plan holds U+{code:04X} at line {line}; {CHARACTER_REFUSED}")
}

fn reference_problem((line, reference): (usize, &str)) -> String {
    let quoted = visible(reference.get(..QUOTED_BYTES).unwrap_or(reference));
    let holds = format!("line {line} of the plan holds the character reference \"{quoted}\"");
    format!("{holds}, {REFERENCE_REFUSED}")
}

#[cfg(test)]
mod tests {
    use super::super::judge;
    use super::super::tests::{framed, framed_with, good_plan, refused, texts_of};
    use super::*;

    const NO_OPEN: &str = "the reply holds no line that is exactly =====UPSTROKE PLAN=====";
    const NO_CLOSE: &str = "the reply holds no line that is exactly =====END UPSTROKE PLAN=====";
    const TWO_OPENS: &str =
        "the reply holds 2 lines that are exactly =====UPSTROKE PLAN=====; one is accepted";
    const TWO_CLOSES: &str =
        "the reply holds 2 lines that are exactly =====END UPSTROKE PLAN=====; one is accepted";
    const CLOSE_FIRST: &str = "the closing marker line comes before the opening one";
    const NO_CONTROL: &str = concat!(
        "no control, bidirectional or separator character is accepted but the line feed ",
        "and the tab",
    );
    const NO_REFERENCE: &str = concat!(
        "which is not accepted: write no numeric character reference and none of &NewLine;, ",
        "&lrm; and &rlm;",
    );

    fn too_long(number: usize) -> String {
        format!("line {number} of the plan is 1001 bytes; at most 1000 are accepted")
    }

    fn character_at(code: &str, n: usize) -> String {
        format!("the plan holds U+{code} at line {n}; {NO_CONTROL}")
    }

    fn reference_at(r: &str, n: usize) -> String {
        format!("line {n} of the plan holds the character reference \"{r}\", {NO_REFERENCE}")
    }

    #[test]
    fn a_reply_with_one_plan_between_the_two_marker_lines_is_accepted() {
        let plan = good_plan();
        let accepted = judge(&framed(&plan)).expect("the reply is accepted");
        assert_eq!(accepted.text, plan);
        assert!(!accepted.text.contains(OPEN));
        assert!(!accepted.text.contains(CLOSE));
    }

    #[test]
    fn no_opening_line_two_openings_and_a_closing_line_first_are_each_refused() {
        let plan = good_plan();
        let no_open = format!("Prose.\n{plan}{CLOSE}\nProse.\n");
        refused(&no_open, Rule::Markers, NO_OPEN);
        let no_close = format!("Prose.\n{OPEN}\n{plan}Prose.\n");
        refused(&no_close, Rule::Markers, NO_CLOSE);
        let two_opens = format!("{OPEN}\n{}", framed(&plan));
        refused(&two_opens, Rule::Markers, TWO_OPENS);
        let two_closes = format!("{}{CLOSE}\n", framed(&plan));
        refused(&two_closes, Rule::Markers, TWO_CLOSES);
        let close_first = format!("Prose.\n{CLOSE}\n{plan}{OPEN}\nProse.\n");
        refused(&close_first, Rule::Markers, CLOSE_FIRST);
    }

    #[test]
    fn a_marker_count_past_sixteen_bits_is_refused_with_its_count() {
        let opens = format!("{OPEN}\n").repeat(65_537);
        let reply = format!("{opens}{}{CLOSE}\n", good_plan());
        let text = format!("the reply holds 65537 lines that are exactly {OPEN}; one is accepted");
        refused(&reply, Rule::Markers, &text);
    }

    #[test]
    fn a_marker_line_inside_a_code_fence_is_still_a_marker_line() {
        let plan = format!("{}```\n{CLOSE}\n```\n", good_plan());
        refused(&framed(&plan), Rule::Markers, TWO_CLOSES);
    }

    #[test]
    fn the_marker_scan_visits_each_line_of_a_megabyte_of_fences_once() {
        let fences = "```\n".repeat(1_048_576 / 4);
        let reply = format!("{fences}{}", framed(&good_plan()));
        assert!(reply.len() >= 1_048_576);
        counts::take_lines();
        assert!(judge(&reply).is_ok());
        assert_eq!(counts::take_lines(), reply.lines().count());
    }

    #[test]
    fn a_plan_over_65536_bytes_or_with_a_line_over_1000_bytes_is_refused_before_it_is_read() {
        let mut plan = good_plan();
        let filler = format!("{}\n", "a".repeat(99));
        while plan.len() < MAX_PLAN_BYTES {
            plan.push_str(&filler);
        }
        plan.truncate(MAX_PLAN_BYTES - 1);
        plan.push('\n');
        assert_eq!(plan.len(), 65_536);
        assert!(texts_of(Rule::Size, &framed(&plan)).is_empty());
        let over = format!("{plan}\n");
        let text = "the plan between the marker lines is 65537 bytes; at most 65536 are accepted";
        assert_eq!(texts_of(Rule::Size, &framed(&over)), [text]);

        let lines = good_plan().lines().count();
        let long = |bytes: usize| format!("{}{}\n", good_plan(), "b".repeat(bytes));
        assert!(texts_of(Rule::Size, &framed(&long(1_000))).is_empty());
        let found = texts_of(Rule::Size, &framed(&long(1_001)));
        assert_eq!(found, [too_long(lines + 1)]);

        let long_line = format!("{}\n", "c".repeat(1_001));
        let seven = format!("{}{}", good_plan(), long_line.repeat(7));
        let mut expected: Vec<String> = (lines + 1..lines + 6).map(too_long).collect();
        expected.push("and 2 more such lines".to_owned());
        assert_eq!(texts_of(Rule::Size, &framed(&seven)), expected);
    }

    #[test]
    fn a_crlf_plan_is_accepted_with_line_feeds_alone() {
        let reply = framed(&good_plan()).replace('\n', "\r\n");
        let accepted = judge(&reply).expect("the reply is accepted");
        assert_eq!(accepted.text, good_plan());
        assert!(!accepted.text.contains('\r'));
    }

    #[test]
    fn a_carriage_return_ends_a_marker_line_only_with_its_line_feed() {
        let plan = good_plan();
        let crlf = framed(&plan).replace('\n', "\r\n");
        let accepted = judge(&crlf).expect("the reply is accepted");
        assert_eq!(accepted.text, plan);
        assert!(!accepted.text.contains('\r'));

        let body = plan.replace('\n', "\r\n");
        let two_returns = format!("Prose.\r\n{OPEN}\r\r\n{body}{CLOSE}\r\nProse.\r\n");
        refused(&two_returns, Rule::Markers, NO_OPEN);
        let no_line_feed = format!("Prose.\r\n{OPEN}\r\n{body}{CLOSE}\r");
        refused(&no_line_feed, Rule::Markers, NO_CLOSE);
    }

    #[test]
    fn a_crlf_plan_is_measured_after_its_line_ends_are_folded() {
        let mut plan = good_plan();
        let filler = format!("{}\n", "a".repeat(99));
        while plan.len() < MAX_PLAN_BYTES {
            plan.push_str(&filler);
        }
        plan.truncate(MAX_PLAN_BYTES - 1);
        plan.push('\n');
        let crlf = plan.replace('\n', "\r\n");
        assert!(crlf.len() > MAX_PLAN_BYTES);
        let folded = size(&crlf).expect("the plan is 65536 bytes once folded");
        assert_eq!(folded, plan);
        assert_eq!(folded.len(), 65_536);

        let over = format!("{crlf}a");
        counts::take_folded();
        let text = "the plan between the marker lines is 65537 bytes; at most 65536 are accepted";
        let expected = problems(Rule::Size, vec![text.to_owned()]);
        assert_eq!(size(&over), Err(expected));
        assert_eq!(counts::take_folded(), 0);
    }

    #[test]
    fn the_text_outside_the_marker_lines_is_never_copied() {
        let prose = "Prose.\r\n".repeat(1_048_576 / 8 + 1);
        assert!(prose.len() > 1_048_576);
        let plan = good_plan().replace('\n', "\r\n");
        let reply = format!("{prose}{OPEN}\r\n{plan}{CLOSE}\r\n{prose}");
        counts::take_folded();
        let accepted = judge(&reply).expect("the reply is accepted");
        assert_eq!(accepted.text, good_plan());
        assert_eq!(counts::take_folded(), plan.len());
    }

    #[test]
    fn a_control_bidirectional_or_separator_character_refuses_the_plan() {
        let cases = [
            ('\u{7}', "0007"),
            ('\u{2028}', "2028"),
            ('\u{202e}', "202E"),
            ('\u{2066}', "2066"),
        ];
        for (c, code) in cases {
            let reply = framed_with("Do the first thing.", &format!("Do the {c}first thing."));
            refused(&reply, Rule::Characters, &character_at(code, 7));
        }
        let tab = framed_with("Do the first thing.", "Do the\tfirst thing.");
        assert!(texts_of(Rule::Characters, &tab).is_empty());

        let bells = framed_with("Do the first thing.", "\u{7}\n".repeat(7).trim_end());
        let mut expected: Vec<String> = (7..12).map(|n| character_at("0007", n)).collect();
        expected.push("and 2 more such characters".to_owned());
        assert_eq!(texts_of(Rule::Characters, &bells), expected);
    }

    #[test]
    fn a_numeric_character_reference_or_one_of_the_three_named_ones_refuses_the_plan_wherever_it_is()
     {
        let body = |r: &str| framed_with("Do the first thing.", &format!("Do the {r} thing."));
        let references = [
            "&#x202e;",
            "&#X202E;",
            "&#39;",
            "&NewLine;",
            "&lrm;",
            "&rlm;",
        ];
        for r in references {
            refused(&body(r), Rule::Characters, &reference_at(r, 7));
        }
        let heading = framed_with("## The first task", "## A&#10;B");
        refused(&heading, Rule::Characters, &reference_at("&#10;", 5));
        let title = framed_with("## The second task", "## Title&#x2028;");
        refused(&title, Rule::Characters, &reference_at("&#x2028;", 12));
        let criterion = framed_with("- the first thing is done", "- the &#x202e; thing is done");
        refused(&criterion, Rule::Characters, &reference_at("&#x202e;", 10));
        let assumption = framed_with("Assumptions: none", "Assumptions:\n- an &#x202e; here");
        refused(&assumption, Rule::Characters, &reference_at("&#x202e;", 4));
        let fenced = framed_with("Do the first thing.", "Do it.\n\n```\n&#x202e;\n```");
        refused(&fenced, Rule::Characters, &reference_at("&#x202e;", 10));
        let annotation = framed_with("id=first kind", "id=first&#45; kind");
        refused(&annotation, Rule::Characters, &reference_at("&#45;", 6));

        let accepted = [
            "&amp;",
            "&lt;",
            "&Tab;",
            "&#;",
            "&#10 with no semicolon",
            "let r = &value;",
        ];
        for fine in accepted {
            let found = texts_of(Rule::Characters, &body(fine));
            assert!(found.is_empty(), "{fine}: {found:?}");
        }

        let seven: String = (1..8).map(|n| format!("&#{n}; ")).collect();
        let mut expected = Vec::new();
        for n in 1..6 {
            expected.push(reference_at(&format!("&#{n};"), 7));
        }
        expected.push("and 2 more such references".to_owned());
        assert_eq!(texts_of(Rule::Characters, &body(&seven)), expected);

        let long = format!("&#{};", "1".repeat(40));
        let quoted = &long[..32];
        refused(&body(&long), Rule::Characters, &reference_at(quoted, 7));

        let both = body("\u{7} &#10;");
        let expected = [character_at("0007", 7), reference_at("&#10;", 7)];
        assert_eq!(texts_of(Rule::Characters, &both), expected);
    }
}
