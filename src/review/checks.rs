#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use crate::catalog;
use crate::error::UpstrokeError;
use crate::ir::{Effort, Plan};
use crate::route::ResolvedChain;

use super::{PassBinding, ReviewPlan};

impl ReviewPlan {
    pub(super) fn self_review_risk(
        &self,
        plan: &Plan,
        chains: &[ResolvedChain],
    ) -> Option<SelfReviewRisk<'_>> {
        let primary = self.primary.as_ref()?;
        let mut at_risk: Vec<(String, Vec<String>)> = plan
            .tasks
            .iter()
            .zip(chains)
            .enumerate()
            .filter_map(|(index, (task, chain))| {
                if self
                    .second_opinion
                    .get(index)
                    .and_then(Option::as_ref)
                    .is_some()
                {
                    return None;
                }
                let mut matching_bindings: Vec<String> = chain
                    .rungs
                    .iter()
                    .filter(|r| {
                        catalog::same_underlying_model(
                            &r.binding.agent,
                            &r.binding.model,
                            &primary.agent,
                            &primary.model,
                        )
                    })
                    .map(|r| format!("{}/{}", r.binding.agent, r.binding.model))
                    .collect();
                if matching_bindings.is_empty() {
                    return None;
                }
                matching_bindings.sort();
                matching_bindings.dedup();
                Some((task.id.to_string(), matching_bindings))
            })
            .collect();
        if at_risk.is_empty() {
            return None;
        }
        at_risk.sort_by(|a, b| a.0.cmp(&b.0));
        Some(SelfReviewRisk { primary, at_risk })
    }
}

pub(super) struct SelfReviewRisk<'a> {
    pub(super) primary: &'a PassBinding,
    at_risk: Vec<(String, Vec<String>)>,
}

impl SelfReviewRisk<'_> {
    pub(super) fn self_review_exact_only(&self, primary_desc: &str) -> bool {
        self.at_risk
            .iter()
            .all(|(_, bindings)| bindings.as_slice() == [primary_desc])
    }

    pub(super) fn self_review_task_ids(&self) -> String {
        self.at_risk
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub(super) fn self_review_entries(&self) -> String {
        self.at_risk
            .iter()
            .map(|(id, bindings)| format!("{id} (via {})", bindings.join(", ")))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

pub(super) fn check_review_efforts(
    plan: &Plan,
    chains: &[ResolvedChain],
    reviews: &ReviewPlan,
    effort: Effort,
) -> Result<(), UpstrokeError> {
    if let Some(primary) = &reviews.primary {
        check_review_effort("the `primary` review role", primary, effort)?;
    }
    if let Some(alternative) = &reviews.alternative {
        // `passes_for` turns to the alternative only where the primary would review its own work.
        if reviews.self_review_risk(plan, chains).is_some() {
            check_review_effort("the `cross-family` review role", alternative, effort)?;
        }
    }
    for (task, second) in plan.tasks.iter().zip(&reviews.second_opinion) {
        let Some(second) = second else {
            continue;
        };
        let role = format!("the `second-opinion` review role for task `{}`", task.id);
        check_review_effort(&role, second, effort)?;
    }
    Ok(())
}

fn check_review_effort(
    role: &str,
    binding: &PassBinding,
    effort: Effort,
) -> Result<(), UpstrokeError> {
    if binding.agent != crate::agent::antigravity::ADAPTER_ID {
        return Ok(());
    }
    crate::agent::antigravity::validate_effort(&binding.model, Some(effort)).map_err(|refusal| {
        UpstrokeError::Refused {
            message: format!("{role} cannot run: {refusal}"),
        }
    })
}
