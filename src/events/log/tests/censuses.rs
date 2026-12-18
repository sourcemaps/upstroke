#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
pub(super) fn the_event_log_is_written_in_exactly_one_module() {
    const PRIMITIVES: &[&str] = &["write_all(", "sync_data(", "set_len(", "OpenOptions::new()"];
    let funnel = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/events/log.rs");
    let module = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/events/mod.rs");

    let funnel_code = strip_comments(&fs::read_to_string(&funnel).expect("the funnel"));
    let module_source = fs::read_to_string(&module).expect("the module");
    let module_code = production_region(&strip_comments(&module_source)).to_owned();
    assert!(
        funnel_code.len() < fs::read_to_string(&funnel).expect("the funnel").len(),
        "the comment strip removed nothing, so the count below is measuring prose"
    );

    let production = production_region(&funnel_code);
    for primitive in PRIMITIVES {
        assert!(
            production.contains(primitive),
            "`{primitive}` left the funnel"
        );
        assert!(
            !module_code.contains(primitive),
            "`{primitive}` is in `src/events/mod.rs`, which is not the funnel module"
        );
    }
    assert_eq!(
        production.matches("self.file.write_all(").count(),
        1,
        "one write path, reached from every append shape; a second needs a reason"
    );
    assert_eq!(production.matches(".sync_data()").count(), 1);
    assert_eq!(
        production.matches("util::fsync_file(").count(),
        1,
        "the file's own barrier, once, and through the shared wrapper"
    );
    assert_eq!(
        production.matches("util::fsync_dir(").count(),
        1,
        "the directory's barrier, once, and through the shared wrapper"
    );
}
fn relative_slashed(path: &Path) -> String {
    path.strip_prefix(env!("CARGO_MANIFEST_DIR"))
        .unwrap_or(path)
        .components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}
