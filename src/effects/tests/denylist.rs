#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use super::super::{
    ALLOWLIST_TOML, DENIAL_CONTROL, DENIAL_FIXTURES, FROZEN_LEGACY_ALLOWLIST, TOPOLOGY_MODULES,
    USED_GOVERNED_LINTS, blank_comments, blank_comments_and_strings, governed_allows,
    legacy_growth, normalize_lint, production_code, production_region, topology_modules_among,
};
use super::fences::file_level_denies;
use super::policy::{PACKET_PRIMITIVES, PACKET_TYPES};
use super::{
    Allowlist, allowlist, crate_roots, denylist, lint_fixture, repo_root, scanned_sources,
    scratch_dir,
};

pub(super) fn the_legacy_section_is_frozen_and_may_only_shrink() {
    let list = allowlist();
    let current: Vec<&str> = list.legacy.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(
        legacy_growth(FROZEN_LEGACY_ALLOWLIST, &current),
        Vec::<&str>::new(),
        "the legacy section grew past the frozen list"
    );
    assert_eq!(
        current.len(),
        FROZEN_LEGACY_ALLOWLIST.len(),
        "PR5 freezes the list at exactly what it ships"
    );

    let grown: Vec<&str> = current.iter().copied().chain(["src/catalog.rs"]).collect();
    assert_eq!(
        legacy_growth(FROZEN_LEGACY_ALLOWLIST, &grown),
        vec!["src/catalog.rs"]
    );
    let shrunk: Vec<&str> = current.iter().copied().skip(1).collect();
    assert!(legacy_growth(FROZEN_LEGACY_ALLOWLIST, &shrunk).is_empty());

    let frozen: BTreeSet<&str> = FROZEN_LEGACY_ALLOWLIST.iter().copied().collect();
    let listed: BTreeSet<&str> = current.iter().copied().collect();
    assert_eq!(frozen, listed);
}

pub(super) fn the_legacy_section_never_contains_a_topology_module() {
    let list = allowlist();
    let current: Vec<&str> = list.legacy.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(
        topology_modules_among(&current),
        Vec::<&str>::new(),
        "a topology module is in the frozen legacy section"
    );

    let probes = [
        "src/topology/registry.rs",
        "src/runner/mod.rs",
        "src/workspace_manager.rs",
        "src/workspace_manager/residue.rs",
        "src/engine/topology.rs",
        "src/engine/topology/create.rs",
    ];
    for probe in probes {
        assert_eq!(
            topology_modules_among(&[probe]),
            vec![probe],
            "`{probe}` is a topology module and the check missed it"
        );
    }
    assert_eq!(
        probes.len(),
        TOPOLOGY_MODULES.len(),
        "one probe per banned shape"
    );

    let sentence_shapes = [
        "src/topology/",
        "src/runner/",
        "src/workspace_manager.rs",
        "src/engine/topology.rs",
    ];
    let submodule = "src/engine/topology/create.rs";
    assert!(
        !submodule.starts_with("src/engine/topology.rs"),
        "the prefix relation this entry exists for no longer holds"
    );
    assert!(
        !sentence_shapes
            .iter()
            .any(|banned| submodule.starts_with(banned) || *banned == submodule),
        "the four shapes the packet sentence names already cover `{submodule}`, \
         so the fifth entry is dead weight and should be removed"
    );

    let before_the_split = [
        "src/topology/",
        "src/runner/",
        "src/workspace_manager.rs",
        "src/engine/topology.rs",
        "src/engine/topology/",
    ];
    let child = "src/workspace_manager/residue.rs";
    assert!(
        !child.starts_with("src/workspace_manager.rs"),
        "the prefix relation this entry exists for no longer holds"
    );
    assert!(
        !before_the_split
            .iter()
            .any(|banned| child.starts_with(banned) || *banned == child),
        "the shapes that predate the `m4-workspace` split already cover \
         `{child}`, so the `src/workspace_manager/` entry is dead weight and \
         should be removed"
    );

    let funnel: BTreeSet<&str> = list.funnel.iter().map(|e| e.path.as_str()).collect();
    for expected in [
        "src/workspace_manager.rs",
        "src/runner/host.rs",
        "src/runner/invocation.rs",
        "src/topology/effects.rs",
    ] {
        assert!(
            funnel.contains(expected),
            "{expected} left the funnel section"
        );
    }
}

pub(super) fn every_allowlist_entry_carries_its_justification_and_names_a_real_file() {
    let list = allowlist();
    let mut absent = Vec::new();
    for entry in &list.funnel {
        assert!(
            !entry.review.trim().is_empty(),
            "{} has no funnel review clause",
            entry.path
        );
        assert!(!entry.packet.trim().is_empty(), "{}", entry.path);
    }
    for entry in &list.legacy {
        assert!(
            entry.legacy_effect.contains("LEGACY-EFFECT"),
            "{} carries no LEGACY-EFFECT justification",
            entry.path
        );
        assert!(
            !entry.shrinks_when.trim().is_empty(),
            "{} does not say when it shrinks",
            entry.path
        );
    }
    for entry in list.funnel.iter().chain(&list.legacy) {
        let exists = repo_root().join(&entry.path).is_file();
        assert_eq!(
            exists, !entry.absent,
            "{} is marked absent={} and exists={exists}",
            entry.path, entry.absent
        );
        if entry.absent {
            absent.push(entry.path.as_str());
            assert!(
                entry.allows.is_empty(),
                "{} is absent and cannot carry an attribute",
                entry.path
            );
        }
    }
    assert_eq!(absent, Vec::<&str>::new(), "the absent set moved");
    assert!(
        repo_root().join("src/runner/container.rs").is_file(),
        "the Container funnel is the entry that used to be absent; if it is gone \
         again, this assertion is the one that says so rather than an empty set \
         reading as agreement"
    );
}

