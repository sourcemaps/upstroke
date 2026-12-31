#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(unix)]
pub(super) fn run_derive_refuses_each_relative_repository_wide_name_before_any_slot() {
    let layout = relative_name_layout("relative-names-refused");
    let listed = layout.store.display().to_string();
    let mut cases: Vec<(&str, String)> = Vec::new();
    for name in [
        "GIT_OBJECT_DIRECTORY",
        "GIT_SHALLOW_FILE",
        "GIT_GRAFT_FILE",
        "GIT_CONFIG",
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_SYSTEM",
    ] {
        cases.push((name, "../elsewhere".to_owned()));
        cases.push((name, String::new()));
    }
    let alternates = "GIT_ALTERNATE_OBJECT_DIRECTORIES";
    cases.extend([
        (alternates, "../pool".to_owned()),
        (alternates, format!("{listed}:../pool")),
        (alternates, format!("\"{listed}\"/pool")),
        (alternates, format!("\"{listed}:{listed}")),
    ]);
    for (name, value) in cases {
        let report = derive_in_a_child(&layout, name, OsStr::new(&value));
        assert!(
            report.contains(DERIVE_ERROR)
                && report.contains(&format!("the inherited `{name}`"))
                && report.contains(&format!("export `{name}` as an absolute path")),
            "`{name}={value}` refuses `derive`, naming the variable: {report}"
        );
    }
}

#[cfg(unix)]
pub(super) fn run_derive_accepts_each_absolute_repository_wide_name() {
    let layout = relative_name_layout("relative-names-accepted");
    let listed = layout.store.display().to_string();
    let store = layout.store.clone().into_os_string();
    let absent = layout.tree.path().join("absent");
    let neutral = super::fixture::neutral_git_config().as_os_str().to_owned();
    let quoted = format!("\"{listed}\"");
    let commented = format!("#../not-a-path:{listed}");
    let alternates = "GIT_ALTERNATE_OBJECT_DIRECTORIES";
    for (name, value) in [
        ("GIT_OBJECT_DIRECTORY", store),
        ("GIT_SHALLOW_FILE", absent.join("shallow").into_os_string()),
        ("GIT_GRAFT_FILE", absent.join("grafts").into_os_string()),
        ("GIT_CONFIG", absent.join("config").into_os_string()),
        ("GIT_CONFIG_GLOBAL", neutral.clone()),
        ("GIT_CONFIG_SYSTEM", neutral),
        (alternates, OsString::new()),
        (alternates, OsString::from(quoted)),
        (alternates, OsString::from(commented)),
    ] {
        let report = derive_in_a_child(&layout, name, &value);
        assert!(
            report.contains(DERIVE_DERIVED),
            "`{name}={}` is not refused: {report}",
            Path::new(&value).display()
        );
    }
}

pub(super) fn run_core_ignorecase_is_gits_effective_answer_at_every_scope() {
    let tree = scratch("d7-ignorecase-scopes");
    let global = tree.path().join("global.gitconfig");
    write_file(&global, b"[core]\n\tignorecase = true\n");
    let challenges: [(&str, Vec<(&str, OsString)>); 3] = [
        ("neutral", Vec::new()),
        (
            "global",
            vec![("GIT_CONFIG_GLOBAL", global.clone().into_os_string())],
        ),
        (
            "environment",
            vec![
                ("GIT_CONFIG_COUNT", OsString::from("1")),
                ("GIT_CONFIG_KEY_0", OsString::from("core.ignorecase")),
                ("GIT_CONFIG_VALUE_0", OsString::from("true")),
            ],
        ),
    ];
    for (scope, mut challenge) in challenges {
        let marker = tree.path().join(format!("ran-{scope}"));
        challenge.push((IGNORECASE_SCOPE, OsString::from(scope)));
        challenge.push((IGNORECASE_MARKER, marker.clone().into_os_string()));
        let status = super::fixture::run_challenged_replacement_witness_child(
            "workspace_manager::tests::core_ignorecase_helper",
            &challenge,
        );
        assert!(status.success(), "the `{scope}` child ended {status:?}");
        assert!(
            marker.exists(),
            "the `{scope}` child never reached the helper, so it measured nothing"
        );
    }
}

/// The directory a `neutral_git_config_planted_link_helper` child plants its
/// link in, which its parent also sets as the child's `TMPDIR`.
#[cfg(unix)]
const PLANTED_LINK_DIRECTORY: &str = "UPSTROKE_R4_PLANTED_LINK_DIRECTORY";

#[cfg(unix)]
pub(super) fn run_the_neutral_git_config_preserves_the_target_of_a_planted_link() {
    let tree = scratch("neutral-gitconfig-planted-link");
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "workspace_manager::tests::staging_and_scrub::neutral_git_config_planted_link_helper",
        &[
            ("TMPDIR", tree.path().as_os_str()),
            (PLANTED_LINK_DIRECTORY, tree.path().as_os_str()),
        ],
        std::time::Duration::from_secs(180),
    );
    assert!(
        ended.status.is_some_and(|status| status.success()) && ended.stdout.contains("1 passed"),
        "the planted-link child: {ended}"
    );
    let sentinel = tree.path().join("sentinel");
    let held = std::fs::read(&sentinel)
        .unwrap_or_else(|error| panic!("reading the sentinel {}: {error}", sentinel.display()));
    assert_eq!(
        held,
        b"seventeen bytes!\n",
        "the sentinel {} still holds its 17 bytes after the child",
        sentinel.display()
    );
}

#[cfg(unix)]
pub(super) fn run_neutral_git_config_planted_link_helper() {
    let Some(named) = crate::util::test_ambient::env_var_os(PLANTED_LINK_DIRECTORY) else {
        return;
    };
    let directory = PathBuf::from(named);
    assert_eq!(
        std::env::temp_dir(),
        directory,
        "this child's temporary directory is the one its parent named"
    );
    let sentinel = directory.join("sentinel");
    write_file(&sentinel, b"seventeen bytes!\n");
    // `link_directory` makes a plain symbolic link on Unix, so its target may
    // be a file as well as a directory.
    let planted = directory.join(format!("upstroke-neutral-gitconfig-{}", std::process::id()));
    super::fixture::link_directory(&sentinel, &planted);
    let config = super::fixture::neutral_git_config();
    let held = std::fs::read(&sentinel)
        .unwrap_or_else(|error| panic!("reading the sentinel {}: {error}", sentinel.display()));
    assert_eq!(
        held,
        b"seventeen bytes!\n",
        "the planted link {}'s target {} was written through",
        planted.display(),
        sentinel.display()
    );
    let written = std::fs::read(config).unwrap_or_else(|error| {
        panic!(
            "reading the neutral Git configuration {}: {error}",
            config.display()
        )
    });
    assert!(
        written.is_empty(),
        "the neutral Git configuration {} is empty",
        config.display()
    );
    assert_ne!(
        config.parent(),
        Some(directory.as_path()),
        "the neutral Git configuration {} is not directly in the temporary directory",
        config.display()
    );
}
