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

pub(super) fn agent_cli_command_at(program: &str, stdin: &[u8]) -> CommandSpec {
    CommandSpec {
        program: program.to_owned(),
        args: vec!["--exact".to_owned(), NO_SUCH_TEST.to_owned()],
        env: Vec::new(),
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