pub(super) fn the_denylist_names_every_primitive_the_packet_enumerates() {
    let denied = denylist();
    let methods: BTreeSet<&str> = denied
        .disallowed_methods
        .iter()
        .map(|e| e.path.as_str())
        .collect();
    let types: BTreeSet<&str> = denied
        .disallowed_types
        .iter()
        .map(|e| e.path.as_str())
        .collect();

    let missing: Vec<&str> = PACKET_PRIMITIVES
        .iter()
        .copied()
        .filter(|path| !methods.contains(path))
        .collect();
    assert!(missing.is_empty(), "disallowed-methods omits {missing:?}");

    let missing: Vec<&str> = PACKET_TYPES
        .iter()
        .copied()
        .filter(|path| !types.contains(path))
        .collect();
    assert!(missing.is_empty(), "disallowed-types omits {missing:?}");

    assert!(!denied.disallowed_methods.is_empty());
    assert!(!denied.disallowed_types.is_empty());
    assert!(
        !denied.disallowed_macros.is_empty(),
        "the macro list is the one that can be vacuous without looking it"
    );

    for entry in denied.all() {
        assert!(
            entry.reason.starts_with("UPSTROKE-EFFECT")
                || entry.reason.starts_with("UPSTROKE-WRAPPER"),
            "{} has no classified reason: {}",
            entry.path,
            entry.reason
        );
    }

    const NAMES_A_CONTAINER_RUNTIME: &[(&str, &str)] = &[
        (
            "src/effects/tests/denylist.rs",
            "this census's own needle table, which is the one place the strings \
             have to be written down",
        ),
        (
            "src/agent/proc/tests.rs",
            "the Process funnel's `#[cfg(test)]` suite, out of line since M6. \
             The reaper-reclaim tests name the runtime the cleanup reaper is \
             armed with -- the same text was inside `src/agent/proc.rs` below \
             its `#[cfg(test)]` cut and so was never in this domain; it is \
             named for the same reason `fake.rs` is, the marker being at the \
             DECLARATION and not in the file",
        ),
        (
            "src/engine/topology/entry.rs",
            "the schema-4 production entry (PR12): it composes the existing \
             `DockerCli`/`ContainerRuntime` and `ContainerRunner`, hands the production \
             runtime to the pre-lock resolution, the startup census, recovery and the \
             container runner, and invokes its read-only image-environment inspection. \
             It creates no process itself: direct process creation stays in \
             `src/runner/container.rs`, the subprocess funnel",
        ),
        (
            "src/runner/container.rs",
            "the Container funnel: `FunnelGroup::Container.module()`, the one \
             production file that creates a container runtime's processes (the \
             schema-4 entry composes and invokes the runtime; direct process creation \
             stays here), and the one `Command::new(` row in \
             `every_production_process_start_is_classified`",
        ),
        (
            "src/runner/container/client.rs",
            "the Container funnel's pure attached-client settlement and outcome-classification \
             child (`#![forbid(clippy::disallowed_methods, clippy::disallowed_types, \
             clippy::disallowed_macros)]`): inherent `impl DockerCli` methods over \
             `deliveries` and `unresolved_questions` and pure outcome readers; creates no \
             process itself (direct `Command::new` and process-funnel calls stay private in \
             `src/runner/container.rs`)",
        ),
        (
            "src/runner/container/exec/tests.rs",
            "the `ContainerRunner`'s `#[cfg(test)]` suite, out of line since W1. \
             The same text was inside `exec.rs` below its `#[cfg(test)]` cut and \
             so was never in this domain; it is named for the same reason \
             `fake.rs` is, the marker being at the DECLARATION and not in the file",
        ),
        (
            "src/runner/container/fake.rs",
            "the funnel's `#[cfg(test)]` substrate — the fake runtime and the \
             Docker gate. Excluded from nothing by `production_region`, because \
             the `#[cfg(test)]` marker is at the DECLARATION and not in the file",
        ),
        (
            "src/runner/container/tests.rs",
            "the funnel's `#[cfg(test)]` suite, for the same reason",
        ),
        (
            "src/runner/container/tests/capabilities.rs",
            "a `#[cfg(test)]` submodule of `src/runner/container/tests.rs`, for the same reason",
        ),
        (
            "src/runner/container/tests/client.rs",
            "a `#[cfg(test)]` submodule of `src/runner/container/tests.rs`, for the same reason",
        ),
        (
            "src/runner/contract/tests/censuses.rs",
            "the runner contract's `#[cfg(test)]` source-census suite, moved out of line from \
             `src/runner/contract.rs`; its process-start census documents `DockerCli` in \
             prose and is excluded for the same reason as `fake.rs` and `container/tests.rs`",
        ),
    ];
    let expected: BTreeSet<&str> = NAMES_A_CONTAINER_RUNTIME
        .iter()
        .map(|(path, _)| *path)
        .collect();
    let mut naming: BTreeSet<String> = BTreeSet::new();
    for (path, source) in scanned_sources() {
        let production = blank_comments(&production_region(&source));
        for needle in ["\"docker", "\"podman", "docker::", "bollard", "DockerCli"] {
            if production.contains(needle) {
                naming.insert(path.clone());
            }
        }
    }
    assert_eq!(
        naming,
        expected.iter().map(|p| (*p).to_owned()).collect(),
        "the set of files naming a container runtime moved. A new one is either \
         a helper the denylist does not name, or a row this table needs"
    );

    for helper in [
        "upstroke::runner::container::runtime::ContainerRuntime::create",
        "upstroke::runner::container::runtime::ContainerRuntime::start",
        "upstroke::runner::container::runtime::ContainerRuntime::stop",
        "upstroke::runner::container::runtime::ContainerRuntime::remove",
        "upstroke::runner::container::GitView::materialize",
        "upstroke::runner::container::GitView::discard",
    ] {
        assert!(
            methods.contains(helper),
            "`{helper}` is a docker invocation helper and disallowed-methods does \
             not name it"
        );
    }
}

pub(super) fn every_platform_conditional_denial_names_something_real() {
    let denied = denylist();
    let sources: String = scanned_sources()
        .into_iter()
        .filter(|(path, _)| {
            path != "src/effects/tests.rs" && !path.starts_with("src/effects/tests/")
        })
        .map(|(_, source)| source)
        .collect();
    assert!(
        !sources.contains("UnixDatagram"),
        "`UnixDatagram` now appears in non-effects sources (or the `src/effects/tests/` \
         exclusion was dropped); remove the `std::os::unix::net::UnixDatagram` full-path \
         exemption below once non-effects code names `UnixDatagram`"
    );
    assert!(
        !sources.contains("every_denied_path_this_host_can_resolve_does_resolve"),
        "`src/effects/tests.rs` leaked into the evidence haystack; keep the effects test \
         suite excluded so test literals cannot fabricate evidence for a denied path"
    );
    let mut checked = 0;
    for entry in denied.all() {
        let conditional = entry.path.starts_with("windows_sys::")
            || entry.path.starts_with("libc::")
            || entry.path.starts_with("std::os::");
        if !conditional {
            continue;
        }
        let item = entry.path.rsplit("::").next().expect("a path has an item");
        // Denied functions this tree never calls. The ones before the named-pipe
        // calls are primitives the packet's sentence requires regardless. The
        // named-pipe calls are denied so that no module starts to make them:
        // `CreateNamedPipeA`, `WaitNamedPipeA` and `CallNamedPipeA` take their
        // name in the ANSI code page, another encoding than the UTF-16 the
        // transport names its pipe in; `DisconnectNamedPipe` throws away the
        // bytes the peer has not read yet; and `CallNamedPipeW`,
        // `TransactNamedPipe` and `ImpersonateNamedPipeClient` are not part of
        // this transport.
        const PACKET_ONLY: &[&str] = &[
            "setsid",
            "execv",
            "execve",
            "execvp",
            "execl",
            "execle",
            "execlp",
            "soft_link",
            "symlink_file",
            "symlink_dir",
            "OpenProcess",
            "TerminateProcess",
            "ResumeThread",
            "OpenJobObjectW",
            "TerminateJobObject",
            "UnlockFileEx",
            "CreateNamedPipeA",
            "WaitNamedPipeA",
            "CallNamedPipeA",
            "DisconnectNamedPipe",
            "CallNamedPipeW",
            "TransactNamedPipe",
            "ImpersonateNamedPipeClient",
        ];
        checked += 1;
        assert!(
            sources.contains(item)
                || PACKET_ONLY.contains(&item)
                || entry.path == "std::os::unix::net::UnixDatagram",
            "`{}` names `{item}`, which appears nowhere in this tree and is not one \
             of the primitives the packet's sentence requires regardless",
            entry.path
        );
    }
    assert!(
        checked >= 45,
        "only {checked} platform-conditional denials were checked"
    );

    let suppressed: BTreeSet<&str> = denied
        .all()
        .filter(|entry| entry.allow_invalid)
        .map(|entry| entry.path.as_str())
        .collect();
    assert_eq!(
        suppressed,
        BTreeSet::from([
            "libc::pipe2",
            "std::os::unix::fs::symlink",
            "std::os::unix::net::UnixDatagram",
            "std::os::unix::net::UnixListener",
            "std::os::unix::net::UnixStream",
            "std::os::windows::fs::symlink_dir",
            "std::os::windows::fs::symlink_file",
        ]),
        "an entry bought silence about whether it resolves"
    );
}

