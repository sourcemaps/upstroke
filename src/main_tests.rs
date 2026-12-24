#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::CommandClass;

#[cfg(test)]
mod dispatch_and_containment;
#[cfg(test)]
mod formatting_and_output;
#[cfg(test)]
mod help_and_parsing;
#[cfg(test)]
mod source_guards;

pub(super) const DISPATCH: &[(&str, &[&str], CommandClass)] = &[
    ("connect", &["upstroke", "connect"], CommandClass::ReadOnly),
    (
        "capacity",
        &["upstroke", "capacity"],
        CommandClass::ReadOnly,
    ),
    (
        "validate",
        &["upstroke", "validate", "plan.md"],
        CommandClass::ReadOnly,
    ),
    ("run", &["upstroke", "run", "plan.md"], CommandClass::Write),
    (
        "resume",
        &["upstroke", "resume", "01ABCDEF"],
        CommandClass::Write,
    ),
    ("status", &["upstroke", "status"], CommandClass::ReadOnly),
    (
        "export-decisions",
        &["upstroke", "export-decisions", "01ABCDEF"],
        CommandClass::ReadOnly,
    ),
    (
        "answer",
        &["upstroke", "answer", "q1", "--decline"],
        CommandClass::ReadOnly,
    ),
    (
        "amend",
        &["upstroke", "amend", "01ABCDEF", "edit.md", "--dry-run"],
        CommandClass::ReadOnly,
    ),
    (
        "plan",
        &["upstroke", "plan", "draft", "--out", "out.md", "--dry-run"],
        CommandClass::ReadOnly,
    ),
    (
        "skill",
        &["upstroke", "skill", "status"],
        CommandClass::ReadOnly,
    ),
];

pub(super) const ABSENT_PLAN: &str = "/upstroke-pr4-no-such-plan-33f1a9/plan.md";
