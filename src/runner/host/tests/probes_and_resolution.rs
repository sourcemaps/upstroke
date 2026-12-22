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

/// A path where nothing can be, because it lies below a scratch tree that this process made under
/// a new name and has removed again; made once, so two runs name the same checkout.
static ABSENT_CHECKOUT: std::sync::LazyLock<PathBuf> = std::sync::LazyLock::new(|| {
    crate::workspace_manager::fixture::scratch("absent-checkout")
        .path()
        .join("checkout")
});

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
        workspace: ABSENT_CHECKOUT.clone(),
        gate_cmds: Vec::new(),
        resume_session: resume.map(str::to_owned),
        settings_path: None,
    }
}

pub(super) fn build_args_for(id: &str, resume: Option<&str>) -> Vec<String> {
    let run = transparency_run(id, resume);
    match id {
        "claude-code" => crate::agent::claude::build_args(&run),
        "codex" => crate::agent::codex::build_args(&run).expect("valid transparency fixture"),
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

pub(super) fn assert_path_precedence(root: &Path) {
    let first = root.join("first");
    let second = root.join("second");
    let both = root.join("both");
    let first_cmd = program_file(&first, "x.cmd");
    let second_exe = program_file(&second, "x.exe");
    let both_com = program_file(&both, "x.com");
    let both_exe = program_file(&both, "x.exe");
    let both_cmd = program_file(&both, "x.cmd");
    program_file(&both, "x.bat");

    let cases: Vec<(&str, Vec<&Path>, &str, &PathBuf)> = vec![
        (
            "an earlier directory's .cmd beats a later directory's .exe",
            vec![&first, &second],
            REAL_PATHEXT,
            &first_cmd,
        ),
        (
            "reversing PATH reverses the answer",
            vec![&second, &first],
            REAL_PATHEXT,
            &second_exe,
        ),
        (
            "within one directory PATHEXT decides, and .COM is first",
            vec![&both],
            REAL_PATHEXT,
            &both_com,
        ),
        (
            "reversing PATHEXT reverses the answer within that directory",
            vec![&both],
            ".CMD;.BAT;.EXE;.COM",
            &both_cmd,
        ),
        (
            "a directory holding four candidates still loses to an earlier one",
            vec![&first, &both],
            REAL_PATHEXT,
            &first_cmd,
        ),
        (
            "a PATHEXT that omits .CMD picks the .EXE beside it",
            vec![&both, &first],
            ".EXE;.COM",
            &both_exe,
        ),
    ];

    let mut resolved = BTreeSet::new();
    for (what, dirs, pathext, expected) in cases {
        let path = path_of(&dirs);
        let env = composed(&[("PATH", &path), ("PATHEXT", OsStr::new(pathext))]);
        let actual = resolve_program("x", &env, KeyCase::Insensitive, ProgramNaming::Windows)
            .unwrap_or_else(|error| panic!("{what}: {error}"));
        assert_eq!(&actual, expected, "{what}");
        resolved.insert(actual);
    }
    assert_eq!(
        resolved.len(),
        5,
        "the grid must reach five distinct files; fewer means an axis is not varying: \
         {resolved:?}"
    );
}

#[cfg(unix)]
pub(super) fn assert_execute_bit_required(root: &Path) {
    let first = root.join("first");
    let second = root.join("second");
    let blocked = unexecutable_file(&first, "x");
    let usable = program_file(&second, "x");

    let both = path_of(&[&first, &second]);
    assert_eq!(
        resolve_program(
            "x",
            &composed(&[("PATH", &both)]),
            KeyCase::Sensitive,
            ProgramNaming::Posix
        )
        .expect("the executable one further along PATH"),
        usable
    );
    assert!(
        blocked.is_file(),
        "the premise: the skipped candidate must exist"
    );

    let only_blocked = path_of(&[&first]);
    resolve_program(
        "x",
        &composed(&[("PATH", &only_blocked)]),
        KeyCase::Sensitive,
        ProgramNaming::Posix,
    )
    .expect_err("a file with no execute bit is not a program");

    let windows = resolve_program(
        "x",
        &composed(&[("PATH", &only_blocked), ("PATHEXT", OsStr::new(".EXE"))]),
        KeyCase::Insensitive,
        ProgramNaming::Windows,
    );
    assert!(
        matches!(windows, Err(UpstrokeError::Refused { .. })),
        "Windows names `x` only through PATHEXT, so this row must refuse for the other reason: \
         {windows:?}"
    );
}

pub(super) fn assert_independent_runner_paths(root: &Path, workspace: &Path) {
    let name = format!("upstroke-d1-{}", crate::ulid::ulid());
    let file = shim_file_name(&name);

    let left_dir = root.join("left");
    let right_dir = root.join("right");
    marker_shim(&left_dir, &file, "LEFT");
    marker_shim(&right_dir, &file, "RIGHT");
    let left =
        HostRunner::new().with_environment(environment_on_path(&[&left_dir], Some(REAL_PATHEXT)));
    let right =
        HostRunner::new().with_environment(environment_on_path(&[&right_dir], Some(REAL_PATHEXT)));

    let ran = |runner: &HostRunner, which: &str| -> String {
        let output = runner
            .run_blocking(&named_request(&name, "arg", workspace))
            .unwrap_or_else(|error| panic!("{which}: {error}"));
        assert_eq!(output.code, Some(0), "{which}: {output:?}");
        output.stdout.trim().to_owned()
    };

    let left_first = [ran(&left, "left"), ran(&right, "right")];
    let right_first = [ran(&right, "right"), ran(&left, "left")];
    assert_eq!(left_first, ["LEFT:arg", "RIGHT:arg"]);
    assert_eq!(right_first, ["RIGHT:arg", "LEFT:arg"]);
    let seen: BTreeSet<&String> = left_first.iter().chain(right_first.iter()).collect();
    assert_eq!(
        seen.len(),
        2,
        "one name reached two boundaries and got one answer: {seen:?}"
    );
}

pub(super) fn assert_absolute_program_precedence(root: &Path, workspace: &Path) {
    let name = format!("upstroke-d1-{}", crate::ulid::ulid());
    let file = shim_file_name(&name);

    let on_path = root.join("on-path");
    marker_shim(&on_path, &file, "ONPATH");
    let installed = root.join(A_DIRECTORY_WITH_A_SPACE);
    let absolute = marker_shim(&installed, &file, "ABSOLUTE");
    assert!(absolute.is_absolute() && absolute.to_string_lossy().contains(' '));

    let runner =
        HostRunner::new().with_environment(environment_on_path(&[&on_path], Some(REAL_PATHEXT)));
    let program = absolute
        .to_str()
        .expect("a scratch path this crate can name")
        .to_owned();

    let by_path = runner
        .run_blocking(&named_request(&program, "arg", workspace))
        .expect("an absolute shim spawns");
    assert_eq!(by_path.code, Some(0), "{by_path:?}");
    assert_eq!(
        by_path.stdout.trim(),
        "ABSOLUTE:arg",
        "an absolute program was re-resolved against PATH"
    );

    let by_name = runner
        .run_blocking(&named_request(&name, "arg", workspace))
        .expect("the bare name resolves on PATH");
    assert_eq!(by_name.stdout.trim(), "ONPATH:arg");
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

pub(super) fn assert_resolution_order(root: &Path, workspace: &Path) {
    let name = format!("upstroke-d1-{}", crate::ulid::ulid());
    let bin = root.join("bin");
    let shim = marker_shim(&bin, &shim_file_name(&name), "ONCE");
    let absolute = shim.to_str().expect("a scratch path this crate can name");

    for (what, program) in [
        ("a bare name", name.as_str()),
        ("an absolute path", absolute),
    ] {
        let witness = ResolutionWitness::new();
        let runner = HostRunner::new()
            .with_environment(environment_on_path(&[&bin], Some(REAL_PATHEXT)))
            .with_hooks(Box::new(witness.handle()));

        let before = program_resolutions();
        let output = runner
            .run_blocking(&named_request(program, "arg", workspace))
            .unwrap_or_else(|error| panic!("{what}: {error}"));
        assert_eq!(output.stdout.trim(), "ONCE:arg", "{what}");
        assert_eq!(
            program_resolutions(),
            before + 1,
            "{what}: one spawn resolved its program more than once, or not at all"
        );

        let seen = witness.seen();
        let points: Vec<SubEffectPoint> = seen.iter().map(|(point, _)| *point).collect();
        assert_eq!(
            points,
            per_spawn_points(),
            "{what}: a resolved program did not reach this platform's containment points \
             in order"
        );
        for (point, count) in seen {
            assert_eq!(
                count,
                before + 1,
                "{what}: at {point:?} the program had been resolved {count} times, not once \
                 — resolution must complete before any of the spawn"
            );
        }
    }

    let witness = ResolutionWitness::new();
    let runner = HostRunner::new()
        .with_environment(environment_on_path(&[&bin], Some(REAL_PATHEXT)))
        .with_hooks(Box::new(witness.handle()));
    let mut request = named_request(&name, "arg", workspace);
    request.command.env = vec![("PATH".to_owned(), "/somewhere/else".to_owned())];
    let before = program_resolutions();
    let error = runner
        .run_blocking(&request)
        .expect_err("an overlay naming a reserved key is refused pre-flight");
    assert!(error.to_string().contains("reserved"), "{error}");
    assert_eq!(
        program_resolutions(),
        before,
        "a request refused by compose still resolved its program"
    );
    assert!(
        witness.seen().is_empty(),
        "a request refused by compose reached a containment point: {:?}",
        witness.seen()
    );

    let witness = ResolutionWitness::new();
    let runner = HostRunner::new()
        .with_environment(environment_on_path(&[&root.join("nothing-here")], None))
        .with_hooks(Box::new(witness.handle()));
    let before = program_resolutions();
    let error = runner
        .run_blocking(&named_request(&name, "arg", workspace))
        .expect_err("a name that matches nothing is refused");
    assert!(error.to_string().contains(&name), "{error}");
    assert_eq!(
        program_resolutions(),
        before + 1,
        "the refusal did not come from a resolution"
    );
    assert!(
        witness.seen().is_empty(),
        "a refused name still reached a containment point: {:?}",
        witness.seen()
    );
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

pub(super) fn assert_search_counts_across_roles(root: &Path, workspace: &Path) {
    let name = format!("upstroke-d2-{}", crate::ulid::ulid());
    let bin = root.join("bin");
    marker_shim(&bin, &shim_file_name(&name), "ONE");

    let on_path = environment_on_path(&[&bin], Some(REAL_PATHEXT));
    let case = on_path.case();
    let mut base = on_path.base().to_vec();
    base.retain(|(key, _)| !case.same_key(key, OsStr::new("CLAUDE_CONFIG_DIR")));
    base.push((os("CLAUDE_CONFIG_DIR"), os("/home/upstroke/.claude")));
    let environment = HostEnvironment::with_base(base, case);

    let requests: Vec<(String, RunnerRequest)> = ExecutionRole::all()
        .iter()
        .filter_map(|role| {
            role_request_for(role, &name, "arg", workspace).map(|request| (role.label(), request))
        })
        .collect();
    assert_eq!(
        requests.len(),
        4,
        "four of the five roles carry a caller's program: {:?}",
        requests.iter().map(|(role, _)| role).collect::<Vec<_>>()
    );

    let composed: BTreeSet<Vec<(OsString, OsString)>> = requests
        .iter()
        .map(|(_, request)| {
            environment
                .compose(
                    &request.role,
                    request.agent.as_ref(),
                    request.credential_profile.as_deref(),
                    &request.command.env,
                )
                .expect("compose each role's environment")
        })
        .collect();
    assert_eq!(
        composed.len(),
        2,
        "the four roles composed {} distinct environments; host-v1 scopes credential \
         locations by role, so a gate's must differ from an agent's",
        composed.len()
    );

    let runner = HostRunner::new().with_environment(environment);
    let searches = program_searches();
    let resolutions = program_resolutions();
    let mut stdouts = BTreeSet::new();
    for (role, request) in &requests {
        let output = runner
            .run_blocking(request)
            .unwrap_or_else(|error| panic!("{role}: {error}"));
        assert_eq!(output.code, Some(0), "{role}: {output:?}");
        stdouts.insert(output.stdout.trim().to_owned());
    }
    assert_eq!(
        stdouts,
        BTreeSet::from(["ONE:arg".to_owned()]),
        "the roles did not all reach one file"
    );
    assert_eq!(
        program_resolutions(),
        resolutions + 4,
        "a program must be decided for every spawn, memo or no memo"
    );
    assert_eq!(
        program_searches(),
        searches + 1,
        "one boundary asked the filesystem more than once for one name"
    );
}

pub(super) fn assert_resolution_cache_key(root: &Path) {
    let name = format!("upstroke-d2-{}", crate::ulid::ulid());
    let file = shim_file_name(&name);
    let left_dir = root.join("left");
    let right_dir = root.join("right");
    let left = marker_shim(&left_dir, &file, "LEFT");
    let right = marker_shim(&right_dir, &file, "RIGHT");

    let runner = HostRunner::new();
    let ask = |path: &Path| -> (PathBuf, u64) {
        let composed = composed(&[
            ("PATH", path_of(&[path]).as_os_str()),
            ("PATHEXT", OsStr::new(REAL_PATHEXT)),
        ]);
        let before = program_searches();
        let answer = runner
            .program_for(&name, &composed)
            .expect("the shim is on this PATH");
        (answer, program_searches() - before)
    };

    let (first, searched_first) = ask(&left_dir);
    let (second, searched_second) = ask(&right_dir);
    let (again, searched_again) = ask(&left_dir);
    assert_eq!(first, left, "the first environment's own file");
    assert_eq!(
        second, right,
        "one runner replayed one environment's answer for another's question"
    );
    assert_eq!(again, left, "the first question stopped being answered");
    assert_eq!(
        (searched_first, searched_second, searched_again),
        (1, 1, 0),
        "a different question must search and the same question must not"
    );
    let files: BTreeSet<PathBuf> = [first, second, again].into_iter().collect();
    assert_eq!(files.len(), 2, "two environments, one answer: {files:?}");

    #[cfg(windows)]
    {
        let both = root.join("both");
        let by_cmd = marker_shim(&both, &format!("{name}.cmd"), "CMDSHIM");
        let by_bat = marker_shim(&both, &format!("{name}.bat"), "BATSHIM");
        let path = path_of(&[&both]);
        let ask_ext = |pathext: &str| -> (PathBuf, u64) {
            let composed =
                composed(&[("PATH", path.as_os_str()), ("PATHEXT", OsStr::new(pathext))]);
            let before = program_searches();
            let answer = runner
                .program_for(&name, &composed)
                .expect("a shim resolves under either PATHEXT");
            (answer, program_searches() - before)
        };
        let (cmd_first, searched_cmd) = ask_ext(".CMD;.BAT");
        let (bat_first, searched_bat) = ask_ext(".BAT;.CMD");
        assert_eq!(cmd_first, by_cmd);
        assert_eq!(
            bat_first, by_bat,
            "the memo replayed one PATHEXT's answer under another"
        );
        assert_eq!((searched_cmd, searched_bat), (1, 1));
    }
}

pub(super) fn assert_cached_refusal(bin: &Path, workspace: &Path) {
    let name = format!("upstroke-d2-{}", crate::ulid::ulid());
    let environment = || environment_on_path(&[bin], Some(REAL_PATHEXT));

    let runner = HostRunner::new().with_environment(environment());
    let searches = program_searches();
    let resolutions = program_resolutions();
    let first = runner
        .run_blocking(&named_request(&name, "arg", workspace))
        .expect_err("nothing of that name is installed");
    assert!(
        matches!(*first.source, UpstrokeError::Refused { .. })
            && first.fate == crate::error::ProcessFate::NeverStarted,
        "an unresolvable name is a refusal before any process: {first:?}"
    );
    let first = first.to_string();
    assert!(first.contains(&name), "{first}");

    marker_shim(bin, &shim_file_name(&name), "LATE");
    let again = runner
        .run_blocking(&named_request(&name, "arg", workspace))
        .expect_err("this boundary already answered for that name")
        .to_string();
    assert_eq!(again, first, "the replayed refusal is not the first one");
    assert_eq!(
        program_searches(),
        searches + 1,
        "the refusal was not remembered, so the filesystem decided twice"
    );
    assert_eq!(
        program_resolutions(),
        resolutions + 2,
        "both spawns must have asked for a program"
    );

    let fresh = HostRunner::new().with_environment(environment());
    let output = fresh
        .run_blocking(&named_request(&name, "arg", workspace))
        .expect("a boundary that had not answered yet finds it");
    assert_eq!(output.stdout.trim(), "LATE:arg");
}

pub(super) fn assert_npm_shim_equivalence(root: &Path, workspace: &Path) {
    const CLIS: [&str; 3] = ["claude", "codex", "copilot"];

    let bin = root.join("node_modules-bin");

    let mut installed = Vec::new();
    for cli in CLIS {
        let file = shim_file_name(cli);
        let path = marker_shim(&bin, &file, &cli.to_uppercase());
        installed.push((cli, file, path));
    }

    let mut contents: Vec<OsString> = std::fs::read_dir(&bin)
        .expect("read the installation directory")
        .map(|entry| entry.expect("an installation entry").file_name())
        .collect();
    contents.sort();
    let mut expected: Vec<&OsStr> = installed
        .iter()
        .map(|(_, file, _)| OsStr::new(file))
        .collect();
    expected.sort();
    assert_eq!(contents, expected, "one file per CLI, and nothing else");
    for (cli, file, _) in &installed {
        assert_eq!(
            Path::new(file).extension().map(OsStr::to_os_string),
            if cfg!(windows) {
                Some(OsString::from("cmd"))
            } else {
                None
            },
            "{cli}: this is not the shape npm installs an agent CLI in"
        );
    }

    let runner =
        HostRunner::new().with_environment(environment_on_path(&[&bin], Some(REAL_PATHEXT)));
    let mut markers = BTreeSet::new();
    for (cli, _, path) in &installed {
        let located = path
            .to_str()
            .expect("a scratch path this crate can name")
            .to_owned();
        assert_ne!(*cli, located, "{cli}: the two program strings must differ");

        let mut stdouts = BTreeSet::new();
        for (what, program) in [
            ("the bare name", (*cli).to_owned()),
            ("the resolved path", located),
        ] {
            let output = runner
                .run_blocking(&named_request(&program, "arg", workspace))
                .unwrap_or_else(|error| panic!("{cli}: {what}: {error}"));
            assert_eq!(output.code, Some(0), "{cli}: {what}: {output:?}");
            assert_eq!(
                output.stdout.trim(),
                format!("{}:arg", cli.to_uppercase()),
                "{cli}: {what}: this did not run the installed shim"
            );
            stdouts.insert(output.stdout.trim().to_owned());
        }
        assert_eq!(
            stdouts.len(),
            1,
            "{cli}: the bare name and the resolved path are different programs: {stdouts:?}"
        );
        markers.extend(stdouts);
    }
    assert_eq!(
        markers.len(),
        CLIS.len(),
        "the three CLIs did not reach three files: {markers:?}"
    );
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

pub(super) fn assert_path_entry_search(root: &Path) {
    fn search_summary(message: &str) -> Option<&str> {
        let (_, after) = message.split_once("this runner composes (")?;
        after.split_once(')').map(|(summary, _)| summary)
    }

    let naming = ProgramNaming::current();
    let program = "upstroke\u{0}no-such-program";
    assert!(
        naming.is_bare_name(program),
        "the program must be a bare name for any entry to be searched: {program:?}"
    );
    let mut located = 0_usize;
    let mut relative = 0_usize;
    for (entry, on_unix, on_windows) in PATH_ENTRY_TABLE {
        let expected = if cfg!(windows) { *on_windows } else { *on_unix };
        assert_eq!(
            Path::new(entry).is_absolute(),
            expected,
            "`{entry}`: this platform disagrees with the table"
        );
        let error = resolve_program(
            program,
            &composed(&[("PATH", path_of(&[Path::new(entry)]).as_os_str())]),
            KeyCase::current(),
            naming,
        )
        .expect_err("nothing of that name exists anywhere");
        if expected {
            located += 1;
            let probe = std::fs::metadata(Path::new(entry).join(program))
                .expect_err("a name with an interior NUL cannot be stat'ed");
            assert_ne!(
                probe.kind(),
                std::io::ErrorKind::NotFound,
                "`{entry}`: the fixture must fail with something other than not-found to decide \
                 anything"
            );
            assert_eq!(
                probe.raw_os_error(),
                None,
                "`{entry}`: the fixture must be refused before the platform is asked: {probe}"
            );
            match error {
                UpstrokeError::Filesystem {
                    operation,
                    path,
                    source,
                } => {
                    assert_eq!(operation, "stat");
                    assert_eq!(
                        path.parent(),
                        Some(Path::new(entry)),
                        "`{entry}` names a location and the search stopped somewhere else: {path:?}"
                    );
                    assert!(
                        path.file_name()
                            .and_then(OsStr::to_str)
                            .is_some_and(|name| name.starts_with(program)),
                        "`{entry}`: the candidate asked about is not this program's: {path:?}"
                    );
                    assert_eq!(
                        (source.kind(), source.raw_os_error()),
                        (probe.kind(), None),
                        "`{entry}`: the source carried must be the refusal the probe met: {source}"
                    );
                }
                other => panic!(
                    "`{entry}` names a location and its search did not stop at its own candidate: \
                     {other}"
                ),
            }
        } else {
            relative += 1;
            let message = match error {
                UpstrokeError::Refused { message } => message,
                other => panic!(
                    "`{entry}` does not name a location and was searched: expected \
                     `UpstrokeError::Refused`, got {other:?}"
                ),
            };
            assert!(
                search_summary(&message).is_some_and(|summary| summary
                    .contains("0 directories searched, 1 PATH entry skipped as not absolute")),
                "`{entry}` does not name a location and was searched: {message}"
            );
        }
    }
    assert_eq!(
        (located, relative),
        (1, 8),
        "the table lost its teeth: it must hold entries of both kinds on both platforms"
    );

    let bin = root.join("bin");
    let probe = std::fs::symlink_metadata(&bin)
        .expect_err("a directory nothing has created must not exist");
    assert_eq!(
        probe.kind(),
        std::io::ErrorKind::NotFound,
        "the fixture must be absent, not merely unreadable, to count a finished search"
    );
    let error = resolve_program(
        "x",
        &composed(&[("PATH", path_of(&[&bin]).as_os_str())]),
        KeyCase::current(),
        naming,
    )
    .expect_err("nothing of that name is installed there");
    let message = match error {
        UpstrokeError::Refused { message } => message,
        other => panic!(
            "an absent entry names a location and its search did not finish: expected \
             `UpstrokeError::Refused`, got {other:?}"
        ),
    };
    assert!(
        search_summary(&message).is_some_and(|summary| summary.contains("1 directory searched,")),
        "an absent entry names a location and was not searched to its end: {message}"
    );
    assert!(
        search_summary(&message).is_some_and(|summary| !summary.contains("skipped")),
        "an absent entry names a location and was skipped: {message}"
    );

    let found = program_file(&bin, &shim_file_name("x"));
    assert_eq!(
        resolve_program(
            "x",
            &composed(&[("PATH", path_of(&[&bin]).as_os_str())]),
            KeyCase::current(),
            naming,
        )
        .expect("an absolute entry is searched"),
        found
    );
}
