#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::PathBuf;

use super::{
    create_dir, git, neutral_git_config, run_challenged_replacement_witness_child, scratch,
    write_file,
};

// -----------------------------------------------------------------------
// The ambient controls over `refs/replace/*`
// -----------------------------------------------------------------------

/// Removed outright from a Git child that measures replacement behaviour:
/// each of these decides that behaviour by its **presence**, or hands the
/// child a path or a ref namespace the fixture did not write.
///
/// `GIT_NO_REPLACE_OBJECTS` and `GIT_REPLACE_REF_BASE` are `git-replace(1)`'s
/// and `git(1)`'s own; `GIT_CONFIG_PARAMETERS` is the undocumented variable
/// Git itself uses to propagate `-c` into its subprocesses, and it reaches
/// `core.useReplaceRefs` exactly as `-c` does; `GIT_CONFIG` redirects
/// `git config`'s **writes**, so a fixture that pins a key with it set would
/// pin it in the operator's file and not in its own repository.
///
/// `GIT_TEMPLATE_DIR` is the seventeenth mechanism, and the one that says why
/// the enumeration is no longer what correctness rests on: it was found by a
/// reviewer within the hour of the previous sixteen being written down.
/// Measured on git 2.43.0, `git init` copies a template's `config` **into the
/// new repository**, above everything `git init` itself writes there, so a
/// template naming `[core] useReplaceRefs = false` decides the question for a
/// repository the fixture created and never asked -- and it does it at
/// creation, which no later environment neutralisation can undo. The same
/// value arrives through `init.templateDir` in a global or system file
/// (measured), and that half is closed by the two pins below.
pub(crate) const REPLACEMENT_CONTROLS_REMOVED: &[&str] = &[
    "GIT_NO_REPLACE_OBJECTS",
    "GIT_REPLACE_REF_BASE",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG",
    "GIT_TEMPLATE_DIR",
];

/// Removed by prefix: the indexed configuration pairs, every index of them.
///
/// **The claim this carried until round 4 was an artefact of the environment it
/// was measured in, and is corrected rather than left standing.** It said that
/// on git 2.43.0 a lone `GIT_CONFIG_KEY_0`/`GIT_CONFIG_VALUE_0` takes effect
/// with `GIT_CONFIG_COUNT` absent. It does not: measured 2026-09-12 with the
/// count genuinely unset, `git config --get core.useReplaceRefs` exits `1` and
/// prints nothing, and exits `0` printing `false` with the count at `1`. What
/// made the earlier reading come out the other way is that this box's build
/// wrapper exports `GIT_CONFIG_COUNT=1` and an indexed pair of its own into
/// every `cargo test` it runs, so the "uncounted" pair was counted by an
/// inherited count nobody had taken away. `git-config(1)` describes the
/// documented behaviour and git 2.43.0 has it.
///
/// What closes the vector is the `GIT_CONFIG_COUNT=0` pin below, and these
/// removals are a second, independent way: measured on git 2.43.0, emptying
/// this list leaves the grid green, so it is defence in depth and not the
/// load-bearing half. They also close the case the pin cannot -- a pair set on
/// the `Command` itself rather than inherited, which the sweep over this
/// process's environment would not see.
pub(crate) const REPLACEMENT_CONTROL_PREFIXES: &[&str] = &["GIT_CONFIG_KEY_", "GIT_CONFIG_VALUE_"];

/// Pinned to a fixed value rather than removed, because an absent value is
/// not a neutral one: absent `GIT_CONFIG_GLOBAL` means *read `$HOME`'s and
/// `$XDG_CONFIG_HOME`'s*, and absent `GIT_CONFIG_COUNT` means *read whatever
/// indexed pairs are there*.
///
/// The two file variables are pinned at a file this process wrote empty, so
/// no `[core] useReplaceRefs`, and no `include.path`/`includeIf` reaching
/// one, survives at either level -- including at `git init`, where a global
/// `init.templateDir` otherwise copies a `config` **into the new repository**
/// and lands below every later `git config` (measured). With both pinned,
/// `git config --show-scope --list` reports `command` and `local` and nothing
/// else (measured), which is the whole claim.
///
/// `GIT_CONFIG_NOSYSTEM` is redundant while `GIT_CONFIG_SYSTEM` is pinned --
/// git(1) says setting the latter means the build-time system file is not
/// read, and the scope listing above confirms it. It is pinned anyway so that
/// neither variable is alone in carrying the claim. The grid does go red when
/// it is dropped, but that is `assert_replacement_controls_pinned`'s own
/// precondition failing, not a measured vector; do not read it as evidence
/// this one is load-bearing.
pub(crate) const REPLACEMENT_CONTROLS_PINNED: &[&str] = &[
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_SYSTEM",
    "GIT_CONFIG_NOSYSTEM",
];