pub(super) fn every_declared_effect_denial_refuses_for_the_reason_it_declares() {
    let tree = scratch_dir("denial");
    let scratch = tree.path();

    let (ok, diagnostics) = lint_fixture(scratch, "control", DENIAL_CONTROL);
    assert!(
        ok && diagnostics.is_empty(),
        "the positive control did not compile clean, so no refusal below is \
         evidence of anything:\n{diagnostics:#?}"
    );

    let mut shapes = BTreeSet::new();
    let mut lints = BTreeSet::new();
    for fixture in DENIAL_FIXTURES {
        let tag = fixture.shape.replace([' ', '-'], "_");
        let (_, diagnostics) = lint_fixture(scratch, &tag, fixture.source);
        let emitted: BTreeSet<&str> = diagnostics.iter().map(|(lint, _)| lint.as_str()).collect();
        assert_eq!(
            emitted,
            BTreeSet::from([fixture.lint]),
            "the `{}` fixture emitted {emitted:?}, not exactly {{{}}}",
            fixture.shape,
            fixture.lint
        );
        let named = diagnostics
            .iter()
            .any(|(_, message)| message.contains(fixture.resolves_to));
        assert!(
            named,
            "the `{}` fixture was denied, but clippy's message never names `{}` -- \
             so this proves a refusal, not that the alias resolved: {diagnostics:#?}",
            fixture.shape, fixture.resolves_to
        );
        shapes.insert(fixture.shape);
        lints.insert(fixture.lint);
    }

    assert_eq!(shapes.len(), 7, "{shapes:?}");
    assert_eq!(lints.len(), 3, "{lints:?}");
    for required in [
        "renamed-import",
        "re-export",
        "function-value",
        "legacy-wrapper call",
    ] {
        assert!(
            shapes.contains(required),
            "proof_tests[4] names `{required}`"
        );
    }
}

struct SocketRefusal {
    tag: &'static str,
    source: &'static str,
    denied_type: &'static str,
}

const SOCKET_FIXTURE_HEADER: &str =
    "#![forbid(clippy::disallowed_methods, clippy::disallowed_types)]\n";

const STD_NET_SOCKET_REFUSALS: &[SocketRefusal] = &[
    SocketRefusal {
        tag: "tcp_listener_bind",
        source: "pub fn go() { let _ = std::net::TcpListener::bind(\"127.0.0.1:0\"); }\n",
        denied_type: "std::net::TcpListener",
    },
    SocketRefusal {
        tag: "tcp_stream_connect",
        source: "pub fn go() { let _ = std::net::TcpStream::connect(\"127.0.0.1:1\"); }\n",
        denied_type: "std::net::TcpStream",
    },
    SocketRefusal {
        tag: "tcp_stream_connect_timeout",
        source: "pub fn go(addr: std::net::SocketAddr) {\n\
                 \x20   let _ = std::net::TcpStream::connect_timeout(\n\
                 \x20       &addr,\n\
                 \x20       std::time::Duration::from_secs(1),\n\
                 \x20   );\n\
                 }\n",
        denied_type: "std::net::TcpStream",
    },
    SocketRefusal {
        tag: "udp_socket_bind",
        source: "pub fn go() { let _ = std::net::UdpSocket::bind(\"127.0.0.1:0\"); }\n",
        denied_type: "std::net::UdpSocket",
    },
    SocketRefusal {
        tag: "tcp_listener_type",
        source: "pub fn go(_: Option<std::net::TcpListener>) {}\n",
        denied_type: "std::net::TcpListener",
    },
    SocketRefusal {
        tag: "tcp_stream_type",
        source: "pub fn go(_: Option<std::net::TcpStream>) {}\n",
        denied_type: "std::net::TcpStream",
    },
    SocketRefusal {
        tag: "udp_socket_type",
        source: "pub fn go(_: Option<std::net::UdpSocket>) {}\n",
        denied_type: "std::net::UdpSocket",
    },
];

