#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use serde::Serialize;

use super::equation::equation;
use super::model::{
    Class, Disagreement, Domain, Fact, LateTotals, Ledger, Outcome, Requirement, Row,
};

#[must_use]
pub fn check(before: &Ledger, after: &Ledger, outcome: Outcome) -> Vec<Disagreement> {
    let late = LateTotals::of(after);
    let mut disagreements = Vec::new();
    for expectation in equation(outcome) {
        let (Some(earlier), Some(later)) = (
            before.observation(expectation.row),
            after.observation(expectation.row),
        ) else {
            disagreements.push(Disagreement {
                row: expectation.row,
                part: None,
                class: expectation.class,
                expected: expectation.holds,
                before: Fact::Unbalanced,
                after: Fact::Unbalanced,
                evidence: "no observation".to_owned(),
            });
            continue;
        };
        if !expectation
            .holds
            .admits_beside(earlier.fact, later.fact, late)
        {
            disagreements.push(Disagreement {
                row: expectation.row,
                part: None,
                class: expectation.class_beside(later.fact, late),
                expected: expectation.holds,
                before: earlier.fact,
                after: later.fact,
                evidence: later.evidence.clone(),
            });
        }
        for (name, class, holds) in &expectation.parts {
            let (Some(before_part), Some(after_part)) = (earlier.part(name), later.part(name))
            else {
                disagreements.push(Disagreement {
                    row: expectation.row,
                    part: Some(name),
                    class: *class,
                    expected: *holds,
                    before: Fact::Unbalanced,
                    after: Fact::Unbalanced,
                    evidence: format!("no observation of `{name}`"),
                });
                continue;
            };
            if !holds.admits_beside(before_part, after_part, late) {
                disagreements.push(Disagreement {
                    row: expectation.row,
                    part: Some(name),
                    class: *class,
                    expected: *holds,
                    before: before_part,
                    after: after_part,
                    evidence: later.evidence.clone(),
                });
            }
        }
    }
    disagreements
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LedgerRecord {
    pub outcome: Outcome,
    pub rows: Vec<LedgerRecordRow>,
    pub at_sweep_inventory: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LedgerRecordPart {
    pub name: &'static str,
    pub class: Class,
    pub expected: Requirement,
    pub before: Fact,
    pub after: Fact,
    pub holds: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LedgerRecordRow {
    pub row: Row,
    pub resource: &'static str,
    pub domain: Domain,
    pub class: Class,
    pub expected: Requirement,
    pub before: Fact,
    pub after: Fact,
    pub holds: bool,
    pub parts: Vec<LedgerRecordPart>,
    pub evidence: String,
}

#[must_use]
pub fn record(before: &Ledger, after: &Ledger, outcome: Outcome) -> LedgerRecord {
    let late = LateTotals::of(after);
    let rows = equation(outcome)
        .into_iter()
        .filter_map(|expectation| {
            let earlier = before.observation(expectation.row)?;
            let later = after.observation(expectation.row)?;
            let parts: Vec<LedgerRecordPart> = expectation
                .parts
                .iter()
                .map(|(name, class, holds)| {
                    let before_part = earlier.part(name).unwrap_or(Fact::Unbalanced);
                    let after_part = later.part(name).unwrap_or(Fact::Unbalanced);
                    LedgerRecordPart {
                        name,
                        class: *class,
                        expected: *holds,
                        before: before_part,
                        after: after_part,
                        holds: earlier.part(name).is_some()
                            && later.part(name).is_some()
                            && holds.admits_beside(before_part, after_part, late),
                    }
                })
                .collect();
            Some(LedgerRecordRow {
                row: expectation.row,
                resource: expectation.row.resource(),
                domain: expectation.row.domain(),
                class: expectation.class_beside(later.fact, late),
                expected: expectation.holds,
                before: earlier.fact,
                after: later.fact,
                holds: expectation
                    .holds
                    .admits_beside(earlier.fact, later.fact, late)
                    && parts.iter().all(|part| part.holds),
                parts,
                evidence: later.evidence.clone(),
            })
        })
        .collect();
    LedgerRecord {
        outcome,
        rows,
        at_sweep_inventory: after.at_sweep_inventory,
    }
}

impl LedgerRecord {
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = "| Row | Resource | Class | Expected | Before | After | Holds | Evidence |\n\
                       |---|---|---|---|---|---|---|---|\n"
            .to_owned();
        for row in &self.rows {
            out.push_str(&format!(
                "| {} | {} | {:?} | {:?} | {:?} | {:?} | {} | {} |\n",
                row.row,
                row.resource,
                row.class,
                row.expected,
                row.before,
                row.after,
                if row.holds { "yes" } else { "NO" },
                row.evidence.replace('|', "\\|"),
            ));
            for part in &row.parts {
                out.push_str(&format!(
                    "| {} › {} | | {:?} | {:?} | {:?} | {:?} | {} | |\n",
                    row.row,
                    part.name,
                    part.class,
                    part.expected,
                    part.before,
                    part.after,
                    if part.holds { "yes" } else { "NO" },
                ));
            }
        }
        out.push_str(if self.at_sweep_inventory {
            "\nAn at-sweep inventory was taken.\n"
        } else {
            "\nNo at-sweep inventory was taken.\n"
        });
        out
    }
}
