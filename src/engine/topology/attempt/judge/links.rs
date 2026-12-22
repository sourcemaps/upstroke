//! Whether a change leads a symbolic link out of the checkout its gates run in.
//!
//! A gate that follows such a link reads or changes files that belong to nobody's change, so the
//! judge asks here before it starts the first one. The answer is about the change: a link that
//! led out before it, with nothing on its way altered, is the operator's own.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use crate::error::UpstrokeError;
use crate::gates::{FEEDBACK_TAIL_BYTES, GateFailure};
use crate::topology::paths::PathSet;
use crate::util::terminal::one_line;

/// How many links one walk follows. More than any system follows, so a walk that stops here is
/// one no gate can make.
const LINKS_FOLLOWED: usize = 64;

/// What stands before a path on the lines of a diff that name one.
const DIFF_NAMES: [&str; 5] = ["--- ", "+++ ", "rename from ", "rename to ", "copy to "];

/// The failure of `gate`, the first one, when the change leads a link out of `checkout`.
///
/// `changed` is what the change altered. Where that list could not be read, the names are looked
/// for in `diff`, the change's text.
pub(super) fn failure(
    gate: &str,
    checkout: &Path,
    changed: &PathSet,
    diff: &str,
) -> Result<Option<GateFailure>, UpstrokeError> {
    let changed = Changed::new(changed, diff);
    let mut first = None;
    let mut lines = Vec::new();
    for link in links_in(checkout)? {
        let Some(altered) = altered_on_the_way_out(checkout, &link, &changed) else {
            continue;
        };
        let name = slashed(&link);
        let target = fs::read_link(checkout.join(&link)).map_or_else(
            |error| format!("a target that cannot be read: {error}"),
            |target| target.display().to_string(),
        );
        let why = if altered == link {
            String::new()
        } else {
            format!(" (the change altered {}, on its way)", slashed(&altered))
        };
        lines.push(one_line(format!("{name} -> {target}{why}")));
        first.get_or_insert(name);
    }
    let Some(first) = first else {
        return Ok(None);
    };
    let more = match lines.len() - 1 {
        0 => String::new(),
        more => format!(" (and {more} more)"),
    };
    Ok(Some(GateFailure {
        gate: gate.to_owned(),
        summary: one_line(format!(
            "not run, because with this change a link leads out of its checkout: `{first}`{more}"
        )),
        log_tail: crate::util::tail(
            &format!(
                "With this change these links lead out of the checkout:\n{}\nNo gate was run: a \
                 gate that follows such a link reads or changes files that are not part of the \
                 change. Remove the links, point each at a path inside the checkout, or put back \
                 what the change altered on its way.",
                lines.join("\n")
            ),
            FEEDBACK_TAIL_BYTES,
        ),
    }))
}

/// Every link in `checkout` by its path from the top, sorted. No link is followed, and Git's own
/// entry at the top is left out.
fn links_in(checkout: &Path) -> Result<Vec<PathBuf>, UpstrokeError> {
    let mut links = Vec::new();
    let mut folders = vec![PathBuf::new()];
    while let Some(folder) = folders.pop() {
        let listed = checkout.join(&folder);
        let refused = |source| UpstrokeError::Io {
            path: listed.clone(),
            source,
        };
        for entry in fs::read_dir(&listed).map_err(refused)? {
            let entry = entry.map_err(refused)?;
            let path = folder.join(entry.file_name());
            if path == Path::new(".git") {
                continue;
            }
            let kind = entry.file_type().map_err(refused)?;
            if kind.is_symlink() {
                links.push(path);
            } else if kind.is_dir() {
                folders.push(path);
            }
        }
    }
    links.sort();
    Ok(links)
}

/// One step of a walk.
enum Step {
    /// A target that starts at a root or a drive.
    Away,
    /// `..`
    Up,
    Into(OsString),
}

/// The steps of a link's target, the last one first.
fn steps_back_from(target: &Path) -> impl Iterator<Item = Step> + '_ {
    target
        .components()
        .rev()
        .filter_map(|component| match component {
            Component::Prefix(_) | Component::RootDir => Some(Step::Away),
            Component::CurDir => None,
            Component::ParentDir => Some(Step::Up),
            Component::Normal(name) => Some(Step::Into(name.to_owned())),
        })
}

