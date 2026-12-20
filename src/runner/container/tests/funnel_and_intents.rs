#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn windows_orphan_window_documented() {
    let window = super::super::orphan_window();
    if cfg!(windows) {
        assert_eq!(window, OrphanWindow::UntilNextWriteCommandStart);
        assert!(!window.closed_by_a_reaper());
    } else {
        assert_eq!(window, OrphanWindow::ClosedByTheUnixReaper);
        assert!(window.closed_by_a_reaper());
    }

    let answers: BTreeSet<OrphanWindow> = OrphanWindow::ALL.iter().copied().collect();
    assert_eq!(answers.len(), 2);
    assert_eq!(
        OrphanWindow::ALL
            .iter()
            .filter(|w| w.closed_by_a_reaper())
            .count(),
        1,
        "exactly one platform has a reaper; `os_matrix` says Windows has none"
    );

    let raw = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/runner/container.rs"),
    )
    .expect("src/runner/container.rs");
    let region = {
        let start = raw
            .find("/// Who closes the window between a coordinator's death")
            .expect("OrphanWindow's rustdoc in src/runner/container.rs");
        let end = raw
            .find("impl OrphanWindow {")
            .expect("`impl OrphanWindow {` in src/runner/container.rs");
        assert!(start < end);
        &raw[start..end]
    };
    let source: String = region
        .replace("//!", " ")
        .replace("///", " ")
        .replace(['>', '*', '`'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for phrase in [
        "orphan window",
        "next write-command start",
        "no reaper",
        "a portable watchdog is deferred",
    ] {
        assert!(
            source.contains(phrase),
            "the orphan window's documentation no longer says `{phrase}`"
        );
    }

    const UNIX: &str = "cfg(unix)";
    const WINDOWS: &str = "Windows";
    let mut markers: Vec<(usize, bool)> = source
        .match_indices(UNIX)
        .map(|(at, _)| (at, true))
        .chain(source.match_indices(WINDOWS).map(|(at, _)| (at, false)))
        .collect();
    markers.sort_unstable();
    assert!(
        markers.len() >= 2,
        "the documentation names fewer than two platforms: {source}"
    );
    let mut said: BTreeMap<bool, String> = BTreeMap::new();
    for (index, (at, is_unix)) in markers.iter().enumerate() {
        let end = markers
            .get(index + 1)
            .map_or(source.len(), |(next, _)| *next);
        said.entry(*is_unix)
            .or_default()
            .push_str(&source[*at..end]);
    }
    let unix_said = said.get(&true).map(String::as_str).unwrap_or_default();
    let windows_said = said.get(&false).map(String::as_str).unwrap_or_default();
    assert!(
        !unix_said.is_empty() && !windows_said.is_empty(),
        "both platforms must be named: {source}"
    );

    let unix_has_a_reaper = unix_said.contains("cleanup reaper");
    let windows_has_a_reaper = windows_said.contains("cleanup reaper");
    assert!(
        unix_has_a_reaper != windows_has_a_reaper,
        "exactly one platform has a reaper; `os_matrix` says Windows has none. \
         unix: `{unix_said}` / windows: `{windows_said}`"
    );

    assert_eq!(
        if cfg!(windows) {
            windows_has_a_reaper
        } else {
            unix_has_a_reaper
        },
        window.closed_by_a_reaper(),
        "the documentation and `orphan_window()`'s own `cfg` disagree about this platform. \
         unix: `{unix_said}` / windows: `{windows_said}`"
    );
    assert!(!unix_said.contains("no reaper"), "{unix_said}");
    assert!(
        windows_said.contains("next write-command start"),
        "{windows_said}"
    );

    let unarmable = crate::runner::container::census::ReaperContainerScope::new(
        "upstroke-definitely-not-a-real-docker",
        Path::new("/srv/upstroke-orphan-window/private"),
        "01KZTAAAAAAAAAAAAAAAAAAAAA",
    )
    .expect("a well-formed scope");
    assert_eq!(
        crate::agent::proc::set_container_reclaim_scope(Some(&unarmable)).is_err(),
        window.closed_by_a_reaper(),
        "a platform with a reaper checks the program that reaper would exec; a platform \
         without one has nothing to arm and must accept the call as the no-op it is"
    );
}

pub(super) fn assert_funnel_site_guards() {
    let mut accepted = 0;
    let mut refused = 0;
    for (index, own_site) in ContainerSite::ALL.iter().copied().enumerate() {
        let tree = scratch(&format!("site-guard-{index}"));
        let root = tree.path();
        // A shared trace catches effects from the runtime, view or hooks on a refused call.
        let trace = ContainerTrace::recording();
        let runtime = FakeRuntime::new(trace.clone());
        runtime.add_image(IMAGE_ID, Some(MANIFEST_DIGEST));
        let view = DisposableDirView::new(trace.clone());
        let ordinal = u32::try_from(index).expect("eight sites");
        let invocation =
            InvocationId::probe(ProbeTarget::Shell, ordinal).expect("a probe identity");
        let name = name_for(RUN_A, INCARNATION_1, &invocation);
        let record = intent_for(RUN_A, INCARNATION_1, &invocation);
        let spec = spec_for(&name, &record, root, IMAGE_ID);
        let (view_path, intent_path, proof) =
            super::prepare_funnel_site(own_site, &tree, &runtime, &name, &record);
        let request = GitViewRequest {
            // Keep the expected path independent of the owned request for the checks below.
            path: view_path.clone(),
            workspace: PathBuf::from("/srv/work/task"),
            head: None,
        };

        let drive = |site: ContainerSite, hooks: &mut RecordingHooks| match own_site {
            ContainerSite::WriteIntent => {
                write_intent(hooks, site, root, &name, &record).map(|_| ())
            }
            ContainerSite::Create => {
                let proof = proof.as_ref().expect("the Create cell mints one");
                create_container(
                    hooks,
                    site,
                    &runtime,
                    proof,
                    CoveredCreate::without_a_reaper(&spec),
                )
                .map(|_| ())
            }
            ContainerSite::Start => {
                let proof = proof.as_ref().expect("the Start cell mints one");
                start_container(
                    hooks,
                    site,
                    &runtime,
                    proof,
                    CoveredStart::without_a_reaper(name.as_str()),
                )
                .map_err(|failure| failure.error)
            }

            ContainerSite::MountGitView => mount_git_view(hooks, site, &view, &request).map(|_| ()),
            ContainerSite::Stop => {
                stop_container(hooks, site, &runtime, &name, StopMode::Graceful).map(|_| ())
            }
            ContainerSite::Remove => remove_container(hooks, site, &runtime, &name).map(|_| ()),

            ContainerSite::UnmountGitView => unmount_git_view(hooks, site, &view, &view_path),
            ContainerSite::RemoveIntent => remove_intent(hooks, site, root, &name),
        };

        for wrong in ContainerSite::ALL.iter().copied() {
            if wrong == own_site {
                continue;
            }
            trace.clear();
            let mut hooks = RecordingHooks::new(trace.clone());
            let Err(error) = drive(wrong, &mut hooks) else {
                panic!(
                    "{} accepted `Container.{}`, which names another operation",
                    own_site.name(),
                    wrong.name()
                );
            };
            assert!(
                matches!(error, UpstrokeError::Refused { .. }),
                "{}/{}: {error}",
                own_site.name(),
                wrong.name()
            );
            assert_eq!(
                trace.rendered(),
                Vec::<String>::new(),
                "{} under `Container.{}` refused and something still happened",
                own_site.name(),
                wrong.name()
            );
            let held = runtime.container(name.as_str());
            match own_site {
                ContainerSite::WriteIntent => assert!(!intent_path.exists()),
                ContainerSite::Create => {
                    assert_eq!(runtime.container_names(), Vec::<String>::new())
                }
                ContainerSite::Start => {
                    assert_eq!(held.map(|c| c.state), Some(Liveness::Exited));
                }
                ContainerSite::MountGitView => assert!(!view_path.exists()),
                ContainerSite::Stop => {
                    assert_eq!(held.map(|c| c.state), Some(Liveness::Running));
                }
                ContainerSite::Remove => assert!(held.is_some()),
                ContainerSite::UnmountGitView => assert!(view_path.exists()),
                ContainerSite::RemoveIntent => assert!(intent_path.exists()),
            }
            refused += 1;
        }

        trace.clear();
        let mut hooks = RecordingHooks::new(trace.clone());
        drive(own_site, &mut hooks).expect("the site that names the operation is accepted");
        assert!(
            !trace.rendered().is_empty(),
            "{}: the accepted call recorded nothing, so the refusals above are vacuous",
            own_site.name()
        );
        let held = runtime.container(name.as_str());
        match own_site {
            ContainerSite::WriteIntent => assert!(intent_path.exists()),
            ContainerSite::Create => assert!(held.is_some()),
            ContainerSite::Start => assert_eq!(held.map(|c| c.state), Some(Liveness::Running)),
            ContainerSite::MountGitView => assert!(view_path.is_dir()),
            ContainerSite::Stop => assert_eq!(held.map(|c| c.state), Some(Liveness::Exited)),
            ContainerSite::Remove => assert!(held.is_none()),
            ContainerSite::UnmountGitView => assert!(!view_path.exists()),
            ContainerSite::RemoveIntent => assert!(!intent_path.exists()),
        }
        accepted += 1;
    }
    assert_eq!(
        (accepted, refused),
        (8, 56),
        "eight APIs, each accepting its own site and refusing the other seven"
    );
}

#[test]
fn every_container_site_is_taken_by_value_by_a_funnel_that_hooks_both_phases() {
    let fixture = Fixture::new("all-sites", RUN_A, INCARNATION_1, &shell_probe());
    let mut hooks = fixture.hooks();
    let name = fixture.plan.name.clone();

    let written = write_intent(
        &mut hooks,
        ContainerSite::WriteIntent,
        &fixture.root,
        &name,
        &fixture.plan.intent,
    )
    .expect("intent");
    create_container(
        &mut hooks,
        ContainerSite::Create,
        &fixture.runtime,
        &written,
        CoveredCreate::without_a_reaper(&fixture.plan.spec),
    )
    .expect("created");
    let view_path = mount_git_view(
        &mut hooks,
        ContainerSite::MountGitView,
        &fixture.view,
        &fixture.plan.view,
    )
    .expect("view");
    start_container(
        &mut hooks,
        ContainerSite::Start,
        &fixture.runtime,
        &written,
        CoveredStart::without_a_reaper(&fixture.plan.spec.name),
    )
    .expect("started");
    stop_container(
        &mut hooks,
        ContainerSite::Stop,
        &fixture.runtime,
        &name,
        StopMode::Graceful,
    )
    .expect("stopped");
    remove_container(&mut hooks, ContainerSite::Remove, &fixture.runtime, &name).expect("removed");
    unmount_git_view(
        &mut hooks,
        ContainerSite::UnmountGitView,
        &fixture.view,
        &view_path,
    )
    .expect("unmounted");
    remove_intent(
        &mut hooks,
        ContainerSite::RemoveIntent,
        &fixture.root,
        &name,
    )
    .expect("intent removed");

    let sites = fixture.trace.sites();
    let expected: Vec<(ContainerSite, TracePhase)> = [
        ContainerSite::WriteIntent,
        ContainerSite::Create,
        ContainerSite::MountGitView,
        ContainerSite::Start,
        ContainerSite::Stop,
        ContainerSite::Remove,
        ContainerSite::UnmountGitView,
        ContainerSite::RemoveIntent,
    ]
    .into_iter()
    .flat_map(|site| [(site, TracePhase::Before), (site, TracePhase::After)])
    .collect();
    assert_eq!(sites, expected);
    let covered: BTreeSet<&str> = sites.iter().map(|(site, _)| site.name()).collect();
    assert_eq!(
        covered.len(),
        ContainerSite::ALL.len(),
        "a site with no funnel is the `PR5D-PROCESS-FUNNEL-TAKES-NO-SITE` shape; \
         the Container group must not become the third"
    );
}
#[test]
fn a_hook_armed_at_a_phase_fails_the_funnel_at_that_phase() {
    let fixture = Fixture::new("hook-arm", RUN_A, INCARNATION_1, &shell_probe());
    let name = fixture.plan.name.clone();

    let mut hooks = fixture.hooks();
    hooks.fail_at(
        EffectSiteId::Container(ContainerSite::WriteIntent),
        crate::topology::effects::HookPhase::Before,
    );
    write_intent(
        &mut hooks,
        ContainerSite::WriteIntent,
        &fixture.root,
        &name,
        &fixture.plan.intent,
    )
    .expect_err("armed before");
    assert!(!name.intent_path(&fixture.root).exists());

    let mut hooks = fixture.hooks();
    hooks.fail_at(
        EffectSiteId::Container(ContainerSite::WriteIntent),
        crate::topology::effects::HookPhase::After,
    );
    write_intent(
        &mut hooks,
        ContainerSite::WriteIntent,
        &fixture.root,
        &name,
        &fixture.plan.intent,
    )
    .expect_err("armed after");
    assert!(
        name.intent_path(&fixture.root).exists(),
        "an Err from the After phase is returned after the primitive ran"
    );
}
#[test]
fn the_intent_record_carries_the_six_fields_and_each_is_read_back() {
    let fixture = Fixture::new("six-fields", RUN_A, INCARNATION_1, &shell_probe());
    let mut hooks = fixture.hooks();
    let written = write_intent(
        &mut hooks,
        ContainerSite::WriteIntent,
        &fixture.root,
        &fixture.plan.name,
        &fixture.plan.intent,
    )
    .expect("written");
    let path = written.path().to_path_buf();

    let read = read_intent(&path).expect("read back");
    assert_eq!(written.record(), &read, "the proof and the file disagree");
    assert_eq!(written.name(), &fixture.plan.name);
    assert_eq!(read.run_id, RUN_A);
    assert_eq!(read.run_dir, format!("/srv/public/{RUN_A}"));
    assert_eq!(read.incarnation, INCARNATION_1);
    assert_eq!(read.repo_key, REPO_KEY);
    assert_eq!(read.invocation, "p.shell.o0");
    assert_eq!(read.runner_policy_sha256, POLICY_DIGEST);
    assert_eq!(read, fixture.plan.intent);

    let values: BTreeSet<&str> = [
        read.run_id.as_str(),
        read.run_dir.as_str(),
        read.incarnation.as_str(),
        read.repo_key.as_str(),
        read.invocation.as_str(),
        read.runner_policy_sha256.as_str(),
    ]
    .into_iter()
    .collect();
    assert_eq!(
        values.len(),
        6,
        "six independently meaningful fields, six distinct values"
    );

    let document: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).expect("bytes")).expect("json");
    let object = document.as_object().expect("an object");
    assert_eq!(object.len(), 6);
    for key in [
        "run_id",
        "run_dir",
        "incarnation",
        "repo_key",
        "invocation",
        "runner_policy_sha256",
    ] {
        assert!(object.contains_key(key), "the record has no `{key}`");
    }
}
#[test]
fn probe_name_reuse_across_incarnations_never_collides() {
    let tree = scratch("probe-reuse");
    let root = tree.path();
    let mut names = BTreeSet::new();
    let mut paths = BTreeSet::new();
    for incarnation in [INCARNATION_1, INCARNATION_2] {
        for invocation in [shell_probe(), agent_probe()] {
            assert_eq!(
                invocation.render(),
                match invocation.probe_target() {
                    Some(ProbeTarget::Shell) => "p.shell.o0".to_owned(),
                    _ => "p.agent-claude-code.o0".to_owned(),
                }
            );
            let name = name_for(RUN_A, incarnation, &invocation);
            names.insert(name.as_str().to_owned());
            paths.insert(name.intent_path(root));
        }
    }
    assert_eq!(
        names.len(),
        4,
        "2 incarnations x 2 probe targets: {names:?}"
    );
    assert_eq!(paths.len(), 4, "and four distinct intent paths");

    let mut hooks = RecordingHooks::new(ContainerTrace::recording());
    for incarnation in [INCARNATION_1, INCARNATION_2] {
        for invocation in [shell_probe(), agent_probe()] {
            let name = name_for(RUN_A, incarnation, &invocation);
            write_intent(
                &mut hooks,
                ContainerSite::WriteIntent,
                root,
                &name,
                &intent_for(RUN_A, incarnation, &invocation),
            )
            .expect("written");
        }
    }
    let found = list_intents(root).expect("scanned");
    assert_eq!(found.len(), 4);
    let incarnations: BTreeSet<&str> = found
        .iter()
        .map(|entry| entry.record.incarnation.as_str())
        .collect();
    assert_eq!(incarnations.len(), 2);
    let invocations: BTreeSet<&str> = found
        .iter()
        .map(|entry| entry.record.invocation.as_str())
        .collect();
    assert_eq!(invocations.len(), 2);
}

