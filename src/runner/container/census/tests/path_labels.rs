#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[cfg(unix)]
use super::super::DiscoveredBy;
use super::super::{LABEL_FILTER, ReaperContainerScope, private_root_label};
#[cfg(unix)]
use super::helpers::{Harness, INC_3, REPO_KEY_B, RUN_B, RUN_C, agent_probe, fresh};
use super::helpers::{INC_1, INC_2, Owner, REPO_KEY_A, RUN_A, shell_probe};
#[cfg(unix)]
use super::{Present, seed};
use crate::runner::container::intent::{
    LABEL_INCARNATION, LABEL_PRIVATE_ROOT, decode_path_label, path_label,
};
#[cfg(unix)]
use crate::runner::container::runtime::Liveness;

pub(super) fn the_private_root_label_this_census_filters_on_is_the_one_the_intent_writes() {
    const EXPECTED: &[(&str, &str)] = &[
        ("/srv/upstroke/private", "/srv/upstroke/private"),
        ("/tmp/a b/c", "/tmp/a%20b/c"),
        ("/srv/a;b", "/srv/a%3Bb"),
        ("/srv/a,b", "/srv/a%2Cb"),
        ("/srv/a=b", "/srv/a%3Db"),
        ("/srv/a%b", "/srv/a%25b"),
        ("/srv/a%5Cb", "/srv/a%255Cb"),
        ("/srv/caf\u{e9}", "/srv/caf%C3%A9"),
    ];
    for (root, expected) in EXPECTED {
        let root = PathBuf::from(root);
        assert_eq!(
            private_root_label(&root),
            *expected,
            "the label encoding of {} moved",
            root.display()
        );
        let record = Owner::new(RUN_A, INC_1, REPO_KEY_A).record(&shell_probe());
        let written = record.labels(&root);
        assert_eq!(
            written.get(LABEL_PRIVATE_ROOT).map(String::as_str),
            Some(*expected),
            "the census's filter value and the funnel's label disagree for {}",
            root.display()
        );
    }

    let backslash = private_root_label(Path::new(r"/srv/a\b"));
    if cfg!(windows) {
        assert_eq!(backslash, "/srv/a/b");
    } else {
        assert_eq!(backslash, "/srv/a%5Cb");
    }
    let record = Owner::new(RUN_A, INC_1, REPO_KEY_A).record(&shell_probe());
    assert_eq!(
        record
            .labels(Path::new(r"/srv/a\b"))
            .get(LABEL_PRIVATE_ROOT)
            .map(String::as_str),
        Some(backslash.as_str())
    );
}

pub(super) fn the_private_root_label_is_injective_over_hostile_roots() {
    let base = Path::new("/srv/private");

    let universal = [
        "a/b",
        "a%5Cb",
        "a%2Fb",
        "a;b",
        "a,b",
        "a=b",
        "a b",
        "a%b",
        "a%25b",
        "caf\u{e9}",
        "a\u{fffd}b",
        "ab",
    ];
    let roots: Vec<PathBuf> = universal.iter().map(|leaf| base.join(leaf)).collect();
    assert_eq!(
        roots.iter().collect::<BTreeSet<_>>().len(),
        universal.len(),
        "the fixture itself must carry {} distinct roots",
        universal.len()
    );
    let labels: BTreeSet<String> = roots.iter().map(|root| private_root_label(root)).collect();
    assert_eq!(
        labels.len(),
        universal.len(),
        "{} distinct roots rendered to {} distinct labels; a census authorized for one of the \
         colliding roots queries and reclaims the other's containers: {:#?}",
        universal.len(),
        labels.len(),
        roots
            .iter()
            .map(|root| (root.display().to_string(), private_root_label(root)))
            .collect::<Vec<_>>()
    );

    #[cfg(unix)]
    {
        let with_backslash = base.join(r"a\b");
        let with_slash = base.join("a").join("b");
        assert_ne!(with_backslash, with_slash);
        assert_ne!(
            private_root_label(&with_backslash),
            private_root_label(&with_slash),
            "`<base>/a\\b` and `<base>/a/b` are different directories on Unix and must not be \
             one world"
        );
    }
    #[cfg(windows)]
    {
        assert_eq!(
            private_root_label(&base.join(r"a\b")),
            private_root_label(&base.join("a").join("b")),
            "on Windows both spellings name one directory, so one label is correct"
        );
    }

    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;
        let ill_formed: Vec<PathBuf> = [b"/srv/private/a\xffb".as_slice(), b"/srv/private/a\xfeb"]
            .iter()
            .map(|bytes| PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
            .collect();
        let mut rendered: BTreeSet<String> = ill_formed
            .iter()
            .map(|root| private_root_label(root))
            .collect();
        assert_eq!(rendered.len(), 2, "two ill-formed roots, two labels");
        rendered.insert(private_root_label(&base.join("a\u{fffd}b")));
        assert_eq!(
            rendered.len(),
            3,
            "an ill-formed root and a root that really contains U+FFFD are different roots"
        );
    }

    for root in &roots {
        let label = private_root_label(root);
        assert!(
            !label.contains([',', '=', '\n', '\r']),
            "`{label}` would change what `--filter label=…` selects"
        );
    }
}

