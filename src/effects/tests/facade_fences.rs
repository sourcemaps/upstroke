#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use super::super::{
    ALLOWLIST_TOML, USED_GOVERNED_LINTS, governed_allows, normalize_lint, topology_modules_among,
};
use super::denylist::{
    ENGINE_FACADE, EngineModule, engine_module_tree, governed_lints_in_use,
    items_beyond_declarations, recorded_allows,
};
use super::fences::file_level_denies;
use super::records::{allowlist, repo_root, scanned_sources};
use crate::effects::lint_levels::leading_inner_attributes;

const GOVERNED: [&str; 3] = [
    "clippy::disallowed_methods",
    "clippy::disallowed_types",
    "clippy::disallowed_macros",
];

const MODELLED_ANCESTOR_ALLOW: [&str; 1] = ["clippy::disallowed_methods"];

pub(super) const TOPOLOGY_CHILD_FIXTURE: &str = "pub fn probe(p: &std::path::Path) -> bool {\n\
     \x20   let _ = upstroke::util::write_text(p, \"x\");\n\
     \x20   println!(\"{}\", p.display());\n\
     \x20   p.exists()\n\
     }\n\
     pub fn takes(_command: std::process::Command) {}\n";

pub(super) const TOPOLOGY_OPEN_FIXTURE: &str = "#[path = \"facade-child.rs\"]\npub mod child;\n";

pub(super) fn topology_denying_fixture(denied: &[&str]) -> String {
    format!(
        "#![deny({})]\n#[path = \"facade-child.rs\"]\npub mod child;\n",
        denied.join(", ")
    )
}

pub(super) fn topology_facade_allow() -> String {
    format!("#![allow({})]\n", MODELLED_ANCESTOR_ALLOW.join(", "))
}

pub(super) fn topology_root_source(allow: &str, topology_file: &str) -> String {
    format!(
        "{allow}#[path = \"{topology_file}\"]\npub mod topology;\n\
         pub fn conductor(p: &std::path::Path) {{\n\
         \x20   let _ = upstroke::util::write_json(p, &1_u8);\n\
         }}\n"
    )
}

pub(super) fn assert_topology_root_source_fence() -> Vec<&'static str> {
    // #306 (`PR7-WRAPPERS-EMPTY-DOMAIN`) put `#![allow(clippy::disallowed_methods)]`
    // on `src/engine/mod.rs` so the v0.1 facade could call two conductor entry
    // points denied by path. A lint level is scoped by the module tree, so
    // that allow reached every module under `engine::topology` -- forty files,
    // none writing an attribute of its own -- and the placement scan could not
    // see it: `governed_allows` records what a file WRITES, and a child
    // exempted by inheritance writes nothing. What stopped it was
    // `#![deny(..)]` on `src/engine/topology.rs`, the one root every topology
    // child descends from. The facade's allow is gone since 2026-09-20
    // (`PR306-FACADE-INLINE-ESCAPE`: its entry points moved into the conductor
    // modules, and `the_engine_facade_allows_no_governed_lint_and_refuses_both_escape_routes`
    // holds that), and the root's deny stays: it is what keeps the topology
    // closed against an allow written above it, by the facade again or by
    // anything else, and an attribute somebody can delete is a weaker
    // guarantee than the absence of an allow ever was. So this test holds it
    // twice: lexically, from the two files, and executed, by compiling the
    // same shape -- an ancestor with the allow #306 wrote, a topology root
    // with this tree's deny, a child reaching one denied primitive per
    // governed lint -- against the real denylist, beside the shape without
    // the deny, which is what removing it would leave.
    const FACADE: &str = "src/engine/mod.rs";
    const TOPOLOGY_ROOT: &str = "src/engine/topology.rs";

    let facade = fs::read_to_string(repo_root().join(FACADE)).expect(FACADE);
    let written_by_the_facade: BTreeSet<String> = governed_allows(&facade)
        .iter()
        .flat_map(|allow| allow.lints.iter().cloned())
        .collect();
    let allowed: BTreeSet<String> = MODELLED_ANCESTOR_ALLOW
        .iter()
        .filter_map(|lint| normalize_lint(lint))
        .map(str::to_owned)
        .collect();
    assert!(
        written_by_the_facade.is_subset(&allowed),
        "{FACADE} allows {written_by_the_facade:?}, which is more than the ancestor allow this \
         test models ({allowed:?}); the compiled fixtures in \
         `the_topology_root_re_denies_every_lint_the_engine_facade_allows` would no longer show \
         what the topology root's deny is held against"
    );

    let topology = fs::read_to_string(repo_root().join(TOPOLOGY_ROOT)).expect(TOPOLOGY_ROOT);
    let denied: Vec<&str> = GOVERNED
        .iter()
        .copied()
        .filter(|lint| file_level_denies(&topology, lint))
        .collect();
    assert_eq!(
        denied, GOVERNED,
        "{TOPOLOGY_ROOT} no longer denies every governed lint at file level, so every module \
         under `engine::topology` inherits whatever a module above it allows -- as it inherited \
         {FACADE}'s allow on #306 -- and the placement scan cannot see it \
         (`PR7-WRAPPERS-EMPTY-DOMAIN`)"
    );
    let mut children = 0;
    for (path, source) in scanned_sources() {
        if !path.starts_with("src/engine/topology/") {
            continue;
        }
        children += 1;
        assert!(
            governed_allows(&source).is_empty(),
            "{path} allows a governed lint below the topology root's deny; that deny is the \
             guarantee this test holds and a child's allow re-opens it"
        );
    }
    assert!(children > 30, "only {children} topology children scanned");
    denied
}