/// [`REPLACEMENT_CONTROLS_PINNED`] with the values they are pinned to.
pub(crate) fn pinned_replacement_controls() -> Vec<(&'static str, OsString)> {
    let neutral = neutral_git_config().as_os_str().to_owned();
    vec![
        ("GIT_CONFIG_COUNT", OsString::from("0")),
        ("GIT_CONFIG_GLOBAL", neutral.clone()),
        ("GIT_CONFIG_SYSTEM", neutral),
        ("GIT_CONFIG_NOSYSTEM", OsString::from("1")),
    ]
}

/// Whether `key` is one of the enumerated ambient controls, under either
/// name rule: Windows matches environment keys case-insensitively, so a
/// filter that matched only the documented spelling would pass
/// `git_no_replace_objects` straight through on that leg of the matrix.
pub(crate) fn is_ambient_replacement_control(key: &OsStr) -> bool {
    let name = key.to_string_lossy().to_ascii_uppercase();
    REPLACEMENT_CONTROLS_REMOVED.contains(&name.as_str())
        || REPLACEMENT_CONTROLS_PINNED.contains(&name.as_str())
        || REPLACEMENT_CONTROL_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

/// This process's environment as [`super::without_ambient_replacement_controls`]
/// would leave it, for a boundary that takes a base rather than a `Command`.
pub(crate) fn environment_without_ambient_replacement_controls() -> Vec<(OsString, OsString)> {
    let mut base: Vec<(OsString, OsString)> = crate::util::test_ambient::env_vars_os()
        .into_iter()
        .filter(|(key, _)| !is_ambient_replacement_control(key))
        .collect();
    for (key, value) in pinned_replacement_controls() {
        base.push((OsString::from(key), value));
    }
    base
}

/// Every enumerated control this process still carries, with its value, for
/// a diagnostic that says what the environment actually was.
///
/// **Every indexed key, every indexed value and `GIT_CONFIG_PARAMETERS` carry
/// their value redacted, and that is not caution.** This box's build wrapper
/// derives `GIT_CONFIG_COUNT=1`,
/// `GIT_CONFIG_KEY_0=http.https://github.com/.extraHeader` and a
/// `GIT_CONFIG_VALUE_0` holding a GitHub personal access token, and exports all
/// three into every `cargo test` it runs (measured 2026-09-12). A diagnostic
/// that prints an enumerated control's value therefore prints that token into a
/// failing test's output, and into CI's log, the first time one of these
/// assertions fires.
///
/// The keys are redacted with the values because a Git configuration key can
/// hold a credential as well: Git accepts `url.<base>.insteadOf` with any URL
/// as `<base>`, so a key of the form `url.https://<token>@<host>/.insteadOf`
/// carries a token in its URL's user part. Every name that starts with a member
/// of [`REPLACEMENT_CONTROL_PREFIXES`] is redacted, through that constant
/// itself, so what is redacted here and what is enumerated as a control cannot
/// drift apart. `GIT_CONFIG_PARAMETERS` is redacted for the same reason: it is
/// how Git propagates `-c` to its own subprocesses, so it carries the same
/// pairs, keys and values both. The length is kept, because "set and empty" and
/// "set to something" are different diagnoses.
pub(crate) fn ambient_replacement_controls() -> Vec<String> {
    let mut seen: Vec<String> = crate::util::test_ambient::env_vars_os()
        .into_iter()
        .filter(|(key, _)| is_ambient_replacement_control(key))
        .map(|(key, value)| {
            let name = key.to_string_lossy().into_owned();
            if carries_a_credential(&key) {
                format!("{name}=<redacted, {} bytes>", value.len())
            } else {
                format!("{name}={}", value.to_string_lossy())
            }
        })
        .collect();
    seen.sort();
    seen
}

/// Whether `key`'s **value** may be a credential -- a Git configuration key
/// included -- and so must never reach a panic message. See
/// [`ambient_replacement_controls`] for the measurement.
fn carries_a_credential(key: &OsStr) -> bool {
    let name = key.to_string_lossy().to_ascii_uppercase();
    name == "GIT_CONFIG_PARAMETERS"
        || REPLACEMENT_CONTROL_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

/// Refuse to measure replacement behaviour in a process that still carries an
/// ambient control over it, and then refuse again on the evidence.
///
/// The first half is the enumeration by name: nothing in
/// [`REPLACEMENT_CONTROLS_REMOVED`] survived, `GIT_CONFIG_COUNT` is the `0`
/// that closes the indexed pairs whatever indices are present, and the two
/// configuration files are files this process can see and that are **empty**
/// -- their *paths* are per-process, so what a child checks is what they hold
/// and never which path the parent chose.
///
/// The second half is [`assert_replacement_refs_are_live`], which is the one
/// that does not depend on the list being complete.
pub(crate) fn assert_replacement_controls_pinned(tag: &str) {
    for key in REPLACEMENT_CONTROLS_REMOVED {
        assert!(
            crate::util::test_ambient::env_var_os(key).is_none(),
            "`{tag}`: `{key}` reached this process, and the reads it governs \
             would answer about the environment rather than about the code \
             under test: {:?}",
            ambient_replacement_controls()
        );
    }
    assert_eq!(
        crate::util::test_ambient::env_var_os("GIT_CONFIG_COUNT").as_deref(),
        Some(OsStr::new("0")),
        "`{tag}`: `GIT_CONFIG_COUNT` must be pinned at `0`; absent, a lone \
         `GIT_CONFIG_KEY_0` still takes effect (measured on git 2.43.0): {:?}",
        ambient_replacement_controls()
    );
    assert!(
        crate::util::test_ambient::env_var_os("GIT_CONFIG_NOSYSTEM").is_some(),
        "`{tag}`: `GIT_CONFIG_NOSYSTEM` must be pinned: {:?}",
        ambient_replacement_controls()
    );
    for key in ["GIT_CONFIG_GLOBAL", "GIT_CONFIG_SYSTEM"] {
        let Some(path) = crate::util::test_ambient::env_var_os(key) else {
            panic!(
                "`{tag}`: `{key}` must be pinned at an empty file, or the level \
                 it names -- and every `include.path` reaching one -- decides \
                 what this process measures: {:?}",
                ambient_replacement_controls()
            );
        };
        let path = PathBuf::from(path);
        let bytes = fs::read(&path).unwrap_or_else(|error| {
            panic!(
                "`{tag}`: reading the pinned `{key}` at {}: {error}",
                path.display()
            )
        });
        assert!(
            bytes.is_empty(),
            "`{tag}`: the pinned `{key}` at {} is not empty, so it is not neutral",
            path.display()
        );
    }
    assert_replacement_refs_are_live(tag);
}

/// What a probe found when it asked whether `refs/replace/*` is honoured.
///
/// A verdict rather than a panic because two of its answers are *evidence* --
/// the grid's controlled leg wants to be told that a treatment really did
/// disable replacements -- and because the third thing that can happen, a
/// `git` command failing outright, must never be counted as either. See
/// [`replacement_liveness`].
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ReplacementLiveness {
    /// `git replace` wrote under `refs/replace/` and a child read through it.
    Live,
    /// `git replace` wrote somewhere else, so this process is not speaking
    /// about the namespace the design and the finding name.
    RefsElsewhere { found: String },
    /// The refs are where they belong and a child ignored them.
    NotHonoured { read: String },
}

/// The exit status the grid's probe helper uses for
/// [`ReplacementLiveness::RefsElsewhere`] and
/// [`ReplacementLiveness::NotHonoured`].
///
/// Distinct from `0` (live) and from the `101` a panicking `git` helper gives,
/// so a caller can tell *the treatment disabled replacements* from *the setup
/// never ran*. A grid that cannot tell them apart credits a malformed
/// configuration file as evidence of replacement suppression, which is what the
/// include-path row did with a backslash in `TMPDIR` (PR #271, round 3).
pub(crate) const REPLACEMENT_DISABLED_EXIT: i32 = 3;

/// Measure -- in **this process's** environment, over a throwaway repository
/// -- whether a Git child still honours `refs/replace/*`.
///
/// The enumeration above is a list of names, and a list of names is exactly
/// what cost this pull request three rounds: a witness sensitive to one vector
/// and blind to the next passes silently. This is the closure that does not
/// depend on the list being complete, and every replacement witness in the
/// crate runs it before it measures anything, so a control nobody enumerated
/// costs a loud failure rather than a false green.
///
/// The child is `read_only_git`'s and `HostEnvironment::from_process`'s own
/// child: both inherit this process's environment, less the work-tree context a
/// Git child or a role in a work tree the engine made sheds there, the four
/// selectors, and with a relative `GIT_COMMON_DIR` given as the absolute path it
/// names at the started checkout, which is why measuring this process is
/// measuring theirs.
///
/// **Every `git` here runs in this process's environment, `git init`
/// included.** That is deliberate, and it is what closes `GIT_TEMPLATE_DIR`
/// honestly rather than by exclusion: a template writes its `config` into the
/// repository at creation, so a probe whose own `init` were neutralised would
/// build a clean instrument, report `Live`, and say nothing about the
/// repositories the witness then builds. The probe pins no repository-local
/// `core.useReplaceRefs` for the same reason -- a local pin would outrank the
/// operator's `~/.gitconfig` and hide a control this exists to find.
pub(crate) fn replacement_liveness(tag: &str) -> ReplacementLiveness {
    let tree = scratch(&format!("replacement-live-{tag}"));
    let repo = tree.path().join("repo");
    create_dir(&repo);
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.email", "tests@upstroke.local"]);
    git(&repo, &["config", "user.name", "upstroke tests"]);
    git(&repo, &["config", "core.autocrlf", "false"]);
    git(&repo, &["config", "core.eol", "lf"]);

    write_file(&repo.join("probe.txt"), b"recorded\n");
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "recorded"]);
    let recorded = git(&repo, &["rev-parse", "HEAD"]);

    write_file(&repo.join("probe.txt"), b"replacing\n");
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "replacing"]);
    let replacing = git(&repo, &["rev-parse", "HEAD"]);
    assert_ne!(recorded, replacing, "two distinct commits");

    git(&repo, &["replace", &recorded, &replacing]);
    let found = git(
        &repo,
        &["for-each-ref", "--format=%(refname)", "refs/replace/"],
    );

    if found == format!("refs/replace/{recorded}") {
        let read = git(&repo, &["show", &format!("{recorded}:probe.txt")]);
        if read == "replacing" {
            ReplacementLiveness::Live
        } else {
            ReplacementLiveness::NotHonoured { read }
        }
    } else {
        ReplacementLiveness::RefsElsewhere { found }
    }
}

