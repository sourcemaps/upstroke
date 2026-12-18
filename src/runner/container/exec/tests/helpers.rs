#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]
use crate::runner::InvocationId;
use crate::runner::invocation::AttemptRole;
use crate::topology::events::{AttemptNumber, GenerationId};
use crate::topology::registry::TaskKey;
#[cfg(unix)]
use std::time::Duration;

pub(super) const RUN_ID: &str = "01KZRN48A4ZK3AEDST3RJ8HMA4";

pub(super) fn repo_key() -> &'static str {
    crate::runner::container::fake::slot_repo_key()
}

pub(super) const INCARNATION_1: &str = "01KZTAAAAAAAAAAAAAAAAAAAAA";

pub(super) const VOLUMES: &[(&str, &str)] = &[
    ("claude-code", "upstroke-creds-claude"),
    ("copilot", "upstroke-creds-copilot"),
    ("codex", "upstroke-creds-codex"),
];

#[cfg(unix)]
pub(super) const FIXTURE_CHILD_BOUND: Duration = Duration::from_secs(120);

pub(super) fn gate_id(ordinal: u32) -> InvocationId {
    InvocationId::attempt(
        TaskKey(0),
        GenerationId(0),
        AttemptNumber(1),
        AttemptRole::Gate(ordinal),
        0,
    )
}

pub(super) const GATED_RUNS: &[(&str, &str)] = &[
    ("env", "01KZGATEDA000000000000000A"),
    ("readonly", "01KZGATEDB000000000000000B"),
    ("confine", "01KZGATEDC000000000000000C"),
    ("gitview", "01KZGATEDD000000000000000D"),
    ("parity", "01KZGATEDE000000000000000E"),
    ("outside", "01KZR1GATED000000000000001"),
    ("daemonspec", "01KZR1GATED000000000000002"),
    ("shadow", "01KZR1GATED000000000000003"),
    ("credenv", "01KZR3BGATED00000000000001"),
    ("descendant", "01KZR3BGATED00000000000002"),
    ("settings", "01KZP12GATED00000000000001"),
    ("user", "01KZP12GATED00000000000002"),
    ("stdin", "01KZP12GATED00000000000003"),
    ("mountro", "01KZP12GATED00000000000004"),
    ("mountrw", "01KZP12GATED00000000000005"),
    ("mountresume", "01KZP12GATED00000000000006"),
    ("slowstart", "01KZCFGATED000000000000001"),
];

#[cfg(target_os = "linux")]
pub(super) const LEASE_KILL_ROOT: &str = "UPSTROKE_TEST_LEASE_KILL_ROOT";