pub(super) fn assert_topology_root_compiled_outcomes(
    (control_ok, control): (bool, &[(String, String)]),
    (inherited_ok, inherited): (bool, &[(String, String)]),
    (tree_ok, tree): (bool, &[(String, String)]),
) {
    let codes = |diagnostics: &[(String, String)]| -> Vec<String> {
        let mut codes: Vec<String> = diagnostics.iter().map(|(code, _)| code.clone()).collect();
        codes.sort();
        codes
    };
    let naming = |diagnostics: &[(String, String)], needle: &str| -> usize {
        diagnostics
            .iter()
            .filter(|(_, message)| message.contains(needle))
            .count()
    };

    // No attribute anywhere: all four reaches are refused, so the fixture
    // sees everything the two shapes below can hide.
    assert!(
        control_ok,
        "the control shape must compile with warnings only: {control:#?}"
    );
    assert_eq!(
        codes(control),
        vec![
            "clippy::disallowed_macros",
            "clippy::disallowed_methods",
            "clippy::disallowed_methods",
            "clippy::disallowed_types",
        ],
        "{control:#?}"
    );
    assert_eq!(
        naming(control, "upstroke::util::write_json"),
        1,
        "{control:#?}"
    );
    assert_eq!(
        naming(control, "upstroke::util::write_text"),
        1,
        "{control:#?}"
    );

    // An ancestor's allow with nothing below it: the child's reach into a
    // denied wrapper goes unrefused, and no file wrote the allow that let it.
    assert!(
        inherited_ok,
        "the inherited shape must compile with warnings only: {inherited:#?}"
    );
    assert_eq!(
        codes(inherited),
        vec!["clippy::disallowed_macros", "clippy::disallowed_types"],
        "a module-level allow on an ancestor did not reach the topology child, so the deny \
         this test holds guards nothing: {inherited:#?}"
    );
    assert_eq!(
        naming(inherited, "upstroke::util::write_text"),
        0,
        "{inherited:#?}"
    );

    // This tree's root under that ancestor: the root's deny makes the child's
    // three reaches build errors again, and the ancestor's own call stays
    // under the allow it wrote.
    assert!(
        !tree_ok,
        "the topology root's deny must make the child's reach a build error: {tree:#?}"
    );
    assert_eq!(
        codes(tree),
        vec![
            "clippy::disallowed_macros",
            "clippy::disallowed_methods",
            "clippy::disallowed_types",
        ],
        "{tree:#?}"
    );
    assert_eq!(
        naming(tree, "upstroke::util::write_text"),
        1,
        "the topology child reached a denied wrapper under an ancestor's allow and was not \
         refused: {tree:#?}"
    );
    assert_eq!(
        naming(tree, "upstroke::util::write_json"),
        0,
        "the ancestor's own call is what its allow is for: {tree:#?}"
    );
}

pub(super) const SIBLING_FIXTURE: &str = "pub(crate) fn r2_unrecorded_inherited_effect(\n\
     \x20   p: &std::path::Path,\n\
     ) -> std::io::Result<()> {\n\
     \x20   std::fs::write(p, b\"r2 effect\")\n\
     }\n";

pub(super) fn sibling_fence() -> String {
    format!("#![deny({})]\n", GOVERNED.join(", "))
}

pub(super) fn sibling_topology_fixture() -> String {
    let fence = sibling_fence();
    format!(
        "{fence}pub fn park(p: &std::path::Path) -> bool {{\n\
         \x20   crate::sibling::r2_unrecorded_inherited_effect(p).is_ok()\n\
         }}\n"
    )
}