#[cfg(unix)]
const UNIX_SOCKET_REFUSALS: &[SocketRefusal] = &[
    SocketRefusal {
        tag: "unix_listener_bind",
        source: "pub fn go() {\n\
                 \x20   let _ = std::os::unix::net::UnixListener::bind(\"upstroke.sock\");\n\
                 }\n",
        denied_type: "std::os::unix::net::UnixListener",
    },
    SocketRefusal {
        tag: "unix_listener_bind_addr",
        source: "pub fn go(addr: &std::os::unix::net::SocketAddr) {\n\
                 \x20   let _ = std::os::unix::net::UnixListener::bind_addr(addr);\n\
                 }\n",
        denied_type: "std::os::unix::net::UnixListener",
    },
    SocketRefusal {
        tag: "unix_stream_connect",
        source: "pub fn go() {\n\
                 \x20   let _ = std::os::unix::net::UnixStream::connect(\"upstroke.sock\");\n\
                 }\n",
        denied_type: "std::os::unix::net::UnixStream",
    },
    SocketRefusal {
        tag: "unix_stream_connect_addr",
        source: "pub fn go(addr: &std::os::unix::net::SocketAddr) {\n\
                 \x20   let _ = std::os::unix::net::UnixStream::connect_addr(addr);\n\
                 }\n",
        denied_type: "std::os::unix::net::UnixStream",
    },
    SocketRefusal {
        tag: "unix_stream_pair",
        source: "pub fn go() { let _ = std::os::unix::net::UnixStream::pair(); }\n",
        denied_type: "std::os::unix::net::UnixStream",
    },
    SocketRefusal {
        tag: "unix_datagram_bind",
        source: "pub fn go() {\n\
                 \x20   let _ = std::os::unix::net::UnixDatagram::bind(\"upstroke.sock\");\n\
                 }\n",
        denied_type: "std::os::unix::net::UnixDatagram",
    },
    SocketRefusal {
        tag: "unix_datagram_bind_addr",
        source: "pub fn go(addr: &std::os::unix::net::SocketAddr) {\n\
                 \x20   let _ = std::os::unix::net::UnixDatagram::bind_addr(addr);\n\
                 }\n",
        denied_type: "std::os::unix::net::UnixDatagram",
    },
    SocketRefusal {
        tag: "unix_datagram_unbound",
        source: "pub fn go() { let _ = std::os::unix::net::UnixDatagram::unbound(); }\n",
        denied_type: "std::os::unix::net::UnixDatagram",
    },
    SocketRefusal {
        tag: "unix_datagram_pair",
        source: "pub fn go() { let _ = std::os::unix::net::UnixDatagram::pair(); }\n",
        denied_type: "std::os::unix::net::UnixDatagram",
    },
    SocketRefusal {
        tag: "unix_listener_type",
        source: "pub fn go(_: Option<std::os::unix::net::UnixListener>) {}\n",
        denied_type: "std::os::unix::net::UnixListener",
    },
    SocketRefusal {
        tag: "unix_stream_type",
        source: "pub fn go(_: Option<std::os::unix::net::UnixStream>) {}\n",
        denied_type: "std::os::unix::net::UnixStream",
    },
    SocketRefusal {
        tag: "unix_datagram_type",
        source: "pub fn go(_: Option<std::os::unix::net::UnixDatagram>) {}\n",
        denied_type: "std::os::unix::net::UnixDatagram",
    },
];

#[cfg(windows)]
struct Win32Refusal {
    tag: &'static str,
    denied_path: &'static str,
}

#[cfg(windows)]
const WIN32_FIXTURE_HEADER: &str =
    "#![forbid(clippy::disallowed_methods, clippy::disallowed_types)]\n";

#[cfg(windows)]
const WIN32_PIPE_REFUSALS: &[Win32Refusal] = &[
    Win32Refusal {
        tag: "create_named_pipe_w",
        denied_path: "windows_sys::Win32::System::Pipes::CreateNamedPipeW",
    },
    Win32Refusal {
        tag: "create_named_pipe_a",
        denied_path: "windows_sys::Win32::System::Pipes::CreateNamedPipeA",
    },
    Win32Refusal {
        tag: "connect_named_pipe",
        denied_path: "windows_sys::Win32::System::Pipes::ConnectNamedPipe",
    },
    Win32Refusal {
        tag: "disconnect_named_pipe",
        denied_path: "windows_sys::Win32::System::Pipes::DisconnectNamedPipe",
    },
    Win32Refusal {
        tag: "wait_named_pipe_w",
        denied_path: "windows_sys::Win32::System::Pipes::WaitNamedPipeW",
    },
    Win32Refusal {
        tag: "wait_named_pipe_a",
        denied_path: "windows_sys::Win32::System::Pipes::WaitNamedPipeA",
    },
    Win32Refusal {
        tag: "call_named_pipe_w",
        denied_path: "windows_sys::Win32::System::Pipes::CallNamedPipeW",
    },
    Win32Refusal {
        tag: "call_named_pipe_a",
        denied_path: "windows_sys::Win32::System::Pipes::CallNamedPipeA",
    },
    Win32Refusal {
        tag: "transact_named_pipe",
        denied_path: "windows_sys::Win32::System::Pipes::TransactNamedPipe",
    },
    Win32Refusal {
        tag: "impersonate_named_pipe_client",
        denied_path: "windows_sys::Win32::System::Pipes::ImpersonateNamedPipeClient",
    },
    Win32Refusal {
        tag: "set_console_ctrl_handler",
        denied_path: "windows_sys::Win32::System::Console::SetConsoleCtrlHandler",
    },
    Win32Refusal {
        tag: "create_directory_w",
        denied_path: "windows_sys::Win32::Storage::FileSystem::CreateDirectoryW",
    },
];

pub(super) fn socket_denials_refuse_types_and_constructors() {
    let tree = scratch_dir("socket_denials");
    let scratch = tree.path();

    let control = format!(
        "{SOCKET_FIXTURE_HEADER}\
         use std::net::{{IpAddr, Shutdown, SocketAddr}};\n\
         pub fn go(_: (SocketAddr, IpAddr)) -> Shutdown {{\n\
         \x20   Shutdown::Write\n\
         }}\n"
    );
    let (ok, diagnostics) = lint_fixture(scratch, "control", &control);
    assert!(
        ok && diagnostics.is_empty(),
        "the permitted socket-value control did not compile clean, so no refusal below is \
         evidence of anything:\n{diagnostics:#?}"
    );

    let check = |cases: &[SocketRefusal]| {
        for case in cases {
            let source = format!("{SOCKET_FIXTURE_HEADER}{}", case.source);
            let (ok, diagnostics) = lint_fixture(scratch, case.tag, &source);
            assert!(
                !ok,
                "the `{}` fixture compiled instead of failing under forbid: {diagnostics:#?}",
                case.tag
            );
            let emitted: BTreeSet<&str> =
                diagnostics.iter().map(|(lint, _)| lint.as_str()).collect();
            assert_eq!(
                emitted,
                BTreeSet::from(["clippy::disallowed_types"]),
                "the `{}` fixture emitted {emitted:?}, not exactly \
                 {{\"clippy::disallowed_types\"}}: {diagnostics:#?}",
                case.tag
            );
            let expected = format!("`{}`", case.denied_type);
            assert!(
                diagnostics
                    .iter()
                    .any(|(_, message)| message.contains(&expected)),
                "the `{}` fixture was denied, but no diagnostic message named {expected}: \
                 {diagnostics:#?}",
                case.tag
            );
        }
    };

    assert_eq!(STD_NET_SOCKET_REFUSALS.len(), 7);
    check(STD_NET_SOCKET_REFUSALS);

    #[cfg(unix)]
    {
        assert_eq!(UNIX_SOCKET_REFUSALS.len(), 12);
        check(UNIX_SOCKET_REFUSALS);
    }

    #[cfg(windows)]
    win32_pipe_denials_refuse_their_paths(scratch);
}

