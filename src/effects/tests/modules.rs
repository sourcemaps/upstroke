#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::{fs, io};

use super::super::{
    USED_GOVERNED_LINTS, blank_comments, blank_comments_and_strings, governed_allows,
    normalize_lint, production_region,
};
use super::artifacts::{SITES_WITHOUT_A_FUNNEL, artifact_content, funnel_module};
use super::cfg;
use super::denylist::inline_module_openers;
use super::{
    AllowlistEntry, allowlist, clippy_outcome, clippy_outcomes, repo_root, scanned_sources,
    scratch_dir,
};
use crate::topology::effects::EffectSiteId;

pub(super) fn every_site_the_inventory_declares_has_a_funnel_that_names_it_or_is_recorded_absent() {
    let list = allowlist();
    let funnel: BTreeMap<&str, &AllowlistEntry> = list
        .funnel
        .iter()
        .map(|entry| (entry.path.as_str(), entry))
        .collect();

    let mut modules: BTreeSet<String> = BTreeSet::new();
    for site in EffectSiteId::all() {
        modules.insert(site.module().to_owned());
    }
    assert_eq!(modules.len(), 7, "{modules:?}");
    for module in &modules {
        assert!(
            funnel.contains_key(module.as_str()),
            "`{module}` is a funnel module the inventory names and the allowlist's \
             funnel section does not list it"
        );
    }

    let mut sources: BTreeMap<String, String> = BTreeMap::new();
    let mut unimplemented = Vec::new();
    let mut mechanisms: BTreeMap<&str, &str> = BTreeMap::new();
    for site in EffectSiteId::all() {
        let group = site.group().name();
        let module = funnel_module(site);
        let entry = funnel[module];
        if entry.absent {
            unimplemented.push(site.name());
            continue;
        }
        let inventory = site.module();
        let source = sources.entry(module.to_owned()).or_insert_with(|| {
            let mut combined = String::new();
            let text = fs::read_to_string(repo_root().join(module)).expect("read funnel module");
            combined.push_str(&blank_comments_and_strings(&production_region(&text)));
            combined.push('\n');
            if module != inventory
                && Path::new(module)
                    .starts_with(super::fences::module_directory(Path::new(inventory)))
            {
                let parent_text = fs::read_to_string(repo_root().join(inventory))
                    .expect("read declared parent funnel module");
                combined.push_str(&blank_comments_and_strings(&production_region(
                    &parent_text,
                )));
                combined.push('\n');
            }
            combined
        });
        let variant = format!("{group}Site::{}", site.variant());
        let parameter = format!(": {group}Site");
        if source.contains(&variant) {
            mechanisms.insert(group, "variant");
        } else if source.contains(&parameter) {
            mechanisms.insert(group, "parameter");
        } else {
            unimplemented.push(site.name());
        }
    }
    let distinct: BTreeSet<&str> = mechanisms.values().copied().collect();
    assert_eq!(distinct.len(), 2, "{mechanisms:?}");

    let expected: BTreeSet<String> = SITES_WITHOUT_A_FUNNEL
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    let actual: BTreeSet<String> = unimplemented.into_iter().collect();
    assert_eq!(
        actual, expected,
        "the set of sites no funnel names moved. Each one is a row of the site \
         inventory in reconciliation-D.md and needs a reason."
    );
}

pub(super) fn no_production_api_exports_a_writable_process_command() {
    fn command_returning_public_signatures(source: &str) -> Vec<String> {
        let code = blank_comments_and_strings(&production_region(source));
        let mut found = Vec::new();
        for (at, _) in code.match_indices("pub") {
            let before_ok = at == 0
                || !(code.as_bytes()[at - 1].is_ascii_alphanumeric()
                    || code.as_bytes()[at - 1] == b'_');
            let tail = &code[at..];
            if !before_ok {
                continue;
            }
            let after_pub = tail["pub".len()..].trim_start();
            let item = if let Some(restricted) = after_pub.strip_prefix('(') {
                let Some(close) = restricted.find(')') else {
                    continue;
                };
                if restricted[..close].trim() != "crate" {
                    continue;
                }
                restricted[close + 1..].trim_start()
            } else {
                after_pub
            };
            if !item.starts_with("fn ") {
                continue;
            }
            let end = tail.find(['{', ';']).unwrap_or(tail.len());
            let signature = &tail[..end];
            let Some(arrow) = signature.find("->") else {
                continue;
            };
            let returns = &signature[arrow + 2..];
            let names_command = returns
                .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
                .any(|token| token == "Command");
            if names_command {
                found.push(signature.split_whitespace().collect::<Vec<_>>().join(" "));
            }
        }
        found
    }

    let mut escapes = Vec::new();
    for (path, source) in scanned_sources() {
        for signature in command_returning_public_signatures(&source) {
            escapes.push(format!("{path}: {signature}"));
        }
    }
    assert!(escapes.is_empty(), "writable Command escapes: {escapes:#?}");

    assert_eq!(
        command_returning_public_signatures(
            "pub fn renamed() -> std::process::Command { todo!() }\n\
             pub ( crate )\n fn pointer() -> fn() -> Command { todo!() }\n\
             fn private() -> Command { todo!() }\n\
             pub fn consumes(_: Command) -> ProcessOutput { todo!() }"
        )
        .len(),
        2,
        "the structural control must catch direct and function-pointer returns only"
    );
}

pub(super) fn every_file_durability_barrier_in_a_funnel_module_goes_through_one_call() {
    const BARRIERS: &[(&str, &str, usize)] = &[
        ("src/util.rs", "fsync_file", 1),
        ("src/util.rs", "fsync_dir", 1),
    ];
    let util = artifact_content(
        &fs::read_to_string(repo_root().join("src/util.rs")).expect("src/util.rs"),
    );
    for (file, function, expected) in BARRIERS {
        let body = util
            .split_once(&format!("fn {function}("))
            .unwrap_or_else(|| panic!("{file} no longer defines `{function}`"))
            .1;
        let body = &body[..body.find("\n}\n").expect("the function ends")];
        let calls = body.matches(".sync_all()").count();
        assert_eq!(
            calls, *expected,
            "`{function}` makes {calls} durability syscall(s), not {expected}; deleting \
             the barrier from inside it is exactly PR5-CONF-012's surviving mutation"
        );
    }

    const FUNNELS: &[&str] = &[
        "src/rundir.rs",
        "src/rundir/answers.rs",
        "src/rundir/cleanup.rs",
        "src/rundir/husks.rs",
        "src/rundir/locks.rs",
        "src/rundir/publication.rs",
        "src/rundir/report.rs",
        "src/workspace_manager.rs",
        "src/workspace_manager/intents.rs",
        "src/workspace_manager/objects.rs",
        "src/workspace_manager/refs.rs",
        "src/workspace_manager/root.rs",
        "src/workspace_manager/worktree_ops.rs",
        "src/events/log.rs",
        "src/runner/container.rs",
        "src/runner/container/intent_store.rs",
        "src/runner/container/ops.rs",
    ];
    for path in FUNNELS {
        let source =
            fs::read_to_string(repo_root().join(path)).unwrap_or_else(|_| panic!("{path}"));
        let production = blank_comments_and_strings(&production_region(&source));
        assert_eq!(
            production.matches(".sync_all()").count(),
            0,
            "{path} calls `sync_all` directly; the file barrier is `util::fsync_file` \
             and the directory barrier is `util::fsync_dir`"
        );
    }

    let log = fs::read_to_string(repo_root().join("src/events/log.rs")).expect("src/events/log.rs");
    assert_eq!(
        blank_comments_and_strings(&production_region(&log))
            .matches(".sync_data()")
            .count(),
        1,
        "the log's own barrier is one `sync_data`; \
         `events::log::tests::the_event_log_is_written_in_exactly_one_module` \
         is the census that owns it"
    );
}