pub(super) fn the_reapers_container_selector_names_the_incarnation_and_not_the_root_alone() {
    let roots = [Path::new("/srv/a"), Path::new("/srv/b")];
    let incarnations = [INC_1, INC_2];
    let mut rendered = BTreeSet::new();
    for root in roots {
        for incarnation in incarnations {
            let scope =
                ReaperContainerScope::new("/usr/bin/docker", root, incarnation).expect("a scope");
            let argv = scope.list_argv();
            assert_eq!(argv[0], "/usr/bin/docker");
            assert_eq!(argv[1], "ps");
            assert!(
                argv.contains(&"--all".to_owned()),
                "an exited container still holds its name, its labels and its layer: {argv:?}"
            );
            let filters: Vec<&String> = argv
                .iter()
                .filter(|argument| argument.starts_with("label="))
                .collect();
            assert_eq!(filters.len(), 2, "{argv:?}");
            assert!(filters.contains(&&format!(
                "label={LABEL_PRIVATE_ROOT}={}",
                private_root_label(root)
            )));
            assert!(filters.contains(&&format!("label={LABEL_INCARNATION}={incarnation}")));
            assert_eq!(
                filters.iter().collect::<BTreeSet<_>>().len(),
                2,
                "two filters carrying one value is one filter"
            );
            rendered.insert(argv.join(" "));
        }
    }
    assert_eq!(
        rendered.len(),
        4,
        "two roots and two incarnations, varied independently, must give four distinct \
         selectors; a selector that dropped either component gives two"
    );

    let scope = ReaperContainerScope::new("docker", roots[0], INC_1).expect("a scope");
    assert_eq!(scope.kill_argv("abc"), vec!["docker", "kill", "abc"]);
    assert_eq!(
        scope.remove_argv("abc"),
        vec!["docker", "rm", "--force", "--volumes", "abc"]
    );
    assert_eq!(scope.program(), Path::new("docker"));
}

pub(super) fn a_reaper_scope_whose_label_value_could_widen_the_filter_cannot_reach_the_reaper() {
    let good_root = Path::new("/srv/private");
    let hostile = ["", "01KZ\nlabel=upstroke.run", "a,b", "a=b"];
    assert_eq!(
        hostile.iter().collect::<BTreeSet<_>>().len(),
        4,
        "four distinct hostile values"
    );
    for value in hostile {
        assert!(
            ReaperContainerScope::new("docker", good_root, value).is_err(),
            "`{value}` was accepted as an incarnation"
        );
    }

    assert!(
        ReaperContainerScope::new("docker", Path::new(""), INC_1).is_err(),
        "an empty private root renders an empty filter value"
    );
    for value in ["01KZ\nlabel=upstroke.run", "a,b", "a=b"] {
        let scope =
            ReaperContainerScope::new("docker", Path::new(value), INC_1).unwrap_or_else(|error| {
                panic!("`{value}` is a legal directory name and was refused: {error}")
            });
        let argv = scope.list_argv();
        let filters: Vec<&String> = argv
            .iter()
            .filter(|argument| argument.starts_with(LABEL_FILTER))
            .collect();
        assert_eq!(
            filters.len(),
            2,
            "`{value}` produced {filters:?}, not two filters"
        );
        assert!(
            filters.contains(&&format!(
                "{LABEL_FILTER}{LABEL_PRIVATE_ROOT}={}",
                private_root_label(Path::new(value))
            )),
            "{argv:?}"
        );
        assert!(
            filters.contains(&&format!("{LABEL_FILTER}{LABEL_INCARNATION}={INC_1}")),
            "{argv:?}"
        );
    }

    assert!(ReaperContainerScope::new("docker", good_root, INC_1).is_ok());
}

