use super::super::host;
use super::*;
use crate::runner::invocation::{AttemptRole, SequenceRole};
use crate::topology::events::{AttemptNumber, GenerationId, SequenceId};
use crate::topology::registry::TaskKey;

#[cfg(test)]
mod censuses;
#[cfg(test)]
mod spec;

pub(crate) trait InlineRunner: Send + Sync {
    fn run_inline(&self, request: &RunnerRequest) -> Result<ProcessOutput, RunnerError>;
}

impl<T: InlineRunner> Runner for T {
    fn run<'a>(&'a self, request: &'a RunnerRequest, _call: RunnerCall<'a>) -> RunFuture<'a> {
        Box::pin(async move { self.run_inline(request) })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedRow {
    pub(crate) name: &'static str,
    pub(crate) adapter: &'static str,
    pub(crate) status: crate::ir::OutcomeStatus,
    pub(crate) detail: Option<String>,
    pub(crate) session: Option<String>,
    pub(crate) cost_usd: Option<f64>,
}

pub(crate) fn adapter_parse_parity(
    runner: &dyn Runner,
    workspace: &std::path::Path,
) -> Vec<ParsedRow> {
    struct Fixture {
        name: &'static str,
        adapter: &'static str,
        payload: &'static str,
        code: i32,
    }

    const FIXTURES: &[Fixture] = &[
        Fixture {
            name: "json envelope, exit 0",
            adapter: crate::agent::claude::ADAPTER_ID,
            payload: r#"{"session_id":"s-parity","total_cost_usd":0.5,"result":"the work is done","subtype":"success"}"#,
            code: 0,
        },
        Fixture {
            name: "json envelope, non-zero exit",
            adapter: crate::agent::claude::ADAPTER_ID,
            payload: r#"{"session_id":"s-parity","total_cost_usd":0.5,"result":"the work is done","subtype":"success"}"#,
            code: 3,
        },
        Fixture {
            name: "plain text, exit 0",
            adapter: crate::agent::copilot::ADAPTER_ID,
            payload: "wrote the encoder",
            code: 0,
        },
    ];

    fn script(code: i32) -> String {
        if cfg!(windows) {
            format!("echo %UPSTROKE_PARITY_PAYLOAD%& exit {code}")
        } else {
            format!("printf '%s\\n' \"$UPSTROKE_PARITY_PAYLOAD\"; exit {code}")
        }
    }

    FIXTURES
        .iter()
        .enumerate()
        .map(|(index, fixture)| {
            let adapter = crate::agent::by_id(fixture.adapter).expect("a shipped adapter");
            let command = crate::gates::ShellKind::native()
                .spec(&script(fixture.code))
                .env("UPSTROKE_PARITY_PAYLOAD", fixture.payload);
            let output = runner
                .run_blocking(&RunnerRequest {
                    command,
                    workspace: workspace.to_path_buf(),
                    role: ExecutionRole::Implement,
                    timeout: Duration::from_secs(60),
                    agent: Some(AgentId::new(fixture.adapter)),
                    invocation: InvocationId::attempt(
                        TaskKey(0),
                        GenerationId(0),
                        AttemptNumber(1),
                        AttemptRole::Worker,
                        u32::try_from(index).unwrap_or(u32::MAX),
                    ),
                    credential_profile: None,
                })
                .unwrap_or_else(|error| panic!("{}: {error}", fixture.name));
            let outcome = adapter
                .parse(&output)
                .unwrap_or_else(|error| panic!("{}: parse: {error}", fixture.name));
            ParsedRow {
                name: fixture.name,
                adapter: fixture.adapter,
                status: outcome.status,
                detail: outcome.detail,
                session: outcome.session_id,
                cost_usd: outcome.cost_usd,
            }
        })
        .collect()
}

#[test]
fn the_host_runners_adapter_parsing_table_is_the_one_pr6_must_match() {
    let workspace = std::env::temp_dir();
    let rows = adapter_parse_parity(&host::HostRunner::new(), &workspace);
    use crate::ir::OutcomeStatus;
    assert_eq!(
        rows,
        vec![
            ParsedRow {
                name: "json envelope, exit 0",
                adapter: "claude-code",
                status: OutcomeStatus::Completed,
                detail: Some("the work is done".to_owned()),
                session: Some("s-parity".to_owned()),
                cost_usd: Some(0.5),
            },
            ParsedRow {
                name: "json envelope, non-zero exit",
                adapter: "claude-code",
                status: OutcomeStatus::AgentError,
                detail: Some("the work is done".to_owned()),
                session: Some("s-parity".to_owned()),
                cost_usd: Some(0.5),
            },
            ParsedRow {
                name: "plain text, exit 0",
                adapter: "copilot",
                status: OutcomeStatus::Completed,
                detail: Some("wrote the encoder".to_owned()),
                session: None,
                cost_usd: None,
            },
        ],
        "the host runner's adapter parsing moved"
    );
    let mut statuses: Vec<String> = rows.iter().map(|row| format!("{:?}", row.status)).collect();
    statuses.sort();
    statuses.dedup();
    assert_eq!(statuses.len(), 2);
    let adapters: std::collections::BTreeSet<_> = rows.iter().map(|row| row.adapter).collect();
    assert_eq!(adapters.len(), 2);
    assert_eq!(rows.iter().filter(|row| row.session.is_some()).count(), 2);
    assert_eq!(rows.iter().filter(|row| row.cost_usd.is_some()).count(), 2);
}