pub(super) fn check_view_census_module_inventory(
    src_root: &Path,
    expected: &BTreeSet<PathBuf>,
    mut read_dir: impl FnMut(&Path) -> io::Result<fs::ReadDir>,
) -> Result<(), BTreeSet<PathBuf>> {
    fn walk_rs(
        path: &Path,
        into: &mut Vec<PathBuf>,
        read_dir: &mut impl FnMut(&Path) -> io::Result<fs::ReadDir>,
    ) {
        let metadata =
            fs::metadata(path).unwrap_or_else(|err| panic!("metadata {}: {err}", path.display()));
        if metadata.is_dir() {
            let entries =
                read_dir(path).unwrap_or_else(|err| panic!("read_dir {}: {err}", path.display()));
            for entry in entries {
                walk_rs(
                    &entry.expect("container source entry").path(),
                    into,
                    read_dir,
                );
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            into.push(path.to_path_buf());
        }
    }

    let runner = src_root.join("runner");
    let mut raw_paths = Vec::new();
    for entry in read_dir(&runner).expect("read runner source directory") {
        let entry = entry.expect("runner source entry");
        if entry
            .file_name()
            .as_encoded_bytes()
            .starts_with(b"container")
        {
            walk_rs(&entry.path(), &mut raw_paths, &mut read_dir);
        }
    }
    let modules: BTreeSet<_> = raw_paths
        .into_iter()
        .map(|path| {
            path.strip_prefix(src_root)
                .expect("under src/")
                .to_path_buf()
        })
        .filter(|path| {
            path == Path::new("runner/container/fake.rs")
                || !cfg::WHOLE_FILE_TEST_MODULES.contains(path)
        })
        .collect();
    if &modules == expected {
        Ok(())
    } else {
        Err(modules)
    }
}

pub(super) fn the_view_directory_has_one_definition_in_the_tree() {
    let src_root = repo_root().join("src");
    let expected = BTreeSet::from([
        PathBuf::from("runner/container.rs"),
        PathBuf::from("runner/container/census.rs"),
        PathBuf::from("runner/container/client.rs"),
        PathBuf::from("runner/container/codec.rs"),
        PathBuf::from("runner/container/diagnostics.rs"),
        PathBuf::from("runner/container/env.rs"),
        PathBuf::from("runner/container/exec.rs"),
        PathBuf::from("runner/container/fake.rs"),
        PathBuf::from("runner/container/hooks.rs"),
        PathBuf::from("runner/container/intent.rs"),
        PathBuf::from("runner/container/intent_store.rs"),
        PathBuf::from("runner/container/lifecycle.rs"),
        PathBuf::from("runner/container/ops.rs"),
        PathBuf::from("runner/container/resolve.rs"),
        PathBuf::from("runner/container/runtime.rs"),
        PathBuf::from("runner/container/view.rs"),
    ]);
    if let Err(modules) =
        check_view_census_module_inventory(&src_root, &expected, |path| fs::read_dir(path))
    {
        panic!(
            "the container substrate's production modules moved; the seam this test \
             pins may no longer be inside the scanned set. Expected {expected:?}; scanned {modules:?}"
        );
    }
    let container: Vec<_> = expected
        .into_iter()
        .map(|path| {
            let source = fs::read_to_string(src_root.join(&path))
                .unwrap_or_else(|err| panic!("read {}: {err}", path.display()));
            (path, source)
        })
        .collect();

    let mut sites = Vec::new();
    let mut located = Vec::new();
    for (path, source) in &container {
        let code = blank_comments(&production_region(source));
        for (index, _) in code.match_indices("\"views\"") {
            let line = code
                .get(..index)
                .expect("a string match starts at a character boundary")
                .matches('\n')
                .count()
                + 1;
            sites.push(path.as_path());
            located.push(format!("{}:{line}", path.display()));
        }
    }
    assert_eq!(
        sites,
        [Path::new("runner/container/census.rs")],
        "the R19 view directory segment is declared in more than one production \
         site. `census::VIEWS_DIR` is the one definition and `exec::view_dir` \
         delegates to `census::view_path`; a second literal is a path that can \
         drift away from the census that has to find it, and no behavioural test \
         crosses the two halves. Sites found: {located:?}"
    );

    let (_, census) = container
        .iter()
        .find(|(path, _)| path.as_path() == Path::new("runner/container/census.rs"))
        .expect("the census module is in the scanned set");
    assert!(
        blank_comments(&production_region(census))
            .contains("pub const VIEWS_DIR: &str = \"views\";"),
        "the scan cannot see the declaration it is counting"
    );

    let root = Path::new("/private/root");
    let name = crate::runner::container::intent::ContainerName::from_parts(
        "repokey",
        "run01",
        "inc01",
        "0123456789abcdef",
    )
    .expect("a well-formed container name");
    assert_eq!(
        crate::runner::container::exec::view_dir(root, &name),
        crate::runner::container::census::view_path(root, &name),
        "the runner mounts the view somewhere the census does not look"
    );
}

pub(super) fn the_module_scan_reads_ancestry_and_visibility_rather_than_text_after_an_attribute() {
    use crate::effects::census_domain::{ScannedDeclaration, scan_module_declarations};
    use crate::effects::{Predicate, entails_test, parse_predicate};

    fn scan(source: &str) -> Vec<ScannedDeclaration> {
        scan_module_declarations(source)
            .unwrap_or_else(|refusal| panic!("the fixture is readable: {refusal}"))
    }
    fn only(source: &str) -> ScannedDeclaration {
        let mut found = scan(source);
        assert_eq!(found.len(), 1, "{source:?} -> {found:#?}");
        found.remove(0)
    }

    let plain = only("#[cfg(test)]\nmod tests;\n");
    assert_eq!(plain.name, "tests");
    assert!(plain.inline_path.is_empty());
    assert_eq!(plain.guard, "test");
    assert!(plain.test_only);

    for written in [
        "#[cfg(test)]\npub mod helpers;\n",
        "#[cfg(test)]\npub(crate) mod helpers;\n",
        "#[cfg(test)]\npub(super) mod helpers;\n",
        "#[cfg(test)]\npub(in crate::a::b) mod helpers;\n",
    ] {
        let qualified = only(written);
        assert_eq!(qualified.name, "helpers", "{written:?}");
        assert!(qualified.test_only, "{written:?}");
    }
    assert!(!only("pub(crate) mod helpers;\n").test_only);

    let inherited =
        only("#[cfg(test)]\npub(crate) mod test_support {\n    pub(crate) mod readiness;\n}\n");
    assert_eq!(inherited.name, "readiness");
    assert_eq!(inherited.inline_path, vec!["test_support".to_owned()]);
    assert_eq!(inherited.guard, "test");
    assert!(inherited.test_only);
    let ungated = only("pub(crate) mod test_support {\n    pub(crate) mod readiness;\n}\n");
    assert_eq!(ungated.inline_path, vec!["test_support".to_owned()]);
    assert!(
        !ungated.test_only,
        "a declaration under an unguarded inline module is production code"
    );

    let deep =
        only("mod outer {\n    #[cfg(test)]\n    mod middle {\n        pub mod leaf;\n    }\n}\n");
    assert_eq!(deep.name, "leaf");
    assert_eq!(
        deep.inline_path,
        vec!["outer".to_owned(), "middle".to_owned()]
    );
    assert!(deep.test_only);

    let both = scan("#[cfg(test)]\nmod inner {\n    mod under;\n}\nmod beside;\n");
    assert_eq!(both.len(), 2, "{both:#?}");
    assert_eq!(both[0].name, "under");
    assert_eq!(both[0].inline_path, vec!["inner".to_owned()]);
    assert!(both[0].test_only);
    assert_eq!(both[1].name, "beside");
    assert!(both[1].inline_path.is_empty());
    assert!(
        !both[1].test_only,
        "a declaration after the guarded block inherited a guard that had closed"
    );

    let after_a_function = scan("#[cfg(test)]\nfn helper() {}\nmod plain;\n");
    assert_eq!(after_a_function.len(), 1, "{after_a_function:#?}");
    assert!(!after_a_function[0].test_only);
    assert!(
        scan("#[cfg(test)]\nmod tests {\n    fn t() {}\n}\n").is_empty(),
        "an inline module with a body names no file"
    );

    for (written, expected) in [
        ("#[cfg(test)]\nmod x;\n", true),
        ("#[cfg(all(test, unix))]\nmod x;\n", true),
        ("#[cfg(all(unix, all(test, windows)))]\nmod x;\n", true),
        ("#[cfg(test)]\n#[cfg(unix)]\nmod x;\n", true),
        ("#[cfg(unix)]\nmod outer {\n#[cfg(test)]\nmod x;\n}\n", true),
        ("#[cfg(any(test, unix))]\nmod x;\n", false),
        ("#[cfg(not(test))]\nmod x;\n", false),
        ("#[cfg(unix)]\nmod x;\n", false),
        ("#[cfg(feature = \"slow\")]\nmod x;\n", false),
        ("mod x;\n", false),
        ("#[cfg_attr(not(test), cfg(test))]\nmod x;\n", true),
        (
            "#[cfg_attr(not(test), cfg_attr(all(), cfg(any())))]\nmod x;\n",
            true,
        ),
        (
            "#[cfg_attr(not(test), allow(dead_code), cfg(test))]\nmod x;\n",
            true,
        ),
        ("#[cfg_attr(unix, cfg(test))]\nmod x;\n", false),
        ("#[cfg_attr(test, cfg(any()))]\nmod x;\n", false),
        ("#[cfg_attr(not(test), allow(dead_code))]\nmod x;\n", false),
        (
            "#[cfg(all(feature = \"a\\\"\", test, feature = \"b\\\"\"))]\nmod x;\n",
            true,
        ),
        (
            "#[cfg(all(feature = \"\\\", test, y = \\\"\"))]\nmod x;\n",
            false,
        ),
    ] {
        assert_eq!(
            only(written).test_only,
            expected,
            "{written:?} was decided the other way"
        );
    }
    for refused in [
        "#![cfg_attr(not(test), cfg(test))]\nmod x;\n",
        "#[cfg_attr(not(te st), cfg(test))]\nmod x;\n",
    ] {
        assert!(
            scan_module_declarations(refused).is_err(),
            "{refused:?}: a generated `cfg` the scan cannot place or read was classified anyway"
        );
    }

    for written in ["test", "all(test, unix)", "not(any(not(test), unix))"] {
        let pred = parse_predicate(written).unwrap_or_else(|why| panic!("{written}: {why}"));
        assert!(entails_test(&pred), "`{written}` does not entail `test`");
    }
    for written in [
        "any(test, unix)",
        "not(test)",
        "unix",
        "target_os = \"linux\"",
        "all(unix, windows)",
    ] {
        let pred = parse_predicate(written).unwrap_or_else(|why| panic!("{written}: {why}"));
        assert!(
            !entails_test(&pred),
            "`{written}` was read as entailing `test`"
        );
    }
    assert_eq!(
        parse_predicate("all(test, unix)").map(|pred| pred.render()),
        Ok("all(test, unix)".to_owned())
    );
    assert_eq!(parse_predicate("test"), Ok(Predicate::Test));

    for prose in [
        "// #[cfg(test)] mod ghost;\n",
        "/* #[cfg(test)] mod ghost; */\n",
        "/// #[cfg(test)] mod ghost;\nfn documented() {}\n",
        "const S: &str = \"#[cfg(test)] mod ghost;\";\n",
        "const S: &str = r#\"#[cfg(test)] mod ghost;\"#;\n",
        "const S: &[u8] = b\"#[cfg(test)] mod ghost;\";\n",
    ] {
        assert!(scan(prose).is_empty(), "{prose:?} derived a declaration");
    }
    let after_a_brace_char = only("const C: char = '{';\n#[cfg(test)]\nmod real;\n");
    assert_eq!(after_a_brace_char.name, "real");
    assert!(after_a_brace_char.inline_path.is_empty());
    assert!(after_a_brace_char.test_only);

    assert!(scan("fn models() {}\nstruct modest;\n").is_empty());

    let past_a_macro = only("thread_local! {\n    static X: u8 = 0;\n}\n#[cfg(test)]\nmod real;\n");
    assert_eq!(past_a_macro.name, "real");
    assert!(past_a_macro.inline_path.is_empty());
    assert!(past_a_macro.test_only);
    let after_attributed_macro = only("#[cfg(test)]\nlazy! [ a, b ]\nmod plain;\n");
    assert_eq!(after_attributed_macro.name, "plain");
    assert!(
        !after_attributed_macro.test_only,
        "a `#[cfg(test)]` above a macro invocation carried to the next item"
    );
    let past_a_negation = only("fn f() { let _ = a != b; }\n#[cfg(test)]\nmod real;\n");
    assert_eq!(past_a_negation.name, "real");
    assert!(past_a_negation.test_only);

    for tokens in [
        "macro_rules! m {\n    (mod $n:ident) => {\n        ()\n    };\n}\n",
        "m! { mod }\n",
        "outer! { inner! { mod } }\n",
    ] {
        assert_eq!(
            scan_module_declarations(tokens).map(|found| found.len()),
            Ok(0),
            "{tokens:?} was read as items rather than discarded"
        );
    }
    let beside_a_macro = only(
        "macro_rules! m {\n    (mod $n:ident) => {\n        ()\n    };\n}\n#[cfg(test)]\nmod real;\n",
    );
    assert_eq!(beside_a_macro.name, "real");
    assert!(beside_a_macro.test_only);

    for spaced in [
        "vec ! [1, 2];\n#[cfg(test)]\nmod real;\n",
        "assert /* sic */ ! (a == b);\n#[cfg(test)]\nmod real;\n",
        "macro_rules ! m {\n    () => {\n        fn go() {}\n    };\n}\n#[cfg(test)]\nmod real;\n",
        "macro_rules ! m {\n    (mod $n:ident) => {\n        ()\n    };\n}\n#[cfg(test)]\nmod real;\n",
        "macro_rules /* named next */ ! m {\n    (mod $n:ident) => {\n        ()\n    };\n}\n#[cfg(test)]\nmod real;\n",
    ] {
        let past = only(spaced);
        assert_eq!(past.name, "real", "{spaced:?}");
        assert!(past.test_only, "{spaced:?}");
    }

    let inside_a_negated_block = only(
        "#[cfg(test)]\nmod outer {\n    fn f() {\n        if !ready { }\n    }\n    mod inner;\n}\n",
    );
    assert_eq!(inside_a_negated_block.name, "inner");
    assert_eq!(
        inside_a_negated_block.inline_path,
        vec!["outer".to_owned()],
        "a negated condition was read as a macro and swallowed the block"
    );
    assert!(inside_a_negated_block.test_only);
    for negation in [
        "fn f() { if !ready { } }\n#[cfg(test)]\nmod real;\n",
        "fn f() { while !done { } }\n#[cfg(test)]\nmod real;\n",
        "fn f() { let _ = !flag; }\n#[cfg(test)]\nmod real;\n",
    ] {
        let past = only(negation);
        assert_eq!(past.name, "real", "{negation:?}");
        assert!(past.test_only, "{negation:?}");
    }
    let inside_a_negated_block = only(
        "#[cfg(test)]\nmod outer {\n    fn f() {\n        if !ready {\n            mod local;\n        }\n    }\n}\n",
    );
    assert_eq!(inside_a_negated_block.name, "local");
    assert_eq!(
        inside_a_negated_block.inline_path,
        vec!["outer".to_owned()],
        "the negated block was skipped as a macro body and its declaration lost"
    );
    assert!(inside_a_negated_block.test_only);
    let inside_a_negated_loop = only(
        "mod outer {\n    fn f() {\n        while !done {\n            mod local;\n        }\n    }\n}\n",
    );
    assert_eq!(inside_a_negated_loop.name, "local");
    assert!(!inside_a_negated_loop.test_only);

    for negated_group in [
        "#[cfg(test)]\nmod outer {\n    fn f() -> bool {\n        if !({ mod local {} true }) { false } else { true }\n    }\n}\n",
        "mod outer {\n    fn f() -> bool {\n        !({ mod local {} true })\n    }\n}\n",
        "mod outer {\n    fn f() {\n        while !({ mod local {} false }) { }\n    }\n}\n",
        "mod outer {\n    fn f() -> bool {\n        return !({ mod local {} true });\n    }\n}\n",
    ] {
        let read = scan_module_declarations(negated_group)
            .unwrap_or_else(|refusal| panic!("{negated_group:?} was refused: {refusal}"));
        assert!(
            read.is_empty(),
            "an inline `mod local {{}}` names no file, so it is a scope and not a declaration: \
             {negated_group:?} -> {read:#?}"
        );
    }
    let through_a_negated_group = only(
        "#[cfg(test)]\nmod outer {\n    fn f() -> bool {\n        if !({ mod local; true }) { false } else { true }\n    }\n}\n",
    );
    assert_eq!(through_a_negated_group.name, "local");
    assert_eq!(
        through_a_negated_group.inline_path,
        vec!["outer".to_owned()],
        "the negated group was skipped as a macro body and its declaration lost"
    );
    assert!(through_a_negated_group.test_only);

    for (written, expected) in [
        ("#[cfg(test)]\nmod r#type;\n", "type"),
        ("#[cfg(test)]\npub(crate) mod r#fn;\n", "fn"),
        ("#[cfg(test)]\nmod r#tests;\n", "tests"),
    ] {
        let raw = only(written);
        assert_eq!(raw.name, expected, "{written:?}");
        assert!(raw.test_only, "{written:?}");
    }
    assert!(scan("struct r#mod;\nfn f() { let raw = 1; }\n").is_empty());
    let beside_a_raw_word = only("fn raw() {}\n#[cfg(test)]\nmod real;\n");
    assert_eq!(beside_a_raw_word.name, "real");

    let raw_binding = "fn f() { let r#mod = 1; }\n#[cfg(test)]\nmod tests;\n";
    let read = scan_module_declarations(raw_binding).unwrap_or_else(|refusal| {
        panic!("`let r#mod = 1;` is valid Rust and was refused: {refusal}")
    });
    assert_eq!(read.len(), 1, "{read:#?}");
    assert_eq!(read[0].name, "tests");
    assert!(read[0].test_only);

    let raw_in_a_use = "#[cfg(test)]\nmod harness {\n    use std::r#mod as tests;\n}\n";
    assert_eq!(
        scan_module_declarations(raw_in_a_use),
        Ok(Vec::new()),
        "`use std::r#mod as tests;` declares no module, and the text inside `r#mod` is not an \
         item"
    );

    for source in [
        "fn f() { let r#mod = 1; }\n#[cfg(test)]\nmod real;\n",
        "fn f() { let r#type = 1; }\n#[cfg(test)]\nmod real;\n",
        "fn f() { let r = 1; }\n#[cfg(test)]\nmod real;\n",
        "fn f() { let raw = 1; }\n#[cfg(test)]\nmod real;\n",
    ] {
        assert_eq!(only(source).name, "real", "{source:?}");
        assert_eq!(
            scan_module_declarations(&source.replace('\n', "\r\n")),
            scan_module_declarations(source),
            "CRLF: {source:?}"
        );
    }

    let past_a_raw_macro = only("r#if! { let _ = 1; }\n#[cfg(test)]\nmod real;\n");
    assert_eq!(past_a_raw_macro.name, "real");
    assert!(past_a_raw_macro.test_only);

    for fixture in [
        "#[cfg(test)]\npub(crate) mod test_support {\n    pub(crate) mod readiness;\n}\n",
        "mod outer {\n    #[cfg(test)]\n    mod middle {\n        pub mod leaf;\n    }\n}\n",
        "macro_rules ! m {\n    (mod $n:ident) => {\n        ()\n    };\n}\n#[cfg(test)]\nmod real;\n",
        "#[cfg(test)]\nmod r#type;\n",
    ] {
        let lf = scan_module_declarations(fixture);
        let crlf = scan_module_declarations(&fixture.replace('\n', "\r\n"));
        assert_eq!(lf, crlf, "CRLF changed the derivation for {fixture:?}");
        assert!(lf.is_ok_and(|found| found.len() == 1));
    }
    for refused in [
        "macro_rules! m {\n    () => {\n        #[cfg(test)]\n        mod x;\n    };\n}\n",
        "#[cfg(test)]\nmod tests;\n#[cfg(test)]\nmod tests;\n",
    ] {
        assert_eq!(
            scan_module_declarations(refused).is_err(),
            scan_module_declarations(&refused.replace('\n', "\r\n")).is_err(),
            "CRLF changed whether {refused:?} is refused"
        );
        assert!(scan_module_declarations(refused).is_err());
    }
}

pub(super) fn the_module_scan_reports_inline_modules_at_every_depth_with_what_they_write() {
    use crate::effects::census_domain::{scan_module_declarations, scan_modules};
    use crate::effects::lint_levels::leading_inner_attributes;

    let source = concat!(
        "//! docs\n",
        "#![deny(clippy::disallowed_methods)]\n",
        "\n",
        "mod plain;\n",
        "\n",
        "#[cfg(test)]\n",
        "#[allow(clippy::disallowed_methods)]\n",
        "pub(crate) mod outer {\n",
        "    #![allow(clippy::disallowed_types)]\n",
        "    // prose that says mod fake { } is not a module\n",
        "    const TEXT: &str = \"mod also_fake { }\";\n",
        "\n",
        "    pub mod inner {\n",
        "        mod leaf;\n",
        "        pub(super) mod deepest {}\n",
        "    }\n",
        "}\n",
        "\n",
        "#[derive(Debug)]\n",
        "struct Carrier;\n",
        "mod after_an_attributed_item {}\n",
        "\n",
        "#[allow(clippy::disallowed_macros)]\n",
        "mod declared;\n",
        "mod after_an_attributed_declaration {}\n",
    );
    let scanned = scan_modules(source).expect("the fixture scans");

    assert_eq!(
        scanned.declared,
        scan_module_declarations(source).expect("the fixture scans")
    );
    let declared: Vec<(&str, Vec<&str>)> = scanned
        .declared
        .iter()
        .map(|declaration| {
            (
                declaration.name.as_str(),
                declaration.inline_path.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    assert_eq!(
        declared,
        vec![
            ("plain", vec![]),
            ("leaf", vec!["outer", "inner"]),
            ("declared", vec![]),
        ]
    );

    let inline: Vec<(&str, Vec<&str>, usize, bool)> = scanned
        .inline
        .iter()
        .map(|module| {
            (
                module.name.as_str(),
                module.inline_path.iter().map(String::as_str).collect(),
                module.line,
                module.test_only,
            )
        })
        .collect();
    assert_eq!(
        inline,
        vec![
            ("outer", vec![], 8, true),
            ("inner", vec!["outer"], 13, true),
            ("deepest", vec!["outer", "inner"], 15, true),
            ("after_an_attributed_item", vec![], 21, false),
            ("after_an_attributed_declaration", vec![], 25, false),
        ],
        "every inline module, at every depth, in source order, and nothing a comment or a \
         string spells"
    );
    assert_eq!(
        inline_module_openers(source),
        scanned.inline.len(),
        "the cruder reading the engine guard checks the scan against disagrees with it on the \
         fixture that pins both"
    );
    for separator in super::super::RUSTC_WHITESPACE {
        let written = format!(
            "#[rustfmt::skip]\npub(super) mod{separator}declared_child{separator};\n\
             mod{separator}inline_child{separator}{{}}\n"
        );
        let read = scan_modules(&written).expect("the separator fixture scans");
        let declared: Vec<&str> = read.declared.iter().map(|d| d.name.as_str()).collect();
        let inline: Vec<&str> = read.inline.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(
            (declared, inline, inline_module_openers(&written)),
            (vec!["declared_child"], vec!["inline_child"], 1),
            "U+{:04X} separates tokens for rustc, so `mod`, it, and a name is a module rustc \
             compiles; the review of 84123789 executed `mod`, U+200E, a child of \
             `src/engine/attempt.rs` that no walk judged: {written:?}",
            u32::from(separator)
        );
    }

    let written = |module: &crate::effects::census_domain::ScannedInlineModule| -> Vec<String> {
        let own = format!(
            "{}\n{}\n",
            module.outer_attributes,
            leading_inner_attributes(&module.body)
        );
        governed_allows(&own)
            .iter()
            .flat_map(|allow| allow.lints.iter().cloned())
            .collect()
    };
    let by_name = |name: &str| {
        scanned
            .inline
            .iter()
            .find(|module| module.name == name)
            .expect("an inline module the fixture writes")
    };
    assert_eq!(
        written(by_name("outer")),
        vec![
            "disallowed_methods".to_owned(),
            "disallowed_types".to_owned()
        ],
        "an inline module's own attributes are the ones outside its braces and the ones inside"
    );
    assert!(
        by_name("outer").outer_attributes.contains("#[cfg(test)]"),
        "{:?}",
        by_name("outer").outer_attributes
    );
    for unattributed in [
        "inner",
        "deepest",
        "after_an_attributed_item",
        "after_an_attributed_declaration",
    ] {
        assert_eq!(
            (
                by_name(unattributed).outer_attributes.as_str(),
                written(by_name(unattributed)),
            ),
            ("", Vec::new()),
            "`{unattributed}` writes no attribute, and was handed one that belongs to a \
             neighbour"
        );
    }

    assert_eq!(
        leading_inner_attributes(source),
        "//! docs\n#![deny(clippy::disallowed_methods)]",
        "the leading attributes of a file are read up to its first item and no further"
    );
    assert_eq!(
        leading_inner_attributes("fn first() {}\n#![allow(x)]\n"),
        ""
    );
    assert_eq!(
        leading_inner_attributes("#![a]\r\n#![b(\r\n  c\r\n)]\r\nmod m;\r\n"),
        "#![a]\r\n#![b(\r\n  c\r\n)]"
    );
}

pub(super) fn is_the_literal_mod_tests_form(
    name: &str,
    inline_path: &[String],
    guard: &str,
) -> bool {
    name == "tests" && inline_path.is_empty() && guard == "test"
}

pub(super) fn a_narrowed_cfg_guard_is_test_only_but_is_not_the_literal_mod_tests_form() {
    use crate::effects::census_domain::{ScannedDeclaration, scan_module_declarations};

    fn only(source: &str) -> ScannedDeclaration {
        let mut found = scan_module_declarations(source)
            .unwrap_or_else(|refusal| panic!("the fixture is readable: {refusal}"));
        assert_eq!(found.len(), 1, "{source:?} -> {found:#?}");
        found.remove(0)
    }
    fn literal(declaration: &ScannedDeclaration) -> bool {
        is_the_literal_mod_tests_form(
            &declaration.name,
            &declaration.inline_path,
            &declaration.guard,
        )
    }

    let plain = only("#[cfg(test)]\nmod tests;\n");
    assert_eq!(plain.guard, "test");
    assert!(plain.test_only);
    assert!(literal(&plain), "{plain:#?}");

    for narrowed in [
        "#[cfg(all(test, unix))]\nmod tests;\n",
        "#[cfg(test)]\n#[cfg(unix)]\nmod tests;\n",
    ] {
        let declaration = only(narrowed);
        assert_eq!(declaration.name, plain.name);
        assert_eq!(declaration.inline_path, plain.inline_path);
        assert!(
            declaration.test_only,
            "a narrowed guard still entails `test`, so the file is still a whole-file test \
             module and still belongs in the census domain: {declaration:#?}"
        );
        assert_ne!(
            declaration.guard, plain.guard,
            "the guard is the only field that differs, so it is the only field that can \
             distinguish them"
        );
        assert!(
            !literal(&declaration),
            "{narrowed:?} is not the literal `#[cfg(test)] mod tests;` form: rustc compiles no \
             such module where the narrowing is false, and a census that counted it as the plain \
             form would skip a file that is not there and lose the module on that platform in \
             silence: {declaration:#?}"
        );
    }

    let inherited = only("#[cfg(test)]\nmod test_support {\n    pub(crate) mod readiness;\n}\n");
    assert_eq!(
        (inherited.guard.as_str(), inherited.name.as_str()),
        ("test", "readiness")
    );
    assert!(
        inherited.test_only && !literal(&inherited),
        "{inherited:#?}"
    );
    let other_name = only("#[cfg(test)]\nmod scaffold;\n");
    assert_eq!(other_name.guard, "test");
    assert!(other_name.inline_path.is_empty());
    assert!(
        other_name.test_only && !literal(&other_name),
        "{other_name:#?}"
    );
}

pub(super) fn the_module_resolver_refuses_every_shape_it_cannot_resolve() {
    use crate::effects::census_domain::{
        CandidateRefusal, ScanRefusal, candidates_for, contained_in, declaration_cycle,
        module_directory, scan_module_declarations, sole_present,
    };
    use crate::effects::parse_predicate;

    fn refusal(source: &str) -> ScanRefusal {
        scan_module_declarations(source).expect_err("this source is refused")
    }

    assert_eq!(
        refusal("#[cfg(test)\nmod tests;\n"),
        ScanRefusal::UnclosedAttribute { line: 1 }
    );
    assert_eq!(
        refusal("mod a { }\n}\n"),
        ScanRefusal::UnbalancedBraces { line: 2 }
    );
    for malformed in ["mod ;\n", "mod x = 3;\n", "mod trailing\n"] {
        assert!(
            matches!(refusal(malformed), ScanRefusal::MalformedDeclaration { .. }),
            "{malformed:?} was read as a declaration"
        );
    }

    for unreadable in [
        "#[cfg(sometimes(test))]\nmod x;\n",
        "#[cfg(test]\nmod x;\n",
        "#[cfg()]\nmod x;\n",
        "#[cfg(not(test, unix))]\nmod x;\n",
        "#[cfg(feature =)]\nmod x;\n",
    ] {
        assert!(
            matches!(refusal(unreadable), ScanRefusal::UnreadablePredicate { .. }),
            "{unreadable:?} was decided rather than refused"
        );
    }
    for unreadable in [
        "",
        "all(test",
        "not(test, unix)",
        "maybe(test)",
        "all(test) extra",
    ] {
        assert!(
            parse_predicate(unreadable).is_err(),
            "`{unreadable}` parsed"
        );
    }

    for pathed in [
        "#[path = \"elsewhere.rs\"]\nmod x;\n",
        "#[cfg_attr(unix, path = \"elsewhere.rs\")]\nmod x;\n",
    ] {
        assert!(
            matches!(
                refusal(pathed),
                ScanRefusal::UnsupportedPathAttribute { .. }
            ),
            "{pathed:?} was resolved"
        );
    }
    assert!(
        scan_module_declarations("#[path = \"x\"]\nstruct S;\nmod y;\n").is_ok(),
        "a `path` attribute on a non-module item is not a module path attribute"
    );

    for shaped in [
        "macro_rules! m {\n    () => {\n        mod x;\n    };\n}\n",
        "macro_rules! m {\n    () => {\n        #[cfg(test)]\n        mod x;\n    };\n}\n",
        "quote! { mod x; }\n",
        "paste!( mod x { } );\n",
        "items![ pub(crate) mod x; ]\n",
        "outer! { inner! { mod x; } }\n",
        "macro_rules! r#mod {\n    () => {\n        mod x;\n    };\n}\n",
        "macro_rules ! r#type {\n    () => {\n        #[cfg(test)]\n        mod x;\n    };\n}\n",
        "quote! { mod r#type; }\n",
        "r#if! { mod r#fn { } }\n",
    ] {
        assert!(
            matches!(refusal(shaped), ScanRefusal::ModuleShapedMacroBody { .. }),
            "{shaped:?} was read rather than refused"
        );
    }
    for spaced in [
        "macro_rules ! m {\n    () => {\n        mod x;\n    };\n}\n",
        "macro_rules\n! m {\n    () => {\n        #[cfg(test)]\n        mod x;\n    };\n}\n",
        "macro_rules /* named next */ ! m {\n    () => {\n        mod x;\n    };\n}\n",
        "#[rustfmt::skip]\nmacro_rules  !  m  {\n    () => {\n        mod x;\n    };\n}\n",
        "quote ! { mod x; }\n",
        "quote // why\n! { mod x; }\n",
        "quote /* why */ ! { pub(crate) mod x; }\n",
        "items\n    ![ mod x { } ]\n",
    ] {
        assert!(
            matches!(refusal(spaced), ScanRefusal::ModuleShapedMacroBody { .. }),
            "{spaced:?} was read rather than refused"
        );
    }

    for ordinary in [
        "vec![1, 2, 3];\n",
        "assert!(a == b, \"mod x; is prose here\");\n",
        "macro_rules! m {\n    () => {\n        fn go() {}\n    };\n}\n",
        "modify!(x);\n",
    ] {
        assert_eq!(
            scan_module_declarations(ordinary).map(|found| found.len()),
            Ok(0),
            "{ordinary:?} was not discarded cleanly"
        );
    }

    assert!(matches!(
        refusal("#![cfg(test)]\nmod x;\n"),
        ScanRefusal::UnsupportedInnerCfg { .. }
    ));

    assert!(matches!(
        refusal("#[cfg(test)]\nmod tests;\n#[cfg(test)]\nmod tests;\n"),
        ScanRefusal::DuplicateDeclaration { .. }
    ));
    assert!(
        scan_module_declarations("mod a {\n    mod x;\n}\nmod b {\n    mod x;\n}\n").is_ok(),
        "two parents each declaring `x` are not a duplicate"
    );

    let roots = crate::effects::tests::crate_roots();
    let root = repo_root();
    let named = |file: &str, inline: &[String], name: &str| {
        candidates_for(roots, &root.join(file), inline, name)
    };
    assert_eq!(
        named(
            "src/agent/proc.rs",
            &["test_support".to_owned()],
            "readiness"
        ),
        Ok([
            root.join("src/agent/proc/test_support/readiness.rs"),
            root.join("src/agent/proc/test_support/readiness/mod.rs"),
        ])
    );
    assert_eq!(
        named("src/agent/proc.rs", &[], "readiness"),
        Ok([
            root.join("src/agent/proc/readiness.rs"),
            root.join("src/agent/proc/readiness/mod.rs"),
        ])
    );
    for flattened in named("src/agent/proc.rs", &[], "readiness").expect("inside the package") {
        assert!(
            !flattened.is_file(),
            "{} exists, so the flattening mutation would resolve instead of refusing",
            flattened.display()
        );
    }

    assert_eq!(
        named("src/engine/mod.rs", &[], "tests").map(|pair| pair[0].clone()),
        Ok(root.join("src/engine/tests.rs"))
    );
    assert_eq!(
        named("src/lib.rs", &[], "effects").map(|pair| pair[0].clone()),
        Ok(root.join("src/effects.rs"))
    );
    assert_eq!(
        named("src/main.rs", &[], "tests").map(|pair| pair[0].clone()),
        Ok(root.join("src/tests.rs"))
    );
    assert!(
        roots.is_root(&root.join("examples/probe.rs")),
        "`examples/probe.rs` is a target of this package: {:?}",
        roots.roots().collect::<Vec<_>>()
    );
    assert_eq!(
        named("examples/probe.rs", &[], "helper").map(|pair| pair[0].clone()),
        Ok(root.join("examples/helper.rs"))
    );
    assert_eq!(
        named("src/a/lib.rs", &[], "tests").map(|pair| pair[0].clone()),
        Ok(root.join("src/a/lib/tests.rs"))
    );
    assert_eq!(
        named("src/a/b/main.rs", &[], "tests").map(|pair| pair[0].clone()),
        Ok(root.join("src/a/b/main/tests.rs"))
    );
    assert_eq!(
        module_directory(roots, &root.join("src/a/mod.rs")),
        Ok(root.join("src/a"))
    );
    assert_eq!(
        module_directory(roots, &root.join("src/a/other.rs")),
        Ok(root.join("src/a/other")),
        "an ordinary module owns a directory named after it, never its parent"
    );
    let elsewhere = std::env::temp_dir().join("upstroke-not-this-package/src/lib.rs");
    assert_eq!(
        module_directory(roots, &elsewhere),
        Err(CandidateRefusal::OutsideThePackage {
            declared_in: elsewhere.clone(),
            package_dir: root.clone(),
        })
    );
    assert!(
        CandidateRefusal::OutsideThePackage {
            declared_in: elsewhere,
            package_dir: root.clone(),
        }
        .to_string()
        .contains("does not say whether it is a crate root"),
        "the refusal says what it could not decide"
    );

    let pair = named("src/a.rs", &[], "b").expect("an ordinary module");
    assert_eq!(sole_present(&pair, &|_| false), Err(0));
    assert_eq!(sole_present(&pair, &|_| true), Err(2));
    assert_eq!(sole_present(&pair, &|at| at == pair[0]), Ok(&pair[0]));
    assert_eq!(sole_present(&pair, &|at| at == pair[1]), Ok(&pair[1]));

    let base = Path::new("src/agent");
    assert!(contained_in(
        base,
        Path::new("src/agent/proc/test_support/readiness.rs")
    ));
    assert!(
        !contained_in(base, base),
        "a directory does not contain itself"
    );
    assert!(!contained_in(base, Path::new("src/effects.rs")));
    assert!(
        !contained_in(base, Path::new("src/agent/../effects.rs")),
        "a `..` component escapes and must not read as contained"
    );

    let edge = |from: &str, to: &str| (PathBuf::from(from), PathBuf::from(to));
    let forest = vec![edge("a.rs", "a/b.rs"), edge("a/b.rs", "a/b/c.rs")];
    assert_eq!(declaration_cycle(&forest), None);
    assert!(
        declaration_cycle(&[edge("a.rs", "a.rs")]).is_some(),
        "a file declaring itself is a cycle"
    );
    assert!(
        declaration_cycle(&[edge("a.rs", "b.rs"), edge("b.rs", "a.rs")]).is_some(),
        "a two-file loop is a cycle"
    );
    let branching = vec![
        edge("a.rs", "a/b.rs"),
        edge("a.rs", "a/c.rs"),
        edge("a/c.rs", "a.rs"),
    ];
    let closed = declaration_cycle(&branching).expect("the second edge closes a loop");
    assert_eq!(
        closed.first(),
        closed.last(),
        "a reported cycle must start and end at the same node: {closed:?}"
    );
    assert!(
        closed.contains(&PathBuf::from("a/c.rs")),
        "the reported cycle does not name the branch that closes it: {closed:?}"
    );
    assert_eq!(
        declaration_cycle(&[edge("a.rs", "a/b.rs"), edge("a.rs", "a/c.rs")]),
        None
    );
    let deferred = vec![
        edge("a.rs", "a/b.rs"),
        edge("a/b.rs", "a/b/leaf.rs"),
        edge("a.rs", "a/c.rs"),
        edge("a/c.rs", "a/d.rs"),
        edge("a/d.rs", "a/c.rs"),
    ];
    assert!(
        declaration_cycle(&deferred).is_some(),
        "a cycle two branches deep was not reached"
    );
}

pub(super) fn the_cfg_census_resolves_module_directories_through_the_target_inventory() {
    for (file, directory) in [
        ("src/lib.rs", "src"),
        ("src/main.rs", "src"),
        ("examples/probe.rs", "examples"),
        ("src/engine/mod.rs", "src/engine"),
        ("src/effects.rs", "src/effects"),
        ("src/a/lib.rs", "src/a/lib"),
        ("src/a/main.rs", "src/a/main"),
    ] {
        assert_eq!(cfg::module_dir(file), directory, "`{file}`");
    }
}

pub(super) fn the_file_level_lint_reader_is_a_census_instrument_and_not_a_shipped_api() {
    fn absent_from_production(source: &str) -> Vec<String> {
        let production = crate::effects::production_code(source);
        let whole = blank_comments_and_strings(source);
        let mut wrong = Vec::new();
        for needle in [
            "fn file_level_lint_state(",
            "fn what_a_lint_path_names(",
            "mod lint_levels",
        ] {
            if !whole.contains(needle) {
                wrong.push(format!("`{needle}` is not in src/effects.rs at all"));
            }
            if production.contains(needle) {
                wrong.push(format!(
                    "`{needle}` survives into the production region, which makes it a shipped \
                     surface rather than a census instrument"
                ));
            }
        }
        wrong
    }

    let source = fs::read_to_string(repo_root().join("src/effects.rs")).expect("src/effects.rs");
    assert!(
        absent_from_production(&source).is_empty(),
        "{:#?}",
        absent_from_production(&source)
    );
    let crlf = source.replace('\n', "\r\n");
    assert!(
        absent_from_production(&crlf).is_empty(),
        "{:#?}",
        absent_from_production(&crlf)
    );

    assert!(
        blank_comments_and_strings(&source).contains("pub(crate) mod lint_levels"),
        "the lint reader's module is no longer `pub(crate)`"
    );
    assert!(
        !blank_comments_and_strings(&source).contains("pub mod lint_levels"),
        "the lint reader's module is `pub`, which is the surface this repair removed"
    );

    for prologue in [
        "#![deny(clippy::disallowed_types)]\n",
        "#![deny(clippy::disallowed_types)]\r\n",
        "//! docs\r\n#![allow(clippy::too_many_arguments)]\r\n#![forbid(clippy::disallowed_macros)]\r\n",
    ] {
        let wanted = if prologue.contains("forbid") {
            ("clippy::disallowed_macros", Some("forbid"))
        } else {
            ("clippy::disallowed_types", Some("deny"))
        };
        assert_eq!(
            crate::effects::lint_levels::file_level_lint_state(prologue, wanted.0),
            wanted.1,
            "{prologue:?}"
        );
    }
}

pub(super) fn the_file_level_lint_reader_answers_what_rustc_does() {
    use crate::effects::lint_levels::{
        Resolution, file_level_lint_resolution, file_level_lint_worlds,
    };

    const GOVERNED: [(&str, &str); 3] = [
        (
            "clippy::disallowed_methods",
            "pub fn go(p: &std::path::Path) { let _ = std::fs::write(p, \"x\"); }\n",
        ),
        (
            "clippy::disallowed_types",
            "pub fn go() -> Option<std::process::Command> { None }\n",
        ),
        (
            "clippy::disallowed_macros",
            "pub fn go() { eprintln!(\"x\"); }\n",
        ),
    ];

    fn predict_world(
        level: Option<&'static str>,
        refused_downgrade: bool,
    ) -> (bool, Vec<&'static str>, bool) {
        if refused_downgrade {
            return (false, Vec::new(), true);
        }
        match level {
            Some("allow" | "expect") => (true, Vec::new(), false),
            None | Some("warn") => (true, vec!["warning"], false),
            Some("deny" | "forbid") => (false, vec!["error"], false),
            other => panic!("the reader answered `{other:?}`, which nothing predicts"),
        }
    }

    fn predict(resolution: Resolution) -> (bool, Vec<&'static str>, bool) {
        assert!(
            !resolution.undecided,
            "a row of the decided table left the reader undecided: {resolution:?}"
        );
        predict_world(resolution.level, resolution.refused_downgrade)
    }

    enum Wants {
        Predicted(Resolution),
        Builds(bool),
        AnotherLintsOldName(Resolution),
    }

    fn starts_the_file(prologue: &str) -> bool {
        prologue.starts_with('\u{feff}')
            || (prologue.starts_with("#!") && !prologue.starts_with("#!["))
    }

    fn judge(
        lint: &str,
        tag: &str,
        wants: &Wants,
        (built, fired, rejected, diagnostics): (bool, Vec<String>, bool, Vec<(String, String)>),
        observed_shapes: &mut BTreeSet<(bool, Vec<String>, bool)>,
    ) {
        match *wants {
            Wants::Predicted(resolution) => {
                let (wants_build, wants_fired, wants_rejected) = predict(resolution);
                assert_eq!(
                    (built, fired.clone(), rejected),
                    (
                        wants_build,
                        wants_fired
                            .iter()
                            .map(|level| (*level).to_owned())
                            .collect(),
                        wants_rejected
                    ),
                    "`{tag}` for `{lint}` — the reader answered {resolution:?} and clippy-driver \
                     did something else: built={built} fired={fired:?} E0453={rejected}; all \
                     diagnostics {diagnostics:?}"
                );
                observed_shapes.insert((built, fired, rejected));
            }
            Wants::Builds(builds) => assert_eq!(
                built, builds,
                "`{tag}` for `{lint}`: clippy-driver did built={built} fired={fired:?} \
                 E0453={rejected}; all diagnostics {diagnostics:?}"
            ),
            Wants::AnotherLintsOldName(resolution) => assert!(
                resolution
                    == Resolution {
                        level: Some("deny"),
                        refused_downgrade: false,
                        undecided: false,
                    }
                    && !built
                    && fired == ["error"],
                "`{tag}` for `{lint}`: another lint's old name lowers nothing: \
                 {resolution:?}, built={built} fired={fired:?}; all diagnostics \
                 {diagnostics:?}"
            ),
        }
    }

    let table: &[(&str, &str)] = &[
        ("bare", ""),
        ("allow", "#![allow(clippy::disallowed_methods)]\n"),
        ("warn", "#![warn(clippy::disallowed_methods)]\n"),
        ("deny", "#![deny(clippy::disallowed_methods)]\n"),
        ("forbid", "#![forbid(clippy::disallowed_methods)]\n"),
        ("expect", "#![expect(clippy::disallowed_methods)]\n"),
        (
            "deny_then_allow",
            "#![deny(clippy::disallowed_methods)]\n#![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "allow_then_deny",
            "#![allow(clippy::disallowed_methods)]\n#![deny(clippy::disallowed_methods)]\n",
        ),
        (
            "deny_then_warn",
            "#![deny(clippy::disallowed_methods)]\n#![warn(clippy::disallowed_methods)]\n",
        ),
        (
            "deny_then_expect",
            "#![deny(clippy::disallowed_methods)]\n#![expect(clippy::disallowed_methods)]\n",
        ),
        (
            "allow_warn_deny",
            "#![allow(clippy::disallowed_methods)]\n#![warn(clippy::disallowed_methods)]\n\
             #![deny(clippy::disallowed_methods)]\n",
        ),
        (
            "allow_then_forbid",
            "#![allow(clippy::disallowed_methods)]\n#![forbid(clippy::disallowed_methods)]\n",
        ),
        (
            "forbid_then_allow",
            "#![forbid(clippy::disallowed_methods)]\n#![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "forbid_then_warn",
            "#![forbid(clippy::disallowed_methods)]\n#![warn(clippy::disallowed_methods)]\n",
        ),
        (
            "forbid_then_deny",
            "#![forbid(clippy::disallowed_methods)]\n#![deny(clippy::disallowed_methods)]\n",
        ),
        (
            "deny_then_allow_bare",
            "#![deny(clippy::disallowed_methods)]\n#![allow(disallowed_methods)]\n",
        ),
        (
            "cfg_attr_not_test_forbid",
            "#![cfg_attr(not(test), forbid(clippy::disallowed_methods))]\n",
        ),
        (
            "cfg_attr_not_test_deny",
            "#![cfg_attr(not(test), deny(clippy::disallowed_methods))]\n",
        ),
        (
            "cfg_attr_test_allow",
            "#![cfg_attr(test, allow(clippy::disallowed_methods))]\n",
        ),
        (
            "cfg_attr_test_forbid",
            "#![cfg_attr(test, forbid(clippy::disallowed_methods))]\n",
        ),
        (
            "cfg_attr_not_test_forbid_then_allow",
            "#![cfg_attr(not(test), forbid(clippy::disallowed_methods))]\n\
             #![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "allow_then_cfg_attr_not_test_forbid",
            "#![allow(clippy::disallowed_methods)]\n\
             #![cfg_attr(not(test), forbid(clippy::disallowed_methods))]\n",
        ),
        (
            "cfg_attr_not_test_two_attributes",
            "#![cfg_attr(not(test), allow(dead_code), forbid(clippy::disallowed_methods))]\n",
        ),
        (
            "cfg_attr_not_test_deny_then_nested_allow",
            "#![cfg_attr(not(test), deny(clippy::disallowed_methods), \
             cfg_attr(not(test), allow(clippy::disallowed_methods)))]\n",
        ),
        (
            "cfg_attr_not_test_forbid_then_nested_allow",
            "#![cfg_attr(not(test), forbid(clippy::disallowed_methods), \
             cfg_attr(not(test), allow(clippy::disallowed_methods)))]\n",
        ),
        (
            "cfg_attr_nested_not_test_forbid",
            "#![cfg_attr(not(test), cfg_attr(not(test), forbid(clippy::disallowed_methods)))]\n",
        ),
        (
            "deny_then_cfg_attr_not_test_nested_test_allow",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(not(test), cfg_attr(test, allow(clippy::disallowed_methods)))]\n",
        ),
        (
            "deny_then_cfg_attr_test_nested_not_test_allow",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(test, cfg_attr(not(test), allow(clippy::disallowed_methods)))]\n",
        ),
        (
            "cfg_attr_not_test_deny_and_allow_in_one",
            "#![cfg_attr(not(test), deny(clippy::disallowed_methods), \
             allow(clippy::disallowed_methods))]\n",
        ),
        (
            "cfg_attr_test_deny_then_allow",
            "#![cfg_attr(test, deny(clippy::disallowed_methods))]\n\
             #![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "cfg_attr_all_not_test_forbid",
            "#![cfg_attr(all(not(test)), forbid(clippy::disallowed_methods))]\n",
        ),
        (
            "cfg_attr_any_test_or_not_test_forbid",
            "#![cfg_attr(any(test, not(test)), forbid(clippy::disallowed_methods))]\n",
        ),
        (
            "cfg_attr_not_not_test_forbid",
            "#![cfg_attr(not(not(test)), forbid(clippy::disallowed_methods))]\n",
        ),
        (
            "cfg_attr_all_empty_forbid",
            "#![cfg_attr(all(), forbid(clippy::disallowed_methods))]\n",
        ),
        (
            "cfg_attr_any_empty_forbid",
            "#![cfg_attr(any(), forbid(clippy::disallowed_methods))]\n",
        ),
        (
            "deny_then_cfg_attr_any_empty_allow",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(any(), allow(clippy::disallowed_methods))]\n",
        ),
        (
            "same_value_twice_is_one_condition",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(feature = \"x\", allow(clippy::disallowed_methods))]\n\
             #![cfg_attr(feature = \"x\", deny(clippy::disallowed_methods))]\n",
        ),
        (
            "reason_that_spells_the_lint",
            "#![deny(dead_code, reason = \"clippy::disallowed_methods, disallowed_methods\")]\n",
        ),
        (
            "prose_decoy",
            "//! `#![allow(clippy::disallowed_methods)]` is written here in prose.\n\
             #![deny(clippy::disallowed_methods)]\n",
        ),
        (
            "attribute_after_the_prologue",
            "#![deny(clippy::disallowed_methods)]\npub const S: &str = \
             \"#![allow(clippy::disallowed_methods)]\";\n",
        ),
        (
            "raw_allow",
            "#![deny(clippy::disallowed_methods)]\n#![r#allow(clippy::disallowed_methods)]\n",
        ),
        (
            "raw_cfg_attr",
            "#![deny(clippy::disallowed_methods)]\n\
             #![r#cfg_attr(not(test), allow(clippy::disallowed_methods))]\n",
        ),
        (
            "nested_raw_allow",
            "#![cfg_attr(not(test), deny(clippy::disallowed_methods), \
             r#allow(clippy::disallowed_methods))]\n",
        ),
        (
            "raw_tool_name",
            "#![deny(clippy::disallowed_methods)]\n#![allow(r#clippy::disallowed_methods)]\n",
        ),
        (
            "raw_forbid_then_allow",
            "#![r#forbid(clippy::disallowed_methods)]\n#![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "spaced_path",
            "#![deny(clippy::disallowed_methods)]\n#![allow(clippy :: disallowed_methods)]\n",
        ),
        (
            "spaced_bang_deny",
            "# ![deny(clippy::disallowed_methods)]\n",
        ),
        (
            "spaced_bracket_forbid",
            "#! [forbid(clippy::disallowed_methods)]\n",
        ),
        (
            "commented_tokens_deny",
            "#/* a */!/* b */[deny(clippy::disallowed_methods)]\n",
        ),
        (
            "bang_and_bracket_on_two_lines_forbid_then_allow",
            "#!\n[forbid(clippy::disallowed_methods)]\n#![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "allow_clippy_all",
            "#![deny(clippy::disallowed_methods)]\n#![allow(clippy::all)]\n",
        ),
        (
            "allow_clippy_style",
            "#![deny(clippy::disallowed_methods)]\n#![allow(clippy::style)]\n",
        ),
        (
            "allow_prefixless_all",
            "#![deny(clippy::disallowed_methods)]\n#![allow(all)]\n",
        ),
        (
            "allow_prefixless_style",
            "#![deny(clippy::disallowed_methods)]\n#![allow(style)]\n",
        ),
        (
            "expect_clippy_all",
            "#![deny(clippy::disallowed_methods)]\n#![expect(clippy::all)]\n",
        ),
        (
            "warn_clippy_style",
            "#![deny(clippy::disallowed_methods)]\n#![warn(clippy::style)]\n",
        ),
        (
            "allow_then_deny_clippy_all",
            "#![allow(clippy::disallowed_methods)]\n#![deny(clippy::all)]\n",
        ),
        (
            "groups_without_the_lint",
            "#![deny(clippy::disallowed_methods)]\n#![allow(clippy::restriction, \
             clippy::pedantic, clippy::nursery, clippy::cargo, clippy::complexity, \
             clippy::correctness, clippy::perf, clippy::suspicious, restriction)]\n",
        ),
        (
            "forbid_by_a_group_then_allow",
            "#![forbid(clippy::all)]\n#![allow(clippy::disallowed_methods)]\n",
        ),
        ("forbid_by_a_group_alone", "#![forbid(clippy::style)]\n"),
        (
            "forbid_by_a_group_then_deny",
            "#![forbid(clippy::all)]\n#![deny(clippy::disallowed_methods)]\n",
        ),
        (
            "forbid_by_a_group_then_warn",
            "#![forbid(clippy::all)]\n#![warn(clippy::disallowed_methods)]\n",
        ),
        (
            "forbid_then_forbid_by_a_group_then_allow",
            "#![forbid(clippy::disallowed_methods)]\n#![forbid(clippy::all)]\n\
             #![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "forbid_by_a_group_then_forbid_then_allow",
            "#![forbid(clippy::all)]\n#![forbid(clippy::disallowed_methods)]\n\
             #![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "forbid_and_a_group_in_one_list_then_allow",
            "#![forbid(clippy::disallowed_methods, clippy::all)]\n\
             #![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "forbid_then_allow_by_a_group",
            "#![forbid(clippy::disallowed_methods)]\n#![allow(clippy::all)]\n",
        ),
        (
            "forbid_by_a_prefixless_group_then_allow",
            "#![forbid(all)]\n#![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "deny_then_allow_warnings",
            "#![deny(clippy::disallowed_methods)]\n#![allow(warnings)]\n",
        ),
        (
            "forbid_then_allow_warnings",
            "#![forbid(clippy::disallowed_methods)]\n#![allow(warnings)]\n",
        ),
        (
            "inner_doc_comment_between",
            "#![deny(clippy::disallowed_methods)]\n//! doc\n#![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "inner_block_doc_comment_between",
            "#![deny(clippy::disallowed_methods)]\n/*! doc */\n\
             #![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "byte_order_mark",
            "\u{feff}#![deny(clippy::disallowed_methods)]\n",
        ),
        (
            "shebang",
            "#!/usr/bin/env run-cargo-script\n#![deny(clippy::disallowed_methods)]\n",
        ),
        (
            "shebang_whose_next_token_is_a_doc_comment",
            "#!/** d */[allow(clippy::disallowed_methods)]\n#![deny(clippy::disallowed_methods)]\n",
        ),
        (
            "trailing_comma",
            "#![deny(clippy::disallowed_methods)]\n#![allow(clippy::disallowed_methods,)]\n",
        ),
        (
            "raw_reason",
            "#![deny(clippy::disallowed_methods)]\n\
             #![allow(clippy::disallowed_methods, r#reason = \"x\")]\n",
        ),
        (
            "empty_list",
            "#![deny(clippy::disallowed_methods)]\n#![allow()]\n",
        ),
        (
            "names_no_lint_resolves",
            "#![deny(clippy::disallowed_methods)]\n#![allow(clippy::no_such_lint_anywhere, \
             clippy::assign_ops, clippy::DISALLOWED_METHODS, rustdoc::disallowed_methods, \
             rustc::disallowed_methods)]\n",
        ),
        (
            "spaced_bang_allow",
            "#![deny(clippy::disallowed_methods)]\n# ![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "spaced_bracket_allow",
            "#![deny(clippy::disallowed_methods)]\n#! [allow(clippy::disallowed_methods)]\n",
        ),
        (
            "commented_bracket_allow",
            "#![deny(clippy::disallowed_methods)]\n#!/**/[allow(clippy::disallowed_methods)]\n",
        ),
        (
            "comment_separated_allow",
            "#![deny(clippy::disallowed_methods)]\n\
             #/**/!/**/[allow(clippy::disallowed_methods)]\n",
        ),
        (
            "bang_and_bracket_on_two_lines_allow",
            "#![deny(clippy::disallowed_methods)]\n#!\n[allow(clippy::disallowed_methods)]\n",
        ),
        (
            "spaced_keyword_allow",
            "#![deny(clippy::disallowed_methods)]\n#![allow (clippy::disallowed_methods)]\n",
        ),
        (
            "separated_by_marks_allow",
            "#![deny(clippy::disallowed_methods)]\n\
             #\u{200E}!\u{2029}[allow\u{000B}(clippy::disallowed_methods)]\n",
        ),
        (
            "raw_lint_name_allow",
            "#![deny(clippy::disallowed_methods)]\n#![allow(clippy::r#disallowed_methods)]\n",
        ),
        (
            "raw_group_allow",
            "#![deny(clippy::disallowed_methods)]\n#![allow(clippy::r#all)]\n",
        ),
        (
            "prefixless_group_alias_allow",
            "#![deny(clippy::disallowed_methods)]\n#![allow(clippy_all)]\n",
        ),
        (
            "prefixless_group_alias_expect",
            "#![deny(clippy::disallowed_methods)]\n#![expect(clippy_style)]\n",
        ),
    ];

    let unread: &[(&str, &str, bool)] = &[
        (
            "warnings_lowered_under_warn",
            "#![warn(clippy::disallowed_methods)]\n#![allow(warnings)]\n",
            true,
        ),
        ("warnings_lowered_alone", "#![allow(warnings)]\n", true),
        ("warnings_raised_alone", "#![deny(warnings)]\n", false),
        (
            "three_segment_path",
            "#![deny(clippy::disallowed_methods)]\n\
             #![allow(clippy::disallowed_methods::x)]\n",
            false,
        ),
        (
            "doc_comment_inside",
            "#![deny(clippy::disallowed_methods)]\n\
             #![allow(/** d */ clippy::disallowed_methods)]\n",
            false,
        ),
        (
            "doc_comment_between_hash_and_bang",
            "#![deny(clippy::disallowed_methods)]\n#/** d */![allow(clippy::disallowed_methods)]\n",
            false,
        ),
        (
            "outer_doc_comment_before_an_inner_attribute",
            "/// doc\n#![deny(clippy::disallowed_methods)]\n",
            false,
        ),
        (
            "custom_inner_attribute",
            "#![deny(clippy::disallowed_methods)]\n#![clippy::allow(clippy::disallowed_methods)]\n",
            false,
        ),
        (
            "brackets_for_parentheses",
            "#![deny(clippy::disallowed_methods)]\n#![allow[clippy::disallowed_methods]]\n",
            false,
        ),
        (
            "literal_entry",
            "#![deny(clippy::disallowed_methods)]\n#![allow(\"clippy::disallowed_methods\")]\n",
            false,
        ),
        (
            "name_value_entry",
            "#![deny(clippy::disallowed_methods)]\n\
             #![allow(clippy::disallowed_methods = \"x\")]\n",
            false,
        ),
        (
            "reason_before_the_lint",
            "#![deny(clippy::disallowed_methods)]\n\
             #![allow(reason = \"r\", clippy::disallowed_methods)]\n",
            false,
        ),
        (
            "unknown_tool",
            "#![deny(clippy::disallowed_methods)]\n#![allow(footool::disallowed_methods)]\n",
            false,
        ),
        (
            "leading_path_separator",
            "#![deny(clippy::disallowed_methods)]\n#![allow(::clippy::disallowed_methods)]\n",
            false,
        ),
        (
            "hash_bang_opening_no_attribute",
            "#![deny(clippy::disallowed_methods)]\n#!/bin/sh\n",
            false,
        ),
    ];

    let undecided: &[(&str, &str, bool)] = &[
        (
            "deny_then_cfg_attr_unix_allow",
            "#![deny(clippy::disallowed_methods)]\n#![cfg_attr(unix, allow(clippy::disallowed_methods))]\n",
            true,
        ),
        (
            "deny_then_cfg_attr_windows_allow",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(windows, allow(clippy::disallowed_methods))]\n",
            true,
        ),
        (
            "cfg_attr_unix_forbid",
            "#![cfg_attr(unix, forbid(clippy::disallowed_methods))]\n",
            true,
        ),
        (
            "cfg_attr_unix_forbid_then_deny",
            "#![cfg_attr(unix, forbid(clippy::disallowed_methods))]\n\
             #![deny(clippy::disallowed_methods)]\n",
            true,
        ),
        (
            "forbid_then_cfg_attr_unix_allow",
            "#![forbid(clippy::disallowed_methods)]\n\
             #![cfg_attr(unix, allow(clippy::disallowed_methods))]\n",
            true,
        ),
        (
            "cfg_attr_feature_forbid",
            "#![cfg_attr(feature = \"not(test)\", forbid(clippy::disallowed_methods))]\n",
            true,
        ),
        (
            "cfg_attr_nested_unix_forbid",
            "#![cfg_attr(not(test), cfg_attr(unix, forbid(clippy::disallowed_methods)))]\n",
            true,
        ),
        (
            "cfg_attr_missing_predicate",
            "#![cfg_attr(, forbid(clippy::disallowed_methods))]\n",
            false,
        ),
        (
            "cfg_attr_split_token_predicate",
            "#![cfg_attr(not(te st), forbid(clippy::disallowed_methods))]\n",
            false,
        ),
        (
            "cfg_attr_not_with_two_arguments",
            "#![cfg_attr(not(test, unix), forbid(clippy::disallowed_methods))]\n",
            false,
        ),
        (
            "cfg_attr_unbalanced_predicate",
            "#![cfg_attr(not(test, forbid(clippy::disallowed_methods))]\n",
            false,
        ),
    ];
    let valued: &[(&str, &str, &[&str])] = &[
        (
            "target_os_values",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(target_os = \"linux\", allow(clippy::disallowed_methods))]\n\
             #![cfg_attr(target_os = \"windows\", deny(clippy::disallowed_methods))]\n",
            &[],
        ),
        (
            "target_os_values_nested",
            "#![cfg_attr(not(test), deny(clippy::disallowed_methods), \
             cfg_attr(target_os = \"linux\", allow(clippy::disallowed_methods)), \
             cfg_attr(target_os = \"windows\", deny(clippy::disallowed_methods)))]\n",
            &[],
        ),
        (
            "target_arch_values",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(target_arch = \"x86_64\", allow(clippy::disallowed_methods))]\n\
             #![cfg_attr(target_arch = \"aarch64\", deny(clippy::disallowed_methods))]\n",
            &[],
        ),
        (
            "feature_values",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(feature = \"one\", allow(clippy::disallowed_methods))]\n\
             #![cfg_attr(feature = \"two\", deny(clippy::disallowed_methods))]\n",
            &["feature=\"one\""],
        ),
        (
            "feature_values_reversed",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(feature = \"two\", allow(clippy::disallowed_methods))]\n\
             #![cfg_attr(feature = \"one\", deny(clippy::disallowed_methods))]\n",
            &["feature=\"one\""],
        ),
        (
            "linux_allow_macos_deny",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(target_os = \"linux\", allow(clippy::disallowed_methods))]\n\
             #![cfg_attr(target_os = \"macos\", deny(clippy::disallowed_methods))]\n",
            &[],
        ),
        (
            "linux_expect_macos_deny",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(target_os = \"linux\", expect(clippy::disallowed_methods))]\n\
             #![cfg_attr(target_os = \"macos\", deny(clippy::disallowed_methods))]\n",
            &[],
        ),
        (
            "linux_warn_macos_deny",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(target_os = \"linux\", warn(clippy::disallowed_methods))]\n\
             #![cfg_attr(target_os = \"macos\", deny(clippy::disallowed_methods))]\n",
            &[],
        ),
        (
            "feature_a_allow_b_deny",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(feature = \"a\", allow(clippy::disallowed_methods))]\n\
             #![cfg_attr(feature = \"b\", deny(clippy::disallowed_methods))]\n",
            &["feature=\"a\""],
        ),
        (
            "feature_a_expect_b_deny",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(feature = \"a\", expect(clippy::disallowed_methods))]\n\
             #![cfg_attr(feature = \"b\", deny(clippy::disallowed_methods))]\n",
            &["feature=\"a\""],
        ),
        (
            "feature_a_warn_b_deny",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(feature = \"a\", warn(clippy::disallowed_methods))]\n\
             #![cfg_attr(feature = \"b\", deny(clippy::disallowed_methods))]\n",
            &["feature=\"a\""],
        ),
        (
            "x86_64_allow_aarch64_deny",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(target_arch = \"x86_64\", allow(clippy::disallowed_methods))]\n\
             #![cfg_attr(target_arch = \"aarch64\", deny(clippy::disallowed_methods))]\n",
            &[],
        ),
        (
            "x86_64_expect_aarch64_deny",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(target_arch = \"x86_64\", expect(clippy::disallowed_methods))]\n\
             #![cfg_attr(target_arch = \"aarch64\", deny(clippy::disallowed_methods))]\n",
            &[],
        ),
        (
            "x86_64_warn_aarch64_deny",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(target_arch = \"x86_64\", warn(clippy::disallowed_methods))]\n\
             #![cfg_attr(target_arch = \"aarch64\", deny(clippy::disallowed_methods))]\n",
            &[],
        ),
        (
            "escaped_quote_values",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(feature = \"a\\\", b\", allow(clippy::disallowed_methods))]\n\
             #![cfg_attr(feature = \"a\\\", c\", deny(clippy::disallowed_methods))]\n",
            &["feature=\"a\\\", b\""],
        ),
    ];
    let tree = scratch_dir("levels");
    let scratch = tree.path();
    let mut observed_shapes: BTreeSet<(bool, Vec<String>, bool)> = BTreeSet::new();
    for (lint, body) in GOVERNED {
        let bare = normalize_lint(lint).expect("a governed lint");
        let spelled = |text: &str| text.replace("disallowed_methods", bare);
        let read = |built: bool, diagnostics: Vec<(String, String)>| {
            let fired: Vec<String> = diagnostics
                .iter()
                .filter(|(_, code)| code == lint)
                .map(|(level, _)| level.clone())
                .collect();
            let rejected = diagnostics.iter().any(|(_, code)| code == "E0453");
            (built, fired, rejected, diagnostics)
        };
        let outcome = |tag: &str, source: &str, cfgs: &[&str]| {
            let (built, diagnostics) =
                clippy_outcome(scratch, &format!("{tag}_{bare}"), source, cfgs);
            read(built, diagnostics)
        };
        let mut passes: Vec<(String, String, Wants)> = Vec::new();
        let mut refused: Vec<(String, String, Wants)> = Vec::new();
        let mut alone: Vec<(String, String, Wants)> = Vec::new();

        for (tag, prologue) in table {
            let source = format!("{}{body}", spelled(prologue));
            let resolution = file_level_lint_resolution(&source, lint);
            assert_eq!(
                file_level_lint_resolution(&source.replace('\n', "\r\n"), lint),
                resolution,
                "`{tag}` for `{lint}` reads differently under CRLF"
            );
            let row = ((*tag).to_owned(), source, Wants::Predicted(resolution));
            if starts_the_file(prologue) {
                alone.push(row);
            } else if predict(resolution).2 {
                refused.push(row);
            } else {
                passes.push(row);
            }
        }

        let every_undecided = undecided
            .iter()
            .map(|(tag, prologue, compiles)| (*tag, *prologue, *compiles, &[][..]))
            .chain(
                valued
                    .iter()
                    .map(|(tag, prologue, cfgs)| (*tag, *prologue, true, *cfgs)),
            );
        for (tag, prologue, compiles, cfgs) in every_undecided {
            let source = format!("{}{body}", spelled(prologue));
            let resolution = file_level_lint_resolution(&source, lint);
            assert!(
                resolution.level.is_none() && !resolution.refused_downgrade,
                "`{tag}` for `{lint}`: the reader claimed a level no single production valuation \
                 decides: {resolution:?}"
            );
            assert!(
                resolution.undecided || !compiles,
                "`{tag}` for `{lint}`: a prologue rustc compiles under one valuation and not \
                 another is undecided, not silently one of them: {resolution:?}"
            );
            assert_eq!(
                file_level_lint_resolution(&source.replace('\n', "\r\n"), lint),
                resolution,
                "`{tag}` for `{lint}` reads differently under CRLF"
            );
            let worlds = file_level_lint_worlds(&source, lint);
            let (built, fired, rejected, diagnostics) = outcome(tag, &source, cfgs);
            if compiles {
                assert!(
                    worlds.len() > 1,
                    "`{tag}` for `{lint}`: the reader refused to decide a prologue every \
                     valuation agrees on: {worlds:?}"
                );
                assert!(
                    worlds.iter().any(|&(level, refused_downgrade)| {
                        predict_world(level, refused_downgrade)
                            == (built, fired.iter().map(String::as_str).collect(), rejected)
                    }),
                    "`{tag}` for `{lint}`: clippy-driver on this host with {cfgs:?} did \
                     built={built} fired={fired:?} E0453={rejected}, which no production \
                     valuation the reader enumerated predicts: {worlds:?}; all diagnostics \
                     {diagnostics:?}"
                );
            } else {
                assert!(
                    !built,
                    "`{tag}` for `{lint}`: clippy-driver compiled a predicate the reader could \
                     not read; the reader's refusal would have hidden a level: all diagnostics \
                     {diagnostics:?}"
                );
            }
        }

        for (tag, prologue, builds) in unread {
            let source = format!("{}{body}", spelled(prologue));
            let resolution = file_level_lint_resolution(&source, lint);
            assert!(
                resolution.undecided
                    && resolution.level.is_none()
                    && !resolution.refused_downgrade
                    && file_level_lint_worlds(&source, lint).is_empty(),
                "`{tag}` for `{lint}`: the prologue states or changes the lint in a way no census \
                 here reads or rustc refuses, and the reader claimed an answer: {resolution:?}"
            );
            assert_eq!(
                file_level_lint_resolution(&source.replace('\n', "\r\n"), lint),
                resolution,
                "`{tag}` for `{lint}` reads differently under CRLF"
            );
            let row = ((*tag).to_owned(), source, Wants::Builds(*builds));
            if *builds && !starts_the_file(prologue) {
                passes.push(row);
            } else {
                alone.push(row);
            }
        }

        for (renamed, to) in [
            ("disallowed_method", "disallowed_methods"),
            ("disallowed_type", "disallowed_types"),
        ] {
            let source = format!("#![deny({lint})]\n#![allow(clippy::{renamed})]\n{body}");
            let resolution = file_level_lint_resolution(&source, lint);
            let wants = if to == bare {
                Wants::Predicted(resolution)
            } else {
                Wants::AnotherLintsOldName(resolution)
            };
            passes.push((format!("renamed_{renamed}"), source, wants));
        }

        for (batch, rows) in [("passes", &passes), ("refused", &refused)] {
            let sources: Vec<&str> = rows.iter().map(|(_, source, _)| source.as_str()).collect();
            let outcomes = clippy_outcomes(scratch, &format!("{bare}_{batch}"), &sources, &[]);
            for ((tag, _, wants), (built, diagnostics)) in rows.iter().zip(outcomes) {
                judge(
                    lint,
                    tag,
                    wants,
                    read(built, diagnostics),
                    &mut observed_shapes,
                );
            }
        }
        for (tag, source, wants) in &alone {
            judge(
                lint,
                tag,
                wants,
                outcome(tag, source, &[]),
                &mut observed_shapes,
            );
        }

        let deny_then_allow = spelled(
            "#![deny(clippy::disallowed_methods)]\n#![allow(clippy::disallowed_methods)]\n",
        );
        assert_eq!(
            file_level_lint_resolution(&format!("{deny_then_allow}{body}"), lint),
            Resolution {
                level: Some("allow"),
                refused_downgrade: false,
                undecided: false,
            },
            "deny then allow is effectively allow"
        );
        let forbid_then_allow = spelled(
            "#![forbid(clippy::disallowed_methods)]\n#![allow(clippy::disallowed_methods)]\n",
        );
        assert_eq!(
            file_level_lint_resolution(&format!("{forbid_then_allow}{body}"), lint),
            Resolution {
                level: Some("forbid"),
                refused_downgrade: true,
                undecided: false,
            },
            "a forbid cannot be weakened; the attempt is E0453 and not a level"
        );
    }

    assert!(
        observed_shapes.len() >= 4,
        "the fixtures produced only {} distinct compiler outcomes: {observed_shapes:?}",
        observed_shapes.len()
    );

    let mut restated = Vec::new();
    for (path, source) in scanned_sources() {
        let blanked = blank_comments_and_strings(&source);
        for lint in USED_GOVERNED_LINTS {
            let bare = normalize_lint(lint).expect("a governed lint");
            let stated = blanked
                .split("#![")
                .skip(1)
                .filter(|attribute| {
                    attribute
                        .split(']')
                        .next()
                        .is_some_and(|body| body.contains(bare))
                })
                .count();
            if stated > 1 {
                restated.push(format!(
                    "{path} states `{lint}` in {stated} inner attributes"
                ));
            }
        }
    }
    assert!(
        restated.is_empty(),
        "the ordered reading is exercised by fixtures only while this holds: {restated:#?}"
    );
}
