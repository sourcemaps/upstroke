#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) struct ParityFixture {
    pub(super) name: &'static str,
    pub(super) script: &'static str,
    pub(super) stdin: &'static str,
    pub(super) timeout: Duration,
    pub(super) floor: Option<Duration>,
}

pub(super) fn parity_fixtures() -> Vec<ParityFixture> {
    vec![
        ParityFixture {
            name: "stdout and exit 0",
            script: "echo hello",
            stdin: "",
            timeout: Duration::from_secs(30),
            floor: None,
        },
        ParityFixture {
            name: "non-zero exit",
            script: "exit 7",
            stdin: "",
            timeout: Duration::from_secs(30),
            floor: None,
        },
        ParityFixture {
            name: "stderr",
            script: "echo problem 1>&2",
            stdin: "",
            timeout: Duration::from_secs(30),
            floor: None,
        },
        ParityFixture {
            name: "a quoted argument survives the spec",
            script: "echo \"quoted arg\"",
            stdin: "",
            timeout: Duration::from_secs(30),
            floor: None,
        },
        ParityFixture {
            name: "stdin is delivered",
            script: if cfg!(windows) {
                "findstr /R \".*\""
            } else {
                "cat"
            },
            stdin: "payload-from-the-spec\n",
            timeout: Duration::from_secs(30),
            floor: None,
        },
        ParityFixture {
            name: "a sleeping child is measured, not the timeout",
            script: if cfg!(windows) {
                "ping -n 2 127.0.0.1 > NUL"
            } else {
                "sleep 1"
            },
            stdin: "",
            timeout: Duration::from_secs(30),
            floor: Some(Duration::from_millis(500)),
        },
        ParityFixture {
            name: "timeout kills the tree",
            script: if cfg!(windows) {
                "ping -n 30 127.0.0.1 > NUL"
            } else {
                "sleep 30"
            },
            stdin: "",
            timeout: Duration::from_millis(400),
            floor: Some(Duration::from_millis(400)),
        },
    ]
}

pub(super) const TRANSPARENT_STDOUT: &[&str] = &[
    r#"{"type":"thread.started","thread_id":"th-transparency"}"#,
    r#"{"type":"item.completed","item":{"type":"agent_message","text":"the verdict"}}"#,
    r#"{"type":"turn.completed","usage":{"input_tokens":11,"output_tokens":7}}"#,
];

pub(super) const TRANSPARENT_STDERR: &[&str] = &["tracing line one", "tracing line two"];

pub(super) fn captured_lines(stream: &str) -> Vec<String> {
    stream
        .replace("\r\n", "\n")
        .lines()
        .map(str::to_owned)
        .collect()
}

pub(super) fn transparency_run(agent: &str, resume: Option<&str>) -> crate::agent::TaskRun {
    crate::agent::TaskRun {
        prompt: "Do the thing.".to_owned(),
        profile: crate::ir::WorkerProfile {
            name: "impl-mid".to_owned(),
            agent: agent.to_owned(),
            model: "a-model".to_owned(),
            pool: "a-pool".to_owned(),
            permissions: crate::ir::PermissionMode::ReadOnly,
            effort: Some(crate::ir::Effort::Medium),
            max_turns: Some(30),
            extra_args: Vec::new(),
        },
        workspace: PathBuf::from("."),
        gate_cmds: Vec::new(),
        resume_session: resume.map(str::to_owned),
        settings_path: None,
    }
}

pub(super) fn build_args_for(id: &str, resume: Option<&str>) -> Vec<String> {
    let run = transparency_run(id, resume);
    match id {
        "claude-code" => crate::agent::claude::build_args(&run),
        "codex" => crate::agent::codex::build_args(&run),
        "copilot" => crate::agent::copilot::build_args(&run),
        "antigravity" => {
            crate::agent::antigravity::build_args(&run).expect("valid transparency fixture")
        }
        other => panic!("an adapter shipped without an entry here: {other}"),
    }
}