struct AmbientRefusal {
    tag: &'static str,
    source: &'static str,
    denied_path: &'static str,
}

const AMBIENT_FIXTURE_HEADER: &str = "#![forbid(clippy::disallowed_methods)]\n";

const AMBIENT_AUTHORITY_REFUSALS: &[AmbientRefusal] = &[
    AmbientRefusal {
        tag: "system_time_now",
        source: "pub fn go() { let _ = std::time::SystemTime::now(); }\n",
        denied_path: "std::time::SystemTime::now",
    },
    AmbientRefusal {
        tag: "instant_now",
        source: "pub fn go() { let _ = std::time::Instant::now(); }\n",
        denied_path: "std::time::Instant::now",
    },
    AmbientRefusal {
        tag: "env_var",
        source: "pub fn go() { let _ = std::env::var(\"PATH\"); }\n",
        denied_path: "std::env::var",
    },
    AmbientRefusal {
        tag: "env_var_os",
        source: "pub fn go() { let _ = std::env::var_os(\"PATH\"); }\n",
        denied_path: "std::env::var_os",
    },
    AmbientRefusal {
        tag: "env_vars",
        source: "pub fn go() { let _ = std::env::vars(); }\n",
        denied_path: "std::env::vars",
    },
    AmbientRefusal {
        tag: "env_vars_os",
        source: "pub fn go() { let _ = std::env::vars_os(); }\n",
        denied_path: "std::env::vars_os",
    },
    AmbientRefusal {
        tag: "random_state_new",
        source: "pub fn go() { let _ = std::hash::RandomState::new(); }\n",
        denied_path: "std::hash::RandomState::new",
    },
];

pub(super) fn ambient_authority_denials_refuse_clock_env_and_randomness() {
    let tree = scratch_dir("ambient_denials");
    let scratch = tree.path();

    let control = format!(
        "{AMBIENT_FIXTURE_HEADER}\
         pub fn go(d: std::time::Duration) -> u64 {{ d.as_secs() }}\n"
    );
    let (ok, diagnostics) = lint_fixture(scratch, "control", &control);
    assert!(
        ok && diagnostics.is_empty(),
        "the permitted Duration control did not compile clean, so no refusal below is \
         evidence of anything:\n{diagnostics:#?}"
    );

    assert_eq!(AMBIENT_AUTHORITY_REFUSALS.len(), 7);
    for case in AMBIENT_AUTHORITY_REFUSALS {
        let source = format!("{AMBIENT_FIXTURE_HEADER}{}", case.source);
        let (ok, diagnostics) = lint_fixture(scratch, case.tag, &source);
        assert!(
            !ok,
            "the `{}` fixture compiled instead of failing under forbid: {diagnostics:#?}",
            case.tag
        );
        let emitted: BTreeSet<&str> = diagnostics.iter().map(|(lint, _)| lint.as_str()).collect();
        assert_eq!(
            emitted,
            BTreeSet::from(["clippy::disallowed_methods"]),
            "the `{}` fixture emitted {emitted:?}, not exactly \
             {{\"clippy::disallowed_methods\"}}: {diagnostics:#?}",
            case.tag
        );
        let expected = format!("`{}`", case.denied_path);
        assert!(
            diagnostics
                .iter()
                .any(|(_, message)| message.contains(&expected)),
            "the `{}` fixture was denied, but no diagnostic message named {expected}: \
             {diagnostics:#?}",
            case.tag
        );
    }

    // Narrow production ambient-env helpers in `src/util.rs` are reachable only
    // from their single declared boundary callers, never as general env backdoors.
    // Use `production_code` (not `production_region`) so production code located
    // after a `#[cfg(test)]` import is scanned, and count exact identifier sites
    // so repeated calls inside an approved file cannot slip past.
    let sources = scanned_sources();
    for (helper, allowed_caller) in [
        ("host_process_environment", "src/runner/host/environment.rs"),
        (
            "claude_oauth_token_env",
            "src/engine/topology/preflight/sign_in.rs",
        ),
    ] {
        let expected = BTreeMap::from([
            ("src/util.rs".to_owned(), 1_usize),
            (allowed_caller.to_owned(), 1_usize),
        ]);
        let counts = ambient_helper_ident_counts(&sources, helper);
        assert_eq!(
            counts, expected,
            "production call-site counts of `{helper}` drifted outside `{allowed_caller}`"
        );
    }

    // Negative controls (standards/12):
    // 1. A call injected into `src/engine/options.rs` AFTER its line-11 `#[cfg(test)]`
    //    import must be caught by `ambient_helper_ident_counts`.
    let mut after_test_import = sources.clone();
    let options_entry = after_test_import
        .iter_mut()
        .find(|(path, _)| path == "src/engine/options.rs")
        .expect("src/engine/options.rs present in scanned_sources");
    assert!(
        options_entry.1.contains("#[cfg(test)]"),
        "fixture precondition: src/engine/options.rs has an early #[cfg(test)] import"
    );
    options_entry.1 = options_entry.1.replacen(
        "        Self {",
        "        let _leak = crate::util::host_process_environment();\n        Self {",
        1,
    );
    let leaked = ambient_helper_ident_counts(&after_test_import, "host_process_environment");
    assert_eq!(
        leaked.get("src/engine/options.rs"),
        Some(&1),
        "census must catch a production caller placed after a #[cfg(test)] import: {leaked:?}"
    );

    // 2. A second call injected into the already-approved boundary file must raise its count.
    let mut duplicate_caller = sources.clone();
    let env_entry = duplicate_caller
        .iter_mut()
        .find(|(path, _)| path == "src/runner/host/environment.rs")
        .expect("src/runner/host/environment.rs present in scanned_sources");
    env_entry.1 = env_entry.1.replacen(
        "crate::util::host_process_environment()",
        "{ let _ = crate::util::host_process_environment(); crate::util::host_process_environment() }",
        1,
    );
    let doubled = ambient_helper_ident_counts(&duplicate_caller, "host_process_environment");
    assert_eq!(
        doubled.get("src/runner/host/environment.rs"),
        Some(&2),
        "census must catch a second call inside an approved file: {doubled:?}"
    );

    // 3. `src/ulid.rs` carries two statement-scoped `#[expect(clippy::disallowed_methods)]`
    //    attributes; verify the exact two disallowed ambient calls in production code so
    //    no extra call can hide under either expectation attribute.
    let ulid_source = sources
        .iter()
        .find(|(path, _)| path == "src/ulid.rs")
        .map(|(_, src)| src.as_str())
        .expect("src/ulid.rs present in scanned_sources");
    assert_eq!(
        ulid_disallowed_call_sites(ulid_source),
        vec!["SystemTime::now", "RandomState::new"],
        "src/ulid.rs must contain exactly one SystemTime::now and one RandomState::new call in production code"
    );
    let mutated_ulid = ulid_source.replacen(
        "SystemTime::now()",
        "SystemTime::now().max(SystemTime::now())",
        1,
    );
    assert_eq!(
        ulid_disallowed_call_sites(&mutated_ulid),
        vec!["SystemTime::now", "SystemTime::now", "RandomState::new"],
        "mutation control: a third denied call inside the annotated expression must be detected"
    );
    let mutated_ulid_env =
        format!("{ulid_source}\nfn sneak() {{ let _ = std::env::var(\"X\"); }}\n");
    assert_eq!(
        ulid_disallowed_call_sites(&mutated_ulid_env),
        vec!["SystemTime::now", "RandomState::new", "env::var"],
        "mutation control: an injected env::var call in src/ulid.rs must be detected"
    );
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn count_ident(code: &str, needle: &str) -> usize {
    let bytes = code.as_bytes();
    let n = needle.len();
    let mut count = 0;
    let mut start = 0;
    while let Some(pos) = code[start..].find(needle) {
        let abs = start + pos;
        let before_ok = abs == 0 || !is_ident_byte(bytes[abs - 1]);
        let after_ok = abs + n == bytes.len() || !is_ident_byte(bytes[abs + n]);
        if before_ok && after_ok {
            count += 1;
        }
        start = abs + n;
    }
    count
}

fn ambient_helper_ident_counts(
    sources: &[(String, String)],
    helper: &str,
) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for (path, source) in sources {
        if path == "src/effects/tests/denylist.rs" {
            continue;
        }
        let prod = blank_comments_and_strings(&production_code(source));
        let n = count_ident(&prod, helper);
        if n > 0 {
            counts.insert(path.clone(), n);
        }
    }
    counts
}

