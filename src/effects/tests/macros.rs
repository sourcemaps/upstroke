#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use super::super::USED_GOVERNED_LINTS;
use super::fences::{ancestor_module_files, is_whole_file_test_module};
use super::{allowlist, crate_roots, repo_root, scanned_sources};

pub(super) fn forbids_non_local_definitions(source: &str) -> bool {
    crate::effects::lint_levels::file_level_lint_state(source, "non_local_definitions")
        == Some("forbid")
}

pub(super) fn every_crate_root_forbids_non_local_definitions() {
    let roots = crate_roots();
    let mut read = Vec::new();
    let mut silent = Vec::new();
    for root in roots.roots() {
        let source = fs::read_to_string(root).expect("a crate root");
        if !forbids_non_local_definitions(&source) {
            silent.push(root.display().to_string());
        }
        read.push(root.display().to_string());
    }
    assert!(
        silent.is_empty(),
        "a crate root that does not forbid `non_local_definitions` at file level lets a macro \
         invoked inside a function define a method reachable from anywhere: {silent:#?}"
    );
    for named in ["src/lib.rs", "src/main.rs", "examples/probe.rs"] {
        assert!(
            roots.is_root_relative(named),
            "`{named}` is no longer a target root of this package, so the census above did not \
             read it: {read:#?}"
        );
    }

    for (source, forbidden) in [
        ("#![forbid(non_local_definitions)]\n", true),
        (
            "//! docs\n#![forbid(non_local_definitions)]\n// a note\n#![allow(dead_code)]\npub mod a;\n",
            true,
        ),
        (
            "#![cfg_attr(not(test), forbid(non_local_definitions))]\n",
            true,
        ),
        ("#![forbid(dead_code, non_local_definitions)]\n", true),
        ("", false),
        ("pub mod a;\n", false),
        ("#![deny(non_local_definitions)]\n", false),
        ("#![warn(non_local_definitions)]\n", false),
        ("#![cfg_attr(test, forbid(non_local_definitions))]\n", false),
        ("#![forbid(dead_code)]\n", false),
        ("// #![forbid(non_local_definitions)]\n", false),
        ("pub mod a;\n#![forbid(non_local_definitions)]\n", false),
        ("#[forbid(non_local_definitions)]\npub mod a;\n", false),
        (
            "mod inner {\n    #![forbid(non_local_definitions)]\n}\n",
            false,
        ),
    ] {
        assert_eq!(
            forbids_non_local_definitions(source),
            forbidden,
            "{source:?}"
        );
    }
}

fn production_files_a_governed_lint_is_not_forbidden_in(
    sources: &[(String, String)],
) -> BTreeSet<String> {
    let by_path: BTreeMap<String, String> = sources.iter().cloned().collect();
    let mut domain = BTreeSet::new();
    for (path, source) in sources {
        if is_whole_file_test_module(path) {
            continue;
        }
        let ancestors = ancestor_module_files(path, &by_path);
        let lowerable = USED_GOVERNED_LINTS.iter().any(|lint| {
            let own = crate::effects::lint_levels::file_level_lint_resolution(source, lint);
            if own.undecided {
                return true;
            }
            let effective = own.level.or_else(|| {
                ancestors.iter().find_map(|ancestor| {
                    by_path.get(ancestor).and_then(|above| {
                        crate::effects::lint_levels::file_level_lint_state(above, lint)
                    })
                })
            });
            effective != Some("forbid")
        });
        if lowerable {
            domain.insert(path.clone());
        }
    }
    domain
}