pub(super) fn assert_transparent(cell: &str, output: &ProcessOutput) {
    assert_eq!(
        output.code,
        Some(0),
        "{cell}: the child exited 0: {output:?}"
    );
    assert!(!output.timed_out, "{cell}: not a timeout");
    assert!(!output.output_limited, "{cell}: not output-limited");
    assert_eq!(
        captured_lines(&output.stdout),
        TRANSPARENT_STDOUT
            .iter()
            .map(|line| (*line).to_owned())
            .collect::<Vec<_>>(),
        "{cell}: stdout is not what the child wrote"
    );
    assert_eq!(
        captured_lines(&output.stderr),
        TRANSPARENT_STDERR
            .iter()
            .map(|line| (*line).to_owned())
            .collect::<Vec<_>>(),
        "{cell}: stderr is not what the child wrote"
    );
    assert!(
        output.stdout.contains("thread.started"),
        "{cell}: the *first* line is gone, which is the session and the \
         verdict: {:?}",
        output.stdout
    );
}

pub(super) struct StubRunner(
    pub(super) Box<dyn Fn() -> Result<ProcessOutput, UpstrokeError> + Send + Sync>,
);

impl crate::runner::contract::tests::InlineRunner for StubRunner {
    fn run_inline(&self, request: &RunnerRequest) -> Result<ProcessOutput, RunnerError> {
        (self.0)().map_err(|error| RunnerError::never_started(&request.invocation, error))
    }
}

pub(super) fn stub_output(code: Option<i32>, timed_out: bool) -> ProcessOutput {
    ProcessOutput {
        code,
        stdout: String::new(),
        stderr: "no such file or directory".to_owned(),
        duration: Duration::from_millis(1),
        timed_out,
        output_limited: false,
    }
}

#[test]
fn a_shell_probe_that_did_not_exit_zero_is_a_preflight_error_however_it_failed() {
    struct Case {
        name: &'static str,
        code: Option<i32>,
        timed_out: bool,
        output_limited: bool,
        ok: bool,
    }
    let cases = [
        Case {
            name: "exit 0 and nothing else",
            code: Some(0),
            timed_out: false,
            output_limited: false,
            ok: true,
        },
        Case {
            name: "a non-zero exit",
            code: Some(127),
            timed_out: false,
            output_limited: false,
            ok: false,
        },
        Case {
            name: "killed, with no exit code and no timeout",
            code: None,
            timed_out: false,
            output_limited: false,
            ok: false,
        },
        Case {
            name: "the probe timeout killed it",
            code: None,
            timed_out: true,
            output_limited: false,
            ok: false,
        },
        Case {
            name: "output-limited after exiting zero",
            code: Some(0),
            timed_out: false,
            output_limited: true,
            ok: false,
        },
        Case {
            name: "output-limited with no exit code",
            code: None,
            timed_out: false,
            output_limited: true,
            ok: false,
        },
    ];
    assert_eq!(cases.len(), 6);
    assert_eq!(
        cases.iter().filter(|case| case.ok).count(),
        1,
        "exactly one of these is a shell this pre-flight may certify"
    );

    for case in cases {
        let output = ProcessOutput {
            output_limited: case.output_limited,
            ..stub_output(case.code, case.timed_out)
        };
        let runner = StubRunner(Box::new(move || Ok(output.clone())));
        let result = run_shell_probe(
            &runner,
            ShellKind::Bash,
            PathBuf::from("."),
            shell_probe_invocation(),
        );
        assert_eq!(result.is_ok(), case.ok, "{}: {result:?}", case.name);
        if let Err(error) = result {
            let message = error.to_string();
            assert!(message.contains("pre-flight"), "{}: {message}", case.name);
            assert!(
                message.contains(ShellKind::Bash.program()),
                "{}: {message}",
                case.name
            );
        }
    }
}

#[cfg(windows)]
pub(super) fn windows_program_search_dirs() -> Vec<PathBuf> {
    let windows_dir = PathBuf::from(
        std::env::var_os("SystemRoot")
            .or_else(|| std::env::var_os("windir"))
            .expect("a Windows host names its own directory"),
    );
    vec![
        std::env::current_exe()
            .expect("test executable")
            .parent()
            .expect("the application directory")
            .to_path_buf(),
        windows_dir.join("System32"),
        windows_dir,
    ]
}