/// [`replacement_liveness`], as the precondition a witness states before it
/// trusts anything it measures.
pub(crate) fn assert_replacement_refs_are_live(tag: &str) {
    let controls = ambient_replacement_controls();
    match replacement_liveness(tag) {
        ReplacementLiveness::Live => {}
        ReplacementLiveness::RefsElsewhere { found } => panic!(
            "`{tag}`: `git replace` wrote `{found}` rather than under \
             `refs/replace/`, so this process is not speaking about the \
             namespace the design and the finding name. `GIT_REPLACE_REF_BASE` \
             moves it, and a probe that writes and reads through the same moved \
             base would answer yes to a question it was not asked. The \
             enumerated controls this process carries are {controls:?}"
        ),
        ReplacementLiveness::NotHonoured { read } => panic!(
            "`{tag}`: this process cannot witness replacement isolation, \
             because a Git child of it does not honour `refs/replace/*` in the \
             first place -- it read `{read}` where the replacing object says \
             `replacing`. The enumerated controls it carries are {controls:?}; \
             if none of them explains this, the enumeration in \
             `REPLACEMENT_CONTROLS_REMOVED` and `REPLACEMENT_CONTROLS_PINNED` \
             is missing a mechanism, and closing it is the fix -- never \
             weakening this check"
        ),
    }
}

