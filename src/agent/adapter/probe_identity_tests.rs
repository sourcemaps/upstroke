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
    let blanked = crate::effects::blank_comments(source);
    let mut kept: Vec<String> = Vec::new();
    let mut skipping_to: Option<String> = None;
    let lines: Vec<&str> = blanked.lines().collect();
    for (index, line) in lines.iter().enumerate() {
        if let Some(closing) = &skipping_to {
            if line.trim_end() == closing.as_str() {
                skipping_to = None;
            }
            continue;
        }
        let trimmed_start = line.trim_start();
        let trimmed = trimmed_start.trim_end();
        let indent = line
            .strip_suffix(trimmed_start)
            .expect("trimmed_start is a suffix of line");
        if trimmed.starts_with("mod probe_ordinal {")
            || (trimmed == "#[cfg(test)]"
                && lines.get(index + 1).is_some_and(|next| {
                    let next_code = next.trim();
                    next_code.starts_with("mod ") && next_code.ends_with('{')
                }))
        {
            skipping_to = Some(format!("{indent}}}"));
            continue;
        }
        if trimmed.contains("probe_ordinal::") {
            kept.push(trimmed.to_owned());
        }
    }
    kept
}

#[test]
fn every_probe_call_site_passes_its_own_ordinal_constant() {
    fn walk_rs(dir: &std::path::Path, into: &mut Vec<std::path::PathBuf>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .expect("read src")
            .map(|entry| entry.expect("entry").path())
            .collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                walk_rs(&path, into);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                into.push(path);
            }
        }
    }

    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let src_dir = root.join("src");
    let mut all_files = Vec::new();
    walk_rs(&src_dir, &mut all_files);
    let test_modules =
        crate::effects::census_domain::whole_file_test_modules(&src_dir, &all_files, 13);

    struct Adapter {
        name: &'static str,
        stem: &'static str,
        declared: &'static [&'static str],
        block_parts: &'static [&'static str],
        call_sites: usize,
        min_files: usize,
    }
    let adapters = [
        Adapter {
            name: "claude-code",
            stem: "claude",
            declared: &["VERSION", "HELP", "AUTH_STATUS"],
            block_parts: &[],
            call_sites: 3,
            min_files: 1,
        },
        Adapter {
            name: "copilot",
            stem: "copilot",
            declared: &["VERSION", "HELP"],
            block_parts: &[],
            call_sites: 2,
            min_files: 1,
        },
        Adapter {
            name: "codex",
            stem: "codex",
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
            min_files: 1,
        },
        Adapter {
            name: "antigravity",
            stem: "antigravity",
            declared: &["VERSION", "HELP"],
            block_parts: &[],
            call_sites: 2,
            min_files: 3,
        },
    ];

    let mut total_sites = 0_usize;
    for adapter in adapters {
        let module_sources: Vec<(String, String)> = all_files
            .iter()
            .filter(|path| !test_modules.contains(*path))
            .filter_map(|path| {
                let rel = path
                    .strip_prefix(&root)
                    .expect("under repo root")
                    .to_string_lossy()
                    .replace('\\', "/");
                if rel == format!("src/agent/{}.rs", adapter.stem)
                    || rel.starts_with(&format!("src/agent/{}/", adapter.stem))
                {
                    let source = std::fs::read_to_string(path).expect("read adapter source");
                    Some((rel, source))
                } else {
                    None
                }
            })
            .collect();
        assert!(
            module_sources.len() >= adapter.min_files,
            "{}: expected at least {} production source file(s), found {:?}",
            adapter.name,
            adapter.min_files,
            module_sources.iter().map(|(p, _)| p).collect::<Vec<_>>()
        );

        let sites: Vec<String> = module_sources
            .iter()
            .flat_map(|(_, source)| use_sites(source))
            .collect();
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

        let calls: usize = module_sources
            .iter()
            .map(|(_, source)| {
                crate::effects::production_code(source)
                    .matches("probe_request(")
                    .count()
            })
            .sum();
        assert_eq!(
            calls, adapter.call_sites,
            "{}: probe call sites moved",
            adapter.name
        );
        total_sites += calls;
    }
    assert_eq!(total_sites, 14, "the adapters' probe call sites moved");
}

#[test]
fn use_sites_counts_trailing_ordinals_after_out_of_line_tests_module() {
    let source = include_str!("../antigravity.rs");
    let base_hits = use_sites(source);
    assert_eq!(base_hits.len(), 2, "antigravity has two base probe sites");

    let with_trailing = format!("{source}\nconst _: u32 = probe_ordinal::VERSION;\n");
    let trailing_hits = use_sites(&with_trailing);
    assert_eq!(
        trailing_hits.len(),
        base_hits.len() + 1,
        "trailing `probe_ordinal::` reference after `#[cfg(test)] mod tests;` must be counted"
    );
    assert!(
        trailing_hits
            .iter()
            .any(|site| site == "const _: u32 = probe_ordinal::VERSION;"),
        "trailing reference missing from `use_sites`: {trailing_hits:?}"
    );

    let normalized = source.replace("\r\n", "\n");
    let with_line_comment = normalized.replacen(
        "mod tests;",
        "mod tests; // Covers probe_ordinal::VERSION.",
        1,
    );
    assert_ne!(
        with_line_comment, normalized,
        "antigravity.rs must declare `mod tests;`"
    );
    assert_eq!(
        use_sites(&with_line_comment).len(),
        base_hits.len(),
        "a line comment on `mod tests;` naming an ordinal must not count as a production site"
    );

    let with_block_comment_and_fn = normalized.replacen(
        "mod tests;",
        "mod tests; /* note {\n*/\nfn trailing() {\n    let _ = probe_ordinal::VERSION;\n}",
        1,
    );
    assert_eq!(
        use_sites(&with_block_comment_and_fn).len(),
        base_hits.len() + 1,
        "a multiline block comment ending in `{{` on `mod tests;` must not put `use_sites` into \
         skip mode for a subsequent function"
    );

    let bare_out_of_line = "#[cfg(test)]\nmod tests;\nconst _: u32 = probe_ordinal::VERSION;\n";
    assert_eq!(
        use_sites(bare_out_of_line),
        vec!["const _: u32 = probe_ordinal::VERSION;".to_owned()],
        "semicolon-terminated `mod tests;` must not put `use_sites` into skip mode"
    );

    let inline_module = "#[cfg(test)]\nmod tests {\n    const _: u32 = probe_ordinal::VERSION;\n}\nconst _: u32 = probe_ordinal::HELP;\n";
    assert_eq!(
        use_sites(inline_module),
        vec!["const _: u32 = probe_ordinal::HELP;".to_owned()],
        "brace-delimited inline `#[cfg(test)] mod tests` must still be skipped while trailing code is scanned"
    );
}
