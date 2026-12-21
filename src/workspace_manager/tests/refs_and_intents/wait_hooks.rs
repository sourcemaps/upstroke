#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_a_swaps_publishability_recheck_waits_through_the_calls_hooks() {
    let fixture = Fixture::created("cas1-recheck-waits");
    let _deadline = super::RegistryDeadline::hold(
        fixture.manager.common_git_dir(),
        PRODUCTION_REGISTRY_DEADLINE,
    );
    let (name, admin) = an_integration_ref_beside_a_torn_registration(&fixture);
    let mut hooks = WaitsOutATear::mending(admin);
    let slept = super::fixture::slept_pauses();

    fixture
        .manager
        .compare_and_swap_ref(
            &mut hooks,
            RefSite::CompareAndSwapIntegration,
            name,
            &fixture.head,
            &fixture.seed,
        )
        .expect("the re-check passes once a wait made through the call's hooks mended the tear");

    assert!(
        hooks.pauses >= 1,
        "the re-check met the tear and waited through the call's hooks"
    );
    assert_eq!(
        super::fixture::slept_pauses(),
        slept,
        "no wait of the re-check slept on the calling thread"
    );
    assert_eq!(
        fixture.manager.direct_ref_target(name).expect("read"),
        Some(fixture.seed.clone()),
        "and the swap moved the ref"
    );
}

pub(super) fn run_a_wait_that_ends_a_swaps_publishability_recheck_moves_no_ref() {
    const ENDS: &str = "the command ended while the re-check waited";
    let fixture = Fixture::created("cas1-recheck-ends");
    let _deadline = super::RegistryDeadline::hold(
        fixture.manager.common_git_dir(),
        PRODUCTION_REGISTRY_DEADLINE,
    );
    let (name, admin) = an_integration_ref_beside_a_torn_registration(&fixture);
    let mut hooks = WaitsOutATear {
        ends: Some(ENDS),
        ..WaitsOutATear::mending(admin)
    };

    let error = fixture
        .manager
        .compare_and_swap_ref(
            &mut hooks,
            RefSite::CompareAndSwapIntegration,
            name,
            &fixture.head,
            &fixture.seed,
        )
        .expect_err("a wait that ends the access ends the swap");

    assert!(
        matches!(&error, UpstrokeError::Refused { message } if message == ENDS),
        "the swap ends with the wait's own error: {error:?}"
    );
    assert_eq!(hooks.pauses, 1, "the access stopped at its first wait");
    assert!(
        hooks.phases.is_empty(),
        "the swap's funnel never opened: {:?}",
        hooks.phases
    );
    assert_eq!(
        fixture.manager.direct_ref_target(name).expect("read"),
        Some(fixture.head.clone()),
        "and the ref is where it was"
    );
}

pub(super) fn run_no_function_that_takes_hooks_reaches_a_registry_wait_that_sleeps_by_default() {
    let sources = this_modules_sources();
    let files: BTreeSet<&Path> = sources.iter().map(|(file, _)| file.as_path()).collect();
    assert!(
        files.contains(Path::new("workspace_manager.rs")),
        "the census reads the parent: {files:?}"
    );
    for child in ["hooks", "worktree", "snapshot_ref", "object", "residue"] {
        assert!(
            files.contains(child_module_path(child).as_path()),
            "the census reads the declared child `{child}`: {files:?}"
        );
    }
    assert!(
        !files.contains(child_module_path("tests").as_path())
            && !files.contains(child_module_path("fixture").as_path()),
        "a test-only child is not production code: {files:?}"
    );
    let texts: Vec<&str> = sources.iter().map(|(_, text)| text.as_str()).collect();
    let census = hooks_routing_census(&texts);
    assert!(
        census.read > 200,
        "the census read this module's functions rather than nothing: {}",
        census.read
    );
    for hookless in [
        "revalidate",
        "worktree_records",
        "assert_publishable",
        "proposal_state",
        "changed_paths",
        "commit_parent",
        "commit_tree_sha",
        "quiescence",
    ] {
        assert!(
            census.sleeping.contains(hookless),
            "the census reads `{hookless}`, a hook-less entry point it exists to keep out of \
             every call that takes hooks, as reaching a sleeping wait: {:?}",
            census.sleeping
        );
    }
    for hooked in [
        "compare_and_swap_ref",
        "write_intent",
        "add_worktree",
        "remove_worktree",
        "assert_publishable_pausing",
        "funnel_lending",
    ] {
        assert!(
            census.hooked.contains(hooked),
            "the census reads `{hooked}` as taking hooks"
        );
    }
    assert!(
        census.violations.is_empty(),
        "these functions take hooks and reach a registry wait that sleeps by default, so on the \
         topology coordinator that wait sleeps on its thread: {:?}",
        census.violations
    );
}

