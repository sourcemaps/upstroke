use std::collections::{BTreeMap, BTreeSet};

#[test]
fn each_agent_probe_request_names_its_own_agent_in_every_field() {
    use crate::runner::{AgentId, CommandSpec, ExecutionRole, ProbeTarget};
    use std::time::Duration;

    fn spec() -> CommandSpec {
        CommandSpec {
            program: "irrelevant".to_owned(),
            args: Vec::new(),
            env: Vec::new(),
            stdin: Vec::new(),
            settings_file: None,
        }
    }

    const NAMES: [&str; 4] = ["antigravity", "claude-code", "codex", "copilot"];
    for order in [
        NAMES.to_vec(),
        NAMES.iter().rev().copied().collect::<Vec<_>>(),
    ] {
        let mut roles = BTreeSet::new();
        let mut agents = BTreeSet::new();
        let mut identities = BTreeSet::new();
        for (index, name) in order.iter().enumerate() {
            let ordinal = u32::try_from(index).expect("small") + 1;
            let request = super::probe_request(name, spec(), ordinal, Duration::from_secs(30))
                .expect("build a probe request");
            assert_eq!(
                request.role,
                ExecutionRole::Probe(ProbeTarget::Agent(AgentId::new(*name))),
                "the probe role names another agent"
            );
            assert_eq!(
                request.agent.as_ref().map(AgentId::as_str),
                Some(*name),
                "the request's agent is not the one probed"
            );
            let rendered = request.invocation.render();
            assert!(
                rendered.contains(name),
                "the invocation identity does not name {name}: {rendered}"
            );
            roles.insert(request.role.label());
            agents.insert(request.agent.map(|agent| agent.as_str().to_owned()));
            identities.insert(rendered);
        }
        assert_eq!(roles.len(), 4, "{roles:?}");
        assert_eq!(agents.len(), 4, "{agents:?}");
        assert_eq!(identities.len(), 4, "{identities:?}");
    }
}

fn use_sites(source: &str) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    let mut skipping_to: Option<String> = None;
    let lines: Vec<&str> = source.lines().collect();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        if let Some(closing) = &skipping_to {
            if line == closing.as_str() {
                skipping_to = None;
            }
            index += 1;
            continue;
        }
        let trimmed = line.trim_start();
        let indent = &line[..line.len() - trimmed.len()];
        if trimmed.starts_with("mod probe_ordinal {")
            || (trimmed == "#[cfg(test)]"
                && lines
                    .get(index + 1)
                    .is_some_and(|next| next.trim_start().starts_with("mod ")))
        {
            skipping_to = Some(format!("{indent}}}"));
            index += 1;
            continue;
        }
        if trimmed.contains("probe_ordinal::")
            && !trimmed.starts_with("//")
            && !trimmed.starts_with("*")
        {
            kept.push(trimmed.to_owned());
        }
        index += 1;
    }
    kept
}

#[test]
fn every_probe_call_site_passes_its_own_ordinal_constant() {
    struct Adapter {
        name: &'static str,
        source: &'static str,
        declared: &'static [&'static str],
        block_parts: &'static [&'static str],
        call_sites: usize,
    }
    let adapters = [
        Adapter {
            name: "claude-code",
            source: include_str!("../claude.rs"),
            declared: &["VERSION", "HELP", "AUTH_STATUS"],
            block_parts: &[],
            call_sites: 3,
        },
        Adapter {
            name: "copilot",
            source: include_str!("../copilot.rs"),
            declared: &["VERSION", "HELP"],
            block_parts: &[],
            call_sites: 2,
        },
        Adapter {
            name: "codex",
            source: include_str!("../codex.rs"),
            declared: &[
                "VERSION",
                "EXEC_HELP",
                "RESUME_HELP",
                "CONFIG_BASE",
                "CONFIG_PER_SURFACE",
                "PROBE_MODELS",
                "LOGIN_STATUS",
                "DISCOVER_MODELS",
            ],
            block_parts: &["CONFIG_BASE", "CONFIG_PER_SURFACE"],
            call_sites: 7,
        },
        Adapter {
            name: "antigravity",
            source: include_str!("../antigravity.rs"),
            declared: &["VERSION", "HELP"],
            block_parts: &[],
            call_sites: 2,
        },
    ];

    let mut total_sites = 0_usize;
    for adapter in adapters {
        let sites = use_sites(adapter.source);
        assert!(
            !sites.is_empty(),
            "{}: no ordinal use site was found, so this test measures nothing",
            adapter.name
        );

        let mut used: BTreeMap<String, usize> = BTreeMap::new();
        for site in &sites {
            let mentioned: Vec<String> = site
                .match_indices("probe_ordinal::")
                .map(|(at, _)| {
                    site[at + "probe_ordinal::".len()..]
                        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                        .next()
                        .unwrap_or_default()
                        .to_owned()
                })
                .collect();
            for name in &mentioned {
                assert!(
                    adapter.declared.contains(&name.as_str()),
                    "{}: `{site}` names `{name}`, which the module does not declare",
                    adapter.name
                );
                *used.entry(name.clone()).or_default() += 1;
            }
            let bare = mentioned.len() == 1 && *site == format!("probe_ordinal::{},", mentioned[0]);
            assert!(
                bare || mentioned
                    .iter()
                    .all(|name| adapter.block_parts.contains(&name.as_str())),
                "{}: `{site}` is neither a bare ordinal argument nor an index into a \
                 documented block — an expression over an ordinal is how two processes \
                 come to share one identity",
                adapter.name
            );
        }

        let collisions: Vec<(&String, &usize)> =
            used.iter().filter(|(_, count)| **count > 1).collect();
        assert!(
            collisions.is_empty(),
            "{}: {collisions:?} reached the Runner from more than one place, so those \
             processes share an invocation identity",
            adapter.name
        );

        let declared: BTreeSet<&str> = adapter.declared.iter().copied().collect();
        let actually_used: BTreeSet<&str> = used.keys().map(String::as_str).collect();
        assert_eq!(
            actually_used, declared,
            "{}: the declared ordinals and the ones production uses have diverged",
            adapter.name
        );

        let calls = adapter
            .source
            .lines()
            .filter(|line| {
                let trimmed = line.trim_start();
                !trimmed.starts_with("///") && trimmed.contains("probe_request(")
            })
            .count();
        assert_eq!(
            calls, adapter.call_sites,
            "{}: probe call sites moved",
            adapter.name
        );
        total_sites += calls;
    }
    assert_eq!(total_sites, 14, "the adapters' probe call sites moved");
}
