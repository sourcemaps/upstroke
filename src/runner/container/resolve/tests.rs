// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause. `effect_site_inventory.mechanism` (2).
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]
#![forbid(clippy::disallowed_macros)]

#[cfg(test)]
mod this_file_is_test_only {}

use crate::runner::container::runtime::QuestionBound;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::*;
use crate::config::{EngineLimits, RunnerSelection};
use crate::engine::{ResumeOptions, RunOptions};
use crate::rundir::scratch_tree::ScratchTree;
use crate::runner::container::FakeRuntime;
use crate::runner::container::runtime::{ContainerTrace, Liveness};
use crate::runner::policy::{canonical_bytes, runner_policy_sha256};

#[cfg(test)]
mod censuses;
#[cfg(test)]
mod helpers;
#[cfg(test)]
mod rebuild;
#[cfg(test)]
mod resolution;

use helpers::*;

#[cfg(any(unix, windows))]
struct MountWorld {
    _tree: ScratchTree,
    root: PathBuf,
    repo: PathBuf,
    private: PathBuf,
    credentials: PathBuf,
    shared: PathBuf,
    tool: PathBuf,
}

#[cfg(any(unix, windows))]
fn mount_world(tag: &str) -> MountWorld {
    let tree = scratch(tag);
    let root = fs::canonicalize(tree.path()).expect("the scratch root canonicalizes");
    let repo = root.join("repo");
    fs::create_dir_all(repo.join(".git")).expect("the repository's .git");
    let private = root.join("state").join("private");
    fs::create_dir_all(&private).expect("the private root");
    let credentials = root.join("home").join(".codex");
    fs::create_dir_all(&credentials).expect("a credential location");
    let shared = root.join("shared");
    fs::create_dir_all(&shared).expect("a shared directory");
    let tool = root.join("tool.bin");
    fs::write(&tool, "tool\n").expect("a tool file");
    MountWorld {
        _tree: tree,
        root,
        repo,
        private,
        credentials,
        shared,
        tool,
    }
}

#[cfg(any(unix, windows))]
impl MountWorld {
    fn context(&self) -> MountContext {
        MountContext::bind_with(
            &self.repo,
            fixtures::plain_checkout(&self.repo.join(".git")),
            &self.private,
            std::slice::from_ref(&self.credentials),
        )
        .expect("the world binds a mount context")
    }
}