pub(super) fn sibling_root_source(allow: &str, sibling: &str) -> String {
    format!(
        "{allow}#[path = \"{sibling}\"]\nmod sibling;\n\
         #[path = \"sibling-topology.rs\"]\npub mod topology;\n\
         pub fn conductor(p: &std::path::Path) {{\n\
         \x20   let _ = upstroke::util::write_json(p, &1_u8);\n\
         }}\n"
    )
}

pub(super) fn assert_engine_facade_children_source_fences() {
    // #306, round 3 (`PR306-FACADE-ALLOW-ESCAPES-TO-SIBLINGS`): the topology-root
    // guard above (`the_topology_root_re_denies_every_lint_the_engine_facade_allows`)
    // holds the deny on `src/engine/topology.rs` and walks only the
    // files under it. `src/engine/mod.rs` declares nine other children, and a
    // lint level inherits into each of them just the same: when the facade
    // allowed `disallowed_methods`, `assembly`, `classify`, `options`,
    // `preflight` and `report` wrote no attribute, so they inherited the
    // allow, the placement scan recorded nothing, and the third review proved
    // it -- a `pub(super) fn` in `engine/assembly.rs` calling `std::fs::write`,
    // referenced from a production body of `engine::topology::integrate`,
    // passed clippy and the whole suite. So the boundary is walked from the
    // facade's own `mod` declarations, recursively, never from a list
    // (`engine_module_tree`): every module carries forward the allows in
    // effect at its parent, and for each lint it inherits it must deny that
    // lint at file level or write its own module-level allow that
    // `effects/allowlist.toml` records. The facade's allow is gone since
    // 2026-09-20, and the fences #306 wrote are held anyway, whatever the
    // facade writes: a module the facade declares itself states its own level
    // -- the whole three-lint fence the topology root wrote first, or a
    // recorded allow of its own -- so that the day an allow is written above
    // them again, by anyone, it reaches nothing. Then the review's witness is
    // compiled: an ancestor with the allow #306 wrote, a sibling reaching
    // `std::fs::write`, a denying topology module referencing the sibling --
    // open, the reach is unreported and the crate builds; fenced with the
    // attribute the children write, it is a build error again.
    const FACADE: &str = ENGINE_FACADE;

    let governed = governed_lints_in_use();
    let list = allowlist();
    let recorded = recorded_allows(&list);

    let tree = engine_module_tree();
    let mut fenced: Vec<&str> = Vec::new();
    let mut recording: Vec<&str> = Vec::new();
    for module in &tree {
        let EngineModule {
            path,
            parent,
            inherited,
            own,
            denied,
            ..
        } = module;
        let rows = recorded.get(path.as_str());
        for lint in inherited {
            let records = own.contains(lint) && rows.is_some_and(|allows| allows.contains(lint));
            assert!(
                denied.contains(lint) || records,
                "{path}, declared by {parent}, neither denies `{lint}` at file level nor records its \
                 own allow of it in {ALLOWLIST_TOML}, so it is exempt by inheritance from {parent}'s \
                 allow and the placement scan cannot see it -- the third review's sibling witness \
                 (`PR306-FACADE-ALLOW-ESCAPES-TO-SIBLINGS`, #306); it writes {own:?} and the \
                 allowlist records {rows:?}"
            );
        }
        let declared_by_the_facade = parent == FACADE;
        if inherited.is_empty() && !declared_by_the_facade {
            continue;
        }
        if own.is_empty() {
            assert_eq!(
                denied, &governed,
                "{path}, declared by {parent}, writes no allow of its own, so it must carry the \
                 whole fence `src/engine/topology.rs` wrote first -- every governed lint denied at \
                 file level -- whether or not {parent} allows anything today: it inherits \
                 {inherited:?}, and a module that leans on its parent's level is exempt the day \
                 that level changes, which is what #306 did to it"
            );
            fenced.push(path);
        } else {
            assert!(
                rows.is_some_and(|allows| own.is_subset(allows)),
                "{path}, declared by {parent}, writes {own:?} and {ALLOWLIST_TOML} records {rows:?}"
            );
            recording.push(path);
        }
    }
    assert!(
        tree.len() > 40,
        "only {} modules walked from {FACADE}: {:?}",
        tree.len(),
        tree.iter().map(|module| &module.path).collect::<Vec<_>>()
    );
    assert!(
        fenced.len() > 1 && recording.len() > 1,
        "the walk from {FACADE} found {fenced:?} fenced and {recording:?} recording, which is not \
         the tree this guard was written against"
    );
}

