#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use crate::rundir::scratch_tree::ScratchTree;

pub(crate) struct CrateUnderTest {
    pub(crate) rlib: PathBuf,
    pub(crate) dependency_dirs: Vec<PathBuf>,
}

impl CrateUnderTest {
    pub(crate) fn rustc_args(&self) -> Vec<OsString> {
        let explicit = explicit_target_context(&self.rlib);
        let host_dirs = explicit
            .as_ref()
            .and_then(|context| context.host_profile.as_deref())
            .map_or_else(Vec::new, |host_profile| {
                self.host_dependency_dirs(host_profile)
            });
        let target_slots = usize::from(explicit.is_some()) * 2;
        let search_slots = 2 * (self.dependency_dirs.len() + host_dirs.len());
        let mut args = Vec::with_capacity(target_slots + search_slots + 2);
        if let Some(context) = explicit {
            args.push(OsString::from("--target"));
            args.push(context.triple.to_os_string());
        }
        for dir in self.dependency_dirs.iter().chain(&host_dirs) {
            let mut search = OsString::from("dependency=");
            search.push(dir);
            args.push(OsString::from("-L"));
            args.push(search);
        }
        let mut upstroke = OsString::from("upstroke=");
        upstroke.push(&self.rlib);
        args.push(OsString::from("--extern"));
        args.push(upstroke);
        args
    }

    fn host_dependency_dirs(&self, host_profile: &Path) -> Vec<PathBuf> {
        let existing: BTreeSet<&Path> = self.dependency_dirs.iter().map(PathBuf::as_path).collect();
        let mut dirs = Vec::new();
        let host_deps = host_profile.join("deps");
        if host_deps.is_dir() && !existing.contains(host_deps.as_path()) {
            dirs.push(host_deps);
        }
        let host_build = host_profile.join("build");
        if host_build.is_dir() {
            for out in unit_out_dirs(&host_build) {
                if !existing.contains(out.as_path()) {
                    dirs.push(out);
                }
            }
        }
        dirs
    }
}

struct ExplicitTargetContext<'a> {
    triple: &'a OsStr,
    host_profile: Option<PathBuf>,
}

fn explicit_target_context(rlib: &Path) -> Option<ExplicitTargetContext<'_>> {
    let profile_dir = profile_dir_of(rlib)?;
    let profile_name = profile_dir.file_name()?;
    let candidate_dir = profile_dir
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())?;
    let target_root = candidate_dir
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty());
    let parent_is_cargo_root = target_root.is_some_and(is_cargo_target_root);
    let candidate_is_host_root =
        has_rustc_info(candidate_dir) || (has_cachedir_tag(candidate_dir) && !parent_is_cargo_root);
    if candidate_is_host_root {
        return None;
    }
    let triple = candidate_dir.file_name()?;
    let is_explicit = parent_is_cargo_root || triple.to_str().is_some_and(looks_like_target_triple);
    if !is_explicit {
        return None;
    }
    Some(ExplicitTargetContext {
        triple,
        host_profile: target_root.map(|root| root.join(profile_name)),
    })
}

fn profile_dir_of(rlib: &Path) -> Option<&Path> {
    let dir = rlib.parent()?;
    let dir_name = dir.file_name()?;
    if dir_name == "deps" {
        return dir.parent();
    }
    if dir_name == "out" {
        let unit = dir.parent()?;
        unit.file_name()?;
        let package = unit.parent()?;
        package.file_name()?;
        let build = package.parent()?;
        if build.file_name()? == "build" {
            return build.parent();
        }
    }
    None
}

fn has_rustc_info(dir: &Path) -> bool {
    dir.join(".rustc_info.json").is_file()
}

fn has_cachedir_tag(dir: &Path) -> bool {
    dir.join("CACHEDIR.TAG").is_file()
}

fn is_cargo_target_root(dir: &Path) -> bool {
    has_rustc_info(dir) || has_cachedir_tag(dir)
}

fn looks_like_target_triple(name: &str) -> bool {
    let mut segments = name.split('-');
    let (Some(arch), Some(vendor), Some(os), env, None) = (
        segments.next(),
        segments.next(),
        segments.next(),
        segments.next(),
        segments.next(),
    ) else {
        return false;
    };
    let valid_segment = |segment: &str| {
        !segment.is_empty()
            && segment
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    };
    if !valid_segment(arch)
        || !valid_segment(vendor)
        || !valid_segment(os)
        || env.is_some_and(|env| !valid_segment(env))
    {
        return false;
    }
    is_recognized_arch(arch) && is_recognized_os(os)
}