#[test]
fn container_intent_written_before_run() {
    let fixture = Fixture::new("intent-before-run", RUN_A, INCARNATION_1, &shell_probe());
    let mut hooks = fixture.hooks();
    let launched =
        launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan).expect("launched");

    let trace = &fixture.trace;
    let rendered = trace.rendered();
    let file = fixture.plan.name.intent_file_name();

    let synced = at(trace, &format!("durable:synced:{file}.tmp"));
    let renamed = at(trace, &format!("durable:renamed:{file}"));
    let dir_synced = trace
        .position_starting("durable:dir-synced:")
        .unwrap_or_else(|| panic!("no directory barrier in {rendered:#?}"));
    let created = at(trace, &format!("rt:create:{}", fixture.plan.name));
    let started = at(trace, &format!("rt:start:{}", fixture.plan.name));

    assert!(
        synced < renamed && renamed < dir_synced && dir_synced < created,
        "the intent must be SYNCED before docker create, not merely written: {rendered:#?}"
    );
    assert!(
        created < started,
        "and created before started: {rendered:#?}"
    );

    assert!(launched.intent_path.exists());
    assert_eq!(
        read_intent(&launched.intent_path).expect("read").run_id,
        RUN_A
    );
}

#[test]
fn container_created_from_recorded_image_id_and_verified() {
    let fixture = Fixture::new("created-from-id", RUN_A, INCARNATION_1, &shell_probe());
    fixture.runtime.move_tag(IMAGE_REFERENCE, OTHER_IMAGE_ID);
    assert_eq!(
        fixture
            .runtime
            .image_by_reference(IMAGE_REFERENCE)
            .expect("reachable")
            .expect("present")
            .id,
        OTHER_IMAGE_ID
    );

    let mut hooks = fixture.hooks();
    let launched =
        launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan).expect("launched");

    assert_eq!(launched.reported_image_id, IMAGE_ID);
    let held = fixture
        .runtime
        .container(fixture.plan.name.as_str())
        .expect("held");
    assert_eq!(
        held.requested_image_id, IMAGE_ID,
        "created from the recorded id, not from what the reference now names"
    );
    assert_ne!(held.requested_image_id, OTHER_IMAGE_ID);
    let created = at(&fixture.trace, &format!("rt:create:{}", fixture.plan.name));
    let started = at(&fixture.trace, &format!("rt:start:{}", fixture.plan.name));
    assert!(created < started);
}

