#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn every_composed_environment_disables_replacement_objects() {
    let mut rows = 0_usize;
    for case in KeyCase::ALL {
        let mut base = synthetic_base();
        base.push((
            os(NO_REPLACEMENT_OBJECTS.0),
            os("whatever-the-operator-exported"),
        ));
        let environment = HostEnvironment::with_base(base, *case);
        for role in ExecutionRole::all() {
            for overlay in [
                Vec::new(),
                vec![(NO_REPLACEMENT_OBJECTS.0.to_owned(), "0".to_owned())],
            ] {
                let composed = environment
                    .compose(
                        &role,
                        Some(&AgentId::new(claude::ADAPTER_ID)),
                        None,
                        &overlay,
                    )
                    .unwrap_or_else(|error| panic!("{role} ({case:?}) was refused: {error}"));
                assert_eq!(
                    value(&composed, NO_REPLACEMENT_OBJECTS.0, *case),
                    Some(OsStr::new(NO_REPLACEMENT_OBJECTS.1)),
                    "{role} ({case:?}, overlay {overlay:?}): the child would read \
                     whatever `git replace` points at the judged objects"
                );
                rows += 1;
            }
        }
    }
    assert_eq!(
        rows,
        5 * 2 * KeyCase::ALL.len(),
        "every role, both overlays"
    );
}

#[test]
fn the_v1_conductors_environment_confines_the_recorded_graph_to_its_repository() {
    let (_tree, repository) = managed_repository();
    let legacy = HostRunner::for_legacy_workspace(repository.clone());
    assert_eq!(
        legacy.environment().objects(),
        &ObjectGraph::RecordedIn(repository.clone()),
        "the environment `engine::run` and `engine::resume` install must read the objects \
         the repository holds, which is the graph `src/workspace.rs` writes the v0.1 \
         workspace and its gate snapshots from, and only in that repository"
    );
    let ours = repository.parameters().to_owned();
    let inherited = "'core.useReplaceRefs'='true'";
    let overlaid = "'core.useReplaceRefs'='true' 'color.ui'='false'";
    let mut rows = 0_usize;
    for case in KeyCase::ALL {
        let spelling = match case {
            KeyCase::Sensitive => CONFIG_PARAMETERS.to_owned(),
            KeyCase::Insensitive => CONFIG_PARAMETERS.to_ascii_lowercase(),
        };
        for (base_value, overlay_value, prefix) in [
            (None, None, None),
            (Some(""), None, None),
            (Some(inherited), None, Some(inherited)),
            (None, Some(overlaid), Some(overlaid)),
            (Some(inherited), Some(overlaid), Some(overlaid)),
        ] {
            let mut base = synthetic_base();
            if let Some(value) = base_value {
                base.push((os(&spelling), os(value)));
            }
            let overlay: Vec<(String, String)> = overlay_value
                .map(|value| vec![(CONFIG_PARAMETERS.to_owned(), value.to_owned())])
                .unwrap_or_default();
            let environment = HostEnvironment::with_base(base, *case)
                .reading(legacy.environment().objects().clone());
            for role in ExecutionRole::all() {
                let composed = environment
                    .compose(
                        &role,
                        Some(&AgentId::new(claude::ADAPTER_ID)),
                        None,
                        &overlay,
                    )
                    .unwrap_or_else(|error| panic!("{role} ({case:?}) was refused: {error}"));
                let mut expected = prefix.map(OsString::from).unwrap_or_default();
                if !expected.is_empty() {
                    expected.push(" ");
                }
                expected.push(&ours);
                assert_eq!(
                    value(&composed, CONFIG_PARAMETERS, *case),
                    Some(expected.as_os_str()),
                    "{role} ({case:?}, base {base_value:?}, overlay {overlay_value:?}): the \
                     includes must come after every inherited entry, because Git reads \
                     `GIT_CONFIG_PARAMETERS` after the counted pairs and the last value wins"
                );
                assert_eq!(
                    composed
                        .iter()
                        .filter(|(name, _)| case.same_key(name, OsStr::new(CONFIG_PARAMETERS)))
                        .count(),
                    1,
                    "{role} ({case:?}): one variable, however the base spelled it"
                );
                assert_eq!(
                    value(&composed, NO_REPLACEMENT_OBJECTS.0, *case),
                    None,
                    "{role} ({case:?}): the process-wide variable reaches every repository a \
                     role creates, which is the regression this policy replaces"
                );
                rows += 1;
            }
        }
    }
    assert_eq!(
        rows,
        5 * 5 * KeyCase::ALL.len(),
        "every role, every source, both key cases"
    );

    let mut base = synthetic_base();
    base.push((os(NO_REPLACEMENT_OBJECTS.0), os("the-operators-own")));
    let composed = HostEnvironment::with_base(base, KeyCase::current())
        .reading(legacy.environment().objects().clone())
        .compose(&ExecutionRole::Gate, None, None, &[])
        .expect("compose");
    assert_eq!(
        value(&composed, NO_REPLACEMENT_OBJECTS.0, KeyCase::current()),
        Some(OsStr::new("the-operators-own")),
        "an operator who exports the variable keeps it: the runner neither adds nor removes it"
    );
    for role in ExecutionRole::all() {
        let composed = legacy
            .environment()
            .compose(&role, Some(&AgentId::new(claude::ADAPTER_ID)), None, &[])
            .unwrap_or_else(|error| panic!("{role} was refused: {error}"));
        let parameters = value(&composed, CONFIG_PARAMETERS, legacy.environment().case())
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default();
        assert!(
            parameters.ends_with(&*ours.to_string_lossy()),
            "{role}: the constructor's own environment, over this process's base, ends with \
             the includes"
        );
    }
}

