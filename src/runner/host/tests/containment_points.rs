#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

const WINDOWS_POINTS: &[SubEffectPoint] = &[
    SubEffectPoint::AmbientJobJoined,
    SubEffectPoint::CreatedSuspended,
    SubEffectPoint::PrivateJobAssigned,
    SubEffectPoint::Resumed,
];

const UNIX_POINTS: &[SubEffectPoint] = &[
    SubEffectPoint::ReaperStarted,
    SubEffectPoint::PreExecPgidAndRegister,
    SubEffectPoint::Exec,
    SubEffectPoint::Registered,
];

#[test]
fn the_declared_platform_of_every_containment_point_matches_the_packet() {
    for point in WINDOWS_POINTS {
        assert_eq!(point.platform(), Platform::Windows, "{point}");
    }
    for point in UNIX_POINTS {
        assert_eq!(point.platform(), Platform::Unix, "{point}");
    }
    assert_eq!(
        WINDOWS_POINTS.len() + UNIX_POINTS.len(),
        SPAWN_SITE.sub_effects().len(),
        "Process.Spawn declares a containment point this table does not name"
    );
}

pub(super) struct OrderedHooks(pub(super) Arc<Mutex<Vec<SubEffectPoint>>>);

impl SpawnHooks for OrderedHooks {
    fn point(&mut self, point: SubEffectPoint) -> crate::topology::effects::Injection {
        self.0.lock().expect("order").push(point);
        crate::topology::effects::Injection::Proceed
    }
}

#[test]
fn the_containment_points_of_a_spawn_fire_in_the_packets_order() {
    let observed = point_order();
    let expected: Vec<SubEffectPoint> = if cfg!(windows) {
        vec![
            SubEffectPoint::CreatedSuspended,
            SubEffectPoint::PrivateJobAssigned,
            SubEffectPoint::Resumed,
        ]
    } else {
        vec![
            SubEffectPoint::ReaperStarted,
            SubEffectPoint::PreExecPgidAndRegister,
            SubEffectPoint::Exec,
            SubEffectPoint::Registered,
        ]
    };
    assert_eq!(observed, expected, "the funnel's containment order moved");
    assert_eq!(
        observed.iter().collect::<BTreeSet<_>>().len(),
        observed.len(),
        "a containment point fired twice in one spawn: {observed:?}"
    );
}

#[cfg(unix)]
#[test]
fn unix_containment_points_execute_and_windows_points_do_not() {
    let hooks = HarnessHooks::new(Arc::new(Mutex::new(HookHarness::new())));
    let observed = observed_points(hooks);
    for point in UNIX_POINTS {
        assert!(
            observed.contains(point),
            "the Unix funnel never reached {point}; reached {observed:?}"
        );
    }
    for point in WINDOWS_POINTS {
        assert!(
            !observed.contains(point),
            "a Unix host reached the Windows containment point {point}"
        );
    }
    assert_eq!(observed.len(), UNIX_POINTS.len());
}

#[cfg(windows)]
#[test]
fn windows_containment_points_execute_and_unix_points_do_not() {
    let hooks = HarnessHooks::new(Arc::new(Mutex::new(HookHarness::new())));
    let observed = observed_points(hooks);
    for point in &[
        SubEffectPoint::CreatedSuspended,
        SubEffectPoint::PrivateJobAssigned,
        SubEffectPoint::Resumed,
    ] {
        assert!(
            observed.contains(point),
            "the Windows funnel never reached {point}; reached {observed:?}"
        );
    }
    for point in UNIX_POINTS {
        assert!(
            !observed.contains(point),
            "a Windows host reached the Unix containment point {point}"
        );
    }
    assert_eq!(observed.len(), 3);
}