fn is_recognized_arch(arch: &str) -> bool {
    const EXACT: &[&str] = &[
        "arm", "i386", "i486", "i586", "i686", "s390x", "wasm32", "wasm64",
    ];
    const PREFIXES: &[&str] = &[
        "x86_64",
        "aarch64",
        "arm64",
        "armeb",
        "armv",
        "loongarch",
        "mips",
        "powerpc",
        "riscv32",
        "riscv64",
        "sparc",
        "thumbv",
    ];
    EXACT.contains(&arch) || PREFIXES.iter().any(|prefix| arch.starts_with(prefix))
}

fn is_recognized_os(os: &str) -> bool {
    const KNOWN_OS: &[&str] = &[
        "aix",
        "android",
        "darwin",
        "dragonfly",
        "emscripten",
        "freebsd",
        "fuchsia",
        "haiku",
        "hermit",
        "hurd",
        "illumos",
        "ios",
        "linux",
        "netbsd",
        "none",
        "openbsd",
        "redox",
        "solaris",
        "tvos",
        "uefi",
        "visionos",
        "wasi",
        "watchos",
        "windows",
    ];
    KNOWN_OS.contains(&os)
}

pub(crate) fn crate_under_test() -> CrateUnderTest {
    let exe = std::env::current_exe().expect("the test executable");
    let beside = exe
        .parent()
        .expect("the test executable is in a directory")
        .to_path_buf();
    if let Some(rlib) = newest_upstroke_rlib(&[beside.as_path()]) {
        return CrateUnderTest {
            rlib,
            dependency_dirs: vec![beside],
        };
    }
    let Some(package) = per_unit_package(&beside) else {
        panic!(
            "no libupstroke-*.rlib beside the test executable in {}, and that directory is not a \
             per-unit `<package>/<unit>/out` directory with `<unit>/fingerprint` beside it, so no \
             other layout was searched. A `cargo test --lib` build compiles no rlib of the \
             library; `cargo build` or `cargo test --all-targets` does",
            beside.display()
        );
    };
    let build = package
        .parent()
        .expect("a per-unit package directory is in the build directory");
    let dependency_dirs = unit_out_dirs(build);
    let own: Vec<&Path> = dependency_dirs
        .iter()
        .filter(|out| out.parent().and_then(Path::parent) == Some(package))
        .map(PathBuf::as_path)
        .collect();
    let Some(rlib) = newest_upstroke_rlib(&own) else {
        panic!(
            "no libupstroke-*.rlib beside the test executable in {}, nor in any of the {} unit \
             output directories {} of its package. A `cargo test --lib` build compiles no rlib of \
             the library; `cargo build` or `cargo test --all-targets` does",
            beside.display(),
            own.len(),
            package.join("*").join("out").display()
        );
    };
    CrateUnderTest {
        rlib,
        dependency_dirs,
    }
}

fn per_unit_package(beside: &Path) -> Option<&Path> {
    if beside.file_name()? != "out" {
        return None;
    }
    let unit = beside.parent()?;
    if !unit.join("fingerprint").is_dir() {
        return None;
    }
    unit.parent()
}

fn unit_out_dirs(build: &Path) -> Vec<PathBuf> {
    let packages = fs::read_dir(build)
        .unwrap_or_else(|error| panic!("the build directory {}: {error}", build.display()));
    let mut dirs = Vec::new();
    for package in packages.flatten() {
        let Ok(units) = fs::read_dir(package.path()) else {
            continue;
        };
        for unit in units.flatten() {
            let out = unit.path().join("out");
            if out.is_dir() {
                dirs.push(out);
            }
        }
    }
    dirs.sort();
    dirs
}

fn newest_upstroke_rlib(dirs: &[&Path]) -> Option<PathBuf> {
    let mut rlibs: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for dir in dirs {
        let entries = fs::read_dir(dir)
            .unwrap_or_else(|error| panic!("the artifact directory {}: {error}", dir.display()));
        rlibs.extend(entries.filter_map(|entry| {
            let path = entry.ok()?.path();
            let name = path.file_name()?.to_str()?;
            (name.starts_with("libupstroke-") && name.ends_with(".rlib")).then(|| {
                let stamp = path
                    .metadata()
                    .and_then(|meta| meta.modified())
                    .unwrap_or(std::time::UNIX_EPOCH);
                (stamp, path)
            })
        }));
    }
    rlibs.sort();
    rlibs.pop().map(|(_, rlib)| rlib)
}