#[cfg(unix)]
#[test]
fn the_includes_refuse_a_common_directory_git_cannot_read_in_a_key() {
    let include = Path::new("/home/u/.upstroke/git/recorded-objects.gitconfig");
    let refused =
        ManagedRepository::new(Path::new("/srv/new\nline/.git"), include, GitdirRule::Posix)
            .expect_err("Git refuses a newline in a configuration key")
            .to_string();
    assert!(refused.contains("newline"), "{refused}");
    for (common, included) in [
        ("relative/.git", "/home/u/include"),
        ("/srv/repo/.git", "relative/include"),
    ] {
        let refused =
            ManagedRepository::new(Path::new(common), Path::new(included), GitdirRule::Posix)
                .expect_err("Git reads neither a relative condition nor a relative include")
                .to_string();
        assert!(refused.contains("absolute"), "{refused}");
    }
    let refused = ManagedRepository::new(
        Path::new("/srv/upstroke-no-such-repository/.git"),
        include,
        GitdirRule::Posix,
    )
    .expect_err("a directory that is not there cannot say whether it folds case")
    .to_string();
    assert!(
        refused.contains("in another case") && refused.contains("upstroke-no-such-repository"),
        "{refused}"
    );
}

#[test]
fn the_windows_rule_spells_a_path_as_git_for_windows_does() {
    for (canonical, spelled) in [
        (r"\\?\C:\Users\Me\repo\.git", "C:/Users/Me/repo/.git"),
        (
            r"\\?\UNC\server\share\repo\.git",
            "//server/share/repo/.git",
        ),
        (r"C:\Users\Me\repo\.git", "C:/Users/Me/repo/.git"),
        ("C:/Users/Me/repo/.git", "C:/Users/Me/repo/.git"),
    ] {
        assert_eq!(
            GitdirRule::Windows.spelling(canonical.as_bytes()),
            spelled.as_bytes(),
            "{canonical}"
        );
    }
    assert_eq!(
        GitdirRule::Posix.spelling(br"/srv/a\b/.git"),
        br"/srv/a\b/.git".to_vec(),
        "a Unix path is spelled as it is"
    );
    for rule in GitdirRule::ALL {
        assert_eq!(
            rule.keyword(),
            "gitdir:",
            "{rule:?}: `gitdir/i:` folds every component, whatever the directory holding it does"
        );
    }
    assert_eq!(
        GitdirRule::native(),
        if cfg!(windows) {
            GitdirRule::Windows
        } else {
            GitdirRule::Posix
        }
    );
    assert_eq!(GitdirRule::ALL.len(), 2);
}

