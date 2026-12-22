#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn the_reserved_values_every_role_gets_are_the_host_boundarys_own() {
    let base = synthetic_base();
    let environment = HostEnvironment::with_base(base.clone(), KeyCase::current());
    let agent = AgentId::new(claude::ADAPTER_ID);
    let roles = ExecutionRole::all();
    assert_eq!(roles.len(), 5, "the grid covers every role");

    let from_the_boundary = ["PATH", "HOME", "USERPROFILE"];
    assert_eq!(from_the_boundary.len(), 3);
    let in_the_base = |key: &str| -> OsString {
        base.iter()
            .find(|(name, _)| name.as_os_str() == OsStr::new(key))
            .map(|(_, value)| value.clone())
            .unwrap_or_else(|| panic!("the synthetic base carries {key}"))
    };

    for role in &roles {
        let supplied = environment.reserved_values(role, Some(&agent), None);
        for key in from_the_boundary {
            let value = supplied
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| value.clone())
                .unwrap_or_else(|| panic!("{role} was not supplied `{key}` at all"));
            assert_eq!(
                value,
                in_the_base(key),
                "{role} was supplied a `{key}` the host boundary does not carry"
            );
        }
    }

    let certified: &[(&str, Vec<ExecutionRole>)] = &[
        (
            "DESIGN.md:263 — probe and execution compose the same reserved values",
            vec![
                ExecutionRole::Probe(ProbeTarget::Agent(agent.clone())),
                ExecutionRole::Implement,
                ExecutionRole::Review,
            ],
        ),
        (
            "the packet — gate-shell availability is checked inside the same boundary",
            vec![
                ExecutionRole::Probe(ProbeTarget::Shell),
                ExecutionRole::Gate,
            ],
        ),
    ];
    assert_eq!(
        certified
            .iter()
            .flat_map(|(_, group)| group.iter().cloned())
            .collect::<BTreeSet<_>>(),
        roles.iter().cloned().collect::<BTreeSet<_>>(),
        "the two groups must partition the five roles, or a role is unasserted"
    );
    for (passage, group) in certified {
        let first = environment.reserved_values(&group[0], Some(&agent), None);
        assert!(
            !first.is_empty(),
            "{passage}: the group's reserved values are empty, so equality below \
             is equality between two absences"
        );
        for role in group {
            assert_eq!(
                environment.reserved_values(role, Some(&agent), None),
                first,
                "{passage}: {role} and {} were supplied different reserved values",
                group[0]
            );
        }
    }

    assert_eq!(
        reserved_keys().len(),
        6,
        "PATH, HOME, USERPROFILE and three credential locations — the reserved set is the \
         one an overlay may not name"
    );
    assert_eq!(
        reserved_keys().into_iter().collect::<BTreeSet<_>>(),
        BTreeSet::from([
            "PATH",
            "HOME",
            "USERPROFILE",
            "CLAUDE_CONFIG_DIR",
            "COPILOT_HOME",
            "CODEX_HOME",
        ])
    );
}

#[test]
fn credential_locations_are_role_scoped() {
    let environment = HostEnvironment::with_base(synthetic_base(), KeyCase::current());
    let agent = AgentId::new(codex::ADAPTER_ID);
    let expected: Vec<(ExecutionRole, bool)> = vec![
        (ExecutionRole::Implement, true),
        (ExecutionRole::Review, true),
        (
            ExecutionRole::Probe(ProbeTarget::Agent(agent.clone())),
            true,
        ),
        (ExecutionRole::Gate, false),
        (ExecutionRole::Probe(ProbeTarget::Shell), false),
    ];
    assert_eq!(
        expected.len(),
        ExecutionRole::all().len(),
        "every role in the grid, and no more"
    );
    assert_eq!(
        expected.iter().filter(|(_, gets)| *gets).count(),
        3,
        "three roles execute an agent CLI"
    );
    for (role, gets) in expected {
        let supplied = environment.reserved_values(&role, Some(&agent), None);
        let has = supplied.iter().any(|(key, _)| *key == "CODEX_HOME");
        assert_eq!(
            has,
            gets,
            "{role} was {} the agent's credential location",
            if has { "given" } else { "denied" }
        );
        assert_eq!(
            supplied.len(),
            if gets { 4 } else { 3 },
            "{role}: PATH, HOME, USERPROFILE{}",
            if gets {
                " and the credential location"
            } else {
                ""
            }
        );
    }
}