pub(super) fn every_macro_invocation_where_a_governed_lint_is_not_forbidden_is_inside_a_function_body()
 {
    let sources = scanned_sources();
    let domain = production_files_a_governed_lint_is_not_forbidden_in(&sources);
    let mut outside = Vec::new();
    for (path, source) in &sources {
        if !domain.contains(path) {
            continue;
        }
        for invocation in
            super::super::census_domain::macro_invocations_outside_function_bodies(source)
        {
            outside.push(format!("{path}:{} `{}!`", invocation.line, invocation.name));
        }
    }
    assert!(
        outside.is_empty(),
        "a macro invoked outside a function body can write an item no census reads -- a `fn` \
         under a name the source does not spell, a module, an allow -- and one in a module-level \
         `const _` defines a method `non_local_definitions` does not lint; in a file that does \
         not forbid every governed lint that item can hold an effect nothing classifies. Move \
         the invocation into a module that forbids all three:\n{outside:#?}"
    );

    for named in [
        "src/rundir.rs",
        "src/runner/host.rs",
        "src/util.rs",
        "src/workspace.rs",
        "src/runner/container.rs",
        "src/main.rs",
        "examples/probe.rs",
    ] {
        assert!(
            domain.contains(named),
            "`{named}` allows a governed lint and is not in the domain: {domain:#?}"
        );
    }
    for forbidding in ["src/util/terminal.rs", "src/runner/host/naming.rs"] {
        assert!(
            !domain.contains(forbidding),
            "`{forbidding}` forbids all three governed lints and was read as lowerable"
        );
    }
    let list = allowlist();
    for entry in list.funnel.iter().chain(&list.legacy) {
        if entry.allows.is_empty() || is_whole_file_test_module(&entry.path) {
            continue;
        }
        let source =
            fs::read_to_string(repo_root().join(&entry.path)).expect("an allowlisted file");
        let allowed_in_production = USED_GOVERNED_LINTS.iter().any(|lint| {
            crate::effects::lint_levels::file_level_lint_state(&source, lint) != Some("forbid")
        });
        assert!(
            !allowed_in_production || domain.contains(&entry.path),
            "`{}` carries an allowance the production build applies and is not in the domain",
            entry.path
        );
    }
}

