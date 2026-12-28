use super::*;
use crate::ir::{Effort, PermissionMode, WorkerProfile};
use std::sync::{Mutex, PoisonError};

struct Boundary {
    installed: String,
    version: String,
    seen: Mutex<Vec<CommandSpec>>,
}

impl Boundary {
    fn holding(installed: &str) -> Self {
        Self::holding_version(installed, "9.9.9")
    }

    fn holding_version(installed: &str, version: &str) -> Self {
        Self {
            installed: installed.to_owned(),
            version: version.to_owned(),
            seen: Mutex::new(Vec::new()),
        }
    }

    fn seen(&self) -> Vec<CommandSpec> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn programs(&self) -> Vec<String> {
        self.seen().into_iter().map(|spec| spec.program).collect()
    }
}

impl crate::runner::contract::tests::InlineRunner for Boundary {
    fn run_inline(
        &self,
        request: &RunnerRequest,
    ) -> Result<ProcessOutput, crate::runner::RunnerError> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(request.command.clone());
        if request.command.program == self.installed {
            let (code, stdout, stderr) =
                scripted_answer(&self.installed, &request.command.args, &self.version);
            return Ok(ProcessOutput {
                code: Some(code),
                stdout,
                stderr,
                duration: Duration::from_millis(1),
                timed_out: false,
                output_limited: false,
            });
        }
        Err(crate::runner::RunnerError::never_started(
            &request.invocation,
            UpstrokeError::Agent {
                message: format!(
                    "`{}` is not present inside this boundary; the agent CLI here is `{}`",
                    request.command.program, self.installed
                ),
            },
        ))
    }
}

fn expected_name(id: &str) -> &'static str {
    match id {
        "claude-code" => "claude",
        "copilot" => "copilot",
        "codex" => "codex",
        "antigravity" => "agy",
        other => panic!("an adapter shipped without a name in this table: {other}"),
    }
}

/// A path where nothing can be, because it lies below a scratch tree that this process made under
/// a new name and has removed again; made once, so two runs name the same checkout.
static ABSENT_CHECKOUT: std::sync::LazyLock<PathBuf> = std::sync::LazyLock::new(|| {
    crate::workspace_manager::fixture::scratch("absent-checkout")
        .path()
        .join("checkout")
});

fn a_run(agent: &str) -> TaskRun {
    TaskRun {
        prompt: "Do the thing.".to_owned(),
        profile: WorkerProfile {
            name: "impl-mid".to_owned(),
            agent: agent.to_owned(),
            model: "a-model".to_owned(),
            pool: "a-pool".to_owned(),
            permissions: PermissionMode::ReadOnly,
            effort: Some(Effort::Medium),
            max_turns: Some(30),
            extra_args: Vec::new(),
        },
        workspace: ABSENT_CHECKOUT.clone(),
        gate_cmds: Vec::new(),
        resume_session: None,
        settings_path: None,
    }
}

fn scripted_help(cli: &str) -> &'static str {
    match cli {
        "claude" => {
            "  -p, --print\n  --output-format <fmt>\n  --model <model>\n  \
             --effort <level>  Effort level (low, medium, high, xhigh, max)\n  \
             --settings <file>\n  --setting-sources <src>\n  --permission-mode <mode>\n  \
             --resume <id>\n"
        }
        "copilot" => {
            "  -s, --stdin\n  --model <model>\n  \
             --effort <level>  Effort level (low, medium, high, xhigh, max)\n  \
             --allow-tool <tool>\n  --deny-tool <tool>\n  --no-ask-user\n"
        }
        "codex" => "--json --sandbox --model -c, --config",
        "agy" => {
            "Usage of agy:\n  \
             --disable-slash-commands  Disable slash command and skill expansion\n  \
             --effort                  Reasoning effort (none|low|medium|high|xhigh|max)\n  \
             --input-format            Input format (text, stream-json)\n  \
             --model                   Model for the current CLI session\n  \
             --output-format           Output format (text, json, stream-json)\n  \
             --resume                  Alias for --conversation\n  \
             --settings                Settings for this session only, never saved\n"
        }
        other => panic!("a CLI shipped without a help script: {other}"),
    }
}