fn colliding_run_dir_pairs() -> Vec<(&'static str, PathBuf, PathBuf)> {
    let mut pairs: Vec<(&'static str, PathBuf, PathBuf)> = Vec::new();
    pairs.extend([
        (
            "a colon, which the reviewer's mutation rewrote next",
            PathBuf::from("/repo/.upstroke/runs/A:B"),
            PathBuf::from("/repo/.upstroke/runs/A/B"),
        ),
        (
            "a comma beside its own escape: `%` must escape itself",
            PathBuf::from("/repo/a,b/.upstroke/runs/X"),
            PathBuf::from("/repo/a%2Cb/.upstroke/runs/X"),
        ),
        (
            "a literal percent beside its escape",
            PathBuf::from("/repo/a%b/.upstroke/runs/X"),
            PathBuf::from("/repo/a%25b/.upstroke/runs/X"),
        ),
    ]);
    #[cfg(unix)]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt as _;
        pairs.extend([
            (
                "a backslash is an ordinary filename byte on Unix",
                PathBuf::from(r"/repo\a/.upstroke/runs/X"),
                PathBuf::from("/repo/a/.upstroke/runs/X"),
            ),
            (
                "and so is a backslash in the run id's own component",
                PathBuf::from(r"/repo/.upstroke/runs/A\B"),
                PathBuf::from("/repo/.upstroke/runs/A/B"),
            ),
            (
                "two ill-formed byte sequences, both `U+FFFD` under to_string_lossy",
                PathBuf::from(OsStr::from_bytes(b"/repo/.upstroke/runs/\xff")),
                PathBuf::from(OsStr::from_bytes(b"/repo/.upstroke/runs/\xfe")),
            ),
            (
                "an ill-formed sequence and a literal replacement character",
                PathBuf::from(OsStr::from_bytes(b"/repo/.upstroke/runs/\xff")),
                PathBuf::from("/repo/.upstroke/runs/\u{fffd}"),
            ),
        ]);
    }
    pairs
}

pub(super) fn the_recorded_run_directory_distinguishes_directories_a_lossy_rendering_merged() {
    let mut recorded: Vec<(String, PathBuf)> = Vec::new();
    for (what, left, right) in colliding_run_dir_pairs() {
        assert_ne!(left, right, "{what}: the fixture's own pair is one path");
        let left_owner = Owner::new(RUN_A, INC_1, REPO_KEY_A).with_run_dir(left);
        let right_owner = Owner::new(RUN_A, INC_1, REPO_KEY_A).with_run_dir(right);
        let left_record = left_owner.record(&shell_probe());
        let right_record = right_owner.record(&shell_probe());
        assert_ne!(
            left_record.run_dir, right_record.run_dir,
            "{what}: two run directories recorded one string, so a census probes one run's lock \
             and reclaims the other's containers"
        );
        assert_eq!(
            left_record.run_dir_path().expect("decodes"),
            left_owner.run_dir,
            "{what}"
        );
        assert_eq!(
            right_record.run_dir_path().expect("decodes"),
            right_owner.run_dir,
            "{what}"
        );
        recorded.push((left_record.run_dir, left_owner.run_dir));
        recorded.push((right_record.run_dir, right_owner.run_dir));
    }
    let by_path: BTreeMap<&PathBuf, &String> = recorded
        .iter()
        .map(|(encoded, path)| (path, encoded))
        .collect();
    let distinct: BTreeSet<&&String> = by_path.values().collect();
    assert_eq!(
        distinct.len(),
        by_path.len(),
        "{} distinct run directories recorded {} distinct values: {:#?}",
        by_path.len(),
        distinct.len(),
        recorded
    );
    assert!(
        by_path.len() >= 6,
        "the table must carry more than one shape of collision, and it carries {}",
        by_path.len()
    );
    for (encoded, path) in &recorded {
        assert_eq!(
            &path_label(path),
            encoded,
            "the record and `intent::path_label` render one path two ways"
        );
    }
}