#[test]
fn substituted_image_id_refused_before_start() {
    let fixture = Fixture::new("substituted", RUN_A, INCARNATION_1, &shell_probe());
    fixture
        .runtime
        .substitute_reported_image_id(fixture.plan.name.as_str(), OTHER_IMAGE_ID);

    let mut hooks = fixture.hooks();
    let error = launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan)
        .expect_err("a substituted image id is refused");
    let message = error.to_string();
    assert!(message.contains(OTHER_IMAGE_ID), "{message}");
    assert!(message.contains(IMAGE_ID), "{message}");
    assert!(message.contains("before start"), "{message}");

    let rendered = fixture.trace.rendered();
    assert!(
        fixture.trace.position_starting("rt:start:").is_none(),
        "the container was started despite the mismatch: {rendered:#?}"
    );
    assert!(
        !fixture
            .trace
            .sites()
            .iter()
            .any(|(site, _)| *site == ContainerSite::Start),
        "the Start site executed despite the mismatch: {rendered:#?}"
    );
    let mounted = at(&fixture.trace, "site:MountGitView:after");
    let pruned = at(&fixture.trace, "site:UnmountGitView:after");
    assert!(
        mounted < pruned,
        "the view is mounted and then pruned by the cancel: {rendered:#?}"
    );

    assert_eq!(fixture.runtime.container_names(), Vec::<String>::new());
    assert!(
        !fixture.plan.view.path.exists(),
        "the refused launch left its R19 view behind"
    );
    assert!(!fixture.plan.name.intent_path(&fixture.root).exists());
    assert_eq!(list_intents(&fixture.root).expect("scan").len(), 0);
}
#[test]
fn the_intents_durability_barriers_are_entered_and_not_merely_traced() {
    let fixture = Fixture::new("barriers", RUN_A, INCARNATION_1, &shell_probe());
    let mut hooks = fixture.hooks();

    let before = crate::util::barriers_on_this_thread();
    let written = write_intent(
        &mut hooks,
        ContainerSite::WriteIntent,
        &fixture.root,
        &fixture.plan.name,
        &fixture.plan.intent,
    )
    .expect("written");
    let path = written.path().to_path_buf();
    let after = crate::util::barriers_on_this_thread();

    assert_eq!(
        after.file - before.file,
        1,
        "`write_intent` must enter the FILE half of the durability barrier; the \
         staged record's own bytes have to be on stable storage before the rename"
    );
    assert_eq!(
        after.directory - before.directory,
        1,
        "`write_intent` must enter the DIRECTORY half; a rename is not durable \
         because the renamed file was synced — the durable thing is the entry"
    );

    let file = fixture.plan.name.intent_file_name();
    let rendered = fixture.trace.rendered();
    assert_eq!(
        rendered
            .iter()
            .filter(|entry| entry.starts_with("durable:synced:"))
            .count(),
        1,
        "{rendered:#?}"
    );
    assert!(
        fixture
            .trace
            .position(&format!("durable:synced:{file}.tmp"))
            < fixture.trace.position(&format!("durable:renamed:{file}"))
    );
    assert!(path.exists());

    let fixture = Fixture::new("barriers-launch", RUN_A, INCARNATION_1, &agent_probe());
    let mut hooks = fixture.hooks();
    let before = crate::util::barriers_on_this_thread();
    launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan).expect("launched");
    let after = crate::util::barriers_on_this_thread();
    assert_eq!(
        (after.file - before.file, after.directory - before.directory),
        (1, 1),
        "one file barrier and one directory barrier for one launch"
    );
}
#[test]
#[cfg(windows)]
fn windows_an_intent_whose_remover_stalls_delete_pending_is_read_and_removed_once_the_stall_ends() {
    let fixture = Fixture::new(
        "stalled-intent-remover",
        RUN_A,
        INCARNATION_1,
        &shell_probe(),
    );
    let mut hooks = fixture.hooks();
    let name = fixture.plan.name.clone();
    let write = |hooks: &mut RecordingHooks| {
        write_intent(
            hooks,
            ContainerSite::WriteIntent,
            &fixture.root,
            &name,
            &fixture.plan.intent,
        )
        .expect("the intent");
        name.intent_path(&fixture.root)
    };

    // The read half: a census discovering intents while another reclaimer is
    // mid-way through deleting one.
    let path = write(&mut hooks);
    let pending = windows_posix_delete_pending(&path);
    let mut found = None;
    let schedule =
        windows_stall_then_release(pending, || found = Some(list_intents(&fixture.root)));
    let found = found.expect("the listing ran").unwrap_or_else(|error| {
        panic!(
            "discovery refused after {} failed attempts over an intent another reclaimer \
                 was still closing: {error}",
            schedule.len()
        )
    });
    assert!(
        found.is_empty(),
        "an intent whose deletion completed during the wait is not a discovered record: \
         {found:?}"
    );
    windows_assert_converged_through_the_wait("discovery", &schedule);
    assert!(!path.exists());

    // The removal half: two reclaimers on one record.
    let path = write(&mut hooks);
    let pending = windows_posix_delete_pending(&path);
    let mut outcome = None;
    let schedule = windows_stall_then_release(pending, || {
        outcome = Some(remove_intent(
            &mut hooks,
            ContainerSite::RemoveIntent,
            &fixture.root,
            &name,
        ));
    });
    outcome.expect("the removal ran").unwrap_or_else(|error| {
        panic!(
            "the loser of an intent-removal race refused after {} failed attempts instead \
                 of waiting out the winner's close: {error}",
            schedule.len()
        )
    });
    windows_assert_converged_through_the_wait("removal", &schedule);
    assert!(!path.exists());
}

