#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod execution_and_gates;
#[cfg(test)]
mod preflight_and_leases;
#[cfg(test)]
mod prompts_and_retries;
#[cfg(test)]
mod resume_policies;
#[cfg(test)]
mod review_policy_and_verdicts;
#[cfg(test)]
mod review_routing;
#[cfg(test)]
mod schema_upgrades;