pub(super) fn extern_dependencies(dirs: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let mut best: BTreeMap<String, (std::time::SystemTime, PathBuf)> = BTreeMap::new();
    let entries = dirs
        .iter()
        .filter_map(|dir| fs::read_dir(dir).ok())
        .flatten();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(stem) = name
            .strip_prefix("lib")
            .and_then(|n| n.strip_suffix(".rlib"))
        else {
            continue;
        };
        let Some((crate_name, _)) = stem.rsplit_once('-') else {
            continue;
        };
        if crate_name == "upstroke" {
            continue;
        }
        let stamp = path
            .metadata()
            .and_then(|meta| meta.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        let key = crate_name.replace('-', "_");
        if best.get(&key).is_none_or(|(seen, _)| stamp >= *seen) {
            best.insert(key, (stamp, path));
        }
    }
    best.into_iter()
        .map(|(name, (_, path))| (name, path))
        .collect()
}

/// A scratch tree for one test, guarded by the token that authorises its
/// deletion.
///
/// The helper here built `temp_dir()/upstroke-effects-<tag>-<pid>` and pre-cleaned it with a
/// discarded `remove_dir_all` before it had any claim on the name, then
/// returned a root nothing reclaimed (`PR64-CLEANUP-003-SCRATCH-PRECLEAN`,
/// `PR7-SCRATCH-FIXTURE-LEAK`). `acquire` refuses an occupied root rather
/// than emptying it, keys on a ULID no recycled pid can supply, and
/// reclaims on drop.
///
/// **Bind the guard to a live local**: `let _ = scratch_dir("x")` drops it at the
/// end of that statement and deletes the fixture.
pub(super) fn scratch_dir(tag: &str) -> ScratchTree {
    let parent = std::env::temp_dir();
    match crate::rundir::scratch_tree::acquire(&parent, tag) {
        Ok(tree) => tree,
        Err(refusal) => panic!(
            "a scratch tree for `{tag}` under {}: {refusal:?}",
            parent.display()
        ),
    }
}

pub(super) fn has_arg_pair(args: &[OsString], flag: &str, value: impl AsRef<OsStr>) -> bool {
    let flag = OsStr::new(flag);
    let value = value.as_ref();
    args.windows(2)
        .any(|pair| matches!(pair, [a, b] if a.as_os_str() == flag && b.as_os_str() == value))
}

pub(super) fn dependency_arg(dir: &Path) -> OsString {
    let mut value = OsString::from("dependency=");
    value.push(dir);
    value
}

pub(super) fn extern_upstroke_arg(rlib: &Path) -> OsString {
    let mut value = OsString::from("upstroke=");
    value.push(rlib);
    value
}

pub(super) fn crate_under_test_rustc_args_omits_target_for_host_and_hyphenated_target_roots() {
    let host_deps = PathBuf::from("root").join("debug").join("deps");
    let host_rlib = host_deps.join("libupstroke-abc.rlib");
    let host_args = CrateUnderTest {
        rlib: host_rlib.clone(),
        dependency_dirs: vec![host_deps.clone()],
    }
    .rustc_args();
    assert!(
        !host_args.iter().any(|arg| arg == "--target"),
        "host classic layout must omit --target: {host_args:?}"
    );
    assert!(has_arg_pair(&host_args, "-L", dependency_arg(&host_deps)));
    assert!(has_arg_pair(
        &host_args,
        "--extern",
        extern_upstroke_arg(&host_rlib)
    ));

    let custom_deps = PathBuf::from("iso-release-d0-20261216")
        .join("debug")
        .join("deps");
    let custom_rlib = custom_deps.join("libupstroke-abc.rlib");
    let custom_args = CrateUnderTest {
        rlib: custom_rlib.clone(),
        dependency_dirs: vec![custom_deps.clone()],
    }
    .rustc_args();
    assert!(
        !custom_args.iter().any(|arg| arg == "--target"),
        "hyphenated custom target root must omit --target: {custom_args:?}"
    );
    assert!(has_arg_pair(
        &custom_args,
        "-L",
        dependency_arg(&custom_deps)
    ));
    assert!(has_arg_pair(
        &custom_args,
        "--extern",
        extern_upstroke_arg(&custom_rlib)
    ));
}