fn scripted_answer(cli: &str, args: &[String], version: &str) -> (i32, String, String) {
    let joined = args.join(" ");
    if joined == "--version" {
        return (0, format!("{version}\n"), String::new());
    }
    if joined.ends_with("--help") {
        let help = match (cli, joined.as_str()) {
            ("codex", "exec resume --help") => "--json --model -c, --config",
            _ => scripted_help(cli),
        };
        return (0, help.to_owned(), String::new());
    }
    if joined.contains("upstroke_probe_deliberately_unknown") {
        return (
            2,
            String::new(),
            "error: unknown key `upstroke_probe_deliberately_unknown` in -c override".to_owned(),
        );
    }
    if joined.contains("model_reasoning_effort=") {
        return (
            2,
            String::new(),
            "error: output schema `upstroke-output-schema-must-not-exist.json` does not exist"
                .to_owned(),
        );
    }
    if joined == "debug models" {
        let models: Vec<serde_json::Value> = crate::catalog::known_models("codex")
            .into_iter()
            .map(|slug| {
                serde_json::json!({
                    "slug": slug,
                    "supported_reasoning_levels": Effort::ALL
                        .into_iter()
                        .map(|effort| serde_json::json!({ "effort": effort.to_string() }))
                        .collect::<Vec<_>>(),
                })
            })
            .collect();
        return (
            0,
            serde_json::json!({ "models": models }).to_string(),
            String::new(),
        );
    }
    (0, String::new(), String::new())
}

#[test]
fn an_adapters_program_is_the_boundarys_and_the_coordinator_host_is_never_asked() {
    let mut host_has = 0_usize;
    let mut host_lacks = 0_usize;
    for adapter in ADAPTERS {
        let name = expected_name(adapter.id());
        let boundary = Boundary::holding(name);

        let spec = adapter
            .build(&a_run(adapter.id()))
            .expect("a named CLI always builds: nothing is resolved");
        assert_eq!(spec.program, name, "{}: built the wrong CLI", adapter.id());
        let program = std::path::Path::new(&spec.program);
        assert!(
            !program.is_absolute(),
            "{}: built `{}`, a location rather than a name",
            adapter.id(),
            spec.program
        );
        assert_eq!(
            program.components().count(),
            1,
            "{}: built `{}`, which carries a directory",
            adapter.id(),
            spec.program
        );

        let caps = adapter
            .probe(&boundary)
            .unwrap_or_else(|error| panic!("{}: {error}", adapter.id()));
        assert_eq!(
            caps.version,
            "9.9.9",
            "{}: certified a version no boundary reported",
            adapter.id()
        );

        let asked = boundary.programs();
        assert!(
            !asked.is_empty(),
            "{}: the boundary was never asked what it has",
            adapter.id()
        );
        assert!(
            asked.iter().all(|program| program == name),
            "{}: a request carried something other than the CLI name: {asked:?}",
            adapter.id()
        );
        assert_eq!(
            boundary.seen()[0].args,
            vec!["--version".to_owned()],
            "{}: the first thing asked of a boundary is not what it has",
            adapter.id()
        );

        match crate::util::find_program(name) {
            Some(resolved) => {
                assert_ne!(
                    spec.program,
                    resolved.to_string_lossy(),
                    "{}: the program is this host's resolution of the name",
                    adapter.id()
                );
                host_has += 1;
            }
            None => host_lacks += 1,
        }
    }
    assert_eq!(
        host_has + host_lacks,
        ADAPTERS.len(),
        "every shipped adapter was measured"
    );
}

#[test]
fn a_cli_this_host_does_not_have_still_certifies_at_the_boundary() {
    let absent: Vec<_> = ADAPTERS
        .iter()
        .filter(|adapter| crate::util::find_program(expected_name(adapter.id())).is_none())
        .collect();
    assert!(
        !absent.is_empty(),
        "every shipped agent CLI is installed on this machine, so \"absent on the host, \
         present at the boundary\" cannot be observed here"
    );

    for adapter in absent {
        let name = expected_name(adapter.id());
        let boundary = Boundary::holding(name);
        let caps = adapter.probe(&boundary).unwrap_or_else(|error| {
            panic!(
                "{}: a CLI absent from this host was refused before the boundary answered: \
                 {error}",
                adapter.id()
            )
        });
        assert_eq!(caps.version, "9.9.9");
        assert!(
            adapter.build(&a_run(adapter.id())).is_ok(),
            "{}: a CLI absent from this host could not be built for",
            adapter.id()
        );
    }
}

