#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_a_relative_or_empty_repository_wide_path_refuses_naming_itself_and_an_absolute_one_does_not()
 {
    let absolute = std::env::temp_dir().join("r5-absolute");
    assert!(
        absolute.is_absolute(),
        "the fixture's absolute value: {}",
        absolute.display()
    );
    for name in REPOSITORY_WIDE_PATHS {
        for relative in ["../objects", "objects", "./config", ""] {
            let refusal =
                refuse_relative_repository_wide_values(only(name, OsStr::new(relative)), None)
                    .expect_err("a value that is not an absolute path refuses");
            assert_eq!(
                refusal,
                Refusal::RelativeRepositoryWideName {
                    name,
                    why: NotAbsolute::Value(OsString::from(relative)),
                },
                "`{name}={relative}`"
            );
            let message = refusal.to_string();
            assert!(
                message.contains(&format!("the inherited `{name}`"))
                    && message.contains(&format!("export `{name}` as an absolute path")),
                "the refusal names the variable and says to export it as an absolute path: \
                 {message}"
            );
        }
        assert_eq!(
            refuse_relative_repository_wide_values(only(name, absolute.as_os_str()), None),
            Ok(()),
            "`{name}` holding an absolute path is not refused"
        );
    }
    assert_eq!(
        refuse_relative_repository_wide_values(
            REPOSITORY_WIDE_PATHS.map(|name| (name, None)),
            None,
        ),
        Ok(()),
        "nothing inherited, nothing refused"
    );
}

pub(super) fn run_the_relative_name_check_reads_the_seven_adopted_names_and_not_the_common_directory()
 {
    let mut read = REPOSITORY_WIDE_PATHS.to_vec();
    read.push(ALTERNATE_OBJECT_DIRECTORIES);
    assert_eq!(
        read,
        [
            "GIT_OBJECT_DIRECTORY",
            "GIT_SHALLOW_FILE",
            "GIT_GRAFT_FILE",
            "GIT_CONFIG",
            "GIT_CONFIG_GLOBAL",
            "GIT_CONFIG_SYSTEM",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        ],
        "R-C-RELSTORE's seven names, as adopted"
    );
    assert!(
        !read.contains(&COMMON_DIR),
        "`GIT_COMMON_DIR` is not refused"
    );
}

pub(super) fn run_the_alternates_list_is_split_and_unquoted_exactly_as_git_does() {
    let sep = char::from(ALTERNATES_SEPARATOR);
    let other = if sep == ':' { ';' } else { ':' };
    let (a, b) = (rooted("a"), rooted("b"));
    let spanning = rooted(&format!("x{sep}y"));
    let relative = |entry: &str| Classified::Relative(entry.to_owned());
    for (list, entries, expected) in [
        (String::new(), Vec::new(), Classified::Accepted),
        (a.clone(), vec![a.clone()], Classified::Accepted),
        (
            format!("{a}{sep}{b}"),
            vec![a.clone(), b.clone()],
            Classified::Accepted,
        ),
        (
            "../pool".to_owned(),
            vec!["../pool".to_owned()],
            relative("../pool"),
        ),
        (
            format!("{a}{sep}../pool"),
            vec![a.clone(), "../pool".to_owned()],
            relative("../pool"),
        ),
        (
            format!("\"{spanning}\""),
            vec![spanning.clone()],
            Classified::Accepted,
        ),
        (
            spanning.clone(),
            vec![rooted("x"), "y".to_owned()],
            relative("y"),
        ),
        (
            format!("{a}{other}y"),
            vec![format!("{a}{other}y")],
            Classified::Accepted,
        ),
        (
            format!("#../not-a-path{sep}{a}"),
            vec![a.clone()],
            Classified::Accepted,
        ),
        (
            format!("{sep}{sep}{a}{sep}{sep}"),
            vec![a.clone()],
            Classified::Accepted,
        ),
        (
            format!("\"\"{sep}{a}"),
            vec![a.clone()],
            Classified::Accepted,
        ),
        (
            format!("\"{a}\"/b"),
            vec![a.clone(), "b".to_owned()],
            relative("b"),
        ),
        (
            format!("\"{a}\"x{sep}{b}"),
            vec![a.clone(), b.clone()],
            Classified::Accepted,
        ),
        (
            format!("\"{a}{sep}{b}"),
            vec![format!("\"{a}"), b.clone()],
            relative(&format!("\"{a}")),
        ),
        (
            format!("\"\\q{a}\""),
            vec![format!("\"\\q{a}\"")],
            relative(&format!("\"\\q{a}\"")),
        ),
        (
            format!("\"\\400{a}\""),
            vec![format!("\"\\400{a}\"")],
            relative(&format!("\"\\400{a}\"")),
        ),
        (
            format!("\"{a}\\t\\\\\\\"\""),
            vec![format!("{a}\t\\\"")],
            Classified::Accepted,
        ),
        (
            format!("\"{a}\\101\""),
            vec![format!("{a}A")],
            Classified::Accepted,
        ),
        (
            format!("\"{a}\\000b\""),
            vec![format!("{a}\0b")],
            Classified::Unclassified,
        ),
    ] {
        let wanted: Vec<Vec<u8>> = entries
            .iter()
            .map(|entry| entry.as_bytes().to_vec())
            .collect();
        assert_eq!(
            alternate_entries(list.as_bytes(), ALTERNATES_SEPARATOR),
            wanted,
            "`{list}` decodes into the entries Git takes"
        );
        let outcome = not_absolute_alternates(OsStr::new(&list));
        match expected {
            Classified::Accepted => assert_eq!(outcome, None, "`{list}`"),
            Classified::Relative(entry) => assert_eq!(
                outcome,
                Some(NotAbsolute::Entry(OsString::from(entry))),
                "`{list}`"
            ),
            Classified::Unclassified => assert!(
                matches!(outcome, Some(NotAbsolute::Unclassified(_))),
                "`{list}`: {outcome:?}"
            ),
        }
    }
    let refusal = refuse_relative_repository_wide_values(
        REPOSITORY_WIDE_PATHS.map(|name| (name, None)),
        Some(OsStr::new("../pool")),
    )
    .expect_err("a relative entry refuses the list");
    let message = refusal.to_string();
    let list = ALTERNATE_OBJECT_DIRECTORIES;
    assert!(
        message.contains(&format!("the inherited `{list}` holds the entry `../pool`"))
            && message.contains(&format!("export `{list}` as an absolute path")),
        "the refusal names the variable and the entry: {message}"
    );
}