pub(super) fn the_macro_position_reader_refuses_every_position_outside_a_function_body() {
    fn outside(source: &str) -> Vec<String> {
        super::super::census_domain::macro_invocations_outside_function_bodies(source)
            .into_iter()
            .map(|invocation| invocation.name)
            .collect()
    }

    for (position, source) in [
        (
            "module item position",
            "thread_local! { static X: u8 = 0; }\n",
        ),
        (
            "a macro's path",
            "std::thread_local! { static X: u8 = 0; }\n",
        ),
        ("spaced", "m ! ( );\n"),
        ("a comment between the tokens", "m /* c */ ! /* d */ { }\n"),
        ("a raw name", "r#m!();\n"),
        ("a raw keyword name", "r#match!();\n"),
        ("a non-ASCII name", "\u{e9}!();\n"),
        ("a definition", "macro_rules! m { () => {}; }\n"),
        ("a raw definition name", "macro_rules! r#m { () => {}; }\n"),
        (
            "an aliased include",
            "use std::include as rd;\nrd!(\"x.inc\");\n",
        ),
        ("an inline module", "mod inner {\n    m!();\n}\n"),
        ("an impl block", "impl X {\n    m!();\n}\n"),
        ("a trait block", "trait T {\n    m!();\n}\n"),
        ("an extern block", "extern \"C\" {\n    m!();\n}\n"),
        (
            "a module-level `const _`",
            "const _: () = {\n    m!();\n};\n",
        ),
        (
            "a nested `const _`",
            "const _: () = {\n    const _: () = {\n        m!();\n    };\n};\n",
        ),
        ("a named `const`", "const C: u8 = m!();\n"),
        ("a `static`", "static S: u8 = m!();\n"),
        (
            "a closure in a `static`",
            "static F: fn() = || {\n    m!();\n};\n",
        ),
        ("an enum discriminant", "enum E {\n    A = m!(),\n}\n"),
        ("a field's type", "struct S {\n    f: m!(),\n}\n"),
        ("a return type", "fn f() -> m!() {\n    0\n}\n"),
        ("a parameter's type", "fn f(x: [u8; m!()]) {}\n"),
        (
            "a const-generic default",
            "fn f<const N: usize = { m!() }>() {}\n",
        ),
        (
            "an attribute's value",
            "#[doc = concat!(\"a\")]\nfn f() {}\n",
        ),
        (
            "production code beside a test item",
            "#[cfg(test)]\nfn t() {}\nm!();\n",
        ),
        (
            "an impl for a type named `r#fn`",
            "impl T for r#fn where u8: Copy {\n    m!();\n}\n",
        ),
        (
            "an associated const after a bodiless declaration",
            "trait T {\n    fn a(&self);\n    const C: () = {\n        m!()\n    };\n}\n",
        ),
        (
            "an impl after a `fn` in a macro's arguments",
            "fn f() {\n    n!(fn x);\n}\nimpl X {\n    m!();\n}\n",
        ),
        (
            "an impl after a `fn` in a macro's brackets",
            "fn f() {\n    n![fn x];\n}\nimpl X {\n    m!();\n}\n",
        ),
        (
            "an impl after a `fn` in a macro's braces",
            "fn f() {\n    n! { fn x }\n}\nimpl X {\n    m!();\n}\n",
        ),
        (
            "an impl whose only generic parameter is test-only",
            "impl<#[cfg(test)] 'a> X {\n    m!();\n}\n",
        ),
        (
            "a trait whose last generic parameter is test-only",
            "trait T<A, #[cfg(test)] B> {\n    m!();\n}\n",
        ),
        (
            "an enum whose last generic parameter is test-only",
            "enum E<#[cfg(test)] T = u8> {\n    A = m!(),\n}\n",
        ),
        (
            "a struct whose last generic parameter is test-only",
            "struct S<#[cfg(test)] const N: usize> {\n    f: m!(),\n}\n",
        ),
        (
            "production code after a generic test-only function",
            "#[cfg(test)]\nfn t<A, B>() -> Result<A, B> {\n    assert!(true);\n}\nm!();\n",
        ),
        (
            "production code after an item a compound gate removes",
            "#[cfg(all(unix, test))]\nmacro_rules! t {\n    () => {};\n}\nm!();\n",
        ),
        (
            "an identifier ending `fn` before a `where`",
            "impl T for Tfn where u8: Copy {\n    m!();\n}\n",
        ),
        (
            "an identifier with `fn` after an underscore before a `where`",
            "impl T for x_fn where u8: Copy {\n    m!();\n}\n",
        ),
        (
            "an identifier with `fn` after a non-ASCII letter before a `where`",
            "impl T for \u{c9}fn where u8: Copy {\n    m!();\n}\n",
        ),
    ] {
        assert_eq!(outside(source).len(), 1, "{position}: {source:?}");
    }

    const LATER_BLOCK: &str = "const WIDE: u32 = if usize::BITS > 16 {\n    const LINE: u32 = line!();\n    LINE + column!()\n} else {\n    0\n};\n";
    for (position, header) in [
        (
            "a macro's parentheses in a function body",
            "fn tokens() -> &'static str {\n    stringify!(fn x <)\n}\n",
        ),
        (
            "a macro's brackets in a function body",
            "fn tokens() -> &'static str {\n    stringify![fn x <]\n}\n",
        ),
        (
            "a macro's braces in a function body",
            "fn tokens() -> &'static str {\n    let tokens = stringify! { fn x < };\n    tokens\n}\n",
        ),
        (
            "an attribute's arguments",
            "#[cfg_attr(any(), witness(fn x <))]\nconst NARROW: u8 = 0;\n",
        ),
    ] {
        let unclosed = format!("{header}{LATER_BLOCK}");
        let closed = unclosed.replacen("fn x <", "fn x", 1);
        assert_ne!(closed, unclosed, "{position}");
        let both = vec!["line".to_owned(), "column".to_owned()];
        assert_eq!(outside(&closed), both, "{position}: {closed:?}");
        assert_eq!(
            outside(&unclosed),
            both,
            "{position}: a `fn` header whose `<` never closes ended where its token tree ends \
             only if the angle depth was zero, so the scan left that tree, reached zero at a \
             later `>`, and took the block after it for the header's body: {unclosed:?}"
        );
    }
    assert_eq!(
        outside("#[cfg_attr(any(), witness(fn x < ; > { m!() }))]\nconst NARROW: u8 = 0;\n"),
        vec!["m".to_owned()],
        "a `;` ends a `fn` header at any angle depth, so the braces after the `>` are not its body"
    );

    for (position, source) in [
        (
            "a block after a `fn` in a macro's parentheses",
            "const C: u8 = if n!(fn x) {\n    m!()\n} else {\n    0\n};\n",
        ),
        (
            "a block after a `fn` in a macro's brackets",
            "const C: u8 = if n![fn x] {\n    m!()\n} else {\n    0\n};\n",
        ),
    ] {
        assert_eq!(
            outside(source),
            vec!["n".to_owned(), "m".to_owned()],
            "{position}: {source:?}"
        );
    }

    for (position, source) in [
        ("a function body", "fn f() {\n    m!();\n}\n"),
        (
            "a method body",
            "impl X {\n    pub fn f(&self) {\n        m!();\n    }\n}\n",
        ),
        (
            "a trait's default body",
            "trait T {\n    fn d(&self) {\n        m!();\n    }\n}\n",
        ),
        (
            "a function inside a `const _`",
            "const _: () = {\n    fn g() {\n        m!();\n    }\n};\n",
        ),
        (
            "a header holding a const block",
            "fn f() -> Foo<{ 1 }> {\n    m!()\n}\n",
        ),
        (
            "a header holding an array",
            "fn f(x: [u8; 3]) -> [u8; 3] {\n    m!(x)\n}\n",
        ),
        (
            "a where clause",
            "fn f<T>() where T: Tr<{ 2 }>, for<'a> &'a T: Fn() -> u8 {\n    m!()\n}\n",
        ),
        (
            "an arrow in the return type",
            "fn f() -> impl Fn() -> u8 {\n    || m!()\n}\n",
        ),
        (
            "qualifiers",
            "pub(crate) const unsafe extern \"C\" fn f() {\n    m!();\n}\n",
        ),
        ("a raw function name", "fn r#match() {\n    m!();\n}\n"),
        ("a non-ASCII function name", "fn \u{e9}() {\n    m!();\n}\n"),
        (
            "a nested function",
            "fn f() {\n    fn g() {\n        m!();\n    }\n    n!();\n}\n",
        ),
        (
            "a test-only item",
            "#[cfg(test)]\nthread_local! { static X: u8 = 0; }\n",
        ),
        (
            "a test-only module",
            "#[cfg(test)]\nmod tests {\n    m!();\n}\n",
        ),
        (
            "no macro",
            "const B: bool = !A;\nfn f(a: bool, b: u8) -> bool {\n    if !a { return !(b != 1); }\n    a != (b == 2)\n}\n",
        ),
        (
            "a keyword before a `!` outside a body",
            "const X: bool = if !A { true } else { !B };\n",
        ),
        ("a macro in a comment", "// m!();\n/* n!{} */\nfn f() {}\n"),
        ("a macro in a string", "const S: &str = \"m!()\";\n"),
        (
            "a comparison in a const block in the return type",
            "fn f() -> Foo<{ N > 1 }> {\n    m!()\n}\n",
        ),
        (
            "a test-only function with two type parameters",
            "#[cfg(test)]\nfn t<A: Copy, B>(a: A, b: B) {\n    assert!(true);\n}\n",
        ),
        (
            "a test-only function with a lifetime and a type",
            "#[cfg(test)]\nfn t<'a, T>(x: &'a T) -> &'a T {\n    panic!()\n}\n",
        ),
        (
            "a test-only generic function returning a two-argument type",
            "#[cfg(test)]\nfn t<T>() -> Result<T, String> {\n    Err(format!(\"x\"))\n}\n",
        ),
        (
            "a test-only function with a where clause of two predicates",
            "#[cfg(test)]\nfn t<T>(x: T) where T: Copy, T: Clone {\n    assert!(true);\n}\n",
        ),
        (
            "the tree's own `same_path`, made generic",
            "#[cfg(test)]\npub(crate) fn same_path<L: AsRef<Path>, R: AsRef<Path>>(left: L, right: R) -> bool {\n    let (left, right) = (left.as_ref(), right.as_ref());\n    match (std::fs::canonicalize(left), std::fs::canonicalize(right)) {\n        _ => panic!(),\n    }\n}\n",
        ),
        (
            "a macro definition under a compound test-only gate",
            "#[cfg(all(unix, test))]\nmacro_rules! observed {\n    ($pid:expr) => {\n        observe_child_group($pid)\n    };\n}\n",
        ),
        (
            "a thread-local under a compound test-only gate",
            "#[cfg(all(test, target_os = \"linux\"))]\nthread_local! { static X: u8 = 0; }\n",
        ),
        (
            "a const initializer under a compound test-only gate",
            "#[cfg(all(unix, test))]\nconst C: u8 = m!();\n",
        ),
        (
            "a test-only trait and impl whose name ends `fn` after a non-ASCII letter",
            "#[cfg(test)]\ntrait \u{c9}fn {\n    const LINE: u32;\n}\n#[cfg(test)]\nimpl \u{c9}fn for u8 {\n    const LINE: u32 = line!();\n}\n",
        ),
    ] {
        assert!(
            outside(source).is_empty(),
            "{position}: {source:?} -> {:?}",
            outside(source)
        );
    }
}