pub(super) fn crate_under_test_rustc_args_emits_target_for_explicit_classic_layouts() {
    let musl_deps = PathBuf::from("root")
        .join("x86_64-unknown-linux-musl")
        .join("debug")
        .join("deps");
    let musl_rlib = musl_deps.join("libupstroke-abc.rlib");
    let musl_args = CrateUnderTest {
        rlib: musl_rlib.clone(),
        dependency_dirs: vec![musl_deps.clone()],
    }
    .rustc_args();
    assert!(
        has_arg_pair(&musl_args, "--target", "x86_64-unknown-linux-musl"),
        "explicit 4-segment target layout must emit --target: {musl_args:?}"
    );
    assert!(has_arg_pair(&musl_args, "-L", dependency_arg(&musl_deps)));
    assert!(has_arg_pair(
        &musl_args,
        "--extern",
        extern_upstroke_arg(&musl_rlib)
    ));

    let darwin_deps = PathBuf::from("root")
        .join("aarch64-apple-darwin")
        .join("debug")
        .join("deps");
    let darwin_rlib = darwin_deps.join("libupstroke-abc.rlib");
    let darwin_args = CrateUnderTest {
        rlib: darwin_rlib.clone(),
        dependency_dirs: vec![darwin_deps.clone()],
    }
    .rustc_args();
    assert!(
        has_arg_pair(&darwin_args, "--target", "aarch64-apple-darwin"),
        "explicit 3-segment target layout must emit --target: {darwin_args:?}"
    );
    assert!(has_arg_pair(
        &darwin_args,
        "-L",
        dependency_arg(&darwin_deps)
    ));
    assert!(has_arg_pair(
        &darwin_args,
        "--extern",
        extern_upstroke_arg(&darwin_rlib)
    ));
}

pub(super) fn crate_under_test_rustc_args_handles_host_and_explicit_per_unit_layouts() {
    let host_out = PathBuf::from("root")
        .join("debug")
        .join("build")
        .join("upstroke")
        .join("u1")
        .join("out");
    let host_rlib = host_out.join("libupstroke-abc.rlib");
    let host_args = CrateUnderTest {
        rlib: host_rlib.clone(),
        dependency_dirs: vec![host_out.clone()],
    }
    .rustc_args();
    assert!(
        !host_args.iter().any(|arg| arg == "--target"),
        "host per-unit layout must omit --target: {host_args:?}"
    );
    assert!(has_arg_pair(&host_args, "-L", dependency_arg(&host_out)));
    assert!(has_arg_pair(
        &host_args,
        "--extern",
        extern_upstroke_arg(&host_rlib)
    ));

    let target_out = PathBuf::from("root")
        .join("aarch64-unknown-linux-musl")
        .join("debug")
        .join("build")
        .join("upstroke")
        .join("u1")
        .join("out");
    let target_rlib = target_out.join("libupstroke-abc.rlib");
    let target_args = CrateUnderTest {
        rlib: target_rlib.clone(),
        dependency_dirs: vec![target_out.clone()],
    }
    .rustc_args();
    assert!(
        has_arg_pair(&target_args, "--target", "aarch64-unknown-linux-musl"),
        "explicit per-unit layout must emit --target: {target_args:?}"
    );
    assert!(has_arg_pair(
        &target_args,
        "-L",
        dependency_arg(&target_out)
    ));
    assert!(has_arg_pair(
        &target_args,
        "--extern",
        extern_upstroke_arg(&target_rlib)
    ));
}

