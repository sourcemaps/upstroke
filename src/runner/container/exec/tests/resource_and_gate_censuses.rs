#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]
use super::super::*;
use super::helpers::GATED_RUNS;
use crate::runner::container::DOCKER_GATED_TESTS;
use std::collections::BTreeSet;

fn container_subtree_production_regions() -> (Vec<(String, String)>, BTreeSet<String>) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("runner");
    let funnel = std::fs::read_to_string(dir.join("container.rs")).expect("the funnel");
    let declarations = crate::effects::blank_comments(&crate::effects::production_region(&funnel));
    let mut regions = vec![("container.rs".to_owned(), declarations.clone())];
    let mut excluded = BTreeSet::new();
    let mut names: Vec<String> = std::fs::read_dir(dir.join("container"))
        .expect("the container subtree")
        .map(|entry| entry.expect("an entry").file_name())
        .filter_map(|name| {
            let name = name.to_string_lossy().into_owned();
            name.ends_with(".rs").then_some(name)
        })
        .collect();
    names.sort();
    for name in names {
        let stem = name.trim_end_matches(".rs");
        if !declarations.contains(&format!("mod {stem};")) {
            excluded.insert(name);
            continue;
        }
        let source = std::fs::read_to_string(dir.join("container").join(&name)).expect("a module");
        regions.push((
            name,
            crate::effects::blank_comments(&crate::effects::production_region(&source)),
        ));
    }
    (regions, excluded)
}

pub(super) fn every_physical_resource_of_a_container_invocation_maps_to_exactly_one_row() {
    const RESOURCES: &[(&str, &str, &str, &str)] = &[
        (
            "the running container and its labels",
            "R26",
            "released",
            "Container.Stop + Container.Remove",
        ),
        (
            "the published `<name>.intent` record",
            "R26",
            "released",
            "Container.RemoveIntent",
        ),
        (
            "the staged `<name>.intent.tmp` half",
            "R26",
            "released",
            "Container.RemoveIntent, reached by the census's staged sweep",
        ),
        (
            "the anonymous volume an image's VOLUME declaration creates",
            "R26",
            "released",
            "Container.Remove, which issues `rm --force --volumes`",
        ),
        (
            "the disposable Git view directory",
            "R19",
            "pruned",
            "Container.UnmountGitView",
        ),
        (
            "the per-agent credential volume",
            "R20",
            "persistent_output",
            "nothing: never created or pruned by a run",
        ),
    ];

    let rows: BTreeSet<&str> = RESOURCES.iter().map(|(_, row, ..)| *row).collect();
    assert_eq!(
        rows,
        BTreeSet::from(["R19", "R20", "R26"]),
        "a container invocation's resources map outside the three rows this slice owns"
    );
    let names: BTreeSet<&str> = RESOURCES.iter().map(|(name, ..)| *name).collect();
    assert_eq!(
        names.len(),
        RESOURCES.len(),
        "two rows name the same resource, so the inventory overlaps"
    );

    let mut by_row: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (_, row, class, _) in RESOURCES {
        by_row.entry(row).or_default().insert(class);
    }
    for (row, classes) in &by_row {
        assert_eq!(
            classes.len(),
            1,
            "`{row}` holds resources of {classes:?}, so it is not one accounting class"
        );
    }
    assert_eq!(by_row["R19"], BTreeSet::from(["pruned"]));
    assert_eq!(by_row["R20"], BTreeSet::from(["persistent_output"]));
    assert_eq!(by_row["R26"], BTreeSet::from(["released"]));
    for (_, _, class, _) in RESOURCES {
        assert!(
            [
                "released",
                "consumed",
                "persistent_output",
                "pruned",
                "resumably_open"
            ]
            .contains(class),
            "`{class}` is not one of the five accounting classes"
        );
    }

    let undisposed: Vec<&str> = RESOURCES
        .iter()
        .filter(|(_, _, _, by)| by.starts_with("nothing"))
        .map(|(name, ..)| *name)
        .collect();
    assert_eq!(
        undisposed,
        vec!["the per-agent credential volume"],
        "a resource other than R20 has nothing that releases it, or R20 acquired one"
    );

    let site_names: BTreeSet<&str> = ContainerSite::ALL.iter().map(|site| site.name()).collect();
    let mut named = 0_usize;
    for (resource, _, _, by) in RESOURCES {
        for word in by.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.')) {
            let Some(site) = word.strip_prefix("Container.") else {
                continue;
            };
            assert!(
                site_names.contains(site),
                "`{resource}` is disposed of at `Container.{site}`, which is not one of the \
                 frozen eight sites"
            );
            named += 1;
        }
    }
    assert!(named >= 4, "the disposers name no sites at all");
}