pub(super) fn the_stable_prefix_barrier_is_the_only_way_a_log_becomes_a_topology_fold() {
    const FOLD_ENTRIES: &[&str] = &["TopologyFold::replay(", "TopologyFold::parse_log("];

    const FOLD_MENTIONS: &[&str] = &[
        "src/engine/report/topology.rs",
        "src/engine/topology/candidate.rs",
        "src/engine/topology/closure.rs",
        "src/engine/topology/create.rs",
        "src/engine/topology/create/steps.rs",
        "src/engine/topology/emit.rs",
        "src/engine/topology/finalize.rs",
        "src/engine/topology/integrate.rs",
        "src/engine/topology/integrate/types.rs",
        "src/engine/topology/ledger.rs",
        "src/engine/topology/observe.rs",
        "src/engine/topology/reachability.rs",
        "src/engine/topology/recover.rs",
        "src/engine/topology/recover/chain.rs",
        "src/engine/topology/recover/residue.rs",
        "src/engine/topology/repair.rs",
        "src/engine/topology/report.rs",
        "src/engine/topology/run.rs",
        "src/engine/topology/run/emitter.rs",
        "src/engine/topology/run/helpers.rs",
        "src/engine/topology/run/operator.rs",
        "src/engine/topology/run/verification.rs",
        "src/engine/topology/seams.rs",
        "src/engine/topology/select.rs",
        "src/engine/topology/select/entitlements.rs",
        "src/engine/topology/settle.rs",
        "src/events/log.rs",
        "src/topology/census.rs",
        "src/topology/fold.rs",
        "src/topology/fold/parse.rs",
        "src/topology/fold/predicates.rs",
        "src/topology/fold/start.rs",
    ];
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let funnel = src.join("events").join("log.rs");
    let observer = src.join("engine").join("topology").join("observe.rs");

    let mut files = Vec::new();
    let mut stack = vec![src.clone()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).expect("src is readable") {
            let path = entry.expect("a directory entry").path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                files.push(path);
            }
        }
    }
    files.sort();

    let test_modules: BTreeSet<PathBuf> =
        crate::effects::census_domain::whole_file_test_modules(&src, &files, 13);
    assert!(
        test_modules.contains(&src.join("events").join("log").join("tests.rs")),
        "this file is declared `#[cfg(test)] mod tests;` and the scan has to know it: {test_modules:?}"
    );

    let mut scanned = 0_usize;
    let mut scanned_bytes = 0_usize;
    let mut mentioning: Vec<String> = Vec::new();
    let mut callers: Vec<(PathBuf, &str, usize)> = Vec::new();
    for path in &files {
        if test_modules.contains(path) {
            continue;
        }
        let source = fs::read_to_string(path).expect("a source file");
        let production = crate::effects::production_code(&source);
        let dense = production
            .as_bytes()
            .iter()
            .filter(|byte| !byte.is_ascii_whitespace())
            .count();
        assert!(
            dense > 0,
            "{}'s region is empty, so it contributes nothing to the counts below",
            path.display()
        );
        scanned += 1;
        scanned_bytes += dense;
        if production.contains("TopologyFold") {
            mentioning.push(relative_slashed(path));
        }
        for entry in FOLD_ENTRIES {
            let count = production.matches(entry).count();
            if count > 0 {
                callers.push((path.clone(), entry, count));
            }
        }
    }

    assert!(scanned > 40, "the walk found only {scanned} source files");
    assert!(
        scanned_bytes > 750_000,
        "the {scanned} regions hold {scanned_bytes} non-whitespace bytes between them, so the \
         counts below are over almost nothing"
    );

    let mut sorted = FOLD_MENTIONS.to_vec();
    sorted.sort_unstable();
    assert_eq!(
        FOLD_MENTIONS,
        &sorted[..],
        "`FOLD_MENTIONS` is compared sorted, so it has to be written sorted"
    );
    let repeated: Vec<&&str> = FOLD_MENTIONS
        .iter()
        .filter(|path| FOLD_MENTIONS.iter().filter(|other| other == path).count() > 1)
        .collect();
    assert!(
        repeated.is_empty(),
        "`FOLD_MENTIONS` names {repeated:?} twice — the shape two merges of the same addition \
         produce, and the one a length comparison would report as a bare number"
    );
    mentioning.sort();
    assert_eq!(
        mentioning,
        FOLD_MENTIONS
            .iter()
            .map(|path| (*path).to_owned())
            .collect::<Vec<_>>(),
        "the control: exactly these production regions name `TopologyFold`. A module missing from \
         the list is one nobody classified; a module in the list that no longer appears means the \
         regions this census scanned are not the ones it thinks they are, and its zero counts \
         below would prove nothing"
    );

    assert_eq!(
        callers,
        FOLD_ENTRIES
            .iter()
            .map(|entry| (observer.clone(), *entry, 1))
            .chain(FOLD_ENTRIES.iter().map(|entry| (funnel.clone(), *entry, 1)))
            .collect::<Vec<_>>(),
        "a topology fold is built from a log in exactly two production places, once each: the \
         barrier, which is the only route to an effect, and the read-only observer (PR12, D1)"
    );

    let observer_code =
        crate::effects::production_code(&fs::read_to_string(&observer).expect("the observer"));
    for effect in [
        "EventLog::",
        "open_funnel",
        "establish_stable_prefix",
        "StablePrefix",
        "OpenOptions",
        "set_len(",
        "sync_data(",
        "sync_all(",
        "fsync",
        "truncate(",
        "fs::write(",
        "remove_file(",
        "rename(",
        "WorktreeLock",
        "RunLock",
    ] {
        assert!(
            !observer_code.contains(effect),
            "the observer names `{effect}`: a fold it builds is a read-only projection, never a \
             route to an effect or a lock, and only the barrier's fold is"
        );
    }

    let funnel_code =
        crate::effects::production_code(&fs::read_to_string(&funnel).expect("the funnel"));
    let barrier = fn_body(&funnel_code, "pub fn establish_stable_prefix(");
    for below in ["pub fn read_all(", "impl LogTail {"] {
        assert!(
            funnel_code.contains(below),
            "`{below}` left the funnel, so the bound below proves nothing"
        );
        assert!(
            !barrier.contains(below),
            "the barrier slice reaches `{below}`, so it is a suffix of the file rather than \
             the function"
        );
    }
    for entry in FOLD_ENTRIES {
        assert_eq!(
            barrier.matches(entry).count(),
            1,
            "`{entry}` is in the funnel but not in `establish_stable_prefix`"
        );
    }
}
pub(super) fn the_blanking_this_census_depends_on_is_live() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut raw_attributes = 0_usize;
    let mut code_attributes = 0_usize;
    let mut raw_folds = 0_usize;
    let mut code_folds = 0_usize;
    let mut files = 0_usize;
    let mut stack = vec![src];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).expect("src is readable") {
            let path = entry.expect("a directory entry").path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            if !path.extension().is_some_and(|ext| ext == "rs") {
                continue;
            }
            let source = fs::read_to_string(&path).expect("a source file");
            let blanked = crate::effects::blank_comments_and_strings(&source);
            files += 1;
            raw_attributes += source.matches("#[cfg(test)]").count();
            code_attributes += blanked.matches("#[cfg(test)]").count();
            raw_folds += source.matches("TopologyFold").count();
            code_folds += crate::effects::production_code(&source)
                .matches("TopologyFold")
                .count();
        }
    }
    assert!(files > 40, "the walk found only {files} source files");
    assert!(
        code_attributes < raw_attributes,
        "the tree names `#[cfg(test)]` {raw_attributes} times and the blanking left \
         {code_attributes} of them; a `#[cfg(test)]` quoted in prose is what collapses a \
         production region to nothing"
    );
    assert!(
        code_folds < raw_folds,
        "the tree names `TopologyFold` {raw_folds} times and the production regions hold \
         {code_folds}; the census above counts this token, so a blanking that removed no \
         prose would be counting sentences"
    );
    assert!(
        code_folds > 0,
        "and it removed everything, which is the other way for a census to prove nothing"
    );
}
fn fn_body(source: &str, header: &str) -> String {
    let start = source
        .find(header)
        .unwrap_or_else(|| panic!("`{header}` is still here"));
    let mut depth = 0_usize;
    let mut opened = false;
    for (offset, byte) in source.as_bytes().iter().enumerate().skip(start) {
        match byte {
            b'{' => {
                depth += 1;
                opened = true;
            }
            b'}' => {
                assert!(opened, "`{header}` closes a brace it never opened");
                depth -= 1;
                if depth == 0 {
                    return source[start..=offset].to_owned();
                }
            }
            _ => {}
        }
    }
    panic!("`{header}` never closes its body");
}
fn production_region(source: &str) -> &str {
    let end = source
        .find("#[cfg(test)]")
        .expect("the funnel declares its test submodules");
    &source[..end]
}
fn strip_comments(source: &str) -> String {
    source
        .lines()
        .map(|line| match line.find("//") {
            Some(at) => &line[..at],
            None => line,
        })
        .collect::<Vec<_>>()
        .join("\n")
}
pub(super) fn the_legacy_engine_reports_and_stops_on_a_returned_append_error() {
    let coordinator = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/engine/coordinator.rs");
    let source = fs::read_to_string(&coordinator).expect("the coordinator");
    let code = strip_comments(&source);
    assert!(
        code.len() < source.len(),
        "the comment strip removed nothing"
    );

    let branch = code
        .split_once("if let Err(error) = settlement {")
        .expect("the settlement append-error branch is still there")
        .1;
    let branch = &branch[..branch
        .find("if let Some(question) = parking_question")
        .expect("the branch ends where the next statement begins")];
    assert!(
        branch.contains("return Err(error)"),
        "the branch must still report the append's own error"
    );
    assert!(
        !branch.contains(".emit("),
        "the branch must not append anything after a returned append error: {branch}"
    );
    let squeezed: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    assert_eq!(
        squeezed.matches("self.log.append_hooked(").count(),
        1,
        "the engine has exactly one place that appends"
    );
    assert_eq!(
        squeezed.matches("self.log.append(").count(),
        0,
        "…and it goes through the observer, or a live run's append cannot be made \
         to fail and both of PR5-CONF-010/-011 come back"
    );
}