#[test]
fn a_create_whose_named_volume_is_absent_is_refused_before_any_effect() {
    const CREDENTIALS: &[(&str, &str)] = &[
        ("claude-code", "upstroke-creds-claude"),
        ("copilot", "upstroke-creds-copilot"),
        ("codex", "upstroke-creds-codex"),
    ];

    let mut refusals = BTreeSet::new();
    for (agent, volume) in CREDENTIALS {
        for (label, present, reachable) in [
            ("absent", false, true),
            ("present", true, true),
            ("unreachable", true, false),
        ] {
            let fixture = Fixture::new(
                &format!("volume-{agent}-{label}"),
                RUN_A,
                INCARNATION_1,
                &shell_probe(),
            );
            for (_, other) in CREDENTIALS {
                if other != volume {
                    fixture.runtime.add_volume(other);
                }
            }
            if present {
                fixture.runtime.add_volume(volume);
            }
            let mut spec = fixture.plan.spec.clone();
            spec.mounts.push(Mount::Volume {
                name: (*volume).to_owned(),
                target: format!("/upstroke/credentials/{agent}"),
                read_only: false,
            });
            if !reachable {
                fixture.runtime.set_unreachable(RuntimeOp::InspectVolume);
            }

            let mut hooks = fixture.hooks();
            let written = write_intent(
                &mut hooks,
                ContainerSite::WriteIntent,
                &fixture.root,
                &fixture.plan.name,
                &fixture.plan.intent,
            )
            .expect("the intent");
            let outcome = create_container(
                &mut hooks,
                ContainerSite::Create,
                &fixture.runtime,
                &written,
                CoveredCreate::without_a_reaper(&spec),
            );

            if present && reachable {
                outcome.expect("a provisioned volume creates");
                assert!(fixture.trace.position_starting("rt:create:").is_some());
                continue;
            }

            let error = outcome.expect_err("an unprovisioned R20 volume refuses");
            let message = error.to_string();
            assert!(
                fixture.trace.position_starting("rt:create:").is_none(),
                "[{agent}/{label}] the runtime was asked to create: {:#?}",
                fixture.trace.rendered()
            );
            assert!(
                !fixture
                    .trace
                    .rendered()
                    .iter()
                    .any(|entry| entry == "site:Create:before"),
                "[{agent}/{label}] the funnel entered `Container.Create`: {:#?}",
                fixture.trace.rendered()
            );
            assert!(
                message.contains(volume),
                "[{agent}/{label}] the refusal does not name the volume: {message}"
            );
            assert!(
                message.contains("R20"),
                "[{agent}/{label}] the refusal does not name the row: {message}"
            );
            refusals.insert(message);
            if reachable {
                assert!(!fixture.runtime.volume_present(volume).expect("reachable"));
            }
        }
    }
    assert_eq!(
        refusals.len(),
        6,
        "three agents x two refusing runtime states, each naming its own volume: a refusal that \
         did not name the volume would collapse these"
    );
}