#[test]
fn the_two_points_whose_operation_is_not_parent_side_are_named_and_counted() {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Coordinate {
        Parent,
        ForkedChildBeforeExec,
        Child,
    }
    let table: &[(SubEffectPoint, Coordinate, Coordinate)] = &[
        (
            SubEffectPoint::AmbientJobJoined,
            Coordinate::Parent,
            Coordinate::Parent,
        ),
        (
            SubEffectPoint::CreatedSuspended,
            Coordinate::Parent,
            Coordinate::Parent,
        ),
        (
            SubEffectPoint::PrivateJobAssigned,
            Coordinate::Parent,
            Coordinate::Parent,
        ),
        (
            SubEffectPoint::Resumed,
            Coordinate::Parent,
            Coordinate::Parent,
        ),
        (
            SubEffectPoint::ReaperStarted,
            Coordinate::Parent,
            Coordinate::Parent,
        ),
        (
            SubEffectPoint::PreExecPgidAndRegister,
            Coordinate::ForkedChildBeforeExec,
            Coordinate::Parent,
        ),
        (SubEffectPoint::Exec, Coordinate::Child, Coordinate::Parent),
        (
            SubEffectPoint::Registered,
            Coordinate::Parent,
            Coordinate::Parent,
        ),
    ];
    let named: BTreeSet<SubEffectPoint> = table.iter().map(|(point, _, _)| *point).collect();
    let declared: BTreeSet<SubEffectPoint> =
        WINDOWS_POINTS.iter().chain(UNIX_POINTS).copied().collect();
    assert_eq!(named, declared, "the table covers the eight points");
    assert_eq!(table.len(), 8);

    let elsewhere: Vec<SubEffectPoint> = table
        .iter()
        .filter(|(_, operation, _)| *operation != Coordinate::Parent)
        .map(|(point, _, _)| *point)
        .collect();
    assert_eq!(
        elsewhere,
        vec![SubEffectPoint::PreExecPgidAndRegister, SubEffectPoint::Exec],
        "exactly these two operate outside the parent"
    );
    assert_eq!(elsewhere.len(), 2, "two of eight, and this is the count");
    assert!(
        table
            .iter()
            .all(|(_, _, injection)| *injection == Coordinate::Parent),
        "every fault is introduced parent-side"
    );
    for point in &elsewhere {
        assert_eq!(point.modes(), &[InjectionMode::Kill], "{point}");
    }
    assert_eq!(
        SubEffectPoint::AmbientJobJoined.modes(),
        InjectionMode::ALL,
        "the ambient join is the one containment point with an error contract"
    );
}

pub(super) fn containment_points() -> Vec<SubEffectPoint> {
    let host = if cfg!(windows) {
        Platform::Windows
    } else {
        Platform::Unix
    };
    SPAWN_SITE
        .sub_effects()
        .iter()
        .copied()
        .filter(|point| point.platform() == host || point.platform() == Platform::Any)
        .collect()
}

pub(super) fn per_spawn_points() -> Vec<SubEffectPoint> {
    containment_points()
        .into_iter()
        .filter(|point| !STARTUP_POINTS.contains(point))
        .collect()
}

pub(super) const STARTUP_POINTS: &[SubEffectPoint] = &[SubEffectPoint::AmbientJobJoined];

#[test]
fn the_startup_and_per_spawn_domains_partition_this_platforms_points() {
    let all = containment_points();
    let per_spawn = per_spawn_points();
    let startup: Vec<SubEffectPoint> = all
        .iter()
        .copied()
        .filter(|point| STARTUP_POINTS.contains(point))
        .collect();
    assert_eq!(
        all.len(),
        per_spawn.len() + startup.len(),
        "a point is in both domains or in neither: all={all:?} per_spawn={per_spawn:?} \
         startup={startup:?}"
    );
    assert_eq!(all.len(), 4, "this platform's containment points: {all:?}");
    assert_eq!(
        startup.len(),
        usize::from(cfg!(windows)),
        "the ambient join is Windows' one startup point and Unix has none: {startup:?}"
    );
    let expected: &[SubEffectPoint] = if cfg!(windows) {
        WINDOWS_POINTS
    } else {
        UNIX_POINTS
    };
    assert_eq!(all, expected, "the derived domain left the packet's split");
}

pub(super) fn shell_command() -> CommandSpec {
    native().spec(SHELL_PROBE_COMMAND)
}

pub(super) const NO_SUCH_TEST: &str = "upstroke_pr4_role_grid_matches_no_test";

pub(super) fn agent_cli_command(stdin: &[u8]) -> CommandSpec {
    agent_cli_command_at(&this_test_binary(), stdin)
}