#[cfg(windows)]
#[test]
fn a_windows_configured_mount_is_recorded_with_its_volume_and_full_file_id_and_rebuilt_from_it() {
    use crate::topology::events::MountSourceKind;

    let world = mount_world("mount-windows");
    let mounted = mounted_selection(vec![
        configured(&world.shared, "/data", true),
        configured(&world.tool, "/opt/tool", false),
    ]);
    let (runtime, _trace) = ready_runtime();
    let record = resolve_container(&runtime, &mounted, &world.context()).expect("resolves");
    assert_eq!(record.completeness(), Ok(()));
    let plain = |path: &Path| {
        let spelled = path.to_str().expect("utf-8");
        spelled.strip_prefix(r"\\?\").unwrap_or(spelled).to_owned()
    };
    assert_eq!(
        record
            .mounts
            .iter()
            .map(|mount| (mount.source.clone(), mount.target.as_str(), mount.read_only))
            .collect::<Vec<_>>(),
        vec![
            (plain(&world.shared), "/data", true),
            (plain(&world.tool), "/opt/tool", false),
        ],
        "the record is the drive-letter spelling, never the verbatim one"
    );
    for (mount, expected) in record
        .mounts
        .iter()
        .zip([MountSourceKind::Directory, MountSourceKind::File])
    {
        match &mount.source_identity {
            MountSourceIdentity::Windows { kind, file_id, .. } => {
                assert_eq!(*kind, expected);
                assert_eq!(file_id.len(), 32, "the full 128-bit file id: {file_id}");
            }
            other => panic!("a Windows build recorded {other:?}"),
        }
    }
    assert!(canonical_bytes(&record).starts_with(b"25:upstroke.runner-policy.v2;"));
    assert_eq!(
        resolve_container(&runtime, &mounted, &world.context()).expect("resolves"),
        record,
        "the same objects are recorded the same way twice"
    );

    let rebuild = || rebuild_by_inspection(&runtime, &record, &mounted, &mut Vec::new());
    assert_eq!(rebuild().expect("rebuilds"), record);
    let away = world.root.join("shared.away");
    let other = world.root.join("other");
    fs::create_dir_all(&other).expect("another directory");
    fs::rename(&world.shared, &away).expect("move the source away");
    match rebuild() {
        Err(InspectionRefusal::MountSourceMoved { reason, .. }) => {
            assert!(reason.contains("is gone"), "{reason}");
        }
        other => panic!("a moved source rebuilt as {other:?}"),
    }
    fs::rename(&other, &world.shared).expect("put another directory at the recorded path");
    match rebuild() {
        Err(InspectionRefusal::MountSourceMoved { reason, .. }) => {
            assert!(reason.contains("names another object"), "{reason}");
        }
        other => panic!("another directory rebuilt as {other:?}"),
    }
    fs::rename(&world.shared, &other).expect("take it back out");
    fs::rename(&away, &world.shared).expect("put the recorded source back");
    assert_eq!(
        rebuild().expect("the restored source re-establishes the record"),
        record
    );
}

#[cfg(unix)]
#[test]
fn a_configured_mount_is_recorded_and_rebuilt_from_the_record() {
    let world = mount_world("mount-recorded");
    let link = world.root.join("link-to-shared");
    std::os::unix::fs::symlink(&world.shared, &link).expect("a link to the shared directory");
    let mounted = mounted_selection(vec![
        configured(&world.tool, "/opt/tool", false),
        configured(&link, "/data", true),
    ]);

    let (runtime, _trace) = ready_runtime();
    let bare = resolve_container(&runtime, &selection(), &world.context()).expect("resolves");
    let with = resolve_container(&runtime, &mounted, &world.context()).expect("resolves");
    assert!(bare.mounts.is_empty());
    assert_eq!(
        with.mounts,
        vec![
            RecordedMount {
                source: world.shared.to_str().expect("utf-8").to_owned(),
                target: "/data".to_owned(),
                read_only: true,
                source_identity: identity_of(&world.shared),
            },
            RecordedMount {
                source: world.tool.to_str().expect("utf-8").to_owned(),
                target: "/opt/tool".to_owned(),
                read_only: false,
                source_identity: identity_of(&world.tool),
            },
        ],
        "the record is the canonical source, the target, the disposition and the identity of \
         each mount, ordered by target"
    );
    assert_eq!(with.completeness(), Ok(()));
    assert_eq!(bare.difference(&with), Some(RunnerField::Mounts));
    assert_ne!(runner_policy_sha256(&bare), runner_policy_sha256(&with));
    assert!(canonical_bytes(&bare).starts_with(b"25:upstroke.runner-policy.v1;"));
    assert!(canonical_bytes(&with).starts_with(b"25:upstroke.runner-policy.v2;"));

    let canonical_spelling = mounted_selection(vec![
        configured(&world.shared, "/data", true),
        configured(&world.tool, "/opt/tool", false),
    ]);
    for (label, today) in [
        ("the configuration it was resolved from", &mounted),
        ("the same mounts spelled canonically", &canonical_spelling),
    ] {
        let mut warnings = Vec::new();
        let rebuilt =
            rebuild_by_inspection(&runtime, &with, today, &mut warnings).expect("rebuilds");
        assert_eq!(rebuilt, with, "`{label}`");
        assert!(
            warnings.is_empty(),
            "`{label}` is the recorded configuration and warned: {warnings:?}"
        );
    }

    let changed: [(&str, RunnerSelection); 5] = [
        (
            "a target moved",
            mounted_selection(vec![
                configured(&link, "/shared", true),
                configured(&world.tool, "/opt/tool", false),
            ]),
        ),
        (
            "made writable",
            mounted_selection(vec![
                configured(&link, "/data", false),
                configured(&world.tool, "/opt/tool", false),
            ]),
        ),
        (
            "another source",
            mounted_selection(vec![
                configured(&world.private, "/data", true),
                configured(&world.tool, "/opt/tool", false),
            ]),
        ),
        (
            "a source that does not exist today",
            mounted_selection(vec![
                configured(&world.root.join("absent"), "/data", true),
                configured(&world.tool, "/opt/tool", false),
            ]),
        ),
        ("no mounts", selection()),
    ];
    for (label, today) in changed {
        let mut warnings = Vec::new();
        let rebuilt =
            rebuild_by_inspection(&runtime, &with, &today, &mut warnings).expect("rebuilds");
        assert_eq!(
            rebuilt, with,
            "`{label}`: today's config reached the rebuilt runner"
        );
        assert_eq!(
            runner_policy_sha256(&rebuilt),
            runner_policy_sha256(&with),
            "`{label}`"
        );
        assert_eq!(warnings.len(), 1, "`{label}`: {warnings:?}");
        assert!(
            warnings[0].contains("configured mount set") && warnings[0].contains("is ignored"),
            "`{label}`: the warning does not name the mount set as ignored: {}",
            warnings[0]
        );
    }
}

#[cfg(any(unix, windows))]
#[test]
fn a_mount_context_withholds_the_git_directories_it_is_given_and_refuses_relative_ones() {
    let world = mount_world("mount-given-git");
    let git_dir = world.repo.join(".git");
    let common = world.root.join("common");
    fs::create_dir_all(common.join("refs")).expect("a common directory outside the checkout");
    let mounted = mounted_selection(vec![configured(&common.join("refs"), "/data", false)]);
    let (runtime, _trace) = ready_runtime();
    resolve_container(&runtime, &mounted, &world.context())
        .expect("the control: beside the checkout's own Git the source is an ordinary directory");

    let relocated = MountContext::bind_with(
        &world.repo,
        RepositoryGit {
            git_dir: &git_dir,
            common_dir: &common,
        },
        &world.private,
        &[],
    )
    .expect("the context binds the directories it is given");
    match resolve_container(&runtime, &mounted, &relocated) {
        Err(InspectionRefusal::MountRefused { reason, .. }) => assert!(
            reason.contains(&format!(
                "lies inside `{}`",
                canonical_spelling(&common).display()
            )) && reason.contains("authoritative Git"),
            "{reason}"
        ),
        other => panic!("a source inside the given common directory resolved as {other:?}"),
    }

    for (git_dir, common_dir) in [
        (Path::new(".git"), common.as_path()),
        (git_dir.as_path(), Path::new("../common")),
    ] {
        let refused = MountContext::bind_with(
            &world.repo,
            RepositoryGit {
                git_dir,
                common_dir,
            },
            &world.private,
            &[],
        )
        .expect_err("a relative Git directory cannot be compared with a source");
        assert!(
            refused.to_string().contains("is not an absolute path"),
            "{refused}"
        );
    }
}

#[cfg(any(unix, windows))]
#[test]
fn the_host_gemini_home_is_a_credential_location_no_configured_mount_reaches() {
    assert!(
        DEFAULT_CREDENTIAL_HOMES.contains(&".gemini"),
        "the default credential homes leave out `.gemini`: {DEFAULT_CREDENTIAL_HOMES:?}"
    );
    if let Some(home) = crate::util::user_upstroke_dir()
        .as_deref()
        .and_then(Path::parent)
    {
        let locations = host_credential_locations();
        assert!(
            locations.contains(&home.join(".gemini")),
            "the host's credential locations leave out the user's `.gemini`: {locations:?}"
        );
    }

    let world = mount_world("mount-gemini-home");
    let gemini = world.root.join("home").join(".gemini");
    let nested = gemini.join("antigravity-cli");
    fs::create_dir_all(&nested).expect("a scratch `.gemini` directory");
    let context = MountContext::bind_with(
        &world.repo,
        fixtures::plain_checkout(&world.repo.join(".git")),
        &world.private,
        std::slice::from_ref(&gemini),
    )
    .expect("the context binds the scratch `.gemini`");
    for (source, relation) in [(&gemini, "is"), (&nested, "lies inside")] {
        let (runtime, trace) = ready_runtime();
        let mounted = mounted_selection(vec![configured(source, "/data", true)]);
        let expected = format!(
            "its source {relation} `{}`, a host credential location",
            canonical_spelling(&gemini).display()
        );
        match resolve_container(&runtime, &mounted, &context) {
            Err(InspectionRefusal::MountRefused { reason, .. }) => {
                assert!(reason.contains(&expected), "{reason}");
            }
            other => panic!("`{}` resolved as {other:?}", source.display()),
        }
        assert!(
            trace.ops().is_empty(),
            "the runtime was asked before the mount was refused: {:?}",
            trace.rendered()
        );
    }

    let (runtime, _trace) = ready_runtime();
    let beside = mounted_selection(vec![configured(&world.shared, "/data", true)]);
    resolve_container(&runtime, &beside, &context)
        .expect("the control: the same context accepts a source outside `.gemini`");
}

#[cfg(any(unix, windows))]
#[test]
fn a_mount_that_reaches_what_a_link_in_the_private_root_names_is_refused() {
    // Spelled out here rather than read from the module, so that a name dropped there fails.
    let names = [
        ("runs", "the directory the private root's `runs` names"),
        (
            "workspaces",
            "the directory the private root's `workspaces` names",
        ),
        (
            "containers",
            "the directory the private root's `containers` names",
        ),
        ("views", "the directory the private root's `views` names"),
        ("git", "the directory the private root's `git` names"),
        (
            "upstroke.toml",
            "the file the private root's `upstroke.toml` names",
        ),
        (
            "pools.toml",
            "the file the private root's `pools.toml` names",
        ),
        (
            "capacity",
            "the directory the private root's `capacity` names",
        ),
    ];
    let mut failures = Vec::new();
    for (name, words) in names {
        let world = mount_world(&format!("mount-linked-{name}"));
        // On Windows the world's paths are verbatim (`\\?\`); `link_directory` hands these to
        // `cmd`, so they are spelled plainly.
        let elsewhere = canonical_spelling(&world.root).join("elsewhere");
        let link = canonical_spelling(&world.private).join(name);
        let store = elsewhere.join("store");
        let inside = store.join("inside");
        fs::create_dir_all(&inside).expect("a directory outside the private root");

        let (runtime, _trace) = ready_runtime();
        let unlinked = mounted_selection(vec![configured(&inside, "/data", true)]);
        resolve_container(&runtime, &unlinked, &world.context()).unwrap_or_else(|refusal| {
            panic!(
                "the control: until `{name}` names the store, the source is an ordinary \
                 directory: {refusal}"
            )
        });

        // The settings files are linked to a directory too: a name is resolved whatever it leads
        // to.
        crate::workspace_manager::fixture::link_directory(&store, &link);
        let context = world.context();
        for (source, relation) in [
            (&link.join("inside"), "lies inside"),
            (&inside, "lies inside"),
            (&store, "is"),
            (&elsewhere, "contains"),
        ] {
            let (runtime, trace) = ready_runtime();
            let mounted = mounted_selection(vec![configured(source, "/data", true)]);
            let expected = format!(
                "its source {relation} `{}`, {words}",
                canonical_spelling(&store).display()
            );
            let outcome = resolve_container(&runtime, &mounted, &context);
            let refused = matches!(
                &outcome,
                Err(InspectionRefusal::MountRefused { reason, .. }) if reason.contains(&expected)
            );
            if !refused || !trace.ops().is_empty() {
                failures.push(format!(
                    "`{name}`: `{}` was to be refused with \"{expected}\" and the runtime asked \
                     nothing; it got {outcome:?} and the runtime was asked {:?}",
                    source.display(),
                    trace.rendered()
                ));
            }
        }

        let (runtime, _trace) = ready_runtime();
        let beside = mounted_selection(vec![configured(&world.shared, "/data", true)]);
        resolve_container(&runtime, &beside, &context).unwrap_or_else(|refusal| {
            panic!(
                "the control: with `{name}` a link, the same context accepts a source outside \
                 the store: {refusal}"
            )
        });
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The host follows every link on a withheld path, so a container that can replace one of them, or
/// create the file where they end, chooses what the host reads.
#[cfg(any(unix, windows))]
#[test]
fn a_mount_that_holds_a_link_on_the_way_or_its_missing_end_is_refused() {
    use crate::workspace_manager::fixture::link_directory;

    /// What lies around the link at the withheld path.
    struct Layout {
        folders: Vec<PathBuf>,
        /// Each other link's target and own path, in the order they are made.
        links: Vec<(PathBuf, PathBuf)>,
        /// The text of the link at the withheld path, which is made last.
        leads_to: PathBuf,
        /// A folder that is there while the links are made, as a junction needs, and then removed.
        removed: Option<PathBuf>,
        /// Each mount source, accepted until the last link is there, and the place inside it that
        /// it is refused for afterwards.
        refused: Vec<(PathBuf, PathBuf)>,
    }

    const SETTINGS: &str = "the file the private root's `upstroke.toml` names";
    const CREDENTIALS: &str = "a host credential location";

    let mut failures = Vec::new();
    let mut check = |case: &str, words: &str, lay_out: fn(&Path, &Path) -> Layout| {
        let world = mount_world(&format!("mount-way-{case}"));
        // On Windows the world's paths are verbatim (`\\?\`); `link_directory` hands these to
        // `cmd`, so they are spelled plainly.
        let root = canonical_spelling(&world.root);
        let withheld = if words == CREDENTIALS {
            canonical_spelling(&world.credentials)
        } else {
            canonical_spelling(&world.private).join(crate::config::MACHINE_SETTINGS)
        };
        let way = root.join("way");
        let elsewhere = root.join("elsewhere");
        let layout = lay_out(&way, &elsewhere);
        for folder in [&way, &elsewhere]
            .into_iter()
            .chain(&layout.folders)
            .chain(&layout.removed)
        {
            fs::create_dir_all(folder).expect("a folder outside every withheld path");
        }
        for (target, link) in &layout.links {
            link_directory(target, link);
        }

        let mut ask = |stage: &str, context: &MountContext, source: &Path, place: Option<&Path>| {
            let (runtime, trace) = ready_runtime();
            let mounted = mounted_selection(vec![configured(source, "/data", false)]);
            let expected =
                place.map(|place| format!("its source contains `{}`, {words}", place.display()));
            let got = resolve_container(&runtime, &mounted, context).map(|_| ());
            let right = match (&got, &expected) {
                (Ok(()), None) => true,
                (Err(InspectionRefusal::MountRefused { reason, .. }), Some(expected)) => {
                    reason.contains(expected) && trace.ops().is_empty()
                }
                _ => false,
            };
            if !right {
                failures.push(format!(
                    "`{case}`, {stage}: `{}` was to get {expected:?} and got {got:?}; the runtime \
                     was asked {:?}",
                    source.display(),
                    trace.rendered()
                ));
            }
        };

        let before = world.context();
        for (source, _) in &layout.refused {
            ask("before the last link", &before, source, None);
        }
        ask("before the last link", &before, &world.shared, None);

        if withheld.exists() {
            fs::remove_dir(&withheld).expect("the credential location makes room for the link");
        }
        link_directory(&layout.leads_to, &withheld);
        if let Some(removed) = &layout.removed {
            fs::remove_dir(removed).expect("the folder that is to be missing");
        }
        let after = world.context();
        for (source, place) in &layout.refused {
            ask("after the last link", &after, source, Some(place));
        }
        ask("after the last link", &after, &world.shared, None);
    };

    check("missing-end", SETTINGS, |way, _| Layout {
        folders: Vec::new(),
        links: Vec::new(),
        leads_to: way.join("gone"),
        removed: Some(way.join("gone")),
        refused: vec![(way.to_path_buf(), way.join("gone"))],
    });
    check("step", SETTINGS, |way, elsewhere| Layout {
        folders: vec![elsewhere.join("store")],
        links: vec![(elsewhere.join("store"), way.join("step"))],
        leads_to: way.join("step"),
        removed: None,
        refused: vec![(way.to_path_buf(), way.join("step"))],
    });
    check("step-to-missing-end", SETTINGS, |way, elsewhere| Layout {
        folders: Vec::new(),
        links: vec![(elsewhere.join("store"), way.join("step"))],
        leads_to: way.join("step"),
        removed: Some(elsewhere.join("store")),
        refused: vec![
            (way.to_path_buf(), way.join("step")),
            (elsewhere.to_path_buf(), elsewhere.join("store")),
        ],
    });
    check("linked-folder", SETTINGS, |way, elsewhere| Layout {
        folders: vec![elsewhere.join("settings")],
        links: vec![(elsewhere.to_path_buf(), way.join("folder"))],
        leads_to: way.join("folder").join("settings"),
        removed: None,
        refused: vec![(way.to_path_buf(), way.join("folder"))],
    });
    // The path goes through `home` twice, and only behind the second time lies its end.
    check("linked-home-twice", SETTINGS, |way, elsewhere| {
        let home = way.join("home");
        let inner = elsewhere.join("inner");
        Layout {
            folders: vec![inner.clone()],
            links: vec![
                (elsewhere.to_path_buf(), home.clone()),
                (home.join("inner").join("gone"), elsewhere.join("step")),
            ],
            leads_to: home.join("step"),
            removed: Some(inner.join("gone")),
            refused: vec![
                (way.to_path_buf(), home),
                (inner.clone(), inner.join("gone")),
            ],
        }
    });
    check("credential-missing-end", CREDENTIALS, |way, _| Layout {
        folders: Vec::new(),
        links: Vec::new(),
        leads_to: way.join("gone"),
        removed: Some(way.join("gone")),
        refused: vec![(way.to_path_buf(), way.join("gone"))],
    });
    // On Unix only: a junction holds no relative text and is made only to a folder that is there.
    #[cfg(unix)]
    check("relative-text", SETTINGS, |way, _| Layout {
        folders: Vec::new(),
        links: Vec::new(),
        // From the private root, `state/private` in the world's root.
        leads_to: PathBuf::from("../../way/gone"),
        removed: Some(way.join("gone")),
        refused: vec![(way.to_path_buf(), way.join("gone"))],
    });
    // Where the links end today stays the first place, before the link on the way there.
    check("step-to-end-beside-it", SETTINGS, |way, _| Layout {
        folders: vec![way.join("end")],
        links: vec![(way.join("end"), way.join("step"))],
        leads_to: way.join("step"),
        removed: None,
        refused: vec![(way.to_path_buf(), way.join("end"))],
    });
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Replacing a link takes write access to the folder that holds it, which a source inside what the
/// link leads to doesn't give.
#[cfg(any(unix, windows))]
#[test]
fn a_source_inside_a_links_own_place_is_accepted_and_one_that_holds_it_is_refused() {
    use crate::workspace_manager::fixture::link_directory;

    const SETTINGS: &str = "the file the private root's `upstroke.toml` names, which holds the \
                            operator's settings for every repository";

    let world = mount_world("mount-own-place");
    // On Windows the world's paths are verbatim (`\\?\`); `link_directory` hands these to `cmd`, so
    // they are spelled plainly.
    let root = canonical_spelling(&world.root);
    let name = canonical_spelling(&world.private).join(crate::config::MACHINE_SETTINGS);
    let way = root.join("way");
    let step = way.join("step");
    let end = root.join("elsewhere").join("end");
    fs::create_dir_all(&way).expect("the folder that holds the link");
    fs::create_dir_all(end.join("data")).expect("a folder where the links end");
    link_directory(&end, &step);
    link_directory(&step, &name);

    let context = world.context();
    let mut failures = Vec::new();
    // Asked as they are written here and not resolved first: on Windows the system may answer with
    // a path that lies inside a link's own place.
    for (source, refusal) in [
        (step.join("data"), None),
        (step.clone(), Some(("is", &step))),
        (way, Some(("contains", &step))),
        (end.clone(), Some(("is", &end))),
        (end.join("data"), Some(("lies inside", &end))),
    ] {
        let expected = refusal.map_or(Ok(()), |(relation, place)| {
            Err(format!(
                "its source {relation} `{}`, {SETTINGS}",
                place.display()
            ))
        });
        let got = refuse_excluded(&source, context.excluded());
        if got != expected {
            failures.push(format!(
                "`{}` was to get {expected:?} and got {got:?}",
                source.display()
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The program reads two names in the checkout and follows a link at each, and on the way to the
/// checkout too, so a container that reaches what these links lead to chooses what the host reads.
#[cfg(any(unix, windows))]
#[test]
fn a_mount_of_what_a_link_in_the_checkout_leads_to_is_refused() {
    use crate::workspace_manager::fixture::link_directory;

    // Spelled out here rather than read from the module, so that a name dropped there fails.
    const SETTINGS: &str = "the file the checkout's `upstroke.toml` names, which holds the \
                            settings and gate commands of its runs";
    const RUNS: &str = "the directory the checkout's `.upstroke/runs` names, which holds every \
                        run's event log";
    const REPOSITORY: &str = "the repository this run integrates into";

    let mut failures = Vec::new();
    // Each source is accepted by the world's own context, and refused with its relation to `place`
    // by the context that `change` gives.
    let mut check = |case: &str,
                     world: &MountWorld,
                     sources: &[(&Path, &str)],
                     place: &Path,
                     words: &str,
                     change: &dyn Fn() -> MountContext| {
        let mut ask =
            |stage: &str, context: &MountContext, source: &Path, relation: Option<&str>| {
                let (runtime, trace) = ready_runtime();
                let mounted = mounted_selection(vec![configured(source, "/data", false)]);
                let expected = relation.map(|relation| {
                    format!("its source {relation} `{}`, {words}", place.display())
                });
                let got = resolve_container(&runtime, &mounted, context).map(|_| ());
                let right = match (&got, &expected) {
                    (Ok(()), None) => true,
                    (Err(InspectionRefusal::MountRefused { reason, .. }), Some(expected)) => {
                        reason == expected && trace.ops().is_empty()
                    }
                    _ => false,
                };
                if !right {
                    failures.push(format!(
                        "`{case}`, {stage}: `{}` was to get {expected:?} and got {got:?}; the \
                         runtime was asked {:?}",
                        source.display(),
                        trace.rendered()
                    ));
                }
            };

        let before = world.context();
        for (source, _) in sources {
            ask("before the change", &before, source, None);
        }
        ask("before the change", &before, &world.shared, None);

        let after = change();
        for (source, relation) in sources {
            ask("after the change", &after, source, Some(relation));
        }
        ask("after the change", &after, &world.shared, None);
    };

    // The settings file is linked to a directory too: a name is resolved whatever it leads to.
    for (name, below, words) in [
        ("upstroke.toml", None, SETTINGS),
        (".upstroke", Some("runs"), RUNS),
    ] {
        let world = mount_world(&format!("mount-checkout-{name}"));
        // On Windows the world's paths are verbatim (`\\?\`); `link_directory` hands these to
        // `cmd`, so they are spelled plainly.
        let link = canonical_spelling(&world.repo).join(name);
        let elsewhere = canonical_spelling(&world.root).join("elsewhere");
        let store = elsewhere.join("store");
        let mut place = store.clone();
        place.extend(below);
        let inside = place.join("inside");
        fs::create_dir_all(&inside).expect("a folder outside every withheld path");
        check(
            name,
            &world,
            &[
                (&place, "is"),
                (&inside, "lies inside"),
                (&elsewhere, "contains"),
            ],
            &place,
            words,
            &|| {
                link_directory(&store, &link);
                world.context()
            },
        );
    }

    // Here the link is there from the start, and only the path the context is bound with changes.
    let world = mount_world("mount-checkout-way");
    let root = canonical_spelling(&world.root);
    let way = root.join("way");
    let step = way.join("step");
    fs::create_dir_all(&way).expect("the folder that holds the link");
    link_directory(&root, &step);
    check(
        "a link on the way to the checkout",
        &world,
        &[(&way, "contains")],
        &step,
        REPOSITORY,
        &|| {
            MountContext::bind_with(
                &step.join("repo"),
                fixtures::plain_checkout(&world.repo.join(".git")),
                &world.private,
                std::slice::from_ref(&world.credentials),
            )
            .expect("the context binds a path to the checkout that passes through a link")
        },
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The system goes a way one name at a time, however long it gets and however often it turns back,
/// so a container that can change any folder on it chooses what the host reads.
#[cfg(unix)]
#[test]
fn a_mount_that_can_change_a_long_or_winding_way_is_refused() {
    use crate::workspace_manager::fixture::link_directory;

    /// What lies around the link at the withheld path.
    struct Layout {
        folders: Vec<PathBuf>,
        /// Each other link's text and own path.
        links: Vec<(PathBuf, PathBuf)>,
        /// The text of the link at the withheld path, which is made last.
        leads_to: PathBuf,
        /// Each mount source, accepted until the last link is there, and the place inside it that
        /// it is refused for afterwards.
        refused: Vec<(PathBuf, PathBuf)>,
    }

    /// The longest text of a link, in bytes.
    const LIMIT: usize = if cfg!(target_os = "macos") {
        1_023
    } else {
        4_095
    };
    // Spelled out here rather than read from the module, so that a word changed there fails.
    const SETTINGS: &str = "the file the private root's `upstroke.toml` names, which holds the \
                            operator's settings for every repository";
    const CHECKOUT: &str = "the file the checkout's `upstroke.toml` names, which holds the \
                            settings and gate commands of its runs";

    /// A text that goes in and out of the folder `d` beside its link until only `rest` fits. It is
    /// less than five bytes shorter than `length`.
    fn winding(length: usize, rest: &str) -> PathBuf {
        const ROUND: &str = "d/../";
        PathBuf::from(ROUND.repeat((length - rest.len()) / ROUND.len()) + rest)
    }

    fn bind(world: &MountWorld) -> Result<MountContext, UpstrokeError> {
        MountContext::bind_with(
            &world.repo,
            fixtures::plain_checkout(&world.repo.join(".git")),
            &world.private,
            std::slice::from_ref(&world.credentials),
        )
    }

    let mut failures = Vec::new();
    let mut check = |case: &str, words: &str, lay_out: fn(&Path) -> Layout| {
        let world = mount_world(&format!("mount-winding-{case}"));
        let withheld = if words == CHECKOUT {
            canonical_spelling(&world.repo).join("upstroke.toml")
        } else {
            canonical_spelling(&world.private).join(crate::config::MACHINE_SETTINGS)
        };
        let layout = lay_out(&canonical_spelling(&world.root));
        for folder in &layout.folders {
            fs::create_dir_all(folder).expect("a folder outside every withheld path");
        }
        for (_, link) in &layout.links {
            fs::create_dir_all(link.with_file_name("d")).expect("the folder beside a link");
        }
        fs::create_dir_all(withheld.with_file_name("d")).expect("the folder beside the last link");
        for (text, link) in &layout.links {
            link_directory(text, link);
        }

        let ask = |stage: &str, context: &MountContext, linked: bool| -> Vec<String> {
            layout
                .refused
                .iter()
                .map(|(source, place)| (source, linked.then_some(place)))
                .chain([(&world.shared, None)])
                .filter_map(|(source, place)| {
                    let (runtime, trace) = ready_runtime();
                    let mounted = mounted_selection(vec![configured(source, "/data", false)]);
                    let expected = place
                        .map(|place| format!("its source contains `{}`, {words}", place.display()));
                    let got = resolve_container(&runtime, &mounted, context).map(|_| ());
                    let right = match (&got, &expected) {
                        (Ok(()), None) => true,
                        (Err(InspectionRefusal::MountRefused { reason, .. }), Some(expected)) => {
                            reason == expected && trace.ops().is_empty()
                        }
                        _ => false,
                    };
                    (!right).then(|| {
                        format!(
                            "`{case}`, {stage}: `{}` was to get {expected:?} and got {got:?}; the \
                             runtime was asked {:?}",
                            source.display(),
                            trace.rendered()
                        )
                    })
                })
                .collect()
        };

        failures.extend(ask("before the last link", &world.context(), false));
        link_directory(&layout.leads_to, &withheld);
        match bind(&world) {
            Ok(context) => failures.extend(ask("after the last link", &context, true)),
            Err(error) => failures.push(format!("`{case}`: no context was bound: {error}")),
        }
    };

    check("long-text", SETTINGS, |root| Layout {
        folders: vec![root.join("elsewhere")],
        links: vec![(root.join("elsewhere"), root.join("way/step"))],
        leads_to: winding(LIMIT, "../../way/step"),
        refused: vec![(root.join("way"), root.join("way/step"))],
    });
    check("two-long-texts", CHECKOUT, |root| Layout {
        folders: vec![root.join("way")],
        links: vec![(
            winding(LIMIT * 3 / 4, "../way/gone"),
            root.join("first/one"),
        )],
        leads_to: winding(LIMIT * 3 / 4, "../first/one"),
        refused: vec![
            (root.join("first"), root.join("first/one")),
            (root.join("way"), root.join("way/gone")),
        ],
    });
    check("ten-long-texts", SETTINGS, |root| {
        let link = |index: usize| root.join(format!("hop-{index}")).join("link");
        Layout {
            folders: vec![root.join("elsewhere")],
            links: (0..10)
                .map(|index| {
                    let rest = if index == 9 {
                        "../elsewhere".to_owned()
                    } else {
                        format!("../hop-{}/link", index + 1)
                    };
                    (winding(LIMIT * 3 / 4, &rest), link(index))
                })
                .collect(),
            leads_to: link(0),
            refused: (0..10)
                .map(|index| (root.join(format!("hop-{index}")), link(index)))
                .collect(),
        }
    });
    // The system gives up on a way through so many links, so only the walk finds where it ends.
    check("many-links", SETTINGS, |root| {
        let link = |index: usize| root.join("hops").join(index.to_string());
        Layout {
            folders: vec![root.join("elsewhere/inner")],
            links: (0..63)
                .map(|index| {
                    let text = if index == 62 {
                        root.join("elsewhere/inner")
                    } else {
                        link(index + 1)
                    };
                    (text, link(index))
                })
                .collect(),
            leads_to: link(0),
            refused: vec![
                (root.join("hops"), link(0)),
                (root.join("elsewhere"), root.join("elsewhere/inner")),
            ],
        }
    });
    // `..` leaves the folder the link leads to, and not the one that holds the link.
    check("back-out-of-a-linked-folder", SETTINGS, |root| Layout {
        folders: vec![root.join("elsewhere/inner"), root.join("elsewhere/next")],
        links: vec![(root.join("elsewhere/inner"), root.join("way/folder"))],
        leads_to: root.join("way/folder/../next/gone"),
        refused: vec![(
            root.join("elsewhere/next"),
            root.join("elsewhere/next/gone"),
        )],
    });
    check("back-out-of-a-folder", SETTINGS, |root| Layout {
        folders: vec![root.join("way/dir"), root.join("elsewhere/end")],
        links: Vec::new(),
        leads_to: root.join("way/dir/../../elsewhere/end"),
        refused: vec![(root.join("way"), root.join("way/dir"))],
    });

    // No system takes a name of 300 bytes, so what the way leads to can't be known.
    let world = mount_world("mount-winding-long-name");
    let withheld = canonical_spelling(&world.private).join(crate::config::MACHINE_SETTINGS);
    let way = canonical_spelling(&world.root).join("way");
    let place = way.join("x".repeat(300));
    fs::create_dir_all(&way).expect("a folder outside every withheld path");
    link_directory(&place, &withheld);
    let begins = format!(
        "[runner] mounts are configured, and `{}` cannot be looked at (",
        place.display()
    );
    let ends = format!(
        "). It lies on the way to `{}`, {SETTINGS}. So whether a mount reaches that path cannot be \
         decided",
        withheld.display()
    );
    let got = bind(&world).map(|_| ());
    let refused = matches!(
        &got,
        Err(UpstrokeError::Refused { message })
            if message.starts_with(&begins) && message.ends_with(&ends)
    );
    if !refused {
        failures.push(format!(
            "`long-name`: the context was to be refused with \"{begins}...{ends}\" and got {got:?}"
        ));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Where the walk can't follow a way to its end, a place on it would be missing from the list, so
/// the run stops and names the place. The same mounts are accepted while the way is an ordinary one.
#[cfg(any(unix, windows))]
#[test]
fn a_way_the_check_cannot_follow_to_its_end_stops_the_run() {
    const CREDENTIALS: &str = "a host credential location; a per-agent credential volume is the \
                               only credential channel into a container";
    const SETTINGS: &str = "the file the private root's `upstroke.toml` names, which holds the \
                            operator's settings for every repository";

    fn bind(world: &MountWorld, credentials: &Path) -> Result<MountContext, UpstrokeError> {
        MountContext::bind_with(
            &world.repo,
            fixtures::plain_checkout(&world.repo.join(".git")),
            &world.private,
            &[credentials.to_path_buf()],
        )
    }

    /// What is wrong with the answer to a mount of `way`, which is to be accepted.
    fn not_accepted(case: &str, context: &MountContext, way: &Path) -> Option<String> {
        let (runtime, _trace) = ready_runtime();
        let mounted = mounted_selection(vec![configured(way, "/data", false)]);
        resolve_container(&runtime, &mounted, context)
            .err()
            .map(|refusal| {
                format!("`{case}`: before the change a mount of `way` was refused: {refusal}")
            })
    }

    /// What is wrong with `got`, which is to be a refusal that begins and ends so.
    fn not_refused(
        case: &str,
        got: &Result<MountContext, UpstrokeError>,
        begins: &str,
        ends: &str,
    ) -> Option<String> {
        let right = matches!(
            got,
            Err(UpstrokeError::Refused { message })
                if message.starts_with(begins) && message.ends_with(ends)
        );
        (!right).then(|| {
            format!(
                "`{case}`: the context was to be refused with \"{begins}...{ends}\" and got \
                 {got:?}"
            )
        })
    }

    let mut failures = Vec::new();

    let world = mount_world("mount-no-end-empty-path");
    let way = canonical_spelling(&world.root).join("way");
    fs::create_dir_all(&way).expect("a folder outside every withheld path");
    failures.extend(not_accepted("empty path", &world.context(), &way));
    failures.extend(not_refused(
        "empty path",
        &bind(&world, Path::new("")),
        "[runner] mounts are configured, and `` cannot be looked at (",
        &format!(
            "). It lies on the way to ``, {CREDENTIALS}. So whether a mount reaches that path \
             cannot be decided"
        ),
    ));

    #[cfg(unix)]
    {
        use crate::workspace_manager::fixture::link_directory;

        const MISSING: &str = "is not there, and the way goes back from it through `..`";

        /// The case, the text of the link at the withheld path, what lies around it, and the place
        /// and the reason of the refusal. The paths come from the world's root.
        type Case = (
            &'static str,
            fn(&Path) -> PathBuf,
            fn(&Path),
            &'static str,
            &'static str,
        );
        let cases: [Case; 5] = [
            (
                "missing name",
                |_| PathBuf::from("../../way/gone/../end"),
                |_| {},
                "way/gone",
                MISSING,
            ),
            (
                "file",
                |_| PathBuf::from("../../way/file/../end"),
                |root| fs::write(root.join("way/file"), "file\n").expect("a file on the way"),
                "way/file",
                "is no directory, and the way goes back from it through `..`",
            ),
            // The program makes this folder itself later, and then the way leads into `way`.
            (
                "made later",
                |_| PathBuf::from("containers/../../../way/end"),
                |_| {},
                "state/private/containers",
                MISSING,
            ),
            (
                "loop",
                |root| root.join("way/first"),
                |root| {
                    link_directory(&root.join("way/second"), &root.join("way/first"));
                    link_directory(&root.join("way/first"), &root.join("way/second"));
                },
                "way/second",
                "is one link more than the 64 this check follows on one way",
            ),
            (
                "65 links",
                |root| root.join("hops/0"),
                |root| {
                    let hops = root.join("hops");
                    fs::create_dir_all(&hops).expect("the folder of the links");
                    for index in 0..63 {
                        link_directory(
                            &hops.join((index + 1).to_string()),
                            &hops.join(index.to_string()),
                        );
                    }
                    link_directory(&root.join("way"), &hops.join("63"));
                },
                "hops/63",
                "is one link more than the 64 this check follows on one way",
            ),
        ];
        for (index, (case, text, lay_out, place, reason)) in cases.into_iter().enumerate() {
            let world = mount_world(&format!("mount-no-end-{index}"));
            let root = canonical_spelling(&world.root);
            let withheld = canonical_spelling(&world.private).join(crate::config::MACHINE_SETTINGS);
            let way = root.join("way");
            fs::create_dir_all(&way).expect("a folder outside every withheld path");
            lay_out(&root);
            failures.extend(not_accepted(case, &world.context(), &way));
            link_directory(&text(&root), &withheld);
            failures.extend(not_refused(
                case,
                &bind(&world, &world.credentials),
                &format!(
                    "[runner] mounts are configured, and `{}` {reason}. It lies on the way to \
                     `{}`, {SETTINGS}. ",
                    root.join(place).display(),
                    withheld.display()
                ),
                "So whether a mount reaches that path cannot be decided",
            ));
        }
    }

    #[cfg(windows)]
    {
        use std::os::windows::fs::symlink_dir;

        for (case, goes_back) in [("a full path", false), ("a text with `..`", true)] {
            let world = mount_world(&format!("mount-no-end-windows-{goes_back}"));
            let root = canonical_spelling(&world.root);
            let withheld = canonical_spelling(&world.private).join(crate::config::MACHINE_SETTINGS);
            // The refusal spells the withheld path as it was given, here with the prefix `\\?\`.
            let given = world.private.join(crate::config::MACHINE_SETTINGS);
            let way = root.join("way");
            fs::create_dir_all(way.join("end")).expect("a folder outside every withheld path");
            failures.extend(not_accepted(case, &world.context(), &way));
            let text = if goes_back {
                PathBuf::from(r"..\..\way\end")
            } else {
                way.join("end")
            };
            symlink_dir(&text, &withheld).expect("a directory link at the withheld path");
            let got = bind(&world, &world.credentials);
            if goes_back {
                failures.extend(not_refused(
                    case,
                    &got,
                    &format!(
                        "[runner] mounts are configured, and `{}` is a link whose text goes back \
                         through `..`, which this check does not follow on Windows; give the link \
                         a full path. It lies on the way to `{}`, {SETTINGS}. ",
                        withheld.display(),
                        given.display()
                    ),
                    "So whether a mount reaches that path cannot be decided",
                ));
            } else if let Err(error) = got {
                failures.push(format!("`{case}`: no context was bound: {error}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[cfg(windows)]
#[test]
fn a_mount_above_a_withheld_path_that_is_not_unicode_is_refused() {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt as _;

    let world = mount_world("mount-not-unicode");
    let holder = canonical_spelling(&world.root).join("holder");
    // Windows holds a name with an unpaired surrogate, and no `str` can spell it.
    let mut name: Vec<u16> = "private-".encode_utf16().collect();
    name.push(0xD800);
    let private = holder.join(OsString::from_wide(&name));
    fs::create_dir_all(&private).expect("a private root whose name is not Unicode");
    // Compared as the whole string, so that a respelled separator or prefix fails too.
    assert_eq!(
        canonical(&private)
            .expect("the private root resolves")
            .as_os_str(),
        private.as_os_str(),
        "the private root is spelled without the verbatim prefix"
    );

    let context = MountContext::bind_with(
        &world.repo,
        fixtures::plain_checkout(&world.repo.join(".git")),
        &private,
        std::slice::from_ref(&world.credentials),
    )
    .expect("the context binds a private root whose name is not Unicode");
    let (runtime, trace) = ready_runtime();
    let above = mounted_selection(vec![configured(&holder, "/data", true)]);
    match resolve_container(&runtime, &above, &context) {
        Err(InspectionRefusal::MountRefused { reason, .. }) => assert!(
            reason.contains("its source contains")
                && reason.contains("the private root, which holds"),
            "{reason}"
        ),
        other => panic!("a mount above the private root resolved as {other:?}"),
    }
    assert!(
        trace.ops().is_empty(),
        "the runtime was asked before the mount was refused: {:?}",
        trace.rendered()
    );

    let (runtime, _trace) = ready_runtime();
    let beside = mounted_selection(vec![configured(&world.shared, "/data", true)]);
    resolve_container(&runtime, &beside, &context)
        .expect("the control: the same context accepts a source outside the private root");
}

#[cfg(unix)]
#[test]
fn every_configured_mount_that_could_reach_a_withheld_path_is_refused_before_the_runtime_is_asked()
{
    use std::os::unix::ffi::OsStrExt as _;

    let world = mount_world("mount-refusals");
    let linked = world.root.join("linked");
    let main_git = world.root.join("main").join(".git");
    let admin = main_git.join("worktrees").join("linked");
    fs::create_dir_all(&admin).expect("a linked worktree's admin directory");
    fs::create_dir_all(main_git.join("objects")).expect("the common objects");
    fs::write(admin.join("commondir"), "../..\n").expect("commondir");
    fs::create_dir_all(&linked).expect("the linked worktree");
    fs::write(
        linked.join(".git"),
        format!("gitdir: {}\n", admin.display()),
    )
    .expect("gitfile");
    let linked_context = MountContext::bind_with(
        &linked,
        RepositoryGit {
            git_dir: &admin,
            common_dir: &main_git,
        },
        &world.private,
        std::slice::from_ref(&world.credentials),
    )
    .expect("a linked worktree binds");

    fs::create_dir_all(world.repo.join("src")).expect("a directory inside the repository");
    fs::create_dir_all(world.private.join("runs")).expect("a directory inside the private root");
    fs::write(world.credentials.join("config.toml"), "x\n").expect("a credential file");
    let socket = world.root.join("socket");
    let _listener = std::os::unix::net::UnixListener::bind(&socket).expect("a socket");
    let spelled = |name: &[u8]| {
        let path = world.root.join(std::ffi::OsStr::from_bytes(name));
        fs::create_dir_all(&path).expect("an awkwardly named directory");
        path
    };
    // A name that is not valid UTF-8 is the one cell a host may refuse to hold:
    // the macOS leg of CI run 41529099549 refused it with OS error 92, "Illegal
    // byte sequence" (`EILSEQ`). Where the name exists, the source resolves and
    // the late UTF-8 refusal is asserted exactly. Where creating it fails with
    // `EILSEQ`, no such source can exist, and the cell asserts the refusal
    // `resolve_source` gives first, from the same resolution: "does not exist"
    // for a lookup answering `NotFound`, "cannot be resolved" for one answering
    // `EILSEQ`. Any other outcome fails with its kind and code. The label says
    // the late UTF-8 guard was not reached.
    let not_utf8 = world.root.join(std::ffi::OsStr::from_bytes(b"bad\xff"));
    let (not_utf8_label, not_utf8_needle) = match fs::create_dir_all(&not_utf8) {
        Ok(()) => ("not UTF-8", "not valid UTF-8"),
        Err(error) if error.raw_os_error() == Some(libc::EILSEQ) => (
            "not UTF-8, refused by this host with EILSEQ: refused before the UTF-8 guard",
            match fs::canonicalize(&not_utf8) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => "does not exist",
                Err(error) if error.raw_os_error() == Some(libc::EILSEQ) => "cannot be resolved",
                Err(error) => panic!(
                    "the host refused the name with EILSEQ and its lookup failed otherwise: \
                     {:?}, os error {:?}: {error}",
                    error.kind(),
                    error.raw_os_error()
                ),
                Ok(found) => panic!(
                    "the host refused the name with EILSEQ and yet it resolves to {}",
                    found.display()
                ),
            },
        ),
        Err(error) => panic!("an awkwardly named directory: {error}"),
    };

    let context = world.context();
    let unbound = MountContext::unbound();
    let source_cells: Vec<(&str, PathBuf, &MountContext, &str)> = vec![
        (
            "relative",
            PathBuf::from("shared"),
            &context,
            "not an absolute host path",
        ),
        (
            "absent",
            world.root.join("absent"),
            &context,
            "does not exist",
        ),
        (
            "a socket",
            socket.clone(),
            &context,
            "neither a directory nor a regular file",
        ),
        (
            "the repository",
            world.repo.clone(),
            &context,
            "its source is `",
        ),
        (
            "inside the repository",
            world.repo.join("src"),
            &context,
            "lies inside",
        ),
        (
            "the repository's .git",
            world.repo.join(".git"),
            &context,
            "lies inside",
        ),
        ("above everything", world.root.clone(), &context, "contains"),
        (
            "the private root",
            world.private.clone(),
            &context,
            "the private root",
        ),
        (
            "inside the private root",
            world.private.join("runs"),
            &context,
            "lies inside",
        ),
        (
            "above the private root",
            world.root.join("state"),
            &context,
            "contains",
        ),
        (
            "a credential location",
            world.credentials.clone(),
            &context,
            "credential",
        ),
        (
            "above a credential location",
            world.root.join("home"),
            &context,
            "credential",
        ),
        (
            "inside a credential location",
            world.credentials.join("config.toml"),
            &context,
            "credential",
        ),
        (
            "the common Git directory",
            main_git.clone(),
            &linked_context,
            "authoritative Git",
        ),
        (
            "inside common Git",
            main_git.join("objects"),
            &linked_context,
            "authoritative Git",
        ),
        (
            "above common Git",
            world.root.join("main"),
            &linked_context,
            "authoritative Git",
        ),
        (
            "a linked admin directory",
            admin.clone(),
            &linked_context,
            "authoritative Git",
        ),
        ("a comma", spelled(b"a,b"), &context, "contains `,`"),
        ("a quote", spelled(b"q\"uote"), &context, "contains `\"`"),
        (
            "a newline",
            spelled(b"new\nline"),
            &context,
            "control character",
        ),
        (
            "a trailing space",
            spelled(b"trailing "),
            &context,
            "whitespace",
        ),
        (not_utf8_label, not_utf8.clone(), &context, not_utf8_needle),
        (
            "unbound",
            world.shared.clone(),
            &unbound,
            "no repository context",
        ),
    ];

    let mut refused = 0_usize;
    let mut expect_refused =
        |label: &str, selection: RunnerSelection, context: &MountContext, needle: &str| {
            let (runtime, trace) = ready_runtime();
            match resolve_container(&runtime, &selection, context) {
                Err(InspectionRefusal::MountRefused { reason, .. }) => assert!(
                    reason.contains(needle),
                    "`{label}` was refused for another reason: {reason}"
                ),
                Err(other) => panic!("`{label}` was refused as {other}"),
                Ok(policy) => panic!("`{label}` was recorded: {:?}", policy.mounts),
            }
            assert!(
                trace.ops().is_empty(),
                "`{label}`: the runtime was asked before the mount was refused: {:?}",
                trace.rendered()
            );
            refused += 1;
        };
    for (label, source, context, needle) in source_cells.iter().cloned() {
        expect_refused(
            label,
            mounted_selection(vec![configured(&source, "/data", true)]),
            context,
            needle,
        );
    }
    for (target, needle) in REFUSED_TARGETS {
        expect_refused(
            target,
            mounted_selection(vec![configured(&world.shared, target, true)]),
            &context,
            needle,
        );
    }
    for (label, first, second) in NESTED_TARGETS {
        expect_refused(
            label,
            mounted_selection(vec![
                configured(&world.shared, first, true),
                configured(&world.tool, second, true),
            ]),
            &context,
            "one holds the other",
        );
    }
    assert_eq!(
        refused,
        source_cells.len() + REFUSED_TARGETS.len() + NESTED_TARGETS.len()
    );

    for reserved in [
        BoundaryLayout::DEFAULT_WORKSPACE,
        BoundaryLayout::DEFAULT_CREDENTIALS,
        BoundaryLayout::DEFAULT_GIT_VIEW,
        BoundaryLayout::DEFAULT_GIT_OBJECTS,
        BoundaryLayout::DEFAULT_SETTINGS,
    ] {
        assert!(
            reserved.starts_with(&format!("{BOUNDARY_ROOT}/")),
            "`{reserved}` is a path the runner composes outside the reserved `{BOUNDARY_ROOT}`"
        );
    }

    let (runtime, _trace) = ready_runtime();
    let accepted = resolve_container(
        &runtime,
        &mounted_selection(vec![
            configured(&world.shared, "/upstroked", true),
            configured(&world.tool, "/tmpfile", false),
            configured(&world.repo.join("src"), "/database", true),
        ]),
        &linked_context,
    )
    .expect(
        "a prefix of a reserved target that is not under it, and a directory of another \
         repository's checkout, are accepted",
    );
    assert_eq!(
        accepted
            .mounts
            .iter()
            .map(|mount| mount.target.as_str())
            .collect::<Vec<_>>(),
        vec!["/database", "/tmpfile", "/upstroked"]
    );
}

#[cfg(unix)]
#[test]
fn the_rebuild_refuses_a_missing_or_rebound_source_before_any_spawn_and_resumes_once_it_is_back() {
    let world = mount_world("mount-rebuild");
    let today = mounted_selection(vec![configured(&world.shared, "/data", false)]);
    let (runtime, _trace) = ready_runtime();
    let record = resolve_container(&runtime, &today, &world.context()).expect("resolves");
    let away = world.root.join("shared.away");
    let other = world.root.join("other");
    fs::create_dir_all(&other).expect("another directory");

    struct Attempt {
        label: &'static str,
        outcome: Result<RunnerPolicy, RebuildRefusal>,
        spawns: usize,
        asked: usize,
    }
    fn assert_moved(attempt: Attempt, needle: &str) {
        let label = attempt.label;
        let refusal = attempt.outcome.expect_err(label);
        assert!(refusal.before_any_spawn(), "`{label}`");
        assert_eq!(attempt.spawns, 0, "`{label}`: the preflight spawned");
        assert_eq!(
            attempt.asked, 0,
            "`{label}`: the runtime was asked before the source was checked"
        );
        match refusal {
            RebuildRefusal::Inspection(InspectionRefusal::MountSourceMoved { reason, .. }) => {
                assert!(reason.contains(needle), "`{label}`: {reason}");
            }
            other => panic!("`{label}` was refused as {other}"),
        }
    }
    let rebuild = |label: &'static str| {
        let (runtime, trace) = ready_runtime();
        let preflight = RecordingPreflight::accepting(trace.clone());
        let mut warnings = Vec::new();
        let outcome = rebuild_from_record(&runtime, &record, &today, &preflight, &mut warnings);
        Attempt {
            label,
            outcome,
            spawns: preflight.spawns(),
            asked: trace.ops().len(),
        }
    };

    fs::rename(&world.shared, &away).expect("move the source away");
    assert_moved(rebuild("moved away"), "is gone");
    fs::rename(&other, &world.shared).expect("put another directory at the recorded path");
    assert_moved(rebuild("another directory"), "names another object");
    fs::rename(&world.shared, &other).expect("take it back out");
    std::os::unix::fs::symlink(&away, &world.shared).expect("a link to the moved source");
    assert_moved(rebuild("a link to the source"), "rebound it");
    fs::remove_file(&world.shared).expect("remove the link");

    fs::rename(&away, &world.shared).expect("put the recorded source back");
    let restored = rebuild("restored");
    assert_eq!(
        restored
            .outcome
            .expect("the restored source re-establishes the record"),
        record
    );
    assert_eq!(restored.spawns, 1, "the restored run reaches its preflight");
}

#[test]
fn legacy_container_selection_refused_before_effects() {
    const CONTAINER_TOML: &str = "container";
    const HOST_TOML: &str = "host";

    for kind in [HOST_TOML, CONTAINER_TOML] {
        let (_tree, repo) = temp_repo(&format!("legacy-{kind}"));
        let private = repo.join("private");
        fs::create_dir_all(&private).expect("private root");
        let config = if kind == HOST_TOML {
            "[runner]\nkind = \"host\"\n".to_owned()
        } else {
            format!(
                "[runner]\nkind = \"container\"\nimage = \"{REFERENCE}\"\n\
                 credential_volumes = {{ claude-code = \"{CLAUDE_VOLUME}\" }}\n"
            )
        };
        fs::write(repo.join("upstroke.toml"), &config).expect("config");
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "config"]);
        let seeded: Vec<(u32, String)> = [1_u32, 2, 3]
            .into_iter()
            .map(|schema| {
                let run_id = format!("01ARZ3NDEKTSV4RRFFQ69G5FA{schema}");
                seed_legacy_run(&repo, &run_id, &private, schema);
                (schema, run_id)
            })
            .collect();

        let run_opts = || {
            let mut opts = RunOptions::new(repo.join("plan.md"), repo.clone());
            opts.pools_path = Some(empty_pools(&repo));
            opts.private_root = Some(private.clone());
            opts.wait_on_block = Some(Duration::ZERO);
            opts.defer_backoff = Duration::ZERO;
            opts.legacy_writer = true;
            opts
        };
        let resume_opts = |run_id: &str| {
            let mut opts = ResumeOptions::new(run_id.to_owned(), repo.clone());
            opts.pools_path = Some(empty_pools(&repo));
            opts.private_root = Some(private.clone());
            opts.wait_on_block = Some(Duration::ZERO);
            opts.defer_backoff = Duration::ZERO;
            opts.legacy_resume = true;
            opts
        };

        {
            let _lease = crate::rundir::WorktreeLock::acquire(&repo).expect("the test's lease");
            let adapters = RecordingAdapters::default();
            let mut outcomes = vec![(
                "a run by the schema-1..3 writer".to_owned(),
                crate::engine::run_with(&run_opts(), &adapters),
            )];
            for (schema, run_id) in &seeded {
                outcomes.push((
                    format!("resume of a schema-{schema} run"),
                    crate::engine::resume_with(&resume_opts(run_id), &adapters),
                ));
            }
            for (command, outcome) in outcomes {
                let error = outcome.expect_err("the lease is held, so nothing can proceed");
                if kind == HOST_TOML {
                    assert!(
                        matches!(&error, UpstrokeError::Refused { message }
                            if message.contains("already driving worktree")),
                        "{command}: the control did not reach the worktree lock, so the \
                         container cell's failure to reach it proves nothing: {error}"
                    );
                } else {
                    let UpstrokeError::Config { message, .. } = &error else {
                        panic!(
                            "{command}: refused as {error:?} — a container selection reached the \
                             worktree lock before it was refused"
                        );
                    };
                    assert!(
                        message.contains("[runner] `kind = \"container\"` is refused"),
                        "{command}: {message}"
                    );
                    assert!(
                        message.contains("no owner run") && message.contains("run.lock"),
                        "{command}: the refusal does not say why a late refusal would be \
                         broken: {message}"
                    );
                }
            }
        }

        let adapters = RecordingAdapters::default();
        let run = crate::engine::run_with(&run_opts(), &adapters);
        assert!(run.is_err(), "the fixture has no agents");
        for (_, run_id) in &seeded {
            assert!(
                crate::engine::resume_with(&resume_opts(run_id), &adapters).is_err(),
                "the fixture has no agents"
            );
        }

        if kind == HOST_TOML {
            assert!(
                !adapters.asked().is_empty(),
                "the control never reached pre-flight, so the container cell's empty adapter \
                 log proves nothing"
            );
            continue;
        }

        assert!(
            adapters.asked().is_empty(),
            "an adapter was resolved before the refusal ({:?}), so a pre-flight probe could \
             have been spawned",
            adapters.asked()
        );
        let runs = repo.join(".upstroke").join("runs");
        let mut ids: Vec<String> = fs::read_dir(&runs)
            .expect("runs root")
            .map(|entry| entry.expect("entry").file_name().to_string_lossy().into())
            .collect();
        ids.sort();
        let mut seeded_ids: Vec<String> = seeded.iter().map(|(_, run_id)| run_id.clone()).collect();
        seeded_ids.sort();
        assert_eq!(
            ids, seeded_ids,
            "the refused fresh run created a run directory"
        );
        for (schema, run_id) in &seeded {
            assert!(
                !runs.join(run_id).join("run.lock").exists(),
                "the refused schema-{schema} resume left a run.lock behind"
            );
        }
        assert!(
            !private.join("runs").exists(),
            "the refused commands created a private run directory"
        );
        assert!(
            !private.join("containers").exists(),
            "a legacy command wrote something into the container intent namespace"
        );
        let branches = String::from_utf8(
            Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(["branch", "--list", "upstroke/*"])
                .output()
                .expect("git branch")
                .stdout,
        )
        .expect("utf-8");
        assert!(
            branches.trim().is_empty(),
            "the refused run created a branch: {branches}"
        );
    }
}

fn schema_4_run_options(repo: &Path, private: &Path) -> RunOptions {
    let mut opts = RunOptions::new(repo.join("plan.md"), repo.to_path_buf());
    opts.pools_path = Some(empty_pools(repo));
    opts.private_root = Some(private.to_path_buf());
    opts.wait_on_block = Some(Duration::ZERO);
    opts.defer_backoff = Duration::ZERO;
    opts.legacy_writer = false;
    opts
}

#[cfg(unix)]
const NO_HOME_MOUNTS: &str = "UPSTROKE_NO_HOME_MOUNTS";

/// Without a home folder nobody can say where the user's own sign-ins lie, so no configured mount
/// can be checked against them.
#[cfg(unix)]
#[test]
fn configured_mounts_refuse_when_default_credential_exclusions_have_no_home() {
    for home in ["", "relative"].map(std::ffi::OsStr::new) {
        let ended = crate::agent::proc::test_support::run_test_isolated(
            "runner::container::resolve::tests::no_home_mounts_child",
            &[("HOME", home), (NO_HOME_MOUNTS, home)],
            Duration::from_secs(120),
        );
        let passed = ended.status.is_some_and(|status| status.success());
        assert!(passed && ended.stdout.contains("1 passed"), "{ended}");
    }
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn no_home_mounts_child() {
    if std::env::var_os(NO_HOME_MOUNTS).is_none() {
        return;
    }
    let (_tree, repo) = temp_repo("mounts-no-home");
    let private_tree = scratch("mounts-no-home-private");
    let private = private_tree.path();
    let refusal_with = |mounts: &str| {
        let config = format!(
            "[runner]\nkind = \"container\"\nimage = \"{REFERENCE}\"\nmounts = [{mounts}]\n\
             credential_volumes = {{ claude-code = \"{CLAUDE_VOLUME}\" }}\n"
        );
        fs::write(repo.join("upstroke.toml"), config).expect("config");
        let opts = schema_4_run_options(&repo, private);
        crate::engine::run_with(&opts, &RecordingAdapters::default())
            .expect_err("the fixture has no container runtime")
            .to_string()
    };
    let refused = "configured container mounts are refused because HOME (on Windows USERPROFILE) \
                   holds no absolute path, so the default host credential folders cannot be \
                   withheld; set it to the host home folder or remove every configured mount";
    let mount = format!("{{ source = \"{}\", target = \"/data\" }}", repo.display());
    assert_eq!(refusal_with(&mount), refused);
    let control = refusal_with("");
    assert!(
        control.contains("runtime"),
        "the control: without a mount the run gets as far as the runtime: {control}"
    );
}

#[cfg(unix)]
const RELATIVE_HOME: &str = "UPSTROKE_RELATIVE_HOME";

/// A caller that withholds the listed folders itself gets no refusal for an empty or relative
/// home, so the list must name the folders that such a home stands for.
#[cfg(unix)]
#[test]
fn relative_home_keeps_credential_exclusions() {
    for home in ["", "relative"].map(std::ffi::OsStr::new) {
        let ended = crate::agent::proc::test_support::run_test_isolated(
            "runner::container::resolve::tests::relative_home_child",
            &[("HOME", home), (RELATIVE_HOME, home)],
            Duration::from_secs(120),
        );
        let passed = ended.status.is_some_and(|status| status.success());
        assert!(passed && ended.stdout.contains("1 passed"), "{ended}");
    }
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn relative_home_child() {
    let Some(home) = std::env::var_os(RELATIVE_HOME).map(PathBuf::from) else {
        return;
    };
    let world = mount_world("mount-relative-home");
    std::env::set_current_dir(&world.root).expect("this process runs no other test");
    let names = [".claude", ".claude.json", ".codex", ".copilot", ".gemini"];
    let locations = host_credential_locations();
    assert!(
        locations.ends_with(&names.map(|name| home.join(name))),
        "the list doesn't end with the five default folders"
    );

    let git = world.repo.join(".git");
    let context = MountContext::bind_with(
        &world.repo,
        fixtures::plain_checkout(&git),
        &world.private,
        &locations,
    )
    .expect("the listed folders bind");
    let resolve = |source: &Path| {
        let mounted = mounted_selection(vec![configured(source, "/data", true)]);
        resolve_container(&ready_runtime().0, &mounted, &context)
    };
    for name in names {
        let withheld = world.root.join(&home).join(name);
        let source = withheld.join("nested");
        fs::create_dir_all(&source).expect("a folder in a credential location");
        let expected = format!(
            "its source lies inside `{}`, a host credential location",
            withheld.display()
        );
        match resolve(&source) {
            Err(InspectionRefusal::MountRefused { reason, .. }) => {
                assert!(reason.contains(&expected), "{reason}");
            }
            other => panic!("`{}` resolved as {other:?}", source.display()),
        }
    }
    resolve(&world.shared).expect("the control: a folder beside them can be mounted");
}

#[test]
fn a_schema_4_host_run_under_a_held_lease_is_refused_by_the_worktree_lock() {
    let (_tree, repo) = temp_repo("schema4-host-control");
    let private_tree = scratch("schema4-host-control-private");
    let private = private_tree.path().join("private");
    fs::create_dir_all(&private).expect("private root");
    fs::write(repo.join("upstroke.toml"), "[runner]\nkind = \"host\"\n").expect("config");
    empty_pools(&repo);
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "config"]);
    let opts = schema_4_run_options(&repo, &private);
    let adapters = RecordingAdapters::default();
    {
        let _lease = crate::rundir::WorktreeLock::acquire(&repo).expect("the test's lease");
        let error = crate::engine::run_with(&opts, &adapters)
            .expect_err("the lease is held, so nothing can proceed");
        assert!(
            matches!(&error, UpstrokeError::Refused { message }
                if message.contains("already driving worktree")),
            "the schema-4 control did not reach the worktree lock: {error}"
        );
    }
    assert!(
        crate::engine::run_with(&opts, &adapters).is_err(),
        "the fixture has no agents"
    );
    assert!(
        !adapters.asked().is_empty(),
        "the control never reached pre-flight, so the container cell's empty adapter log \
         proves nothing"
    );
}

#[test]
fn real_docker_a_schema_4_run_refuses_an_absent_image_before_the_worktree_lock() {
    let trace = ContainerTrace::recording();
    let docker = match crate::runner::container::fake::docker_gate(
        "real_docker_a_schema_4_run_refuses_an_absent_image_before_the_worktree_lock",
        trace,
    ) {
        Ok(docker) => docker,
        Err(reason) => {
            assert_eq!(
                reason,
                crate::runner::container::fake::absent_reason(),
                "a Docker-gated test skipped for a reason the gate does not know about"
            );
            return;
        }
    };
    let nonce = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("the clock is after the epoch")
            .as_nanos()
    );
    let reference = format!("upstroke-pr12-absent/r{nonce}:never");
    let volume = format!("upstroke-pr12-absent-{nonce}");
    assert!(
        docker
            .image_by_reference(&reference)
            .expect("a read-only inspection of the controlled reference")
            .is_none(),
        "the fixture's premise: the runtime does not hold `{reference}`"
    );

    let (_tree, repo) = temp_repo("schema4-absent-image");
    let private = repo.join("private");
    fs::create_dir_all(&private).expect("private root");
    fs::write(
        repo.join("upstroke.toml"),
        format!(
            "[runner]\nkind = \"container\"\nimage = \"{reference}\"\n\
             credential_volumes = {{ claude-code = \"{volume}\" }}\n"
        ),
    )
    .expect("config");
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "config"]);
    let opts = schema_4_run_options(&repo, &private);
    let adapters = RecordingAdapters::default();
    {
        let _lease = crate::rundir::WorktreeLock::acquire(&repo).expect("the test's lease");
        // This asserts the machine's own runtime's refusal, so it must not meet the unarmed double.
        let _armed = crate::engine::topology::entry::container_runtime::arm(
            &crate::runner::container::observed::Journal::default(),
        );
        let error =
            crate::engine::run_with(&opts, &adapters).expect_err("an absent image refuses the run");
        let UpstrokeError::Refused { message } = &error else {
            panic!("a schema-4 run refused as {error:?}, not by its pre-lock inspection");
        };
        assert!(
            !message.contains("already driving worktree"),
            "a schema-4 run reached the worktree lock before resolving its runner: {message}"
        );
        assert!(
            message.contains(&reference) && message.contains("does not hold the image reference"),
            "the refusal names the absent reference: {message}"
        );
    }
    assert!(
        adapters.asked().is_empty(),
        "an adapter was resolved before the refusal: {:?}",
        adapters.asked()
    );
    assert!(
        docker
            .image_by_reference(&reference)
            .expect("a read-only inspection of the controlled reference")
            .is_none(),
        "the refused run left `{reference}` held by the runtime"
    );
    let runs = repo.join(".upstroke").join("runs");
    assert!(
        !runs.exists() || fs::read_dir(&runs).expect("runs root").next().is_none(),
        "the refused run created a run directory"
    );
    assert!(
        !private.join("runs").exists(),
        "the refused run created a private run directory"
    );
}

#[test]
fn every_engine_limits_reading_is_classified_for_a_container_selection() {
    let all = [
        EngineLimits::Fresh,
        EngineLimits::Topology,
        EngineLimits::TopologyResume,
        EngineLimits::SequentialResume,
        EngineLimits::SequentialResumeWithRecordedGates,
    ];
    let selects = |limits: EngineLimits| match limits {
        EngineLimits::Topology | EngineLimits::TopologyResume => true,
        EngineLimits::Fresh
        | EngineLimits::SequentialResume
        | EngineLimits::SequentialResumeWithRecordedGates => false,
    };

    let tree = scratch("engine-limits");
    let dir = tree.path();
    let mut refused = 0;
    let mut selected = 0;
    for limits in all {
        fs::write(
            dir.join("upstroke.toml"),
            format!("[runner]\nkind = \"container\"\nimage = \"{REFERENCE}\"\n"),
        )
        .expect("config");
        let mut warnings = Vec::new();
        let loaded = crate::config::load_limits(
            Some(&dir.join("upstroke.toml")),
            dir,
            Some(&empty_pools(dir)),
            limits,
            &mut warnings,
        );
        if selects(limits) {
            let config = loaded.expect("a schema-4 reading selects the container boundary");
            assert_eq!(config.runner.kind, RunnerKind::Container, "{limits:?}");
            selected += 1;
        } else {
            let error = loaded.expect_err("a sequential reading refuses a container selection");
            assert!(
                matches!(&error, UpstrokeError::Config { message, .. }
                    if message.contains("[runner] `kind = \"container\"` is refused")),
                "{limits:?}: {error}"
            );
            refused += 1;
        }

        fs::write(dir.join("upstroke.toml"), "[runner]\nkind = \"host\"\n").expect("config");
        let config = crate::config::load_limits(
            Some(&dir.join("upstroke.toml")),
            dir,
            Some(&empty_pools(dir)),
            limits,
            &mut warnings,
        )
        .expect("a host selection loads");
        assert_eq!(config.runner.kind, RunnerKind::Host);
        assert!(config.runner.from_config);
    }
    assert_eq!(refused, 3, "every sequential reading was driven");
    assert_eq!(selected, 2, "both schema-4 readings were driven");
}

struct LoggingRuntime {
    inner: FakeRuntime,
    log: SharedLog,
}

macro_rules! logged {
    ($self:ident, $op:expr) => {{
        $self.log.push(&format!("rt:{}", $op.name()));
    }};
}

impl ContainerRuntime for LoggingRuntime {
    fn probe(&self) -> Result<(), RuntimeError> {
        logged!(self, RuntimeOp::Probe);
        self.inner.probe()
    }

    fn image_by_reference(&self, reference: &str) -> Result<Option<ImageInspection>, RuntimeError> {
        logged!(self, RuntimeOp::InspectImageByReference);
        self.inner.image_by_reference(reference)
    }

    fn image_by_id(&self, id: &str) -> Result<Option<ImageInspection>, RuntimeError> {
        logged!(self, RuntimeOp::InspectImageById);
        self.inner.image_by_id(id)
    }

    fn volume_present(&self, name: &str) -> Result<bool, RuntimeError> {
        logged!(self, RuntimeOp::InspectVolume);
        self.inner.volume_present(name)
    }

    fn containers_with_label(
        &self,
        key: &str,
        value: &str,
    ) -> Result<Vec<crate::runner::container::runtime::DiscoveredContainer>, RuntimeError> {
        logged!(self, RuntimeOp::ListByLabel);
        self.inner.containers_with_label(key, value)
    }

    fn observe(&self, name: &str, bound: QuestionBound<'_>) -> Result<Liveness, RuntimeError> {
        logged!(self, RuntimeOp::Observe);
        self.inner.observe(name, bound)
    }

    fn collect(
        &self,
        name: &str,
    ) -> Result<crate::runner::container::runtime::ContainerExecution, RuntimeError> {
        logged!(self, RuntimeOp::Collect);
        self.inner.collect(name)
    }

    fn create(
        &self,
        covered: crate::runner::container::CoveredCreate<'_>,
    ) -> Result<crate::runner::container::runtime::CreatedContainer, RuntimeError> {
        logged!(self, RuntimeOp::Create);
        self.inner.create(covered)
    }

    fn start(
        &self,
        covered: crate::runner::container::CoveredStart<'_>,
    ) -> Result<(), RuntimeError> {
        logged!(self, RuntimeOp::Start);
        self.inner.start(covered)
    }

    fn stop(
        &self,
        name: &str,
        mode: crate::runner::container::runtime::StopMode,
    ) -> Result<crate::runner::container::runtime::Settled, RuntimeError> {
        logged!(self, RuntimeOp::Stop);
        self.inner.stop(name, mode)
    }

    fn remove(
        &self,
        name: &str,
    ) -> Result<crate::runner::container::runtime::Settled, RuntimeError> {
        logged!(self, RuntimeOp::Remove);
        self.inner.remove(name)
    }
}

fn git(repo: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// The guard comes back with the path because it owns the root the path is
/// under: dropping it here would reclaim the repository before the caller's
/// first assertion.
fn temp_repo(tag: &str) -> (ScratchTree, PathBuf) {
    let tree = scratch(tag);
    let dir = tree.path().to_path_buf();
    git(&dir, &["init", "-q", "-b", "main"]);
    git(&dir, &["config", "user.email", "test@upstroke.local"]);
    git(&dir, &["config", "user.name", "upstroke tests"]);
    fs::write(dir.join("README.md"), "seed\n").expect("seed");
    fs::write(
        dir.join("plan.md"),
        "## Implement the widget\n<!-- upstroke: id=t1 depends= -->\nMake it.\n",
    )
    .expect("plan");
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "seed"]);
    (tree, dir)
}

fn empty_pools(dir: &Path) -> PathBuf {
    let path = dir.join("pools.toml");
    if !path.exists() {
        fs::write(&path, "# no pools\n").expect("pools");
    }
    path
}

fn seed_legacy_run(repo: &Path, run_id: &str, private: &Path, schema: u32) {
    let public = crate::rundir::public_dir(repo, run_id);
    fs::create_dir_all(&public).expect("public dir");
    let head = String::from_utf8(
        Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(["rev-parse", "HEAD"])
            .output()
            .expect("git rev-parse")
            .stdout,
    )
    .expect("utf-8");
    let started = crate::events::RunStarted {
        schema,
        upstroke_version: env!("CARGO_PKG_VERSION").to_owned(),
        run_id: run_id.to_owned(),
        branch: format!("upstroke/run-{run_id}"),
        base_sha: head.trim().to_owned(),
        plan_path: "plan.md".to_owned(),
        config_path: Some("upstroke.toml".to_owned()),
        plan_hash: "unused-by-the-refusal".to_owned(),
        normalized_plan_digest: Some(format!("sha256:{}", "0".repeat(64))),
        private_dir: private.join("runs").join(run_id).display().to_string(),
        gates: Vec::new(),
        gates_from_config: false,
        interaction_mode: "off".to_owned(),
        chains: Vec::new(),
        effort_policy: None,
        gate_cmds: None,
        reviews: Some(crate::review::ReviewPlan::default()),
    };
    let event = crate::events::Event::now(crate::events::EventBody::RunStarted {
        data: Box::new(started),
    });
    let line = serde_json::to_string(&event).expect("serialize run_started");
    fs::write(public.join("events.jsonl"), format!("{line}\n")).expect("events.jsonl");
}