#[test]
fn a_cli_this_host_does_not_have_is_refused_by_name_and_by_boundary() {
    use crate::runner::host::HostRunner;

    let absent: Vec<_> = ADAPTERS
        .iter()
        .filter(|adapter| crate::util::find_program(expected_name(adapter.id())).is_none())
        .collect();
    assert!(
        !absent.is_empty(),
        "every shipped agent CLI is installed on this machine, so a host-boundary refusal \
         cannot be observed here"
    );

    let runner = HostRunner::new();
    let mut messages = std::collections::BTreeSet::new();
    for adapter in absent {
        let name = expected_name(adapter.id());
        let error = adapter
            .probe(&runner)
            .expect_err("this host has no such CLI, so the boundary cannot certify it");
        let message = error.to_string();
        assert!(
            message.contains(name),
            "{}: the refusal must name the CLI: {message}",
            adapter.id()
        );
        assert!(
            message.contains("installed inside the boundary that executes it"),
            "{}: the refusal must say which boundary is missing it: {message}",
            adapter.id()
        );
        assert!(
            message.contains("on PATH for the host runner"),
            "{}: the refusal must say what to do about it: {message}",
            adapter.id()
        );
        assert!(
            message.contains("no `") && message.contains("` on PATH either"),
            "{}: the refusal must say this host does not have it either: {message}",
            adapter.id()
        );
        assert!(
            message.contains("nothing of that name is on the PATH this runner composes"),
            "{}: the CLI was not refused before the spawn: {message}",
            adapter.id()
        );
        assert!(
            !message.contains("failed to spawn"),
            "{}: the boundary tried to spawn a name it could not resolve: {message}",
            adapter.id()
        );
        messages.insert(message);
    }
    assert_eq!(
        messages.len(),
        ADAPTERS
            .iter()
            .filter(|adapter| crate::util::find_program(expected_name(adapter.id())).is_none())
            .count(),
        "two absent CLIs produced one refusal: {messages:?}"
    );
}

#[test]
fn the_program_preflight_certifies_is_the_program_the_attempt_would_run() {
    for adapter in ADAPTERS {
        let name = expected_name(adapter.id());

        let build_first = Boundary::holding(name);
        let built_first = adapter.build(&a_run(adapter.id())).expect("build");
        adapter.probe(&build_first).expect("probe");

        let probe_first = Boundary::holding(name);
        adapter.probe(&probe_first).expect("probe");
        let built_second = adapter.build(&a_run(adapter.id())).expect("build");

        assert_eq!(
            built_first,
            built_second,
            "{}: the order of build and probe changed what build produces",
            adapter.id()
        );
        assert_eq!(
            build_first.programs(),
            probe_first.programs(),
            "{}: the order changed what pre-flight sent",
            adapter.id()
        );
        for program in build_first.programs() {
            assert_eq!(
                program,
                built_first.program,
                "{}: pre-flight certified `{program}` while the attempt would run `{}`",
                adapter.id(),
                built_first.program
            );
        }
    }
}

#[test]
fn two_boundaries_in_one_process_each_certify_their_own_cli() {
    use std::collections::BTreeSet;

    for adapter in ADAPTERS {
        let name = expected_name(adapter.id());
        let mut versions = BTreeSet::new();

        for order in [["1.1.1", "2.2.2"], ["2.2.2", "1.1.1"]] {
            let first = Boundary::holding_version(name, order[0]);
            let second = Boundary::holding_version(name, order[1]);

            let from_first = adapter.probe(&first).expect("first boundary");
            let from_second = adapter.probe(&second).expect("second boundary");

            assert_eq!(
                from_first.version,
                order[0],
                "{}: the first boundary's own version was not what it certified",
                adapter.id()
            );
            assert_eq!(
                from_second.version,
                order[1],
                "{}: the second boundary in this process was handed the first one's answer",
                adapter.id()
            );
            assert_eq!(
                first.programs(),
                second.programs(),
                "{}: the two boundaries were asked different things",
                adapter.id()
            );
            versions.insert(from_first.version);
            versions.insert(from_second.version);
        }
        assert_eq!(
            versions.len(),
            2,
            "{}: the two boundaries did not report two distinct versions, so a shared \
             answer would be unobservable",
            adapter.id()
        );
    }
}

#[test]
fn the_adapters_hold_no_process_wide_resolution_state() {
    const HOLDERS: [&str; 4] = ["static ", "thread_local!", "OnceLock", "LazyLock"];

    fn walk_rs(dir: &std::path::Path, into: &mut Vec<std::path::PathBuf>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .expect("read src")
            .map(|entry| entry.expect("entry").path())
            .collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                walk_rs(&path, into);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                into.push(path);
            }
        }
    }

    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let src_dir = root.join("src");
    let mut all_files = Vec::new();
    walk_rs(&src_dir, &mut all_files);
    let test_modules =
        crate::effects::census_domain::whole_file_test_modules(&src_dir, &all_files, 13);

    let stems = ["antigravity", "bin", "claude", "codex", "copilot"];
    assert_eq!(stems.len(), ADAPTERS.len() + 1, "each adapter and bin.rs");
    let mut sources: Vec<(String, String)> = Vec::new();
    for path in &all_files {
        if test_modules.contains(path) {
            continue;
        }
        let rel = path
            .strip_prefix(&root)
            .expect("under repo root")
            .to_string_lossy()
            .replace('\\', "/");
        if stems.iter().any(|stem| {
            rel == format!("src/agent/{stem}.rs") || rel.starts_with(&format!("src/agent/{stem}/"))
        }) {
            let source = std::fs::read_to_string(path).expect("read adapter source");
            sources.push((rel, source));
        } else if rel.starts_with("src/agent/")
            && rel != "src/agent/mod.rs"
            && rel != "src/agent/adapter.rs"
            && !rel.starts_with("src/agent/adapter/")
            && rel != "src/agent/proc.rs"
            && !rel.starts_with("src/agent/proc/")
        {
            panic!("unlisted production file under src/agent/: {rel}");
        }
    }

    for stem in stems {
        let root_file = format!("src/agent/{stem}.rs");
        let dir_prefix = format!("src/agent/{stem}/");
        assert!(
            sources
                .iter()
                .any(|(path, _)| path == &root_file || path.starts_with(&dir_prefix)),
            "adapter state census stem `{stem}` matched no files"
        );
    }
    for required in [
        "src/agent/antigravity.rs",
        "src/agent/antigravity/output.rs",
        "src/agent/antigravity/probe.rs",
    ] {
        assert!(
            sources.iter().any(|(path, _)| path == required),
            "adapter state census missed `{required}`"
        );
    }
    let holders_in = |source: &str| {
        let code = crate::effects::production_code(source);
        HOLDERS
            .into_iter()
            .filter(|holder| {
                code.match_indices(*holder).any(|(at, _)| {
                    *holder != "static "
                        || code.get(..at).and_then(|before| before.chars().next_back())
                            != Some('\'')
                })
            })
            .collect::<Vec<_>>()
    };

    let inert = r###"