pub(super) fn this_test_binary() -> String {
    std::env::current_exe()
        .expect("this test binary's own path")
        .to_str()
        .expect("a target directory this crate can name")
        .to_owned()
}

/// The environment entries that production puts on an agent's command: the Git settings of the
/// Antigravity adapter, which `every_command_carries_the_same_git_settings` holds to this list.
pub(super) fn agent_entries() -> Vec<(String, String)> {
    [
        ("GIT_CONFIG_COUNT", "3"),
        ("GIT_CONFIG_KEY_0", "core.hooksPath"),
        ("GIT_CONFIG_VALUE_0", "/dev/null"),
        ("GIT_CONFIG_KEY_1", "core.fsmonitor"),
        ("GIT_CONFIG_VALUE_1", "false"),
        ("GIT_CONFIG_KEY_2", "diff.ignoreSubmodules"),
        ("GIT_CONFIG_VALUE_2", "all"),
    ]
    .map(|(name, value)| (name.to_owned(), value.to_owned()))
    .to_vec()
}

pub(super) fn agent_cli_command_at(program: &str, stdin: &[u8]) -> CommandSpec {
    CommandSpec {
        program: program.to_owned(),
        args: vec!["--exact".to_owned(), NO_SUCH_TEST.to_owned()],
        env: agent_entries(),
        stdin: stdin.to_vec(),
        settings_file: None,
    }
}

pub(super) struct ProgramShape {
    pub(super) what: &'static str,
    pub(super) command: CommandSpec,
    pub(super) reports: bool,
}

pub(super) const A_DIRECTORY_WITH_A_SPACE: &str = "John Smith";

pub(super) fn program_shapes(root: &Path, stdin: &[u8]) -> Vec<ProgramShape> {
    let shell = shell_command();
    let mut shapes = vec![ProgramShape {
        what: "an absolute path to a native executable — `bin::locate` on a \
               normally-installed CLI",
        command: agent_cli_command(stdin),
        reports: true,
    }];
    if cfg!(windows) {
        shapes.push(ProgramShape {
            what: "an absolute `.cmd` batch shim — how npm installs `claude`, `codex` \
                   and `copilot` on Windows",
            command: agent_cli_command_at(&forwarding_shim(root, "upstroke-shim.cmd"), stdin),
            reports: true,
        });
        shapes.push(ProgramShape {
            what: "an absolute `.cmd` batch shim whose path contains a space — \
                   `C:\\Users\\John Smith\\npm\\copilot.cmd`, verbatim",
            command: agent_cli_command_at(
                &forwarding_shim(&root.join(A_DIRECTORY_WITH_A_SPACE), "upstroke-shim.cmd"),
                stdin,
            ),
            reports: true,
        });
        shapes.push(ProgramShape {
            what: "an absolute `.bat` batch shim — the other batch extension \
                   `CreateProcessW` routes through an interpreter",
            command: agent_cli_command_at(&forwarding_shim(root, "upstroke-shim.bat"), stdin),
            reports: true,
        });
    } else {
        shapes.push(ProgramShape {
            what: "an absolute shebang script with no extension — how npm installs a \
                   CLI on Unix",
            command: agent_cli_command_at(&forwarding_shim(root, "upstroke-shim"), stdin),
            reports: true,
        });
        shapes.push(ProgramShape {
            what: "an absolute shebang script whose path contains a space",
            command: agent_cli_command_at(
                &forwarding_shim(&root.join(A_DIRECTORY_WITH_A_SPACE), "upstroke-shim"),
                stdin,
            ),
            reports: true,
        });
    }
    shapes.push(ProgramShape {
        what: "a bare program name resolved on `PATH` — `gates::ShellKind::spec`, the \
               only production spec that is not an absolute path",
        command: CommandSpec {
            stdin: Vec::new(),
            ..shell
        },
        reports: false,
    });
    shapes
}