fn ulid_disallowed_call_sites(source: &str) -> Vec<&'static str> {
    const NEEDLES: &[&str] = &[
        "SystemTime::now",
        "Instant::now",
        "RandomState::new",
        "env::var_os",
        "env::vars_os",
        "env::vars",
        "env::var",
    ];
    let prod = blank_comments_and_strings(&production_code(source));
    let bytes = prod.as_bytes();
    let mut hits: Vec<(usize, &'static str)> = Vec::new();
    for &needle in NEEDLES {
        let n = needle.len();
        let mut start = 0;
        while let Some(pos) = prod[start..].find(needle) {
            let abs = start + pos;
            let before_ok = abs == 0 || !is_ident_byte(bytes[abs - 1]);
            let after_ok = abs + n == bytes.len() || !is_ident_byte(bytes[abs + n]);
            if before_ok && after_ok {
                hits.push((abs, needle));
            }
            start = abs + n;
        }
    }
    hits.sort_by_key(|(pos, _)| *pos);
    hits.into_iter().map(|(_, needle)| needle).collect()
}

/// The named-pipe transport's raw Win32 calls, each refused by its path. Run
/// from `socket_denials_refuse_types_and_constructors`, whose `#[test]` is in
/// `src/effects/tests.rs`.
#[cfg(windows)]
fn win32_pipe_denials_refuse_their_paths(scratch: &Path) {
    let control = format!(
        "{WIN32_FIXTURE_HEADER}\
         use windows_sys::Win32::System::Pipes::{{CreatePipe, PIPE_TYPE_BYTE}};\n\
         pub fn go() -> u32 {{\n\
         \x20   let _ = CreatePipe;\n\
         \x20   PIPE_TYPE_BYTE\n\
         }}\n"
    );
    let (ok, diagnostics) = lint_fixture(scratch, "win32_pipe_control", &control);
    assert!(
        ok && diagnostics.is_empty(),
        "the `CreatePipe` and `PIPE_TYPE_BYTE` control did not compile clean, so one of them is \
         denied or no refusal below is evidence of anything:\n{diagnostics:#?}"
    );

    assert_eq!(WIN32_PIPE_REFUSALS.len(), 12);
    for case in WIN32_PIPE_REFUSALS {
        let source = format!(
            "{WIN32_FIXTURE_HEADER}\
             pub fn go() {{\n\
             \x20   let _ = {};\n\
             }}\n",
            case.denied_path
        );
        let (ok, diagnostics) = lint_fixture(scratch, case.tag, &source);
        assert!(
            !ok,
            "the `{}` fixture compiled instead of failing under forbid: {diagnostics:#?}",
            case.tag
        );
        let emitted: BTreeSet<&str> = diagnostics.iter().map(|(lint, _)| lint.as_str()).collect();
        assert_eq!(
            emitted,
            BTreeSet::from(["clippy::disallowed_methods"]),
            "the `{}` fixture emitted {emitted:?}, not exactly \
             {{\"clippy::disallowed_methods\"}}: {diagnostics:#?}",
            case.tag
        );
        let expected = format!("`{}`", case.denied_path);
        assert!(
            diagnostics
                .iter()
                .any(|(_, message)| message.contains(&expected)),
            "the `{}` fixture was denied, but no diagnostic message named {expected}: \
             {diagnostics:#?}",
            case.tag
        );
    }
}

pub(super) const ENGINE_FACADE: &str = "src/engine/mod.rs";

pub(super) const FACADE_ALLOW_OF_306: &str = "#![allow(clippy::disallowed_methods)]\n";

pub(super) struct EngineModule {
    pub(super) path: String,
    pub(super) parent: String,
    pub(super) test_only: bool,
    pub(super) inherited: BTreeSet<String>,
    pub(super) own: BTreeSet<String>,
    pub(super) denied: BTreeSet<String>,
    pub(super) source: String,
    pub(super) inline: Vec<crate::effects::census_domain::ScannedInlineModule>,
}

impl EngineModule {
    pub(super) fn in_effect(&self) -> BTreeSet<String> {
        self.inherited
            .difference(&self.denied)
            .cloned()
            .chain(self.own.iter().cloned())
            .collect()
    }
}

pub(super) fn governed_lints_in_use() -> BTreeSet<String> {
    USED_GOVERNED_LINTS
        .iter()
        .filter_map(|lint| normalize_lint(lint))
        .map(str::to_owned)
        .collect()
}

pub(super) fn recorded_allows(list: &Allowlist) -> BTreeMap<&str, BTreeSet<String>> {
    list.funnel
        .iter()
        .chain(list.legacy.iter())
        .map(|entry| {
            let allows = entry
                .allows
                .iter()
                .filter_map(|lint| normalize_lint(lint))
                .map(str::to_owned)
                .collect();
            (entry.path.as_str(), allows)
        })
        .collect()
}