pub const REVIEW_CANARY_TEXT: &str = "OnceLock";
fn label() -> &'static str { "OnceLock" }
const RAW: &str = r#"static CACHE: LazyLock; #[cfg(test)]"#;
const BYTES: &[u8] = b"thread_local!";
const RAW_BYTES: &[u8] = br#"OnceLock"#;
const CHARACTER: char = 's';
// static COMMENT: OnceLock<LazyLock<()>>;
/* thread_local! { static BLOCK: usize = 0; } */
"###;
    assert!(
        holders_in(inert).is_empty(),
        "literals and comments are inert"
    );
    let test_only = r#"
#[cfg(test)]
mod tests {
    static TEST_CACHE: OnceLock<()> = OnceLock::new();
}
"#;
    assert!(
        holders_in(test_only).is_empty(),
        "test-only state is excluded"
    );
    for (declaration, expected) in [
        ("static CACHE: usize = 0;", vec!["static "]),
        (
            "thread_local! { static CACHE: usize = 0; }",
            vec!["static ", "thread_local!"],
        ),
        ("struct Cache { value: OnceLock<String> }", vec!["OnceLock"]),
        ("struct Cache { value: LazyLock<String> }", vec!["LazyLock"]),
    ] {
        assert_eq!(holders_in(declaration), expected, "{declaration}");
        assert_eq!(
            holders_in(&format!("{inert}\n{test_only}\n{declaration}")),
            expected,
            "production state after inert or test-only text remains visible"
        );
    }

    let mut offenders: Vec<String> = Vec::new();
    for (name, source) in &sources {
        for holder in holders_in(source) {
            offenders.push(format!("{name}: {holder}"));
        }
    }
    assert!(
        offenders.is_empty(),
        "an adapter holds a value across calls: {offenders:?}. A resolution remembered in one \
         is handed to the next boundary — `PR4-ADAPTER-RESOLVES-ON-THE-HOST`"
    );
}

#[test]
fn the_host_runner_executes_a_bare_program_name_as_it_executes_the_resolved_path() {
    use crate::runner::host::HostRunner;
    use crate::runner::{InvocationId, gate_request};

    let resolved =
        crate::util::find_program("git").expect("git is on PATH wherever this repository builds");
    let resolved = resolved
        .to_str()
        .expect("this repository's git lives at a Unicode path")
        .to_owned();
    assert_ne!(resolved, "git", "the two program strings must differ");
    assert!(std::path::Path::new(&resolved).is_absolute());

    let runner = HostRunner::new();
    let run_one = |program: &str, ordinal: u32| {
        let request = gate_request(
            CommandSpec::new(program).arg("--version"),
            PathBuf::from(env!("CARGO_MANIFEST_DIR")),
            Duration::from_secs(60),
            InvocationId::probe(crate::runner::ProbeTarget::Shell, ordinal)
                .expect("a shell probe identity"),
        );
        runner.run_blocking(&request).expect("git --version runs")
    };

    let named = run_one("git", 0);
    let at_path = run_one(&resolved, 1);

    assert_eq!(named.code, Some(0), "{}", named.stderr);
    assert_eq!(
        named.code, at_path.code,
        "the bare name and the resolved path exited differently"
    );
    assert_eq!(
        named.stdout.trim(),
        at_path.stdout.trim(),
        "the bare name and the resolved path are different programs"
    );
    assert!(
        named.stdout.contains("git version"),
        "this did not run git at all: {:?}",
        named.stdout
    );
}