pub(super) fn assert_program_shapes(shapes: &[ProgramShape]) {
    assert_eq!(
        shapes.len(),
        if cfg!(windows) { 5 } else { 4 },
        "the program shapes this platform's production can produce"
    );
    let programs: BTreeSet<&str> = shapes
        .iter()
        .map(|shape| shape.command.program.as_str())
        .collect();
    assert_eq!(
        programs.len(),
        shapes.len(),
        "two shapes share a program, so one of them proves nothing: {programs:?}"
    );
    assert_eq!(
        shapes
            .iter()
            .filter(|shape| !Path::new(&shape.command.program).is_absolute())
            .count(),
        1,
        "exactly one shape is a bare name the child's program search has to resolve"
    );
    assert_eq!(
        shapes
            .iter()
            .filter(|shape| shape.command.program.contains(' '))
            .count(),
        1,
        "exactly one shape's path needs quoting, so quoting and file kind are two \
         fields and not one"
    );
    #[cfg(windows)]
    {
        let batch = |suffix: &str| {
            shapes
                .iter()
                .filter(|shape| shape.command.program.to_ascii_lowercase().ends_with(suffix))
                .count()
        };
        assert_eq!(batch(".cmd"), 2, "the npm shape, with and without a space");
        assert_eq!(batch(".bat"), 1, "the other batch extension");
    }
}

pub(super) const WORKER_STDIN: &str = "## Task one\n\nthe materialized worker prompt, delivered on \
                            stdin the way `AgentAdapter::stdin_payload` says\n";

pub(super) const REVIEW_STDIN: &str = "review the candidate diff and answer with the structured \
                            verdict\n";

pub(super) const AGENT_PROBE_TIMEOUT: Duration = Duration::from_secs(60);

pub(super) fn production_request(
    role: &ExecutionRole,
    workspace: &Path,
) -> Result<RunnerRequest, UpstrokeError> {
    Ok(match role {
        ExecutionRole::Probe(ProbeTarget::Shell) => {
            shell_probe_request(native(), workspace.to_path_buf(), shell_probe_invocation())
        }
        ExecutionRole::Probe(ProbeTarget::Agent(agent)) => crate::agent::probe_request(
            agent.as_str(),
            agent_cli_command(b""),
            0,
            AGENT_PROBE_TIMEOUT,
        )?,
        ExecutionRole::Implement => crate::runner::worker_request(
            agent_cli_command(WORKER_STDIN.as_bytes()),
            workspace.to_path_buf(),
            fixture_agent(),
            crate::engine::DEFAULT_ATTEMPT_TIMEOUT,
            worker_invocation(),
        ),
        ExecutionRole::Gate => crate::runner::gate_request(
            shell_command(),
            workspace.to_path_buf(),
            crate::config::DEFAULT_GATE_TIMEOUT,
            gate_invocation(),
        ),
        ExecutionRole::Review => crate::runner::review_request(
            agent_cli_command(REVIEW_STDIN.as_bytes()),
            workspace.to_path_buf(),
            fixture_agent(),
            crate::config::DEFAULT_REVIEW_PASS_TIMEOUT,
            review_invocation(),
        ),
    })
}