pub(super) fn assert_engine_facade_sibling_outcomes(
    (control_ok, control): (bool, &[(String, String)]),
    (hole_ok, hole): (bool, &[(String, String)]),
    (tree_ok, tree): (bool, &[(String, String)]),
) {
    let codes = |diagnostics: &[(String, String)]| -> Vec<String> {
        let mut codes: Vec<String> = diagnostics.iter().map(|(code, _)| code.clone()).collect();
        codes.sort();
        codes
    };
    let naming = |diagnostics: &[(String, String)], needle: &str| -> usize {
        diagnostics
            .iter()
            .filter(|(_, message)| message.contains(needle))
            .count()
    };

    // No attribute anywhere: the sibling's reach and the facade's own are
    // both reported, so the fixture sees what the two shapes below can hide.
    assert!(
        control_ok,
        "the control shape must compile with warnings only: {control:#?}"
    );
    assert_eq!(
        codes(control),
        vec!["clippy::disallowed_methods", "clippy::disallowed_methods"],
        "{control:#?}"
    );
    assert_eq!(naming(control, "std::fs::write"), 1, "{control:#?}");
    assert_eq!(
        naming(control, "upstroke::util::write_json"),
        1,
        "{control:#?}"
    );

    // The allow #306 wrote over an open sibling, the topology root denying: the
    // sibling's reach goes unreported, the crate builds, and no file wrote the
    // allow that let it -- the hole the third review executed.
    assert!(
        hole_ok,
        "the inherited shape must compile with warnings only: {hole:#?}"
    );
    assert!(
        hole.is_empty(),
        "an allow above the open sibling did not reach it, so the fence this test holds guards \
         nothing: {hole:#?}"
    );

    // The same ancestor over this tree's sibling: it carries the fence the
    // children write, its reach is a build error again, and the ancestor's own
    // call stays under the allow it wrote.
    assert!(
        !tree_ok,
        "the sibling's fence must make its reach a build error: {tree:#?}"
    );
    assert_eq!(codes(tree), vec!["clippy::disallowed_methods"], "{tree:#?}");
    assert_eq!(
        naming(tree, "std::fs::write"),
        1,
        "the sibling reached a denied primitive under an ancestor's allow and was not refused: \
         {tree:#?}"
    );
    assert_eq!(
        naming(tree, "upstroke::util::write_json"),
        0,
        "the ancestor's own call is what its allow is for: {tree:#?}"
    );
}

const INLINE_ROUTE: &str = "mod r3_inline_child {\n\
     \x20   pub(super) fn r3_inline_inherited_effect(\n\
     \x20       p: &std::path::Path,\n\
     \x20   ) -> std::io::Result<()> {\n\
     \x20       std::fs::write(p, b\"r3 inline effect\")\n\
     \x20   }\n\
     }\n";

const DIRECT_ROUTE: &str = "fn r3_unclassified_facade_effect(\n\
     \x20   p: &std::path::Path,\n\
     ) -> std::io::Result<()> {\n\
     \x20   std::fs::write(p, b\"r3 facade effect\")\n\
     }\n";

pub(super) const ESCAPE_ROUTES: [(&str, &str, &str); 2] = [
    (
        "inline",
        INLINE_ROUTE,
        "crate::r3_inline_child::r3_inline_inherited_effect",
    ),
    (
        "direct",
        DIRECT_ROUTE,
        "crate::r3_unclassified_facade_effect",
    ),
];

pub(super) fn escape_route_topology_fixture(reach: &str) -> String {
    let fence = format!("#![deny({})]\n", USED_GOVERNED_LINTS.join(", "));
    format!(
        "{fence}pub fn park(p: &std::path::Path) -> bool {{\n\
         \x20   {reach}(p).is_ok()\n\
         }}\n"
    )
}

pub(super) fn escape_route_facade_source(
    attributes: &str,
    held_by_the_facade: &str,
    route: &str,
) -> String {
    format!(
        "{attributes}\n{held_by_the_facade}\
         #[path = \"routes-topology-{route}.rs\"]\npub mod topology;\n"
    )
}