pub(super) fn run_the_hooks_routing_census_reports_a_swap_that_drops_its_hooks() {
    let sources = this_modules_sources();
    let routed = "        self.assert_publishable_pausing(hooks, refname)?;\n        \
                  refuse_new(refname, new)?;\n";
    let texts: Vec<String> = sources
        .iter()
        .map(|(file, text)| {
            if file == Path::new("workspace_manager/refs.rs") {
                assert_eq!(
                    text.matches(routed).count(),
                    1,
                    "the swap's routed re-check is spelt once in the live source"
                );
                text.replacen(
                    routed,
                    "        self.assert_publishable(refname)?;\n        refuse_new(refname, new)?;\n",
                    1,
                )
            } else {
                text.clone()
            }
        })
        .collect();
    let dropped: Vec<&str> = texts.iter().map(String::as_str).collect();
    assert_eq!(
        hooks_routing_census(&dropped).violations,
        BTreeSet::from(["compare_and_swap_ref".to_owned()]),
        "the swap that asks the hook-less check is reported, and nothing else"
    );

    let through_a_helper = "impl M {\n    fn checked(&self) -> R {\n        self.revalidate()\n    }\n    pub fn primitive(&self, hooks: &mut dyn EffectHooks) -> R {\n        self.checked()?;\n        funnel(hooks, S, || Ok(()))\n    }\n    pub fn revalidate(&self) -> R {\n        self.revalidate_with(&mut sleep_for)\n    }\n}\n";
    assert_eq!(
        hooks_routing_census(&[through_a_helper]).violations,
        BTreeSet::from(["primitive".to_owned()]),
        "a hook-less wait reached through a helper is reported at the function that took hooks"
    );
    let handed_none = "fn primitive(&self, hooks: &mut dyn EffectHooks) -> R {\n    self.revalidate_pausing(&mut NoHooks)?;\n    funnel(hooks, S, || Ok(()))\n}\n";
    assert_eq!(
        hooks_routing_census(&[handed_none]).violations,
        BTreeSet::from(["primitive".to_owned()]),
        "a pausing twin handed no hooks is reported"
    );
    let the_seam = "fn registry_pause(&mut self, pause: Duration) -> R {\n    super::sleep_for(pause)\n}\nfn primitive(&self, hooks: &mut dyn EffectHooks) -> R {\n    self.revalidate_with(&mut |pause| hooks.registry_pause(pause))\n}\n";
    assert!(
        hooks_routing_census(&[the_seam]).violations.is_empty(),
        "a wait asked of the caller's hooks is the routing itself, whatever their default does"
    );

    for (what, prose) in [
        ("a block comment", format!("/*\n{handed_none}*/\n")),
        (
            "a raw string literal",
            format!("const S: &str = r\"{handed_none}\";\n"),
        ),
    ] {
        let census = hooks_routing_census(&[prose.as_str()]);
        assert!(
            census.violations.is_empty() && census.read == 0,
            "{what} is prose, not a function of this module: {:?}",
            census.violations
        );
    }
}