pub(super) fn the_container_subtree_can_only_inspect_a_volume() {
    let (regions, excluded) = container_subtree_production_regions();

    let files: BTreeSet<&str> = regions.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        files,
        [
            "container.rs",
            "census.rs",
            "client.rs",
            "codec.rs",
            "diagnostics.rs",
            "env.rs",
            "exec.rs",
            "hooks.rs",
            "intent.rs",
            "intent_store.rs",
            "lifecycle.rs",
            "ops.rs",
            "resolve.rs",
            "runtime.rs",
            "view.rs",
        ]
        .into_iter()
        .collect::<BTreeSet<_>>(),
        "the domain of the R20 vocabulary census moved. Every production module of the \
         container subtree must be in it: `PR6-ACCT-002` measured this census reading \
         `container.rs` alone and reporting on seven files, because the sources were \
         concatenated and cut at the FIRST `#[cfg(test)]`"
    );
    assert_eq!(
        excluded,
        ["fake.rs", "tests.rs"]
            .into_iter()
            .map(str::to_owned)
            .collect::<BTreeSet<_>>(),
        "a file of this subtree is neither declared above `container.rs`'s `#[cfg(test)]` cut \
         (production, in the domain) nor below it (test-only, excluded), so nothing decides \
         which it is"
    );
    for (name, production) in &regions {
        assert!(
            production.len() > 2_000,
            "`{name}`'s production region is {} bytes, so the census below is measuring \
             almost nothing of it — this is `PR5-R1-CFG-TEST-SHRINKS-THE-DOMAIN`",
            production.len()
        );
    }
    let joined: String = regions
        .iter()
        .map(|(_, production)| production.as_str())
        .collect::<Vec<_>>()
        .join("\n");

    assert_eq!(
        joined.matches("\"volume\",").count(),
        1,
        "the `docker volume` census is measuring nothing"
    );
    assert!(joined.contains("\"inspect\""));
    for mutating in ["\"create\", ", "volume rm", "volume prune", "\"prune\""] {
        assert_eq!(
            joined.matches(mutating).count(),
            0,
            "the container subtree names `{mutating}`, so a run could create or prune a volume"
        );
    }

    let funnel = &regions
        .iter()
        .find(|(name, _)| name == "ops.rs")
        .expect("the container-ops funnel")
        .1;
    assert!(
        funnel.contains("fn expect_mounted_volumes_present"),
        "the create-time volume guard is gone, so `docker create` can create an R20 volume \
         without this subtree naming `volume create` at all"
    );
    assert_eq!(
        funnel.matches("expect_mounted_volumes_present").count(),
        2,
        "the guard must be defined and called exactly once"
    );

    let seam = &regions
        .iter()
        .find(|(name, _)| name == "runtime.rs")
        .expect("the seam")
        .1;
    assert_eq!(seam.matches("fn volume").count(), 1, "one volume method");
    assert!(seam.contains("fn volume_present(&self, name: &str) -> Result<bool, RuntimeError>"));
}

pub(super) fn real_docker_a_container_descendant_test_is_gated_to_linux() {
    const GUARDED: &str = "real_docker_a_container_contains_a_daemonised_descendant";
    let source = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("runner")
            .join("container")
            .join("exec")
            .join("tests.rs"),
    )
    .expect("read this module");
    let attributes = attributes_of_test(&source, GUARDED);
    assert!(
        attributes.contains(&"#[cfg(target_os = \"linux\")]"),
        "`{GUARDED}` finds its container's processes through the host's own `/proc`, which a \
         Docker Desktop or Lima host on macOS does not have, so anywhere but Linux it fails \
         after its invocation instead of observing anything; its attributes are \
         {attributes:?} (`PR366-MACOS-PROC-SAMPLER`)"
    );
}

/// The attribute lines directly above `fn {name}() {` in `source`, nearest
/// first, each with its trailing whitespace removed so that a CRLF checkout
/// (the Windows guest's) reads the same as an LF one: `str::lines` keeps the
/// `\r` of the last line, because `source[..at]` ends before its `\n`.
///
/// The signature and the attribute lines are found in `source` with its
/// comments and literals blanked (`PR366-CFG-SCAN-LITERAL-SPOOF`), so a
/// Linux-gated copy of the signature in a block comment or a raw string above
/// the function cannot stand in for it. The blanker keeps every byte where it
/// was and every `\n`, so each line it yields is read back from `source` at
/// the same offsets: the blanked one spells `"linux"` as spaces.
fn attributes_of_test<'a>(source: &'a str, name: &str) -> Vec<&'a str> {
    let blanked = crate::effects::blank_comments_and_strings(source);
    let signature = format!("\nfn {name}() {{");
    let at = blanked
        .find(&signature)
        .unwrap_or_else(|| panic!("`{name}` is not a test here"));
    blanked[..at]
        .lines()
        .rev()
        .zip(source[..at].lines().rev())
        .take_while(|(code, _)| code.trim_end().starts_with("#["))
        .map(|(_, line)| line.trim_end())
        .collect()
}

