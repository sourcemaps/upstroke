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