/// Follows `link` as the system does. When the walk leaves `checkout`, the first changed name it
/// passed until then, the link's own included. Nothing when it stays inside, and nothing when it
/// leaves with none of those names changed.
fn altered_on_the_way_out(checkout: &Path, link: &Path, changed: &Changed) -> Option<PathBuf> {
    // Where the walk stands: a path from the top with no link in it.
    let mut at = link.parent()?.to_path_buf();
    let mut ahead = vec![Step::Into(link.file_name()?.to_owned())];
    let mut altered = None;
    let mut followed = 0;
    while let Some(step) = ahead.pop() {
        match step {
            Step::Away => return altered,
            Step::Up => {
                if !at.pop() {
                    return altered;
                }
                continue;
            }
            Step::Into(name) => at.push(name),
        }
        if altered.is_none() && changed.holds(&at) {
            altered = Some(at.clone());
        }
        let here = checkout.join(&at);
        match fs::symlink_metadata(&here) {
            Ok(entry) if entry.file_type().is_symlink() => {
                if followed == LINKS_FOLLOWED {
                    return None;
                }
                followed += 1;
                let Ok(target) = fs::read_link(&here) else {
                    return altered;
                };
                at.pop();
                ahead.extend(steps_back_from(&target));
            }
            Ok(_) => {}
            // A gate can make a folder there, so the walk goes on as through one.
            Err(error)
                if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {}
            Err(_) => return altered,
        }
    }
    None
}

/// What the change altered, in lower case: a file system may not tell the two apart.
enum Changed {
    Paths(BTreeSet<String>),
    /// The list could not be read. The ends of the diff's lines that name a path.
    Diff(Vec<String>),
}

impl Changed {
    fn new(changed: &PathSet, diff: &str) -> Self {
        match changed.prefixes() {
            Some(paths) => Self::Paths(
                paths
                    .iter()
                    .map(|path| path.as_str().to_lowercase())
                    .collect(),
            ),
            None => Self::Diff(
                diff.lines()
                    .filter_map(|line| {
                        DIFF_NAMES
                            .iter()
                            .find_map(|before| line.strip_prefix(before))
                    })
                    .map(|named| named.trim_end_matches(['\t', '"']).to_lowercase())
                    .collect(),
            ),
        }
    }

    fn holds(&self, path: &Path) -> bool {
        let name = slashed(path);
        let lower = name.to_lowercase();
        match self {
            Self::Paths(paths) => paths.contains(&lower),
            // Only the end is compared: Git's configuration can change what stands before it.
            Self::Diff(named) => {
                quoted_by_git(&name) || named.iter().any(|named| named.ends_with(&lower))
            }
        }
    }
}

/// Whether a diff may hold `name` only quoted and escaped, which is not undone here.
fn quoted_by_git(name: &str) -> bool {
    name.chars()
        .any(|letter| !letter.is_ascii() || letter.is_ascii_control() || "\"\\".contains(letter))
}