#[test]
fn the_shell_probe_request_is_non_slotted_and_names_its_target() {
    let request = shell_probe_request(
        ShellKind::Sh,
        PathBuf::from("/tmp"),
        shell_probe_invocation(),
    );
    assert_eq!(request.role, ExecutionRole::Probe(ProbeTarget::Shell));
    assert!(
        !request.role.is_slotted(),
        "R3: the shell probe and gates are non-slotted"
    );
    assert_eq!(request.agent, None);
    assert_eq!(
        request.invocation.probe_target(),
        Some(&ProbeTarget::Shell),
        "the identity's own third form is (probe, target: Shell, ordinal)"
    );
    assert_eq!(request.invocation.render(), "p.shell.o0");
    assert_eq!(request.command.program, "sh");
    assert_eq!(
        request.command.args,
        vec!["-c".to_owned(), "exit 0".to_owned()]
    );
    assert!(request.command.env.is_empty(), "the probe adds no overlay");
}

#[test]
fn the_shell_probe_spells_every_shell_the_way_gates_do() {
    for shell in [
        ShellKind::Cmd,
        ShellKind::Sh,
        ShellKind::Bash,
        ShellKind::PowerShell,
        ShellKind::Pwsh,
    ] {
        let gate_form = shell.command(SHELL_PROBE_COMMAND);
        let expected_program = gate_form.get_program().to_string_lossy().into_owned();
        let expected_args: Vec<String> = gate_form
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let request = shell_probe_request(shell, PathBuf::from("/tmp"), shell_probe_invocation());
        assert_eq!(request.command.program, expected_program, "{shell:?}");
        assert_eq!(request.command.args, expected_args, "{shell:?}");
        assert!(
            expected_args.iter().any(|a| a.contains("exit 0")),
            "{shell:?} does not carry `exit 0`: {expected_args:?}"
        );
    }
}

pub(super) fn naming_grid() -> Vec<ProgramNaming> {
    let mut all = Vec::new();
    for naming in [ProgramNaming::Posix, ProgramNaming::Windows] {
        match naming {
            ProgramNaming::Posix | ProgramNaming::Windows => all.push(naming),
        }
    }
    all
}

pub(super) fn composed(pairs: &[(&str, &OsStr)]) -> Vec<(OsString, OsString)> {
    pairs
        .iter()
        .map(|(key, value)| (OsString::from(*key), (*value).to_os_string()))
        .collect()
}

pub(super) fn path_of(dirs: &[&Path]) -> OsString {
    std::env::join_paths(dirs).expect("a synthetic PATH")
}

pub(super) const REAL_PATHEXT: &str = ".COM;.EXE;.BAT;.CMD;.VBS;.VBE;.JS;.JSE;.WSF;.WSH;.MSC;.CPL";

pub(super) fn shim_file_name(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.cmd")
    } else {
        name.to_owned()
    }
}

pub(super) fn environment_on_path(dirs: &[&Path], pathext: Option<&str>) -> HostEnvironment {
    let case = KeyCase::current();
    let mut base: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(name, _)| {
            !case.same_key(name, OsStr::new("PATH")) && !case.same_key(name, OsStr::new("PATHEXT"))
        })
        .collect();
    base.push((os("PATH"), path_of(dirs)));
    if let Some(value) = pathext {
        base.push((os("PATHEXT"), os(value)));
    }
    HostEnvironment::with_base(base, case)
}

pub(super) fn named_request(program: &str, argument: &str, workspace: &Path) -> RunnerRequest {
    crate::runner::gate_request(
        CommandSpec {
            program: program.to_owned(),
            args: vec![argument.to_owned()],
            env: Vec::new(),
            stdin: Vec::new(),
            settings_file: None,
        },
        workspace.to_path_buf(),
        Duration::from_secs(60),
        gate_invocation(),
    )
}

const NAME_TABLE: &[(&str, bool, bool)] = &[
    ("claude", true, true),
    ("codex", true, true),
    ("cmd", true, true),
    ("claude.cmd", true, true),
    ("/usr/local/bin/claude", false, false),
    ("./claude", false, false),
    ("sub/claude", false, false),
    (r"C:\Users\John Smith\npm\copilot.cmd", true, false),
    (r"sub\claude", true, false),
    ("C:claude", true, false),
    (r"\\?\C:\x\claude.exe", true, false),
    ("", false, false),
];

