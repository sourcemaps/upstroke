#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::gate_worktree_probe::probe_git_past_another_registrations_write;
use super::*;

/// The repository a role creates inside its own working directory. Its name is
/// short because Windows' `MAX_PATH` is 260 characters and a gate's working
/// directory is the product's snapshot, nested in the private root at
/// `runs/<ULID>/gate-worktrees/worktrees/upstroke-gates-<pid>-<ULID>`: the
/// longest path Git writes in it, `.git/refs/replace/<40 hex>.lock`, is checked
/// against [`WINDOWS_MAX_PATH`] as the `path-budget` record, so a name that grows
/// fails there, with the length, before Git's "Filename too long".
const INSIDE_FIXTURE: &str = "fx";

/// Windows' `MAX_PATH`, 260 characters with the terminating null.
const WINDOWS_MAX_PATH: usize = 260;

fn probe_fixture(parent: &Path, name: &str) -> Result<String, String> {
    let fixture = parent.join(name);
    let read = (|| {
        fs_create_dir_all(&fixture).map_err(|error| error.to_string())?;
        let git = |args: &[&str]| probe_git(&fixture, args).map(|out| out.trim().to_owned());
        git(&["init", "-q"])?;
        fs_write(fixture.join("f.txt"), "recorded\n").map_err(|error| error.to_string())?;
        git(&["add", "f.txt"])?;
        // `maintenance.autoDetach=false` works around
        // PR326-MACOS-A-DAEMONIZING-DESCENDANT-HANGS-UP-THE-ROLE, owner ruling
        // 2026-09-28: a commit whose auto-maintenance detaches forks, exits and
        // calls setsid, and on macOS the role that ran it then dies of SIGHUP.
        // The witnesses avoid that trigger; the defect is filed, not absent.
        git(&[
            "-c",
            "user.name=probe",
            "-c",
            "user.email=probe@upstroke.local",
            "-c",
            "maintenance.autoDetach=false",
            "commit",
            "-q",
            "-m",
            "recorded",
        ])?;
        let recorded = git(&["rev-parse", "HEAD:f.txt"])?;
        fs_write(fixture.join("replacing.txt"), "replacing\n")
            .map_err(|error| error.to_string())?;
        let replacing = git(&["hash-object", "-w", "replacing.txt"])?;
        git(&["replace", &recorded, &replacing])?;
        git(&["cat-file", "-p", &recorded])
    })();
    let _ = fs_remove_dir_all(&fixture);
    read
}