/// `path` with a slash between its names, as Git spells it.
fn slashed(path: &Path) -> String {
    path.components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::ladder::FailureKind;
    use crate::rundir::scratch_tree::ScratchTree;
    use crate::topology::paths::GitPath;
    use crate::workspace_manager::fixture::{create_dir, link_directory, scratch, write_file};

    /// A checkout with a file in it, and a folder with a file beside it.
    fn checkout_beside_a_folder(tag: &str) -> (ScratchTree, PathBuf, PathBuf) {
        let tree = scratch(tag);
        let checkout = tree.path().join("checkout");
        let outside = tree.path().join("outside");
        write_file(&checkout.join("file.txt"), b"in the change\n");
        write_file(&outside.join("theirs.txt"), b"not in the change\n");
        (tree, checkout, outside)
    }

    fn paths(names: &[&str]) -> PathSet {
        PathSet::Prefixes {
            paths: names.iter().map(|name| GitPath::from(*name)).collect(),
        }
    }

    fn found(checkout: &Path, changed: &PathSet, diff: &str) -> Option<GateFailure> {
        failure("check", checkout, changed, diff).expect("the checkout is read")
    }

    /// The line of the list for `link`.
    fn line_of(checkout: &Path, link: &str) -> String {
        let target = fs::read_link(checkout.join(link)).expect("a link");
        format!("{link} -> {}", target.display())
    }

    #[test]
    fn a_changed_link_out_of_the_checkout_is_named_with_its_target() {
        let (_tree, checkout, outside) = checkout_beside_a_folder("links-named");
        create_dir(&checkout.join("deep"));
        link_directory(&outside, &checkout.join("deep").join("inner"));
        link_directory(&outside, &checkout.join("packages"));

        let failed = found(
            &checkout,
            &paths(&["deep/inner", "file.txt", "gone.txt", "packages"]),
            "",
        )
        .expect("two links lead out");
        let attempt = crate::engine::classify::gate_failure(&failed);
        assert_eq!(attempt.kind, FailureKind::GateFailed);
        assert_eq!(
            attempt.reason,
            "gate `check` failed: not run, because with this change a link leads out of its \
             checkout: `deep/inner` (and 1 more)"
        );
        assert_eq!(
            failed.log_tail,
            format!(
                "With this change these links lead out of the checkout:\n{}\n{}\nNo gate was run: \
                 a gate that follows such a link reads or changes files that are not part of the \
                 change. Remove the links, point each at a path inside the checkout, or put back \
                 what the change altered on its way.",
                line_of(&checkout, "deep/inner"),
                line_of(&checkout, "packages")
            )
        );

        let one = found(&checkout, &paths(&["packages"]), "").expect("one link leads out");
        assert_eq!(
            one.summary,
            "not run, because with this change a link leads out of its checkout: `packages`"
        );
    }

    #[test]
    fn a_link_that_was_not_changed_is_not_looked_at() {
        let (_tree, checkout, outside) = checkout_beside_a_folder("links-unchanged");
        link_directory(&outside, &checkout.join("earlier"));
        assert!(
            checkout.join("earlier").join("theirs.txt").exists(),
            "the premise: the removed path below is answered through the link"
        );
        for changed in [
            paths(&[]),
            paths(&["file.txt"]),
            paths(&["file.txt", "earlier/theirs.txt"]),
        ] {
            let failed = found(&checkout, &changed, "+++ b/earlier\n");
            assert!(failed.is_none(), "{changed:?}: {failed:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_older_link_counts_when_the_change_altered_its_way() {
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-older");
        link_directory(Path::new("vendor/../outside"), &checkout.join("earlier"));
        link_directory(Path::new("."), &checkout.join("vendor"));
        let naming = |name: &str| format!("--- /dev/null\n+++ b/{name}\n@@ -0,0 +1 @@\n+.\n");

        for (changed, diff) in [
            (paths(&["file.txt", "vendor"]), String::new()),
            (paths(&["VENDOR"]), String::new()),
            (PathSet::RepoWide, naming("vendor")),
            (PathSet::RepoWide, naming("Vendor")),
        ] {
            let failed = found(&checkout, &changed, &diff)
                .unwrap_or_else(|| panic!("{changed:?} {diff:?}: the link counts"));
            assert!(
                failed.summary.ends_with(": `earlier`"),
                "{changed:?} {diff:?}: {failed:?}"
            );
            assert_eq!(
                failed.log_tail.lines().nth(1),
                Some("earlier -> vendor/../outside (the change altered vendor, on its way)"),
                "{changed:?} {diff:?}"
            );
        }
        for (changed, diff) in [
            (paths(&["file.txt", "vendor/file.txt"]), String::new()),
            (PathSet::RepoWide, naming("file.txt")),
        ] {
            let failed = found(&checkout, &changed, &diff);
            assert!(failed.is_none(), "{changed:?} {diff:?}: {failed:?}");
        }
    }

    #[test]
    fn a_change_that_could_not_be_read_has_the_links_its_diff_names_looked_at() {
        let (_tree, checkout, outside) = checkout_beside_a_folder("links-unreadable");
        create_dir(&checkout.join(".git"));
        for link in [".git/hooks", "linked tools", "packages"] {
            link_directory(&outside, &checkout.join(link));
        }
        let named_by = |diff: &str| found(&checkout, &PathSet::RepoWide, diff);

        for diff in [
            "",
            "--- a/file.txt\n+++ b/file.txt\n@@ -1 +1 @@\n-packages\n+linked tools\n",
            "--- /dev/null\n+++ \"b/a\\\\b\"\n--- /dev/null\n+++ b/.git/hooks\n",
        ] {
            let failed = named_by(diff);
            assert!(failed.is_none(), "{diff:?}: {failed:?}");
        }
        for (diff, link) in [
            ("--- /dev/null\n+++ b/packages\n", "packages"),
            ("--- /dev/null\n+++ packages\n", "packages"),
            ("--- a/packages\n+++ /dev/null\n", "packages"),
            ("rename from old\nrename to packages\n", "packages"),
            ("rename from packages\nrename to new\n", "packages"),
            ("copy from old\ncopy to packages\n", "packages"),
            ("--- /dev/null\n+++ b/linked tools\t\n", "linked tools"),
        ] {
            let failed = named_by(diff).unwrap_or_else(|| panic!("{diff:?}: the link counts"));
            assert!(
                failed.summary.ends_with(&format!(": `{link}`")),
                "{diff:?}: {failed:?}"
            );
        }

        link_directory(&outside, &checkout.join("b\u{fc}cher"));
        let failed = named_by("").expect("a name a diff only holds escaped counts");
        assert!(
            failed.summary.ends_with(": `b\u{fc}cher`"),
            "{:?}",
            failed.summary
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_followed_the_way_the_system_follows_it() {
        let (_tree, checkout, _outside) = checkout_beside_a_folder("links-followed");
        create_dir(&checkout.join("a/b"));
        write_file(&checkout.join("c/file.txt"), b"further down\n");
        // Links the cases go through. None of them is in the change.
        link_directory(Path::new("../c"), &checkout.join("a/to-c"));
        link_directory(Path::new(".."), &checkout.join("a/to-top"));
        link_directory(Path::new("../outside"), &checkout.join("away"));

        let too_long = format!("{}/file.txt", "n".repeat(300));
        let inside = [
            ("folder", "a/b"),
            ("a/b/file", "../../c/./file.txt"),
            ("a/top", ".."),
            ("missing", "nowhere/at/all"),
            ("below-a-file", "file.txt/further/../down"),
            ("loop", "loop"),
            ("through", "a/to-c/../file.txt"),
        ];
        let out = [
            ("up", "../outside"),
            ("up-past-a-missing-name", "nowhere/../../outside"),
            ("a/b/up", "../../../outside"),
            ("out-and-back", "../checkout/file.txt"),
            ("text-stays-inside", "a/to-top/../outside"),
            ("second-link", "away/theirs.txt"),
            ("root", "/"),
            ("too-long", too_long.as_str()),
        ];
        for (cases, leads_out) in [(&inside[..], false), (&out[..], true)] {
            for &(link, target) in cases {
                link_directory(Path::new(target), &checkout.join(link));
                let failed = found(&checkout, &paths(&[link]), "");
                assert_eq!(
                    failed.as_ref().map(|failed| failed.summary.as_str()),
                    leads_out
                        .then(|| format!(
                            "not run, because with this change a link leads out of its checkout: \
                             `{link}`"
                        ))
                        .as_deref(),
                    "{link} -> {target}"
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn what_the_worker_is_told_is_bounded_and_one_line_for_each_link() {
        let (_tree, checkout, outside) = checkout_beside_a_folder("links-bounded");
        let names: Vec<String> = (0..400).map(|link| format!("link\n{link:03}")).collect();
        for name in &names {
            link_directory(&outside, &checkout.join(name));
        }
        let changed = paths(&names.iter().map(String::as_str).collect::<Vec<_>>());

        let failed = found(&checkout, &changed, "").expect("every link leads out");
        assert_eq!(
            failed.summary,
            "not run, because with this change a link leads out of its checkout: `link 000` (and \
             399 more)"
        );
        assert!(
            failed.log_tail.len() <= FEEDBACK_TAIL_BYTES + '\u{2026}'.len_utf8(),
            "{} bytes",
            failed.log_tail.len()
        );
        let lines: Vec<&str> = failed.log_tail.lines().collect();
        let (last, listed) = lines.split_last().expect("a text");
        assert!(last.starts_with("No gate was run: "), "{last}");
        // The first line kept may be cut; every other one is a whole line of the list.
        let whole = &listed[1..];
        assert!(whole.len() > 10, "{listed:#?}");
        for (line, link) in whole.iter().zip(400 - whole.len()..) {
            assert_eq!(
                *line,
                format!("link {link:03} -> {}", outside.display()),
                "{listed:#?}"
            );
        }
    }
}