#[test]
fn a_program_that_names_a_location_is_used_as_given_and_only_a_name_is_searched() {
    let empty = composed(&[]);
    let mut disagreements = 0_usize;
    for (program, posix_is_name, windows_is_name) in NAME_TABLE {
        assert_eq!(
            ProgramNaming::Posix.is_bare_name(program),
            *posix_is_name,
            "Posix: `{program}`"
        );
        assert_eq!(
            ProgramNaming::Windows.is_bare_name(program),
            *windows_is_name,
            "Windows: `{program}`"
        );
        if posix_is_name != windows_is_name {
            disagreements += 1;
        }

        for naming in naming_grid() {
            let is_name = match naming {
                ProgramNaming::Posix => *posix_is_name,
                ProgramNaming::Windows => *windows_is_name,
            };
            let resolved = resolve_program(program, &empty, KeyCase::Sensitive, naming);
            if is_name {
                let error = resolved.expect_err(&format!(
                    "{naming:?}: `{program}` is a name and nothing is on PATH"
                ));
                assert!(
                    error.to_string().contains(program),
                    "{naming:?}: the refusal must name the program: {error}"
                );
            } else {
                assert_eq!(
                    resolved.unwrap_or_else(|error| panic!(
                        "{naming:?}: `{program}` is a location: {error}"
                    )),
                    PathBuf::from(program),
                    "{naming:?}: a location was rewritten"
                );
            }
        }
    }
    assert_eq!(
        disagreements, 4,
        "the two naming rules must disagree on the four rows only Windows treats as \
         locations; if they agree everywhere this grid measures one rule twice"
    );
}

pub(super) struct ResolutionWitness {
    at_points: Arc<Mutex<Vec<(SubEffectPoint, u64)>>>,
}

impl ResolutionWitness {
    pub(super) fn new() -> Self {
        Self {
            at_points: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub(super) fn handle(&self) -> Self {
        Self {
            at_points: Arc::clone(&self.at_points),
        }
    }

    pub(super) fn seen(&self) -> Vec<(SubEffectPoint, u64)> {
        self.at_points
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl SpawnHooks for ResolutionWitness {
    fn point(&mut self, point: SubEffectPoint) -> Injection {
        self.at_points
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((point, program_resolutions()));
        Injection::Proceed
    }
}

pub(super) fn role_request_for(
    role: &ExecutionRole,
    program: &str,
    argument: &str,
    workspace: &Path,
) -> Option<RunnerRequest> {
    let spec = CommandSpec {
        program: program.to_owned(),
        args: vec![argument.to_owned()],
        env: Vec::new(),
        stdin: Vec::new(),
        settings_file: None,
    };
    let timeout = Duration::from_secs(60);
    match role {
        ExecutionRole::Probe(ProbeTarget::Shell) => None,
        ExecutionRole::Probe(ProbeTarget::Agent(agent)) => Some(
            crate::agent::probe_request(agent.as_str(), spec, 0, timeout)
                .expect("a shipped adapter id"),
        ),
        ExecutionRole::Implement => Some(crate::runner::worker_request(
            spec,
            workspace.to_path_buf(),
            fixture_agent(),
            timeout,
            worker_invocation(),
        )),
        ExecutionRole::Review => Some(crate::runner::review_request(
            spec,
            workspace.to_path_buf(),
            fixture_agent(),
            timeout,
            review_invocation(),
        )),
        ExecutionRole::Gate => Some(crate::runner::gate_request(
            spec,
            workspace.to_path_buf(),
            timeout,
            gate_invocation(),
        )),
    }
}

pub(super) const PATH_ENTRY_TABLE: &[(&str, bool, bool)] = &[
    ("", false, false),
    (".", false, false),
    ("..", false, false),
    ("bin", false, false),
    ("./bin", false, false),
    ("/usr/local/bin", true, false),
    (r"\Windows\System32", false, false),
    (r"\\server\share\bin", false, true),
    ("~/bin", false, false),
];