// Each layout gives `CrateUnderTest` owned copies so the checks can derive
// the expected `-L` and `--extern` arguments independently from the original paths.
pub(super) fn assert_classic_target_and_host_deps(
    classic_target_deps: PathBuf,
    classic_host_deps: &Path,
) {
    let classic_rlib = classic_target_deps.join("libupstroke-abc.rlib");
    let classic_args = CrateUnderTest {
        rlib: classic_rlib.clone(),
        dependency_dirs: vec![classic_target_deps.clone()],
    }
    .rustc_args();
    assert!(
        has_arg_pair(&classic_args, "--target", "x86_64-unknown-linux-musl"),
        "classic explicit target must emit --target: {classic_args:?}"
    );
    assert!(
        has_arg_pair(&classic_args, "-L", dependency_arg(&classic_target_deps)),
        "classic explicit target must keep target deps: {classic_args:?}"
    );
    assert!(
        has_arg_pair(&classic_args, "-L", dependency_arg(classic_host_deps)),
        "classic explicit target must emit host deps for proc-macros: {classic_args:?}"
    );
    assert!(has_arg_pair(
        &classic_args,
        "--extern",
        extern_upstroke_arg(&classic_rlib)
    ));

    // A host dir already listed in `dependency_dirs` is not emitted twice.
    let dedup_args = CrateUnderTest {
        rlib: classic_rlib,
        dependency_dirs: vec![classic_target_deps, classic_host_deps.to_path_buf()],
    }
    .rustc_args();
    let host_dep_value = dependency_arg(classic_host_deps);
    assert_eq!(
        dedup_args
            .iter()
            .filter(|arg| arg.as_os_str() == host_dep_value.as_os_str())
            .count(),
        1,
        "host deps already in dependency_dirs must not be duplicated: {dedup_args:?}"
    );
}

pub(super) fn assert_per_unit_target_and_host_dirs(target_unit_out: &Path, host_unit_out: &Path) {
    let per_unit_rlib = target_unit_out.join("libupstroke-abc.rlib");
    let per_unit_args = CrateUnderTest {
        rlib: per_unit_rlib.clone(),
        dependency_dirs: vec![target_unit_out.to_path_buf()],
    }
    .rustc_args();
    assert!(
        has_arg_pair(&per_unit_args, "--target", "aarch64-unknown-linux-musl"),
        "per-unit explicit target must emit --target: {per_unit_args:?}"
    );
    assert!(
        has_arg_pair(&per_unit_args, "-L", dependency_arg(target_unit_out)),
        "per-unit explicit target must keep target unit out: {per_unit_args:?}"
    );
    assert!(
        has_arg_pair(&per_unit_args, "-L", dependency_arg(host_unit_out)),
        "per-unit explicit target must emit host unit out for proc-macros: {per_unit_args:?}"
    );
    assert!(has_arg_pair(
        &per_unit_args,
        "--extern",
        extern_upstroke_arg(&per_unit_rlib)
    ));
}

pub(super) fn assert_triple_named_cargo_root_args(triple_root_deps: &Path) {
    let triple_root_rlib = triple_root_deps.join("libupstroke-abc.rlib");
    let triple_root_args = CrateUnderTest {
        rlib: triple_root_rlib.clone(),
        dependency_dirs: vec![triple_root_deps.to_path_buf()],
    }
    .rustc_args();
    assert!(
        !triple_root_args.iter().any(|arg| arg == "--target"),
        "host root named like a target triple with Cargo marker must omit --target: \
         {triple_root_args:?}"
    );
    assert!(has_arg_pair(
        &triple_root_args,
        "-L",
        dependency_arg(triple_root_deps)
    ));
    assert!(has_arg_pair(
        &triple_root_args,
        "--extern",
        extern_upstroke_arg(&triple_root_rlib)
    ));
}

pub(super) fn assert_classic_cross_args_with_nested_tag(
    classic_target_deps: &Path,
    classic_host_deps: &Path,
) {
    let classic_rlib = classic_target_deps.join("libupstroke-abc.rlib");
    let classic_args = CrateUnderTest {
        rlib: classic_rlib.clone(),
        dependency_dirs: vec![classic_target_deps.to_path_buf()],
    }
    .rustc_args();
    assert!(
        has_arg_pair(&classic_args, "--target", "x86_64-unknown-linux-musl"),
        "classic cross layout with CACHEDIR.TAG in triple dir must emit --target: \
         {classic_args:?}"
    );
    assert!(
        has_arg_pair(&classic_args, "-L", dependency_arg(classic_target_deps)),
        "classic cross layout must keep target deps: {classic_args:?}"
    );
    assert!(
        has_arg_pair(&classic_args, "-L", dependency_arg(classic_host_deps)),
        "classic cross layout must emit host deps for proc-macros: {classic_args:?}"
    );
    assert!(has_arg_pair(
        &classic_args,
        "--extern",
        extern_upstroke_arg(&classic_rlib)
    ));
}