pub(super) fn the_macro_position_reader_names_each_invocation_and_the_line_of_its_bang() {
    fn outside(source: &str) -> Vec<(String, usize)> {
        super::super::census_domain::macro_invocations_outside_function_bodies(source)
            .into_iter()
            .map(|invocation| (invocation.name, invocation.line))
            .collect()
    }
    let named = |name: &str, line: usize| (name.to_owned(), line);

    assert_eq!(outside("m!();\n"), vec![named("m", 1)]);
    assert_eq!(outside("fn f() {}\n\nm!();\n"), vec![named("m", 3)]);
    assert_eq!(
        outside("const C: u8 = m\n    !\n    ();\n"),
        vec![named("m", 2)],
        "the line is the `!`'s, not the name's"
    );
    assert_eq!(
        outside("declare_const!();\nx_fn!();\n"),
        vec![named("declare_const", 1), named("x_fn", 2)],
        "a name is read through its underscores, so neither is a keyword"
    );
    assert_eq!(
        outside("n! { fn x > { m!() } }\n"),
        vec![named("n", 1), named("m", 1)],
        "a `>` that closes no `<` ends a header that has no body, so the braces after it are \
         not a function body and what is inside them is reported"
    );
}

pub(super) fn the_macro_census_domain_is_every_production_file_a_governed_lint_can_be_lowered_in() {
    const ALL_THREE: &str = "#![forbid(\n    clippy::disallowed_methods,\n    clippy::disallowed_types,\n    clippy::disallowed_macros\n)]\n";
    let tree: Vec<(String, String)> = [
        ("src/forbidding.rs", ALL_THREE.to_owned()),
        (
            "src/forbidding/silent_child.rs",
            "pub fn f() {}\n".to_owned(),
        ),
        (
            "src/allowing.rs",
            "#![allow(clippy::disallowed_methods)]\n#![forbid(clippy::disallowed_types, clippy::disallowed_macros)]\n".to_owned(),
        ),
        (
            "src/allowing/silent_child.rs",
            "#![forbid(clippy::disallowed_types, clippy::disallowed_macros)]\n".to_owned(),
        ),
        (
            "src/denying.rs",
            "#![deny(clippy::disallowed_methods)]\n#![forbid(clippy::disallowed_types, clippy::disallowed_macros)]\n".to_owned(),
        ),
        ("src/silent.rs", "pub fn f() {}\n".to_owned()),
        (
            "src/test_only_forbid.rs",
            "#![cfg_attr(test, forbid(\n    clippy::disallowed_methods,\n    clippy::disallowed_types,\n    clippy::disallowed_macros\n))]\n".to_owned(),
        ),
        (
            "src/forbidding/undecided_child.rs",
            "#![cfg_attr(unix, forbid(clippy::disallowed_methods))]\n#![forbid(clippy::disallowed_types, clippy::disallowed_macros)]\n".to_owned(),
        ),
        (
            "src/rundir/tests.rs",
            "#![allow(clippy::disallowed_methods)]\n".to_owned(),
        ),
        ("examples/root.rs", "#![allow(clippy::disallowed_macros)]\n".to_owned()),
        (
            "src/far_allow.rs",
            "#![allow(clippy::disallowed_methods)]\n#![forbid(clippy::disallowed_types, clippy::disallowed_macros)]\n".to_owned(),
        ),
        ("src/far_allow/near_forbid.rs", ALL_THREE.to_owned()),
        (
            "src/far_allow/near_forbid/silent_grandchild.rs",
            "pub fn f() {}\n".to_owned(),
        ),
        ("src/far_forbid.rs", ALL_THREE.to_owned()),
        (
            "src/far_forbid/near_allow.rs",
            "#![allow(clippy::disallowed_methods)]\n#![forbid(clippy::disallowed_types, clippy::disallowed_macros)]\n".to_owned(),
        ),
        (
            "src/far_forbid/near_allow/silent_grandchild.rs",
            "pub fn f() {}\n".to_owned(),
        ),
    ]
    .into_iter()
    .map(|(path, source)| (path.to_owned(), source))
    .collect();
    let domain = production_files_a_governed_lint_is_not_forbidden_in(&tree);
    let expected: BTreeSet<String> = [
        "src/allowing.rs",
        "src/allowing/silent_child.rs",
        "src/denying.rs",
        "src/silent.rs",
        "src/test_only_forbid.rs",
        "src/forbidding/undecided_child.rs",
        "examples/root.rs",
        "src/far_allow.rs",
        "src/far_forbid/near_allow.rs",
        "src/far_forbid/near_allow/silent_grandchild.rs",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    assert_eq!(domain, expected);
}