#[test]
fn a_repository_whose_path_differs_from_the_managed_one_only_in_case_keeps_its_replacements() {
    let status = crate::workspace_manager::fixture::run_replacement_witness_child(
        "runner::host::tests::v1_case_sibling_helper",
    );
    assert!(
        status.success(),
        "the child scopes a v0.1 runner to `Repo` under each rule this platform's Git reads, \
         beside `repo`, and has its gates read both, and ended {status:?}"
    );
}

pub(super) const INHERITED_SELECTORS: [(&str, &str); 4] = [
    ("GIT_DIR", "/inherited/selected.git"),
    ("GIT_WORK_TREE", "/inherited/work"),
    ("GIT_IMPLICIT_WORK_TREE", "1"),
    ("GIT_INDEX_FILE", "/inherited/selected.git/index"),
];

pub(super) const KEPT_INHERITED: [(&str, &str); 16] = [
    ("GIT_OBJECT_DIRECTORY", "/inherited/objects"),
    ("GIT_ALTERNATE_OBJECT_DIRECTORIES", "/inherited/pool"),
    ("GIT_NAMESPACE", "tenant"),
    ("GIT_SHALLOW_FILE", "/inherited/shallow"),
    ("GIT_GRAFT_FILE", "/inherited/grafts"),
    ("GIT_REPLACE_REF_BASE", "refs/inherited-replace/"),
    ("GIT_PREFIX", "sub/"),
    ("GIT_CONFIG", "/inherited/config"),
    ("GIT_CONFIG_COUNT", "1"),
    ("GIT_CONFIG_KEY_0", "o3r.key"),
    ("GIT_CONFIG_VALUE_0", "value"),
    ("GIT_LITERAL_PATHSPECS", "1"),
    ("GIT_GLOB_PATHSPECS", "0"),
    ("GIT_NOGLOB_PATHSPECS", "0"),
    ("GIT_ICASE_PATHSPECS", "0"),
    ("GIT_ATTR_SOURCE", "HEAD"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CommonDirForm {
    Absent,
    Absolute,
    Relative,
}

pub(super) fn role_request(
    role: &ExecutionRole,
    workspace: &Path,
    command: CommandSpec,
    timeout: Duration,
) -> RunnerRequest {
    match role {
        ExecutionRole::Probe(ProbeTarget::Shell) => RunnerRequest {
            command,
            workspace: workspace.to_path_buf(),
            role: role.clone(),
            timeout,
            agent: None,
            invocation: shell_probe_invocation(),
            credential_profile: None,
        },
        ExecutionRole::Probe(ProbeTarget::Agent(agent)) => RunnerRequest {
            command,
            workspace: workspace.to_path_buf(),
            role: role.clone(),
            timeout,
            agent: Some(agent.clone()),
            invocation: InvocationId::probe(ProbeTarget::Agent(agent.clone()), 1)
                .expect("an agent probe's identity"),
            credential_profile: None,
        },
        ExecutionRole::Implement => crate::runner::worker_request(
            command,
            workspace.to_path_buf(),
            fixture_agent(),
            timeout,
            worker_invocation(),
        ),
        ExecutionRole::Gate => crate::runner::gate_request(
            command,
            workspace.to_path_buf(),
            timeout,
            gate_invocation(),
        ),
        ExecutionRole::Review => crate::runner::review_request(
            command,
            workspace.to_path_buf(),
            fixture_agent(),
            timeout,
            review_invocation(),
        ),
    }
}

pub(super) fn context_dump_request(
    role: &ExecutionRole,
    workspace: &Path,
    overlay: &[(String, String)],
) -> RunnerRequest {
    let mut env = vec![("UPSTROKE_ENV_DUMP".to_owned(), "1".to_owned())];
    env.extend(overlay.iter().cloned());
    let command = CommandSpec {
        program: std::env::current_exe()
            .expect("test executable")
            .to_string_lossy()
            .into_owned(),
        args: vec![
            "environment_dump_helper".to_owned(),
            "--ignored".to_owned(),
            "--nocapture".to_owned(),
        ],
        env,
        stdin: Vec::new(),
        settings_file: None,
    };
    role_request(role, workspace, command, Duration::from_secs(120))
}

pub(super) fn dumped_or_refused(
    runner: &HostRunner,
    request: &RunnerRequest,
) -> Result<Vec<String>, RunnerError> {
    let output = runner.run_blocking(request)?;
    assert_eq!(output.code, Some(0), "{output:?}");
    let body = output
        .stdout
        .split("<<ENV")
        .nth(1)
        .expect("the dump helper never ran")
        .split("ENV>>")
        .next()
        .expect("the dump was never terminated");
    Ok(body
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(ToOwned::to_owned)
        .collect())
}

pub(super) fn dumped_value<'a>(environment: &'a [String], name: &str) -> Option<&'a str> {
    environment.iter().find_map(|line| {
        line.strip_prefix(name)
            .and_then(|rest| rest.strip_prefix('='))
    })
}