#[test]
fn compose_gives_a_child_the_credential_location_of_its_own_agent_and_no_other() {
    let all_credentials = [
        ("claude-code", "CLAUDE_CONFIG_DIR", "/home/upstroke/.claude"),
        ("copilot", "COPILOT_HOME", "/home/upstroke/.copilot"),
        ("codex", "CODEX_HOME", "/home/upstroke/.codex"),
    ];
    let runs_an_agent_cli = |role: &ExecutionRole| match role {
        ExecutionRole::Implement
        | ExecutionRole::Review
        | ExecutionRole::Probe(ProbeTarget::Agent(_)) => true,
        ExecutionRole::Gate | ExecutionRole::Probe(ProbeTarget::Shell) => false,
    };

    let mut supplied_count = 0_usize;
    let mut denied_count = 0_usize;
    for case in KeyCase::ALL {
        let environment = HostEnvironment::with_base(synthetic_base(), *case);
        for role in ExecutionRole::all() {
            for agent in [
                None,
                Some("claude-code"),
                Some("copilot"),
                Some("codex"),
                Some("gemini"),
            ] {
                let agent = agent.map(AgentId::new);
                let composed = environment
                    .compose(&role, agent.as_ref(), None, &[])
                    .expect("compose");
                for (id, key, expected) in all_credentials {
                    let bound = agent.as_ref().is_some_and(|a| a.as_str() == id);
                    let earned = bound && runs_an_agent_cli(&role);
                    let seen = value(&composed, key, *case)
                        .map(|value| value.to_string_lossy().into_owned());
                    assert_eq!(
                        seen,
                        earned.then(|| expected.to_owned()),
                        "{role} bound to {agent:?} ({case:?}): {key}"
                    );
                    if earned {
                        supplied_count += 1;
                    } else {
                        denied_count += 1;
                    }
                }
                for (key, expected) in [
                    ("PATH", "/usr/bin:/bin"),
                    ("HOME", "/home/upstroke"),
                    ("USERPROFILE", "C:\\Users\\upstroke"),
                ] {
                    assert_eq!(
                        value(&composed, key, *case).map(|v| v.to_string_lossy().into_owned()),
                        Some(expected.to_owned()),
                        "{role} bound to {agent:?} ({case:?}) lost `{key}`"
                    );
                }
                for (key, expected) in [("LANG", "C.UTF-8"), ("UPSTROKE_RUN", "01ABCDEF")] {
                    assert_eq!(
                        value(&composed, key, *case).map(|v| v.to_string_lossy().into_owned()),
                        Some(expected.to_owned()),
                        "{role} bound to {agent:?} ({case:?}) lost the unreserved `{key}`"
                    );
                }
            }
        }
    }
    assert_eq!(supplied_count + denied_count, 2 * 5 * 5 * 3);
    assert_eq!(
        supplied_count,
        2 * 3 * 3,
        "two name rules x three agent-CLI roles x the one bound agent each"
    );
}

#[test]
fn the_credential_location_is_the_bound_agents_and_no_others_value() {
    let environment = HostEnvironment::with_base(synthetic_base(), KeyCase::current());
    for (agent, key, expected) in [
        ("claude-code", "CLAUDE_CONFIG_DIR", "/home/upstroke/.claude"),
        ("copilot", "COPILOT_HOME", "/home/upstroke/.copilot"),
        ("codex", "CODEX_HOME", "/home/upstroke/.codex"),
    ] {
        let agent = AgentId::new(agent);
        assert_eq!(credential_location(&agent), Some(key));
        let supplied = environment.reserved_values(&ExecutionRole::Implement, Some(&agent), None);
        assert!(
            supplied.contains(&(key, os(expected))),
            "{agent} did not receive {key}"
        );
        let others: Vec<&'static str> = CREDENTIAL_LOCATIONS
            .iter()
            .map(|(_, k)| *k)
            .filter(|k| *k != key)
            .collect();
        for other in others {
            assert!(
                !supplied.iter().any(|(k, _)| *k == other),
                "{agent} was also supplied {other}"
            );
        }
    }
    assert_eq!(credential_location(&AgentId::new("gemini")), None);
    assert_eq!(credential_location(&AgentId::new("antigravity")), None);
}

pub(super) fn handed_config_dirs(environment: &[String]) -> Vec<&str> {
    environment
        .iter()
        .filter_map(|entry| entry.strip_prefix("CLAUDE_CONFIG_DIR="))
        .collect()
}