pub(super) fn assert_role_grid(requests: &[RunnerRequest]) {
    assert_eq!(requests.len(), 5, "one request per role");

    let labels: BTreeSet<String> = requests.iter().map(|r| r.role.label()).collect();
    assert_eq!(labels.len(), 5, "five distinct roles: {labels:?}");
    let bound = requests.iter().filter(|r| r.agent.is_some()).count();
    assert_eq!(bound, 3, "the worker, the reviewer and the agent probe");
    assert_eq!(requests.len() - bound, 2, "the gate and the shell probe");
    for request in requests {
        assert_eq!(
            request.agent.is_some(),
            request.role.is_slotted(),
            "{}: R3 — \"agent slot + pool slot pair (worker, review, re-ask, agent probe) … \
             the shell probe and gates are non-slotted\"",
            request.role
        );
    }
    let ids: BTreeSet<String> = requests.iter().map(|r| r.invocation.render()).collect();
    assert_eq!(ids.len(), 5, "five distinct identities: {ids:?}");
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.invocation.probe_target().is_some())
            .count(),
        2,
        "both probes carry a probe identity"
    );
    let attempt_tokens: BTreeSet<&str> = ids
        .iter()
        .filter(|id| id.starts_with('k'))
        .filter_map(|id| id.split('.').nth(3))
        .collect();
    assert_eq!(
        attempt_tokens,
        BTreeSet::from(["worker", "gate0", "review_pass0"]),
        "the three in-attempt roles carry their own role token, not one shared identity"
    );
    let paired: BTreeSet<(String, bool, String)> = requests
        .iter()
        .map(|r| (r.role.label(), r.agent.is_some(), r.invocation.render()))
        .collect();
    assert_eq!(paired.len(), 5, "five distinct (role, binding, identity)");

    let carrying_a_payload: BTreeSet<String> = requests
        .iter()
        .filter(|r| !r.command.stdin.is_empty())
        .map(|r| r.role.label())
        .collect();
    assert_eq!(
        carrying_a_payload,
        BTreeSet::from(["implement".to_owned(), "review".to_owned()]),
        "the roles whose adapter delivers a prompt on stdin"
    );
    let payloads: BTreeSet<&[u8]> = requests
        .iter()
        .map(|r| r.command.stdin.as_slice())
        .collect();
    assert_eq!(
        payloads.len(),
        3,
        "empty, a worker prompt and a reviewer prompt — three distinct payloads, so a \
         suppression keyed on the payload cannot be green in either direction"
    );

    let shell_program = native().spec(SHELL_PROBE_COMMAND).program;
    let on_the_recorded_shell: BTreeSet<String> = requests
        .iter()
        .filter(|r| r.command.program == shell_program)
        .map(|r| r.role.label())
        .collect();
    assert_eq!(
        on_the_recorded_shell,
        BTreeSet::from(["gate".to_owned(), "probe(shell)".to_owned()]),
        "the two roles production runs on the recorded shell"
    );
    let programs: BTreeSet<&str> = requests
        .iter()
        .map(|r| r.command.program.as_str())
        .collect();
    assert_eq!(
        programs.len(),
        2,
        "a shell and a CLI: {programs:?} — a grid whose every child was a shell proves \
         nothing about the three roles that never run one"
    );
    let argv: BTreeSet<&[String]> = requests.iter().map(|r| r.command.args.as_slice()).collect();
    assert_eq!(argv.len(), 2, "and two distinct argument vectors: {argv:?}");
    for request in requests {
        assert_eq!(
            request.command.program != shell_program,
            request.agent.is_some(),
            "{}: a request runs a CLI without a binding, or is bound and runs a shell",
            request.role
        );
    }
    assert_ne!(
        carrying_a_payload,
        requests
            .iter()
            .filter(|r| r.agent.is_some())
            .map(|r| r.role.label())
            .collect::<BTreeSet<String>>(),
        "the stdin payload and the agent binding partition the grid identically, so a \
         suppression keyed on either would be indistinguishable"
    );

    let timeouts: BTreeSet<(String, Duration)> = requests
        .iter()
        .map(|r| (r.role.label(), r.timeout))
        .collect();
    assert_eq!(
        timeouts,
        BTreeSet::from([
            ("probe(shell)".to_owned(), SHELL_PROBE_TIMEOUT),
            ("probe(claude-code)".to_owned(), AGENT_PROBE_TIMEOUT),
            (
                "implement".to_owned(),
                crate::engine::DEFAULT_ATTEMPT_TIMEOUT
            ),
            ("gate".to_owned(), crate::config::DEFAULT_GATE_TIMEOUT),
            (
                "review".to_owned(),
                crate::config::DEFAULT_REVIEW_PASS_TIMEOUT
            ),
        ]),
        "each role carries the timeout production gives it"
    );
    assert_eq!(
        requests
            .iter()
            .map(|r| r.timeout)
            .collect::<BTreeSet<Duration>>()
            .len(),
        5,
        "five distinct timeouts, so a suppression keyed on one value cannot survive"
    );

    for request in requests {
        let expected = if request.agent.is_some() {
            agent_entries()
        } else {
            Vec::new()
        };
        assert_eq!(
            request.command.env, expected,
            "{}: an adapter puts entries in the environment of its commands, and nothing puts \
             any on a gate or the shell probe",
            request.role
        );
    }

    let workspaces: BTreeSet<&Path> = requests.iter().map(|r| r.workspace.as_path()).collect();
    assert_eq!(
        workspaces.len(),
        2,
        "the coordinator's directory and the worktree: {workspaces:?}"
    );
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.workspace == crate::agent::probe_workspace())
            .map(|r| r.role.label())
            .collect::<BTreeSet<String>>(),
        BTreeSet::from(["probe(claude-code)".to_owned()]),
        "`probe_request` is the one builder that chooses its own workspace"
    );
    assert!(
        requests.iter().all(|r| r.workspace.is_absolute()),
        "every request's workspace is absolute — `HostRunner::run` clears the environment, \
         so a drive-relative path would resolve against nothing"
    );
}