fn v1_role_probe(role: &str) {
    let Some(dir) = crate::util::test_ambient::env_var_os(ROLE_PROBE) else {
        return;
    };
    let dir = PathBuf::from(dir);
    let spec = fs::read_to_string(dir.join("spec")).expect("the spec the witness wrote");
    let here = std::env::current_dir().expect("this role's working directory");
    let mut record: Vec<String> = Vec::new();
    let mut note = |check: &str, ok: bool, detail: String| {
        let verdict = if ok { "ok" } else { "FAIL" };
        record.push(format!("{role} {check} {verdict} {detail}"));
    };
    note(
        "variable",
        crate::util::test_ambient::env_var_os("GIT_NO_REPLACE_OBJECTS").is_none(),
        "GIT_NO_REPLACE_OBJECTS is not in this role's environment".to_owned(),
    );
    if role == "gate" && spec.lines().any(|line| line == "worktree true") {
        let set = probe_git_past_another_registrations_write(
            &here,
            &["config", "--worktree", "core.useReplaceRefs", "true"],
        );
        note("worktree-true", set.is_ok(), format!("{set:?}"));
    }
    let trimmed = |read: Result<String, String>| read.map(|out| out.trim().to_owned());
    for line in spec.lines() {
        let (kind, rest) = line.split_once(' ').unwrap_or((line, ""));
        let (first, second) = rest.split_once(' ').unwrap_or((rest, ""));
        match kind {
            "include" => {
                let origin = probe_git(
                    &here,
                    &[
                        "config",
                        "-z",
                        "--show-origin",
                        "--get",
                        "core.useReplaceRefs",
                    ],
                );
                let expected = format!("file:{}\0false\0", rest.replace('\\', "/"));
                let read = origin.clone().map(|origin| origin.replace('\\', "/"));
                note("include", read == Ok(expected), format!("{origin:?}"));
            }
            "blob" => {
                let read = trimmed(probe_git(&here, &["cat-file", "-p", first]));
                note("blob", read.as_deref() == Ok(second), format!("{read:?}"));
            }
            "tree" => {
                let read = trimmed(probe_git(
                    &here,
                    &["rev-parse", &format!("{first}:inner.txt")],
                ));
                note("tree", read.as_deref() == Ok(second), format!("{read:?}"));
            }
            "commit" => {
                let read = trimmed(probe_git(&here, &["log", "-1", "--format=%s", first]));
                note("commit", read.as_deref() == Ok(second), format!("{read:?}"));
            }
            "candidate" if role == "worker" => {
                fs_write(here.join("candidate.txt"), format!("{first}\n"))
                    .expect("the worker's candidate");
                let replacing = dir.join(format!("replacing-{}", std::process::id()));
                fs_write(&replacing, format!("{second}\n")).expect("the replacing content");
                let recorded = trimmed(probe_git(&here, &["hash-object", "-w", "candidate.txt"]));
                let replacement = trimmed(probe_git(
                    &here,
                    &["hash-object", "-w", &replacing.to_string_lossy()],
                ));
                let installed = match (&recorded, &replacement) {
                    (Ok(recorded), Ok(replacement)) => {
                        probe_git(&here, &["replace", "-f", recorded, replacement])
                    }
                    _ => Err(format!("{recorded:?} {replacement:?}")),
                };
                note(
                    "candidate-replaced",
                    installed.is_ok(),
                    format!("{installed:?}"),
                );
                let read = match &recorded {
                    Ok(recorded) => trimmed(probe_git(&here, &["cat-file", "-p", recorded])),
                    Err(error) => Err(error.clone()),
                };
                note(
                    "candidate",
                    read.as_deref() == Ok(first),
                    format!("{read:?}"),
                );
            }
            "candidate" => {
                let read = trimmed(probe_git(&here, &["show", "HEAD:candidate.txt"]));
                note(
                    "candidate",
                    read.as_deref() == Ok(first),
                    format!("{read:?}"),
                );
                let recorded = trimmed(probe_git(&here, &["hash-object", "candidate.txt"]));
                let listed = trimmed(probe_git(&here, &["replace", "-l"]));
                note(
                    "candidate-replacement-installed",
                    matches!((&recorded, &listed), (Ok(id), Ok(list)) if list.lines().any(|line| line == id)),
                    format!("{recorded:?} in {listed:?}"),
                );
                let diff = probe_git(&here, &["diff", "--quiet", "--exit-code", "HEAD"]);
                note("diff", diff.is_ok(), format!("{diff:?}"));
                let status = trimmed(probe_git(&here, &["status", "--porcelain"]));
                note("status", status.as_deref() == Ok(""), format!("{status:?}"));
            }
            "worktree" => {}
            _ => note(
                "spec",
                false,
                format!("a spec line this probe cannot read: {line:?}"),
            ),
        }
    }
    let outside = format!("fixture-{role}-{}", std::process::id());
    for (place, parent, name) in [
        ("inside", here.clone(), INSIDE_FIXTURE),
        ("outside", dir.join("fixtures"), outside.as_str()),
    ] {
        if place == "inside" {
            let deepest = parent
                .join(name)
                .join(".git")
                .join("refs")
                .join("replace")
                .join(format!("{}.lock", "0".repeat(40)));
            let length = deepest.to_string_lossy().chars().count();
            note(
                "path-budget",
                !cfg!(windows) || length < WINDOWS_MAX_PATH,
                format!("{length} {}", deepest.display()),
            );
        }
        let read = probe_fixture(&parent, name);
        note(
            &format!("fixture-{place}"),
            read.as_deref() == Ok("replacing"),
            format!("{read:?}"),
        );
    }
    let failed = record.iter().any(|line| line.contains(" FAIL "));
    let log = dir.join("log");
    fs_create_dir_all(&log).expect("the record's directory");
    fs_write(
        log.join(format!(
            "{role}-{}-{}",
            std::process::id(),
            crate::ulid::ulid()
        )),
        record.join("\n") + "\n",
    )
    .expect("the record");
    if role == "gate" && failed {
        std::process::exit(1);
    }
}

pub(super) fn run_v1_role_probe_worker() {
    v1_role_probe("worker");
}

pub(super) fn run_v1_role_probe_gate() {
    v1_role_probe("gate");
}

pub(super) fn run_v1_role_probe_reviewer() {
    if crate::util::test_ambient::env_var_os(ROLE_PROBE).is_none() {
        return;
    }
    v1_role_probe("reviewer");
    write_all_to(
        &mut std::io::stdout(),
        format!("{REVIEW_MARKER}\n").as_bytes(),
    )
    .expect("the review marker");
}
