//! Laying the repository's settings over the machine's (DESIGN.md §17).
//!
//! Settings have two scopes. The machine-level file, `upstroke.toml` beside the
//! pools file (`~/.upstroke/upstroke.toml`), holds what an operator wants in
//! every repository on the machine; the repository's own `upstroke.toml` holds
//! what that repository needs. Both are the same schema, and the repository
//! wins wherever both speak.
//!
//! The merge is over TOML tables, before either file is interpreted, and has
//! two rules:
//!
//! - **a table merges key by key**, recursively, so `[engine] max_per_pool`
//!   from the machine and `[engine] shell` from the repository both stand;
//! - **anything else replaces whole**: a scalar, and an array. `[[gates]]`,
//!   `[[pins]]` and `[[routing.overrides]]` are arrays, so a repository that
//!   writes any `[[gates]]` runs exactly its own and none of the machine's.
//!   Appending would make a repository's gate list depend on a file outside
//!   it, with no way for the repository to take one away.
//!
//! One thing a repository cannot win: a container the machine-level file sets
//! up. A repository may repeat that container's mounts and credential volumes,
//! or drop its mounts, not add to them or change them.
//!
//! Everything here is a pure function over parsed values.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::Path;

use super::{RunnerKind, RunnerSelection, bounded_name};
use crate::error::UpstrokeError;

/// `over` laid on `base`: tables merge, everything else replaces.
pub(super) fn merge(mut base: toml::Table, over: toml::Table) -> toml::Table {
    for (key, value) in over {
        let merged = match (base.remove(&key), value) {
            (Some(toml::Value::Table(beneath)), toml::Value::Table(above)) => {
                toml::Value::Table(merge(beneath, above))
            }
            (_, above) => above,
        };
        base.insert(key, merged);
    }
    base
}

/// The dotted keys `base` supplies to the merge: every leaf of `base` that
/// `over` leaves alone, in `base`'s own (sorted) order.
///
/// This is what the loader reports, so an operator reading a run's warnings
/// can see which of its settings came from outside the repository. A path's
/// first key, its section, is named as `bounded_name` names a key. The keys
/// after it are joined by dots and measured as one name, so a path that runs
/// past 64 characters there is shown by its section and its length alone: one
/// long key, a credential pasted as a routing kind say, or several short ones
/// that spell a longer string between them. An array is one leaf, because it
/// is replaced as one.
pub(super) fn supplied(base: &toml::Table, over: &toml::Table) -> Vec<String> {
    let mut out = Vec::new();
    collect(base, Some(over), &mut Vec::new(), &mut out);
    out
}

fn collect<'a>(
    base: &'a toml::Table,
    over: Option<&toml::Table>,
    keys: &mut Vec<&'a str>,
    out: &mut Vec<String>,
) {
    for (key, value) in base {
        keys.push(key);
        match (value, over.and_then(|over| over.get(key))) {
            (toml::Value::Table(beneath), None) => collect(beneath, None, keys, out),
            (toml::Value::Table(beneath), Some(toml::Value::Table(above))) => {
                collect(beneath, Some(above), keys, out);
            }
            (_, None) => out.push(named(keys)),
            (_, Some(_)) => {}
        }
        keys.pop();
    }
}

fn named(keys: &[&str]) -> String {
    let mut shown: Vec<String> = keys.iter().take(1).map(|key| bounded_name(key)).collect();
    let rest: Vec<&str> = keys.iter().skip(1).copied().collect();
    if !rest.is_empty() {
        shown.push(bounded_name(&rest.join(".")));
    }
    shown.join(".")
}

/// Whether two paths name one file.
///
/// The machine-level settings file is looked for beside the pools file, and a
/// pools file kept in a repository's own root puts it at the repository's
/// `upstroke.toml`. That is one file, not two layers, and reading it twice
/// would report every key in it as machine-level. Compared as written first,
/// which is all two absent files can be compared by, and then by what the
/// filesystem resolves them to.
pub(super) fn same_file(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    match (std::fs::canonicalize(left), std::fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        (Ok(_), Err(_)) | (Err(_), Ok(_)) | (Err(_), Err(_)) => false,
    }
}