pub(super) fn additional_invocation_cases(workspace: &Path) -> Vec<(&'static str, RunnerRequest)> {
    let attempt = |role| InvocationId::legacy_attempt(TaskKey(0), AttemptNumber(1), role, 0);
    let cases: Vec<(&str, RunnerRequest)> = vec![
        (
            "a review re-ask",
            crate::runner::review_request(
                agent_cli_command(REVIEW_STDIN.as_bytes()),
                workspace.to_path_buf(),
                fixture_agent(),
                crate::config::DEFAULT_REVIEW_PASS_TIMEOUT,
                attempt(AttemptRole::ReviewReask(0)),
            ),
        ),
        (
            "the third review pass",
            crate::runner::review_request(
                agent_cli_command(REVIEW_STDIN.as_bytes()),
                workspace.to_path_buf(),
                fixture_agent(),
                crate::config::DEFAULT_REVIEW_PASS_TIMEOUT,
                attempt(AttemptRole::ReviewPass(2)),
            ),
        ),
        (
            "the fourth gate of an attempt's gate list",
            crate::runner::gate_request(
                shell_command(),
                workspace.to_path_buf(),
                crate::config::DEFAULT_GATE_TIMEOUT,
                attempt(AttemptRole::Gate(3)),
            ),
        ),
        (
            "an agent probe at the auth-status ordinal",
            crate::agent::probe_request(
                claude::ADAPTER_ID,
                agent_cli_command(b""),
                2,
                AGENT_PROBE_TIMEOUT,
            )
            .expect("a shipped adapter id"),
        ),
    ];
    let grid: BTreeSet<String> = ExecutionRole::all()
        .iter()
        .map(|role| {
            production_request(role, workspace)
                .unwrap_or_else(|error| panic!("{role}: {error}"))
                .invocation
                .render()
        })
        .collect();
    let here: BTreeSet<String> = cases
        .iter()
        .map(|(_, request)| request.invocation.render())
        .collect();
    assert_eq!(here.len(), 4, "four distinct identities: {here:?}");
    assert!(
        here.is_disjoint(&grid),
        "an identity the role grid already sends: {here:?} vs {grid:?}"
    );
    cases
}

pub(super) fn shipped_agent_bindings() -> Vec<&'static str> {
    let roster: Vec<&str> = crate::agent::ADAPTERS
        .iter()
        .map(|adapter| adapter.id())
        .collect();
    assert_eq!(
        roster.len(),
        4,
        "the shipped adapters, as the adapter registry lists them: {roster:?}"
    );
    assert!(
        roster.contains(&claude::ADAPTER_ID),
        "the grid's own id is in the roster, so this test is a superset of it"
    );
    roster
}

pub(super) fn shim_role_cases(shim: &str, workspace: &Path) -> Vec<(&'static str, RunnerRequest)> {
    let cases: Vec<(&str, RunnerRequest)> = vec![
        (
            "implement",
            crate::runner::worker_request(
                agent_cli_command_at(shim, WORKER_STDIN.as_bytes()),
                workspace.to_path_buf(),
                fixture_agent(),
                crate::engine::DEFAULT_ATTEMPT_TIMEOUT,
                worker_invocation(),
            ),
        ),
        (
            "review",
            crate::runner::review_request(
                agent_cli_command_at(shim, REVIEW_STDIN.as_bytes()),
                workspace.to_path_buf(),
                fixture_agent(),
                crate::config::DEFAULT_REVIEW_PASS_TIMEOUT,
                review_invocation(),
            ),
        ),
        (
            "probe(claude-code)",
            crate::agent::probe_request(
                claude::ADAPTER_ID,
                agent_cli_command_at(shim, b""),
                0,
                AGENT_PROBE_TIMEOUT,
            )
            .expect("a shipped adapter id"),
        ),
    ];
    assert_eq!(
        cases.len(),
        ExecutionRole::all()
            .iter()
            .filter(|role| {
                !matches!(
                    role,
                    ExecutionRole::Gate | ExecutionRole::Probe(ProbeTarget::Shell)
                )
            })
            .count(),
        "every role production runs on an agent CLI, and only those"
    );
    cases
}