/// Where a replacement witness tells its helper to do the work.
///
/// Guarded by a variable because each helper is `#[ignore]`, and a run with
/// `--include-ignored` would otherwise execute its body in a process that still
/// carries whatever the machine exported -- which is the one environment a
/// replacement witness must never be measured in.
pub(crate) const REPLACEMENT_WITNESS: &str = "UPSTROKE_PR271_REPLACEMENT_WITNESS";

/// Run this test binary again at `test`, `--exact --ignored`, with **every**
/// ambient control over `refs/replace/*` taken away from the child, and return
/// its exit status.
///
/// [`super::run_kill_child`] sets variables; this one takes away the ones that would
/// make a witness pass for the wrong reason. `Command` inherits the parent's
/// environment, so a suite run under an exported `GIT_NO_REPLACE_OBJECTS=1` --
/// which is what this pull request makes upstroke's own gates supply -- would
/// hand the child the protection the child exists to prove the code installs.
/// Round 2 removed that one variable and the reviewer reached the same silent
/// pass through `core.useReplaceRefs=false` instead, so what is removed here is
/// the enumeration [`super::without_ambient_replacement_controls`] carries, and the
/// child measures what is left before it trusts it.
///
/// Convenience wrapper over [`run_challenged_replacement_witness_child`] with no
/// extra challenge variables. Witnesses in `gates::tests` and
/// `workspace::tests::replacements_and_census` keep their ignored helpers in
/// the same module. Witnesses in `workspace_manager::tests::snapshots_and_diffs`,
/// `engine::tests::legacy_interaction::replacement_witnesses`,
/// `engine::tests::topology_public::git_env_and_object_graph`, and
/// `runner::host::tests::recorded_graph_and_context` use ignored helpers
/// defined in their respective parent modules.
pub(crate) fn run_replacement_witness_child(test: &str) -> std::process::ExitStatus {
    run_challenged_replacement_witness_child(test, &[])
}