#[test]
fn the_spawn_site_files_every_role_under_one_context_and_the_count_says_which() {
    use crate::topology::effects::{Adjacent, DurableEvent, FaultRow, ObservableOrder};

    assert_eq!(SPAWN_SITE, EffectSiteId::Process(ProcessSite::Spawn));
    assert_eq!(
        SPAWN_SITE.adjacent(),
        Adjacent::After(DurableEvent::AttemptStarted)
    );
    assert_eq!(SPAWN_SITE.fault_row(), FaultRow::TAttempt);
    assert_eq!(
        SPAWN_SITE.observable_orders(),
        &[ObservableOrder::EventBeforeEffect],
        "one order, which is why `A3-REG-001`'s order-free key stays \
         equivalent for this site rather than becoming live debt here"
    );

    let roles: Vec<(ExecutionRole, bool)> = vec![
        (ExecutionRole::Implement, true),
        (ExecutionRole::Gate, true),
        (ExecutionRole::Review, true),
        (ExecutionRole::Probe(ProbeTarget::Shell), false),
        (
            ExecutionRole::Probe(ProbeTarget::Agent(AgentId::new("claude-code"))),
            false,
        ),
    ];
    assert_eq!(
        roles.len(),
        ExecutionRole::all().len(),
        "every role this slice routes is classified here"
    );
    let outside: Vec<String> = roles
        .iter()
        .filter(|(_, inside)| !*inside)
        .map(|(role, _)| role.label())
        .collect();
    assert_eq!(
        outside,
        vec!["probe(shell)".to_owned(), "probe(claude-code)".to_owned()],
        "the pre-flight roles, whose spawns precede `run_started` and are \
         nevertheless recorded under a site adjacent to `attempt_started`"
    );
    assert_eq!(
        outside.len(),
        2,
        "two of the five roles spawn outside the context this site names — \
         counted so the boundary cannot grow in silence"
    );
}

#[test]
fn the_containment_coordinates_are_pinned_against_written_literals() {
    use crate::topology::effects::ProcessSite;

    const PINNED: &[(SubEffectPoint, &str, &str)] = &[
        (
            SubEffectPoint::AmbientJobJoined,
            "Spawn.AmbientJobJoined",
            "\"ambient_job_joined\"",
        ),
        (
            SubEffectPoint::CreatedSuspended,
            "Spawn.CreatedSuspended",
            "\"created_suspended\"",
        ),
        (
            SubEffectPoint::PrivateJobAssigned,
            "Spawn.PrivateJobAssigned",
            "\"private_job_assigned\"",
        ),
        (SubEffectPoint::Resumed, "Spawn.Resumed", "\"resumed\""),
        (
            SubEffectPoint::ReaperStarted,
            "Spawn.ReaperStarted",
            "\"reaper_started\"",
        ),
        (
            SubEffectPoint::PreExecPgidAndRegister,
            "Spawn.PreExecPgidAndRegister",
            "\"pre_exec_pgid_and_register\"",
        ),
        (SubEffectPoint::Exec, "Spawn.Exec", "\"exec\""),
        (
            SubEffectPoint::Registered,
            "Spawn.Registered",
            "\"registered\"",
        ),
    ];

    let declared: std::collections::BTreeSet<SubEffectPoint> =
        SPAWN_SITE.sub_effects().iter().copied().collect();
    let pinned: std::collections::BTreeSet<SubEffectPoint> =
        PINNED.iter().map(|(point, _, _)| *point).collect();
    assert_eq!(
        pinned, declared,
        "the site declares a containment point this table does not pin"
    );
    assert_eq!(PINNED.len(), 8);

    for (point, coordinate, wire) in PINNED {
        assert_eq!(
            format!("{}.{}", ProcessSite::Spawn.name(), point.name()),
            *coordinate,
            "the coordinate the packet writes moved"
        );
        assert_eq!(
            serde_json::to_string(point).expect("encode a containment point"),
            *wire,
            "the wire form of {coordinate} moved"
        );
        let decoded: SubEffectPoint =
            serde_json::from_str(wire).expect("decode the written literal");
        assert_eq!(decoded, *point, "{coordinate} no longer accepts {wire}");
    }
}

fn assert_harness_consults_declared_modes() {
    // The hooks, their drop-time exporter and this test share one record. The guard
    // reads both points together and drops before the exporter locks the harness.
    let harness = Arc::new(Mutex::new(HookHarness::new()));
    let mut hooks = HarnessHooks::new(Arc::clone(&harness));
    for point in [
        SubEffectPoint::AmbientJobJoined,
        SubEffectPoint::CreatedSuspended,
    ] {
        assert_eq!(hooks.point(point), Injection::Proceed);
    }
    let harness = harness.lock().expect("harness");
    assert!(harness.reached_point(
        SPAWN_SITE,
        SubEffectPoint::AmbientJobJoined,
        InjectionMode::Kill
    ));
    assert!(harness.reached_point(
        SPAWN_SITE,
        SubEffectPoint::AmbientJobJoined,
        InjectionMode::ErrorReturn
    ));
    assert!(harness.reached_point(
        SPAWN_SITE,
        SubEffectPoint::CreatedSuspended,
        InjectionMode::Kill
    ));
    assert!(!harness.reached_point(
        SPAWN_SITE,
        SubEffectPoint::CreatedSuspended,
        InjectionMode::ErrorReturn
    ));
}