/// A refusal of the merged settings, saying that a second file is involved.
///
/// A merged configuration is refused under the repository file's name, since
/// the repository's keys are the ones that win. The cause can still be a key
/// the machine-level file supplied, or the two together, and an operator who
/// is told only about the file they are looking at will not find it.
pub(super) fn beneath(error: UpstrokeError, machine: &Path) -> UpstrokeError {
    match error {
        UpstrokeError::Config { path, message } => UpstrokeError::Config {
            path,
            message: format!(
                "{message} (the machine-level settings in {} are applied beneath this file, \
                 and a key it leaves unset is read from there)",
                machine.display()
            ),
        },
        other => other,
    }
}

/// Refuses a merged runner that widens the container the machine-level file
/// sets up.
///
/// A mount names a folder of the user's and a credential volume a signed-in
/// account, so only the user's own file may add or change one. Where that file
/// sets up no container, there is nothing to widen.
pub(super) fn refuse_widened_container(
    machine: &RunnerSelection,
    merged: &RunnerSelection,
    machine_path: &Path,
    repo_path: &Path,
) -> Result<(), UpstrokeError> {
    if machine.kind != RunnerKind::Container {
        return Ok(());
    }
    let key = if merged
        .mounts
        .iter()
        .any(|mount| !machine.mounts.contains(mount))
    {
        "mounts"
    } else if merged
        .credential_volumes
        .iter()
        .any(|(agent, volume)| machine.credential_volumes.get(agent) != Some(volume))
    {
        "credential_volumes"
    } else {
        return Ok(());
    };
    Err(UpstrokeError::Config {
        path: repo_path.to_path_buf(),
        message: format!(
            "`[runner] {key}` adds to or changes the container that the machine-level settings in \
             {} set up; a repository may repeat what they give it, not widen it. Make the change \
             in that file, or take it out of this one",
            machine_path.display()
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(text: &str) -> toml::Table {
        toml::from_str(text).expect("a TOML fixture")
    }

    #[test]
    fn a_table_merges_key_by_key_and_the_repository_wins_where_both_speak() {
        let machine = table(
            "[engine]\nmax_parallel = 4\nmax_per_pool = 2\n\n[routing.strategy]\nmode = \"value-max\"\n",
        );
        let repo = table("[engine]\nmax_per_pool = 1\nshell = \"bash\"\n");
        assert_eq!(
            merge(machine, repo),
            table(
                "[engine]\nmax_parallel = 4\nmax_per_pool = 1\nshell = \"bash\"\n\n\
                 [routing.strategy]\nmode = \"value-max\"\n"
            )
        );
    }

    #[test]
    fn an_inline_table_is_a_table_and_merges_like_one() {
        let machine = table("[routing]\nreview = { tier = \"mid\", cross_family = false }\n");
        let repo = table("[routing]\nreview = { timeout_secs = 100 }\n");
        assert_eq!(
            merge(machine, repo),
            table(
                "[routing]\nreview = { tier = \"mid\", cross_family = false, timeout_secs = 100 }\n"
            )
        );
    }

    #[test]
    fn an_array_is_replaced_whole_and_never_appended_to() {
        let machine = table(
            "notify = [\"cli\", \"desktop\"]\n\n[[gates]]\nname = \"lint\"\ncmd = \"make lint\"\n\n\
             [[gates]]\nname = \"test\"\ncmd = \"make test\"\n",
        );
        let repo =
            table("notify = [\"cli\"]\n\n[[gates]]\nname = \"check\"\ncmd = \"cargo check\"\n");
        assert_eq!(merge(machine.clone(), repo.clone()), repo);
        assert_eq!(
            merge(machine.clone(), toml::Table::new()),
            machine,
            "a repository that writes no gates takes the machine's"
        );
    }

    #[test]
    fn a_value_of_another_shape_replaces_what_was_there() {
        let machine = table("[budgets]\nrun_usd = 15.0\n");
        let repo = table("budgets = 3\n");
        assert_eq!(merge(machine.clone(), repo.clone()), repo);
        assert_eq!(
            merge(repo, machine.clone()),
            machine,
            "and the other way round: the layer on top is what stands"
        );
    }

    #[test]
    fn merging_a_file_with_nothing_changes_nothing() {
        let settings = table("[engine]\nmax_parallel = 2\n\n[[pins]]\ntier = \"mid\"\n");
        assert_eq!(merge(settings.clone(), toml::Table::new()), settings);
        assert_eq!(merge(toml::Table::new(), settings.clone()), settings);
        assert_eq!(merge(settings.clone(), settings.clone()), settings);
    }

    #[test]
    fn supplied_names_exactly_the_leaves_the_repository_leaves_alone() {
        let machine = table(
            "[engine]\nmax_parallel = 4\nmax_per_pool = 2\n\n[routing.strategy]\n\
             mode = \"value-max\"\nspend_down_after = 0.7\n\n[budgets]\nrun_usd = 15.0\n\n\
             [[gates]]\nname = \"test\"\ncmd = \"make test\"\n",
        );
        let repo = table(
            "[engine]\nmax_per_pool = 1\n\n[routing.strategy]\nmode = \"conserve\"\n\n\
             [[gates]]\nname = \"check\"\ncmd = \"cargo check\"\n",
        );
        assert_eq!(
            supplied(&machine, &repo),
            vec![
                "budgets.run_usd",
                "engine.max_parallel",
                "routing.strategy.spend_down_after",
            ]
        );
        assert_eq!(
            supplied(&machine, &toml::Table::new()),
            vec![
                "budgets.run_usd",
                "engine.max_parallel",
                "engine.max_per_pool",
                "gates",
                "routing.strategy.mode",
                "routing.strategy.spend_down_after",
            ]
        );
        assert!(supplied(&machine, &machine).is_empty());
        assert!(supplied(&toml::Table::new(), &repo).is_empty());
    }

    #[test]
    fn supplied_measures_the_path_past_its_section_as_one_name() {
        let k40 = "k".repeat(40);
        let l40 = "l".repeat(40);
        let m40 = "m".repeat(40);
        let n40 = "n".repeat(40);
        let forty = ["x"; 40].join(".");
        let rows = [
            (
                "a dotted key of two keys",
                format!("[routing]\n{k40}.{l40} = 1\n"),
                "routing.<redacted: 81 characters>",
            ),
            (
                "a header of two keys",
                format!("[routing.{k40}.{l40}]\nm = 1\n"),
                "routing.<redacted: 83 characters>",
            ),
            (
                "a dotted key of four keys",
                format!("[routing]\n{k40}.{l40}.{m40}.{n40} = 1\n"),
                "routing.<redacted: 163 characters>",
            ),
            (
                "a dotted key of forty one-character keys",
                format!("[routing]\n{forty} = 1\n"),
                "routing.<redacted: 79 characters>",
            ),
            (
                "a dotted key beneath a kind's table",
                format!("[routing.implementation]\n{k40}.{l40} = 1\n"),
                "routing.<redacted: 96 characters>",
            ),
            (
                "a dotted key in another section",
                format!("[gates]\n{k40}.{l40} = 1\n"),
                "gates.<redacted: 81 characters>",
            ),
            (
                "one quoted key holding a dot",
                format!("[routing]\n\"{k40}.{l40}\" = 1\n"),
                "routing.<redacted: 81 characters>",
            ),
        ];
        for (row, machine, named) in rows {
            let shown = supplied(&table(&machine), &toml::Table::new());
            assert!(
                shown == vec![named.to_owned()],
                "{row}: the keys after the section are measured as one name"
            );
            assert!(
                !shown.iter().any(|path| path.contains(&l40)),
                "{row}: a path past 64 characters must not be repeated"
            );
        }
        let machine = table(&format!("[routing]\n{k40}.{l40} = 1\n{k40}.z = 1\n"));
        let repo = table(&format!("[routing]\n{k40}.z = 2\n"));
        let shown = supplied(&machine, &repo);
        assert!(
            shown == vec!["routing.<redacted: 81 characters>".to_owned()],
            "only the leaf the repository leaves alone is named, by its length alone"
        );
        assert!(
            !shown.iter().any(|path| path.contains(&l40)),
            "a path past 64 characters must not be repeated"
        );
    }

    #[test]
    fn supplied_names_a_path_of_sixty_four_characters_whole_and_a_longer_one_by_its_length() {
        let kind = |zs: usize| format!("github_pat_{}", "Z".repeat(zs));
        let named = kind(53);
        let pasted = kind(54);
        let empty = toml::Table::new();

        let scalars = table(&format!("[routing]\n{named} = 1\n{pasted} = 1\n"));
        let shown = supplied(&scalars, &empty);
        assert!(
            shown
                == vec![
                    format!("routing.{named}"),
                    "routing.<redacted: 65 characters>".to_owned(),
                ],
            "a kind of 64 characters is named whole and one of 65 by its length alone"
        );
        assert!(
            !shown.iter().any(|path| path.contains(&pasted)),
            "a kind past 64 characters must not be repeated"
        );

        let chains = table(&format!(
            "[routing]\n{} = {{ chain = [\"small\"] }}\n{} = {{ chain = [\"small\"] }}\n\
             {named} = {{ chain = [\"small\"] }}\n{pasted} = {{ chain = [\"small\"] }}\n",
            kind(47),
            kind(48),
        ));
        let shown = supplied(&chains, &empty);
        assert!(
            shown
                == vec![
                    format!("routing.{}.chain", kind(47)),
                    "routing.<redacted: 65 characters>".to_owned(),
                    "routing.<redacted: 70 characters>".to_owned(),
                    "routing.<redacted: 71 characters>".to_owned(),
                ],
            "a kind with a key beneath it is named whole only while the two, joined, fit 64"
        );
        assert!(
            !shown
                .iter()
                .any(|path| path.contains(&kind(48)) || path.contains(&named)),
            "a path past 64 characters must not be repeated"
        );

        let top = table(&format!("{pasted} = 1\n"));
        assert!(
            supplied(&top, &empty) == vec!["<redacted: 65 characters>".to_owned()],
            "a section past 64 characters is named by its length alone"
        );
        let header = table(&format!("[{pasted}]\nx = 1\n"));
        assert!(
            supplied(&header, &empty) == vec!["<redacted: 65 characters>.x".to_owned()],
            "a section is measured apart from the keys after it"
        );

        let e32 = "é".repeat(32);
        let e31 = "é".repeat(31);
        let wide = table(&format!(
            "[routing]\n\"{e32}\".\"{e31}\" = 1\n\"{e32}\".\"{e32}\" = 1\n"
        ));
        assert!(
            supplied(&wide, &empty)
                == vec![
                    format!("routing.{e32}.{e31}"),
                    "routing.<redacted: 65 characters>".to_owned(),
                ],
            "a path is measured in characters, not bytes"
        );
    }

    #[test]
    fn supplied_agrees_with_merge_about_what_the_machine_file_decided() {
        let machine = table(
            "[engine]\nmax_parallel = 4\n\n[routing]\nreview = { tier = \"mid\" }\n\n\
             [budgets]\nrun_usd = 15.0\n",
        );
        let repo =
            table("[routing]\nreview = { timeout_secs = 100 }\n\n[budgets]\nrun_usd = 3.0\n");
        let merged = merge(machine.clone(), repo.clone());
        for key in supplied(&machine, &repo) {
            let lookup = |table: &toml::Table| {
                let mut segments = key.split('.');
                let first = segments.next().expect("a key has a first segment");
                segments.try_fold(table.get(first)?.clone(), |value, segment| {
                    value.get(segment).cloned()
                })
            };
            assert_eq!(
                lookup(&merged),
                lookup(&machine),
                "`{key}` is reported as the machine's, so the merge must carry the machine's value"
            );
            assert_eq!(lookup(&repo), None, "`{key}` is also set by the repository");
        }
    }

    #[test]
    fn two_spellings_of_one_path_are_one_file_and_two_absent_files_are_not() {
        assert!(same_file(
            Path::new("a/upstroke.toml"),
            Path::new("a/upstroke.toml")
        ));
        assert!(!same_file(
            Path::new("upstroke-layers-absent-a/upstroke.toml"),
            Path::new("upstroke-layers-absent-b/upstroke.toml")
        ));
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(
            same_file(
                &manifest.join("Cargo.toml"),
                &manifest.join("src").join("..").join("Cargo.toml")
            ),
            "a file reached through `..` is the file it resolves to"
        );
        assert!(!same_file(
            &manifest.join("Cargo.toml"),
            &manifest.join("Cargo.lock")
        ));
    }

    #[test]
    fn a_refusal_of_merged_settings_names_the_machine_file_too() {
        let refused = beneath(
            UpstrokeError::Config {
                path: "repo/upstroke.toml".into(),
                message: "`max_parallel = 0` is not a ceiling".to_owned(),
            },
            Path::new("home/.upstroke/upstroke.toml"),
        );
        let text = refused.to_string();
        assert!(text.contains("repo/upstroke.toml"), "{text}");
        assert!(
            text.contains("`max_parallel = 0` is not a ceiling"),
            "{text}"
        );
        assert!(text.contains("home/.upstroke/upstroke.toml"), "{text}");

        let other = beneath(
            UpstrokeError::Refused {
                message: "not a config error".to_owned(),
            },
            Path::new("machine.toml"),
        );
        assert_eq!(other.to_string(), "not a config error");
    }
}