#[cfg(unix)]
pub(super) fn a_live_owner_under_a_hostile_run_directory_is_probed_where_it_actually_is() {
    let mut harness = Harness::new("hostile-run-dir-live-owner");
    let real = PathBuf::from(r"/repo\a/.upstroke/runs/B");
    let lossy = PathBuf::from("/repo/a/.upstroke/runs/B");
    assert_ne!(real, lossy);

    let live = Owner::new(RUN_B, INC_2, REPO_KEY_A).with_run_dir(real);
    harness.liveness.set_live(&live.run_dir);
    let held = seed(
        &harness.root,
        &harness.runtime,
        &live,
        &shell_probe(),
        Present::Both,
        Liveness::Running,
    );
    let dead = Owner::new(RUN_C, INC_3, REPO_KEY_B);
    let orphan = seed(
        &harness.root,
        &harness.runtime,
        &dead,
        &agent_probe(),
        Present::Both,
        Liveness::Running,
    );

    let complete = harness.census(&fresh(INC_1)).expect("a foreign census");
    harness.liveness.with_probe_log(|log| {
        assert!(
            log.contains(&live.run_dir),
            "the census never asked about the directory the owner actually locked: {log:?}"
        );
        assert!(
            !log.contains(&lossy),
            "the census probed `{}`, a different real directory, where there is no lock: {log:?}",
            lossy.display()
        );
    });
    assert!(
        complete.report().was_untouched(&held),
        "a live owner's container was reclaimed"
    );
    assert!(harness.holds(&held) && harness.intent_exists(&held));
    assert!(
        !harness.holds(&orphan),
        "the dead orphan beside it survived"
    );
}

#[cfg(unix)]
pub(super) fn a_label_only_container_under_a_hostile_run_directory_reaches_the_same_lock() {
    let mut harness = Harness::new("hostile-run-dir-label-only");
    let real = PathBuf::from(r"/repo\a/.upstroke/runs/B");
    let live = Owner::new(RUN_B, INC_2, REPO_KEY_A).with_run_dir(real);
    harness.liveness.set_live(&live.run_dir);
    let held = seed(
        &harness.root,
        &harness.runtime,
        &live,
        &shell_probe(),
        Present::LabelOnly,
        Liveness::Running,
    );

    let complete = harness.census(&fresh(INC_1)).expect("a foreign census");
    harness.liveness.with_probe_log(|log| {
        assert_eq!(
            log,
            std::slice::from_ref(&live.run_dir),
            "the label half of discovery probed a different directory than the record half"
        );
    });
    assert!(complete.report().was_untouched(&held));
    assert_eq!(
        complete.report().untouched[0].discovered_by,
        DiscoveredBy::LabelOnly
    );
    assert!(harness.holds(&held));
}

pub(super) fn a_path_label_decodes_exactly_or_refuses() {
    let exact: &[(&str, &str)] = &[
        ("/repo/.upstroke/runs/X", "/repo/.upstroke/runs/X"),
        ("/repo%5Ca/runs/X", r"/repo\a/runs/X"),
        ("/repo/a%2Cb", "/repo/a,b"),
        ("/repo/a%3Db", "/repo/a=b"),
        ("/repo/a%25b", "/repo/a%b"),
        ("/repo/a%20b", "/repo/a b"),
        ("C:/repo/runs", "C:/repo/runs"),
        ("/repo/caf%C3%A9", "/repo/caf\u{e9}"),
    ];
    for (value, expected) in exact {
        assert_eq!(
            decode_path_label(value).expect("well formed"),
            PathBuf::from(expected),
            "`{value}`"
        );
        let backslash = expected.contains('\\');
        if !backslash || cfg!(unix) {
            assert_eq!(
                &path_label(Path::new(expected)).as_str(),
                value,
                "`{value}`"
            );
        } else {
            assert_eq!(
                path_label(Path::new(expected)),
                expected.replace('\\', "/"),
                "on Windows both spellings name one directory, so one label is correct"
            );
        }
    }

    for value in ["%", "%5", "%zz", "/repo/%g0/x", "/repo/x%", "/repo/%5c/x"] {
        let error = decode_path_label(value)
            .expect_err("a value no funnel could have written must be refused, not guessed at");
        assert!(
            error.to_string().contains(value),
            "the refusal must name the value: {error}"
        );
    }
    assert!(decode_path_label("/repo/%5c/x").is_err());
    assert!(decode_path_label("/repo/%5C/x").is_ok());
}
