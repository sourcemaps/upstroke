#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::time::Duration;

use crate::ir::Question;
use crate::util;

pub(super) fn question(question: &Question) -> String {
    let header = format!(
        "question {} [{}] — parks: {}",
        question.id,
        question.kind,
        question
            .affected_tasks
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    );
    let context = question.context.trim();
    let all = format!("{header}{context}{}", question.options.concat());
    let typed = if all.contains(|c: char| c.is_control() && !"\t\n\r".contains(c)) {
        r"\u{5c}u{"
    } else {
        r"\u{"
    };
    let mut out = util::terminal::TerminalLines::default();
    out.push(format_args!("{}", header.replace(r"\u{", typed)));
    for line in context.split('\n') {
        out.push(format_args!("{}", line.replace(r"\u{", typed)));
    }
    for (index, option) in question.options.iter().enumerate() {
        out.push(format_args!(
            "  {}) {}",
            index + 1,
            option.replace(r"\u{", typed)
        ));
    }
    out.into_string()
}

pub(super) fn waiting_shown(line: &str) -> String {
    if line.contains(|c: char| c.is_control() && !"\t\n\r".contains(c)) {
        util::terminal::one_line(line.replace(r"\u{", r"\u{5c}u{"))
    } else {
        util::terminal::one_line(line.to_owned())
    }
}

pub(super) fn announcement(question: &Question) -> String {
    let first_line = question
        .context
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("(no context)");
    waiting_shown(&format!(
        "question {} [{}]: {} — parking {}; the run continues",
        question.id,
        question.kind,
        util::head(first_line, 160),
        question
            .affected_tasks
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

pub(super) fn reset_wait_line(pool: &str, reset_at: &str, wait: Duration) -> String {
    let whole_minutes = wait.as_secs().div_ceil(60);
    let (hours, minutes) = (whole_minutes / 60, whole_minutes % 60);
    format!(
        "waiting for pool {pool}'s usage limit to reset at {reset_at}: {hours}h {minutes}m, to \
         two minutes past it"
    )
}