#[cfg(unix)]
pub(super) fn run_on_unix_an_alternates_entry_is_classified_over_the_exact_bytes_git_decodes() {
    use std::os::unix::ffi::OsStringExt as _;

    assert_eq!(
        not_absolute_alternates(OsStr::new("\"\\057a\"")),
        None,
        "`\\057` decodes to `/`"
    );
    assert_eq!(
        not_absolute_alternates(OsStr::new("\"\\377x\"")),
        Some(NotAbsolute::Entry(OsString::from_vec(vec![0xff, b'x']))),
        "an entry that is not UTF-8 is still the bytes Git resolves"
    );
}

#[cfg(windows)]
pub(super) fn run_on_windows_a_drive_or_root_relative_value_refuses_and_a_drive_or_unc_path_does_not()
 {
    for relative in ["C:x", "C:", "\\x", "/x"] {
        assert_eq!(
            refuse_relative_repository_wide_values(
                only("GIT_OBJECT_DIRECTORY", OsStr::new(relative)),
                None,
            ),
            Err(Refusal::RelativeRepositoryWideName {
                name: "GIT_OBJECT_DIRECTORY",
                why: NotAbsolute::Value(OsString::from(relative)),
            }),
            "`{relative}` as a value"
        );
        assert_eq!(
            not_absolute_alternates(OsStr::new(&format!("C:\\a;{relative}"))),
            Some(NotAbsolute::Entry(OsString::from(relative))),
            "`{relative}` as an entry"
        );
    }
    for absolute in ["C:\\x", "C:/x", "\\\\server\\share\\x"] {
        assert_eq!(
            refuse_relative_repository_wide_values(
                only("GIT_OBJECT_DIRECTORY", OsStr::new(absolute)),
                None,
            ),
            Ok(()),
            "`{absolute}` as a value"
        );
        assert_eq!(
            not_absolute_alternates(OsStr::new(&format!("C:\\a;{absolute}"))),
            None,
            "`{absolute}` as an entry"
        );
    }
    assert_eq!(not_absolute_alternates(OsStr::new("\"C:\\\\a\"")), None);
    assert_eq!(
        not_absolute_alternates(OsStr::new("\"C:\\a\"")),
        Some(NotAbsolute::Entry(OsString::from("C:\u{7}")))
    );
    assert!(matches!(
        not_absolute_alternates(OsStr::new("\"\\377x\"")),
        Some(NotAbsolute::Unclassified(_))
    ));
}