pub(super) fn real_docker_a_container_descendant_gate_reads_lf_and_crlf_alike() {
    let lf = "}\n\n#[test]\n#[cfg(target_os = \"linux\")]\nfn guarded() {\n}\n";
    let crlf = lf.replace('\n', "\r\n");
    assert!(crlf.contains("\r\n#[cfg"), "the CRLF fragment is not CRLF");
    for source in [lf, crlf.as_str()] {
        assert_eq!(
            attributes_of_test(source, "guarded"),
            ["#[cfg(target_os = \"linux\")]", "#[test]"],
            "the attributes of {source:?}"
        );
    }
}

pub(super) fn real_docker_a_container_descendant_gate_reads_past_a_decoy_in_a_comment_or_a_raw_string()
 {
    let decoy = "#[test]\n#[cfg(target_os = \"linux\")]\nfn guarded() {\n}\n";
    let real = "\n#[test]\n#[cfg(unix)]\nfn guarded() {\n}\n";
    let in_a_comment = format!("/*\n{decoy}*/\n{real}");
    let in_a_raw_string = format!("const EXAMPLE: &str = r#\"\n{decoy}\"#;\n{real}");
    for lf in [in_a_comment, in_a_raw_string] {
        let crlf = lf.replace('\n', "\r\n");
        for source in [lf.as_str(), crlf.as_str()] {
            let first = source
                .find("\nfn guarded() {")
                .expect("the fixture spells the signature");
            assert!(
                source[..first]
                    .trim_end()
                    .ends_with("#[cfg(target_os = \"linux\")]"),
                "the first spelling of the signature in {source:?} is not the decoy's, so a scan \
                 of the raw text would not be fooled by it"
            );
            assert_eq!(
                attributes_of_test(source, "guarded"),
                ["#[cfg(unix)]", "#[test]"],
                "the attributes of {source:?}"
            );
        }
    }
}

pub(super) fn every_gated_test_of_this_lane_is_counted() {
    const MINE: &[&str] = &[
        "real_docker_runs_from_the_recorded_image_id_and_composes_over_the_image_environment",
        "real_docker_refuses_a_reviewer_write_to_its_read_only_mount",
        "real_docker_confines_a_gate_to_its_mount",
        "real_docker_a_git_dependent_gate_sees_only_the_role_view",
        "real_docker_adapter_parsing_matches_the_host_table",
        "real_docker_a_gate_write_outside_every_declared_mount_fails",
        "real_docker_the_daemon_holds_exactly_the_specs_mounts_and_a_read_only_root",
        "real_docker_a_worktree_binary_cannot_shadow_the_certified_cli",
        "real_docker_withholds_an_image_credential_variable_from_a_role_that_takes_none",
        "real_docker_a_container_contains_a_daemonised_descendant",
        "real_docker_a_containerized_agent_reads_its_own_settings_and_cannot_write_them",
        "real_docker_a_container_runs_as_the_coordinators_user_and_leaves_what_it_can_reclaim",
        "real_docker_a_containerized_program_reads_its_exact_stdin_then_eof",
        "real_docker_a_read_only_configured_mount_is_readable_and_not_writable",
        "real_docker_a_read_write_configured_mount_is_writable_as_the_coordinators_user",
        "real_docker_a_resume_with_changed_mount_config_keeps_the_recorded_mounts",
        "real_docker_a_container_slow_to_start_still_reaches_its_timeout",
    ];
    assert_eq!(MINE.len(), 17);
    assert_eq!(GATED_RUNS.len(), MINE.len(), "one run id per gated test");
    let ids: BTreeSet<&str> = GATED_RUNS.iter().map(|(_, run)| *run).collect();
    assert_eq!(
        ids.len(),
        GATED_RUNS.len(),
        "two gated tests share a run id, so they would fight over a container name"
    );
    let source = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("runner")
            .join("container")
            .join("exec")
            .join("tests.rs"),
    )
    .expect("read this module");
    for name in MINE {
        assert!(
            DOCKER_GATED_TESTS.contains(name),
            "`{name}` is gated and nothing counts it"
        );
        assert!(
            source.contains(&format!("fn {name}(")),
            "`{name}` is counted and is not a test here"
        );
    }
}