pub(super) const fn keeps_the_inherited_context(legacy: bool, role: &ExecutionRole) -> bool {
    match role {
        ExecutionRole::Probe(_) => true,
        ExecutionRole::Implement => legacy,
        ExecutionRole::Gate | ExecutionRole::Review => false,
    }
}

#[cfg(unix)]
pub(super) fn tree_bytes(at: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    fn walk(at: &Path, into: &mut std::collections::BTreeMap<PathBuf, Vec<u8>>) {
        let Ok(metadata) = std::fs::symlink_metadata(at) else {
            return;
        };
        if metadata.file_type().is_symlink() {
            let link = std::fs::read_link(at).expect("a link's target");
            into.insert(at.to_path_buf(), link.into_os_string().into_encoded_bytes());
        } else if metadata.is_dir() {
            into.insert(at.to_path_buf(), Vec::new());
            for entry in std::fs::read_dir(at).expect("read a watched directory") {
                walk(&entry.expect("a directory entry").path(), into);
            }
        } else {
            into.insert(
                at.to_path_buf(),
                std::fs::read(at).expect("read a watched file"),
            );
        }
    }
    let mut bytes = std::collections::BTreeMap::new();
    walk(at, &mut bytes);
    bytes
}

#[cfg(unix)]
pub(super) fn own_administrative_directory(work_tree: &Path) -> PathBuf {
    let dotgit =
        std::fs::read_to_string(work_tree.join(".git")).expect("a linked work tree's .git");
    let target = dotgit
        .trim_end_matches('\n')
        .strip_prefix("gitdir: ")
        .expect("a gitfile");
    std::fs::canonicalize(work_tree.join(target)).expect("its administrative directory")
}

#[cfg(unix)]
pub(super) fn printed_path(cwd: &Path, output: &ProcessOutput) -> Option<PathBuf> {
    let printed = output.stdout.strip_suffix('\n').unwrap_or(&output.stdout);
    (output.code == Some(0))
        .then(|| std::fs::canonicalize(cwd.join(printed)).ok())
        .flatten()
}

#[cfg(unix)]
fn git_spec(args: &[&str]) -> CommandSpec {
    args.iter()
        .fold(CommandSpec::new("git"), |spec, arg| spec.arg(*arg))
}

#[cfg(unix)]
pub(super) fn slot_role(
    runner: &HostRunner,
    role: &ExecutionRole,
    slot: &Path,
    args: &[&str],
) -> ProcessOutput {
    runner
        .run_blocking(&role_request(
            role,
            slot,
            git_spec(args),
            Duration::from_secs(60),
        ))
        .unwrap_or_else(|error| panic!("{role} in {}: {args:?}: {error}", slot.display()))
}

#[cfg(unix)]
pub(super) fn single_quoted_for_sh(text: &OsStr) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;

    let mut quoted = vec![b'\''];
    for byte in text.as_bytes() {
        if *byte == b'\'' {
            quoted.extend_from_slice(b"'\\''");
        } else {
            quoted.push(*byte);
        }
    }
    quoted.push(b'\'');
    quoted
}