pub(super) fn assert_engine_facade_source_fences() -> String {
    let governed = governed_lints_in_use();
    let tree = engine_module_tree();
    let by_path: BTreeMap<&str, &EngineModule> = tree
        .iter()
        .map(|module| (module.path.as_str(), module))
        .collect();

    let mut above_topology: BTreeSet<&str> = BTreeSet::new();
    let mut topology_modules = 0;
    for module in &tree {
        if topology_modules_among(&[module.path.as_str()]).is_empty() {
            continue;
        }
        topology_modules += 1;
        let mut at = module.parent.as_str();
        while let Some(parent) = by_path.get(at) {
            above_topology.insert(at);
            at = parent.parent.as_str();
        }
    }
    assert!(
        topology_modules > 30,
        "only {topology_modules} topology modules were walked from {ENGINE_FACADE}"
    );
    assert!(
        above_topology.contains(ENGINE_FACADE)
            && above_topology
                .iter()
                .any(|path| topology_modules_among(&[*path]).is_empty()),
        "the walk found no module outside the topology that a topology module descends from, \
         which is the one thing this test exists to hold: {above_topology:?}"
    );
    for path in &above_topology {
        let module = by_path.get(path).expect("a walked module");
        let written = governed_allows(&module.source);
        assert!(
            written.is_empty(),
            "{path} writes an allow of a governed lint, and a topology module descends from it. \
             Everything in that file -- a private fn, an inline `mod x {{ .. }}` at any depth -- is \
             visible to that topology module and covered by the allow, and nothing classifies \
             it: the two routes the fourth review of #306 executed \
             (`PR306-FACADE-INLINE-ESCAPE`). Move what needs the allow into a module that may \
             carry one; found {written:#?}"
        );
        assert!(
            module.in_effect().is_empty(),
            "{path} has {:?} allowed in effect by inheritance from {}, and a topology module \
             descends from it",
            module.in_effect(),
            module.parent
        );
    }
    for path in &above_topology {
        if !topology_modules_among(&[*path]).is_empty() {
            continue;
        }
        let module = by_path.get(path).expect("a walked module");
        let beyond = items_beyond_declarations(&module.source);
        assert!(
            beyond.is_empty(),
            "{path} holds something other than its leading attributes, `mod x;` declarations and \
             `use` re-exports, and a topology module descends from it. Whatever it holds is \
             visible to that topology module; an inline module, a function, a macro or an \
             `include!` can carry an allow that no scan of this file reads -- the review of \
             409a6138 brought one in through `include!` and one through a macro that substitutes \
             `mod` and `allow` (`PR309-FACADE-EXPANSION-ESCAPE`). Put it in a module this one \
             declares; found (line, item): {beyond:#?}"
        );
    }
    let facade = by_path
        .get(ENGINE_FACADE)
        .expect("the walk starts at the facade");
    assert_eq!(
        facade.denied, governed,
        "{ENGINE_FACADE} no longer denies every governed lint at file level. No walked module \
         stands above it, so without that deny its level -- and the level of every inline module \
         and item in it -- is whatever the crate root and the command line say"
    );

    let header = leading_inner_attributes(&facade.source);
    assert!(
        header.contains("#![deny("),
        "the facade's leading attributes were read as {header:?}, which carries no deny; the \
         compiled shape in \
         `the_engine_facade_allows_no_governed_lint_and_refuses_both_escape_routes` would not be \
         this tree's"
    );
    header.to_owned()
}

pub(super) fn assert_engine_facade_escape_route_outcomes(
    route: &str,
    (control_ok, control): (bool, &[(String, String)]),
    (hole_ok, hole): (bool, &[(String, String)]),
    (tree_ok, tree_shape): (bool, &[(String, String)]),
) {
    let naming = |diagnostics: &[(String, String)]| -> usize {
        diagnostics
            .iter()
            .filter(|(code, message)| {
                code == "clippy::disallowed_methods" && message.contains("std::fs::write")
            })
            .count()
    };

    assert!(
        control_ok,
        "{route}: the control shape must compile with warnings only: {control:#?}"
    );
    assert_eq!(
        (control.len(), naming(control)),
        (1, 1),
        "{route}: {control:#?}"
    );

    assert!(
        hole_ok && hole.is_empty(),
        "{route}: the allow #306 wrote on the facade did not cover what the facade holds, so \
         the refusal below proves nothing: ok={hole_ok} {hole:#?}"
    );

    assert!(
        !tree_ok,
        "{route}: under {ENGINE_FACADE}'s own attributes the reach must be a build error, and \
         the fixture built: {tree_shape:#?}"
    );
    assert_eq!(
        (tree_shape.len(), naming(tree_shape)),
        (1, 1),
        "{route}: a topology module reached `std::fs::write` through what the facade holds \
         and was not refused for exactly that: {tree_shape:#?}"
    );
}