pub(super) fn engine_module_tree() -> Vec<EngineModule> {
    use crate::effects::census_domain::{candidates_for, scan_modules, sole_present};

    let root = repo_root();
    let roots = crate_roots();
    let mut pending: Vec<(String, String, bool, BTreeSet<String>)> = vec![(
        ENGINE_FACADE.to_owned(),
        String::new(),
        false,
        BTreeSet::new(),
    )];
    let mut walked: Vec<EngineModule> = Vec::new();
    while let Some((path, parent, test_only, inherited)) = pending.pop() {
        assert!(
            walked.iter().all(|module| module.path != path),
            "{path} is declared twice under {ENGINE_FACADE}"
        );
        let source = fs::read_to_string(root.join(&path)).expect("a module the walk resolved");
        let own: BTreeSet<String> = governed_allows(&source)
            .iter()
            .filter(|allow| allow.inner && allow.module_level)
            .flat_map(|allow| allow.lints.iter().cloned())
            .collect();
        let denied: BTreeSet<String> = USED_GOVERNED_LINTS
            .iter()
            .filter(|lint| file_level_denies(&source, lint))
            .filter_map(|lint| normalize_lint(lint))
            .map(str::to_owned)
            .collect();
        let scanned = scan_modules(&source).unwrap_or_else(|refusal| panic!("{path}: {refusal}"));
        let module = EngineModule {
            path: path.clone(),
            parent,
            test_only,
            inherited,
            own,
            denied,
            source,
            inline: scanned.inline,
        };
        let in_effect = module.in_effect();
        let declared_in = root.join(&path);
        for declaration in scanned.declared {
            let candidates = candidates_for(
                roots,
                &declared_in,
                &declaration.inline_path,
                &declaration.name,
            )
            .unwrap_or_else(|refusal| panic!("{path}: {refusal}"));
            let file = sole_present(&candidates, &|candidate: &Path| candidate.is_file())
                .unwrap_or_else(|present| {
                    panic!(
                        "`mod {};` in {path} resolves to {present} files among {candidates:?}; the \
                         tree has to be readable for this guard to walk it",
                        declaration.name
                    )
                });
            let child = file
                .strip_prefix(&root)
                .expect("under the manifest")
                .to_string_lossy()
                .replace('\\', "/");
            pending.push((
                child,
                path.clone(),
                test_only || declaration.test_only,
                in_effect.clone(),
            ));
        }
        walked.push(module);
    }
    walked
}

pub(super) fn items_beyond_declarations(source: &str) -> Vec<(usize, String)> {
    use crate::effects::lint_levels::leading_inner_attributes;

    let blanked = blank_comments_and_strings(source);
    let is_ident = |word: &str| {
        !word.is_empty()
            && word
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    };
    let mut beyond = Vec::new();
    let mut at = leading_inner_attributes(source).len();
    while let Some(rest) = blanked.get(at..) {
        let from = at + (rest.len() - rest.trim_start().len());
        let Some(text) = blanked.get(from..).filter(|text| !text.is_empty()) else {
            break;
        };
        let length = text.find(';').map_or(text.len(), |semicolon| semicolon + 1);
        let item = text.get(..length).unwrap_or(text);
        let written = item.trim_end_matches(';').trim();
        let written = written
            .strip_prefix("#[cfg(test)]")
            .map_or(written, str::trim_start);
        let words: Vec<&str> = written.split_whitespace().collect();
        let declares_a_module = match words.as_slice() {
            ["mod", name] => is_ident(name),
            [visibility, "mod", name] => {
                visibility.starts_with("pub") && !visibility.contains('!') && is_ident(name)
            }
            _ => false,
        };
        let re_exports = match words.as_slice() {
            ["use", ..] => true,
            [visibility, "use", ..] => visibility.starts_with("pub"),
            _ => false,
        } && written.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || byte.is_ascii_whitespace()
                || matches!(byte, b'_' | b':' | b'{' | b'}' | b',' | b'*' | b'(' | b')')
        });
        if !(declares_a_module || re_exports) {
            let line = blanked
                .get(..from)
                .map_or(0, |before| before.matches('\n').count())
                + 1;
            let shown: String = written.split_whitespace().collect::<Vec<_>>().join(" ");
            beyond.push((line, shown.chars().take(96).collect()));
        }
        at = from + length;
    }
    beyond
}

pub(super) fn includes_a_file(source: &str) -> bool {
    let blanked = blank_comments_and_strings(source);
    let bytes = blanked.as_bytes();
    blanked.match_indices("include").any(|(at, word)| {
        let glued = at
            .checked_sub(1)
            .and_then(|before| bytes.get(before))
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_');
        let after = blanked
            .get(at + word.len()..)
            .unwrap_or_default()
            .trim_start();
        !glued && after.starts_with('!')
    })
}

pub(super) fn no_scanned_source_includes_a_file_no_scan_reads() {
    let mut scanned = 0;
    for (path, source) in scanned_sources() {
        scanned += 1;
        assert!(
            !includes_a_file(&source),
            "{path} uses `include!`. What it includes is Rust that no scan here reads -- not the \
             placement scan, not the module walk, not the classification census, each of which \
             reads `.rs` sources -- so an allow, a module or a function arrives unread; the \
             review of 409a6138 brought an allowed inline module into the engine facade that way \
             (`PR309-FACADE-EXPANSION-ESCAPE`)"
        );
    }
    assert!(scanned > 150, "only {scanned} sources were scanned");
    for (text, includes) in [
        ("include!(\"x.inc\");\n", true),
        ("include ! { \"x.inc\" }\n", true),
        ("const TEXT: &str = include_str!(\"x.txt\");\n", false),
        ("const BYTES: &[u8] = include_bytes!(\"x.bin\");\n", false),
        (
            "// include!(\"prose.inc\");\nconst S: &str = \"include!(quoted)\";\n",
            false,
        ),
        ("fn preinclude() {}\n", false),
    ] {
        assert_eq!(includes_a_file(text), includes, "{text:?}");
    }
}

pub(super) fn inline_module_openers(source: &str) -> usize {
    let blanked = blank_comments_and_strings(source);
    let bytes = blanked.as_bytes();
    let word = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_';
    let mut found = 0;
    for (at, _) in blanked.match_indices("mod") {
        let glued = at
            .checked_sub(1)
            .and_then(|before| bytes.get(before))
            .is_some_and(|byte| word(byte) || *byte == b'#');
        if glued {
            continue;
        }
        let mut cursor = at + "mod".len();
        let spaced = bytes.get(cursor).is_some_and(u8::is_ascii_whitespace);
        while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        let name_from = cursor;
        while bytes.get(cursor).is_some_and(word) {
            cursor += 1;
        }
        if !spaced || cursor == name_from {
            continue;
        }
        while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        if bytes.get(cursor) == Some(&b'{') {
            found += 1;
        }
    }
    found
}

pub(super) const DECLARATION_ONLY_MODULES: &[&str] = &[
    ENGINE_FACADE,
    "src/lib.rs",
    "src/agent/mod.rs",
    "src/runner/mod.rs",
];