pub(super) fn run_in_role(
    runner: &HostRunner,
    role: &ExecutionRole,
    workspace: &Path,
) -> Result<(), UpstrokeError> {
    if matches!(role, ExecutionRole::Probe(ProbeTarget::Shell)) {
        return runner.shell_probe(native(), workspace, shell_probe_invocation());
    }
    let request = production_request(role, workspace)?;
    let output = runner.run_blocking(&request)?;
    assert_eq!(output.code, Some(0), "{role}: {output:?}");
    Ok(())
}

// The runner owns the hooks. The test keeps a handle to read the same spawn's observations
// after the call returns. Callbacks lock one record at a time. Tests that read two records
// together lock the harness before the child list.
pub(super) struct RoleWitness {
    pub(super) harness: Arc<Mutex<HookHarness>>,
    pub(super) order: Arc<Mutex<Vec<SubEffectPoint>>>,
    pub(super) children: Arc<Mutex<Vec<u32>>>,
    #[cfg(unix)]
    pub(super) led_own_group: Arc<Mutex<Vec<proc::GroupObservation>>>,
}

#[cfg(unix)]
pub(super) fn group_leadership(observations: &[proc::GroupObservation]) -> (Vec<bool>, String) {
    let leads = observations
        .iter()
        .map(proc::GroupObservation::leads_own_group)
        .collect();
    let seen = observations
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" | ");
    (leads, seen)
}

impl RoleWitness {
    pub(super) fn new() -> Self {
        Self {
            harness: Arc::new(Mutex::new(HookHarness::new())),
            order: Arc::new(Mutex::new(Vec::new())),
            children: Arc::new(Mutex::new(Vec::new())),
            #[cfg(unix)]
            led_own_group: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub(super) fn handle(&self) -> Self {
        Self {
            harness: Arc::clone(&self.harness),
            order: Arc::clone(&self.order),
            children: Arc::clone(&self.children),
            #[cfg(unix)]
            led_own_group: Arc::clone(&self.led_own_group),
        }
    }
}

impl SpawnHooks for RoleWitness {
    fn point(&mut self, point: SubEffectPoint) -> Injection {
        self.order.lock().expect("order").push(point);
        HarnessHooks::new(Arc::clone(&self.harness)).point(point)
    }

    #[cfg(unix)]
    fn child_created(&mut self, pid: u32) {
        self.children.lock().expect("children").push(pid);
        self.led_own_group
            .lock()
            .expect("groups")
            .push(proc::observe_child_group(pid));
    }

    #[cfg(windows)]
    fn child_created(&mut self, pid: u32) {
        self.children.lock().expect("children").push(pid);
    }
}

pub(super) struct KillAtPoint(pub(super) SubEffectPoint);

impl SpawnHooks for KillAtPoint {
    fn point(&mut self, point: SubEffectPoint) -> crate::topology::effects::Injection {
        if point == self.0 {
            crate::topology::effects::Injection::Kill
        } else {
            crate::topology::effects::Injection::Proceed
        }
    }

    fn point_mode(
        &mut self,
        point: SubEffectPoint,
        mode: InjectionMode,
    ) -> crate::topology::effects::Injection {
        if mode == InjectionMode::Kill {
            self.point(point)
        } else {
            crate::topology::effects::Injection::Proceed
        }
    }
}

pub(super) struct FailAt(pub(super) SubEffectPoint);

impl SpawnHooks for FailAt {
    fn point(&mut self, point: SubEffectPoint) -> Injection {
        if point == self.0 {
            Injection::Error
        } else {
            Injection::Proceed
        }
    }
}
