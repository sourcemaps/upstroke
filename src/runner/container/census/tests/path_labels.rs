#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::super::private_root_label;
use super::helpers::{INC_1, Owner, REPO_KEY_A, RUN_A, shell_probe};
use crate::runner::container::intent::{LABEL_PRIVATE_ROOT, decode_path_label, path_label};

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