pub(super) fn a_declaring_module_holds_declarations_and_re_exports_and_nothing_else() {
    for path in DECLARATION_ONLY_MODULES {
        let source = fs::read_to_string(repo_root().join(path)).expect(path);
        assert_eq!(items_beyond_declarations(&source), Vec::new(), "{path}");
        assert!(
            source.matches("mod ").count() >= 4,
            "{path} no longer declares modules, so the empty answer above says nothing"
        );
        let with_a_body = format!("{source}\nfn rf_probe_body() {{}}\n");
        assert_eq!(
            items_beyond_declarations(&with_a_body).len(),
            1,
            "{path}: a function appended to a declaring module is refused"
        );
    }
    let facade = fs::read_to_string(repo_root().join(ENGINE_FACADE)).expect(ENGINE_FACADE);
    assert!(
        facade.contains("pub use "),
        "the facade no longer re-exports, so the table below exercises nothing"
    );

    let holds = |addition: &str| -> Vec<String> {
        items_beyond_declarations(&format!("{facade}\n{addition}\n"))
            .into_iter()
            .map(|(_, item)| item)
            .collect()
    };
    for (addition, refused) in [
        ("mod plain;", 0),
        ("pub(crate) mod visible;", 0),
        ("#[cfg(test)]\nmod more_tests;", 0),
        (
            "pub use report::{one, two};\nuse crate::error::UpstrokeError;",
            0,
        ),
        ("mod inline_child {}", 1),
        ("mod inline_child { pub(super) fn f() -> u8 { 1 } }", 1),
        ("fn private() {}", 1),
        ("const LIMIT: usize = 3;", 1),
        ("include!(\"rf_review_include.inc\");", 1),
        (
            "#[allow(clippy::disallowed_methods)]\nmod assembly_again;",
            1,
        ),
        ("#[path = \"elsewhere.rs\"]\nmod elsewhere;", 1),
        (
            "macro_rules! rf_generate { ($kind:ident, $level:ident) => { \
             #[$level(clippy::disallowed_methods)] $kind rf_generated {} }; }\n\
             rf_generate!(mod, allow);",
            2,
        ),
    ] {
        assert_eq!(
            holds(addition).len(),
            refused,
            "{addition:?}: {:#?}",
            holds(addition)
        );
    }
    for separator in super::super::RUSTC_WHITESPACE {
        let declaration = format!("pub(crate) mod{separator}rf4_facade_child;");
        let walked = crate::effects::census_domain::scan_modules(&declaration)
            .expect("one declaration scans")
            .declared;
        assert_eq!(
            (holds(&declaration).len(), walked.len()),
            (0, 1),
            "U+{:04X}: the whitelist admits a declaration and the walk has to read the same one, \
             or the facade declares a child nobody judges -- with U+000B, U+0085, U+2028 and \
             U+2029 the whitelist admitted it and the walk did not (the review of 84123789)",
            u32::from(separator)
        );
        assert_eq!(
            holds(&format!("#[rustfmt::skip]\n{declaration}")).len(),
            1,
            "U+{:04X}: the attribute that silences `cargo fmt --check` is not a declaration",
            u32::from(separator)
        );
    }
}

pub(super) fn every_inline_module_under_the_engine_facade_is_walked_and_answered_for() {
    use crate::effects::lint_levels::leading_inner_attributes;

    let list = allowlist();
    let recorded = recorded_allows(&list);
    let classified: BTreeSet<&str> = super::super::CLASSIFIED_MODULES.iter().copied().collect();

    let tree = engine_module_tree();
    let mut visited = 0;
    let mut deepest = 0;
    let mut files_holding_one = 0;
    let mut exempt_in_production: Vec<&str> = Vec::new();
    for module in &tree {
        let path = module.path.as_str();
        assert_eq!(
            module.inline.len(),
            inline_module_openers(&module.source),
            "{path}: `scan_modules` reports {} inline modules and the text opens {} -- one of the \
             two readings has gone quiet, and an inline module nobody reports is one nobody \
             judges: {:?}",
            module.inline.len(),
            inline_module_openers(&module.source),
            module
                .inline
                .iter()
                .map(|inline| (inline.line, inline.name.as_str()))
                .collect::<Vec<_>>()
        );
        let rows = recorded.get(path);
        let in_the_file = module.in_effect();
        if !in_the_file.is_empty() && !module.test_only {
            exempt_in_production.push(path);
            assert!(
                classified.contains(path),
                "{path} has {in_the_file:?} allowed in effect in production code and is not in \
                 `CLASSIFIED_MODULES`, so no census classifies what it holds and nothing denies \
                 it to a topology module: the direct-facade route of `PR306-FACADE-INLINE-ESCAPE`"
            );
        }
        if !module.inline.is_empty() {
            files_holding_one += 1;
        }
        for inline in &module.inline {
            visited += 1;
            deepest = deepest.max(inline.inline_path.len() + 1);
            let own_attributes = format!(
                "{}\n{}\n",
                inline.outer_attributes,
                leading_inner_attributes(&inline.body)
            );
            let written: BTreeSet<String> = governed_allows(&own_attributes)
                .iter()
                .flat_map(|allow| allow.lints.iter().cloned())
                .collect();
            let named = if inline.inline_path.is_empty() {
                inline.name.clone()
            } else {
                format!("{}::{}", inline.inline_path.join("::"), inline.name)
            };
            for lint in in_the_file.iter().chain(&written) {
                assert!(
                    rows.is_some_and(|allows| allows.contains(lint)),
                    "{path}:{}: the inline module `{named}` has `{lint}` allowed in effect (the \
                     file has {in_the_file:?} in effect and the module writes {written:?}) and \
                     {ALLOWLIST_TOML} records {rows:?} for {path}; an inline module is answered \
                     for by its file's row or by nothing",
                    inline.line
                );
            }
            let exempt = !in_the_file.is_empty() || !written.is_empty();
            if exempt && !(module.test_only || inline.test_only) {
                assert!(
                    classified.contains(path),
                    "{path}:{}: the inline module `{named}` is production code with a governed \
                     lint allowed in effect, and {path} is not in `CLASSIFIED_MODULES`, so nothing \
                     classifies the fns it holds: the inline route of \
                     `PR306-FACADE-INLINE-ESCAPE`",
                    inline.line
                );
            }
        }
    }
    assert!(
        visited > 10 && files_holding_one > 4 && deepest > 1,
        "the walk from {ENGINE_FACADE} visited {visited} inline modules in {files_holding_one} \
         files, the deepest at depth {deepest}; this tree holds more than that, nested ones \
         included, so the derivation has stopped finding them"
    );
    assert!(
        exempt_in_production.len() > 2,
        "only {exempt_in_production:?} were found with a governed lint allowed in effect in \
         production, so the classification half of this test judged nothing"
    );
}