pub(super) fn assert_per_unit_cross_args_with_nested_tag(
    target_unit_out: &Path,
    host_unit_out: &Path,
) {
    let per_unit_rlib = target_unit_out.join("libupstroke-abc.rlib");
    let per_unit_args = CrateUnderTest {
        rlib: per_unit_rlib.clone(),
        dependency_dirs: vec![target_unit_out.to_path_buf()],
    }
    .rustc_args();
    assert!(
        has_arg_pair(&per_unit_args, "--target", "aarch64-unknown-linux-musl"),
        "per-unit cross layout with CACHEDIR.TAG in triple dir must emit --target: \
         {per_unit_args:?}"
    );
    assert!(
        has_arg_pair(&per_unit_args, "-L", dependency_arg(target_unit_out)),
        "per-unit cross layout must keep target unit out: {per_unit_args:?}"
    );
    assert!(
        has_arg_pair(&per_unit_args, "-L", dependency_arg(host_unit_out)),
        "per-unit cross layout must emit host unit out for proc-macros: {per_unit_args:?}"
    );
    assert!(has_arg_pair(
        &per_unit_args,
        "--extern",
        extern_upstroke_arg(&per_unit_rlib)
    ));
}

pub(super) fn assert_classic_cross_args_with_untagged_root(
    classic_target_deps: &Path,
    classic_host_deps: &Path,
) {
    let classic_rlib = classic_target_deps.join("libupstroke-abc.rlib");
    let classic_args = CrateUnderTest {
        rlib: classic_rlib.clone(),
        dependency_dirs: vec![classic_target_deps.to_path_buf()],
    }
    .rustc_args();
    assert!(
        has_arg_pair(&classic_args, "--target", "x86_64-unknown-linux-musl"),
        "classic cross layout under rustc_info-only root must emit --target: {classic_args:?}"
    );
    assert!(
        has_arg_pair(&classic_args, "-L", dependency_arg(classic_target_deps)),
        "classic cross layout under rustc_info-only root must keep target deps: {classic_args:?}"
    );
    assert!(
        has_arg_pair(&classic_args, "-L", dependency_arg(classic_host_deps)),
        "classic cross layout under rustc_info-only root must emit host deps for proc-macros: \
         {classic_args:?}"
    );
    assert!(has_arg_pair(
        &classic_args,
        "--extern",
        extern_upstroke_arg(&classic_rlib)
    ));
}

pub(super) fn assert_per_unit_cross_args_with_untagged_root(
    target_unit_out: &Path,
    host_unit_out: &Path,
) {
    let per_unit_rlib = target_unit_out.join("libupstroke-abc.rlib");
    let per_unit_args = CrateUnderTest {
        rlib: per_unit_rlib.clone(),
        dependency_dirs: vec![target_unit_out.to_path_buf()],
    }
    .rustc_args();
    assert!(
        has_arg_pair(&per_unit_args, "--target", "aarch64-unknown-linux-musl"),
        "per-unit cross layout under rustc_info-only root must emit --target: {per_unit_args:?}"
    );
    assert!(
        has_arg_pair(&per_unit_args, "-L", dependency_arg(target_unit_out)),
        "per-unit cross layout under rustc_info-only root must keep target unit out: \
         {per_unit_args:?}"
    );
    assert!(
        has_arg_pair(&per_unit_args, "-L", dependency_arg(host_unit_out)),
        "per-unit cross layout under rustc_info-only root must emit host unit out for \
         proc-macros: {per_unit_args:?}"
    );
    assert!(has_arg_pair(
        &per_unit_args,
        "--extern",
        extern_upstroke_arg(&per_unit_rlib)
    ));
}

pub(super) fn assert_untagged_host_root_args(host_triple_deps: &Path) {
    let host_triple_rlib = host_triple_deps.join("libupstroke-abc.rlib");
    let host_triple_args = CrateUnderTest {
        rlib: host_triple_rlib.clone(),
        dependency_dirs: vec![host_triple_deps.to_path_buf()],
    }
    .rustc_args();
    assert!(
        !host_triple_args.iter().any(|arg| arg == "--target"),
        "triple-named host root holding only .rustc_info.json must omit --target: \
         {host_triple_args:?}"
    );
    assert!(
        has_arg_pair(&host_triple_args, "-L", dependency_arg(host_triple_deps)),
        "triple-named host root must keep host deps: {host_triple_args:?}"
    );
    assert!(has_arg_pair(
        &host_triple_args,
        "--extern",
        extern_upstroke_arg(&host_triple_rlib)
    ));
}
