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
