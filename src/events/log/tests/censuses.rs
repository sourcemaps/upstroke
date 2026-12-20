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

#[derive(Debug)]
struct BuildRefusal {
    code: String,
    line: usize,
    body: String,
}

fn declared_build_refusals() -> Vec<BuildRefusal> {
    let source =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/events/log.rs"))
            .expect("the event log funnel source");
    let mut refusals = Vec::new();
    let mut open: Option<BuildRefusal> = None;
    for (index, raw_line) in source.lines().enumerate() {
        let Some(doc) = raw_line
            .trim_start()
            .strip_prefix("//!")
            .or_else(|| raw_line.trim_start().strip_prefix("///"))
        else {
            continue;
        };
        let doc = doc.strip_prefix(' ').unwrap_or(doc);
        if let Some(refusal) = open.as_mut() {
            if doc.trim_end() == "```" {
                refusals.push(open.take().expect("a block is open"));
            } else {
                refusal.body.push_str(doc);
                refusal.body.push('\n');
            }
            continue;
        }
        if let Some(info) = doc.trim_end().strip_prefix("```compile_fail") {
            let code = info.trim_start_matches(',').trim().to_owned();
            assert!(
                code.len() == 5
                    && code
                        .strip_prefix('E')
                        .is_some_and(|digits| digits.chars().all(char::is_numeric)),
                "a compile_fail fence at src/events/log.rs:{} declares `{code}`, which is not an \
                 error code — a fence with no code is green whether it failed for the intended \
                 reason or a typo",
                index + 1
            );
            open = Some(BuildRefusal {
                code,
                line: index + 1,
                body: String::new(),
            });
        }
    }
    assert!(
        open.is_none(),
        "an unterminated compile_fail block in src/events/log.rs"
    );
    refusals
}

fn error_codes(stderr: &str) -> BTreeSet<&str> {
    stderr
        .match_indices("error[")
        .filter_map(|(at, marker)| {
            stderr
                .get(at + marker.len()..)
                .and_then(|rest| rest.split_once(']'))
                .map(|(code, _)| code)
        })
        .collect()
}

pub(super) fn every_declared_build_refusal_fails_for_the_reason_it_declares() {
    let manifest = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"))
        .expect("the manifest");
    assert!(
        manifest.contains("edition = \"2024\""),
        "this harness compiles its fixtures at edition 2024 and the crate no longer is"
    );

    let tree = super::scratch("build-refusal");
    let dir = tree.path();

    let (control_ok, control_stderr) = super::typecheck(
        dir,
        "control",
        "use std::path::Path;\n\
         use upstroke::events::{EventLog, LogTail, read_all};\n\
         use upstroke::topology::effects::EventSite;\n\
         let mut warnings = Vec::new();\n\
         let log = EventLog::open(EventSite::OpenLog, Path::new(\"events.jsonl\"), &mut warnings)\n\
         .expect(\"open\");\n\
         let _ = log.path();\n\
         let _ = read_all(Path::new(\"events.jsonl\"), &mut warnings);\n\
         let _ = LogTail::new(Path::new(\"events.jsonl\").to_path_buf());\n",
    );
    assert!(
        control_ok,
        "the control did not compile. Either this harness cannot tell a refusal from a broken \
         invocation, or a public path an external caller names has moved:\n{control_stderr}"
    );

    let refusals = declared_build_refusals();
    assert_eq!(
        refusals.len(),
        3,
        "three build-refusal fixtures: the private handle, the schema-4 event handed to the \
         schema-1..3 append, and the un-round-tripped line. Found {:?}",
        refusals.iter().map(|r| &r.code).collect::<Vec<_>>()
    );
    assert_eq!(
        refusals
            .iter()
            .map(|refusal| refusal.code.as_str())
            .collect::<BTreeSet<_>>()
            .len(),
        3,
        "three fixtures, three distinct reasons; two that fail the same way test one thing twice"
    );

    for refusal in &refusals {
        let name = format!("refusal-{}", refusal.code);
        let (compiled, stderr) = super::typecheck(dir, &name, &refusal.body);
        assert!(
            !compiled,
            "src/events/log.rs:{} declares `{}` and the fixture compiled",
            refusal.line, refusal.code
        );
        assert_eq!(
            error_codes(&stderr),
            BTreeSet::from([refusal.code.as_str()]),
            "src/events/log.rs:{} must fail with exactly `{}` — anything else means it failed for \
             a reason the fixture is not about:\n{stderr}",
            refusal.line,
            refusal.code
        );
    }
}
