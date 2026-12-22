#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn os(value: &str) -> OsString {
    OsString::from(value)
}

pub(super) fn gate_invocation() -> InvocationId {
    InvocationId::attempt(
        TaskKey(0),
        GenerationId(0),
        AttemptNumber(1),
        AttemptRole::Gate(0),
        0,
    )
}

pub(super) fn shell_probe_invocation() -> InvocationId {
    InvocationId::probe(ProbeTarget::Shell, 0).expect("the shell probe identity")
}

pub(super) fn worker_invocation() -> InvocationId {
    InvocationId::attempt(
        TaskKey(0),
        GenerationId(0),
        AttemptNumber(1),
        AttemptRole::Worker,
        0,
    )
}

pub(super) fn review_invocation() -> InvocationId {
    InvocationId::attempt(
        TaskKey(0),
        GenerationId(0),
        AttemptNumber(1),
        AttemptRole::ReviewPass(0),
        0,
    )
}

pub(super) fn fixture_agent() -> AgentId {
    AgentId::new(claude::ADAPTER_ID)
}

pub(super) fn synthetic_base() -> Vec<(OsString, OsString)> {
    vec![
        (os("PATH"), os("/usr/bin:/bin")),
        (os("HOME"), os("/home/upstroke")),
        (os("USERPROFILE"), os("C:\\Users\\upstroke")),
        (os("CLAUDE_CONFIG_DIR"), os("/home/upstroke/.claude")),
        (os("COPILOT_HOME"), os("/home/upstroke/.copilot")),
        (os("CODEX_HOME"), os("/home/upstroke/.codex")),
        (os("LANG"), os("C.UTF-8")),
        (os("UPSTROKE_RUN"), os("01ABCDEF")),
    ]
}

pub(super) fn value<'a>(
    composed: &'a [(OsString, OsString)],
    key: &str,
    case: KeyCase,
) -> Option<&'a OsStr> {
    composed
        .iter()
        .find(|(name, _)| case.same_key(name, OsStr::new(key)))
        .map(|(_, v)| v.as_os_str())
}

pub(super) fn native() -> ShellKind {
    ShellKind::native()
}

#[test]
fn new_resolves_the_same_record_as_resolve_host() {
    let runner = HostRunner::new();
    let resolved = resolve_host().expect("host policy resolves");
    assert_eq!(runner.policy(), &resolved);
    assert_eq!(
        runner.policy_digest(),
        crate::runner::policy::runner_policy_sha256(&resolved)
    );
}

#[test]
fn environment_composition_fixtures() {
    struct Fixture {
        name: &'static str,
        role: ExecutionRole,
        agent: Option<AgentId>,
        overlay: Vec<(String, String)>,
        expect: Vec<(&'static str, Option<&'static str>)>,
    }

    let fixtures = vec![
        Fixture {
            name: "a gate inherits the base and is handed no credential location",
            role: ExecutionRole::Gate,
            agent: None,
            overlay: Vec::new(),
            expect: vec![
                ("PATH", Some("/usr/bin:/bin")),
                ("HOME", Some("/home/upstroke")),
                ("LANG", Some("C.UTF-8")),
                ("UPSTROKE_RUN", Some("01ABCDEF")),
                ("CLAUDE_CONFIG_DIR", None),
                ("COPILOT_HOME", None),
                ("CODEX_HOME", None),
            ],
        },
        Fixture {
            name: "a gate that names an agent is still handed no credential location",
            role: ExecutionRole::Gate,
            agent: Some(AgentId::new(codex::ADAPTER_ID)),
            overlay: Vec::new(),
            expect: vec![
                ("PATH", Some("/usr/bin:/bin")),
                ("CODEX_HOME", None),
                ("CLAUDE_CONFIG_DIR", None),
                ("COPILOT_HOME", None),
            ],
        },
        Fixture {
            name: "an overlay key absent from the base is added",
            role: ExecutionRole::Implement,
            agent: Some(AgentId::new(claude::ADAPTER_ID)),
            overlay: vec![(
                "CLAUDE_CODE_MAX_OUTPUT_TOKENS".to_owned(),
                "8000".to_owned(),
            )],
            expect: vec![
                ("CLAUDE_CODE_MAX_OUTPUT_TOKENS", Some("8000")),
                ("CLAUDE_CONFIG_DIR", Some("/home/upstroke/.claude")),
                ("PATH", Some("/usr/bin:/bin")),
                ("CODEX_HOME", None),
                ("COPILOT_HOME", None),
            ],
        },
        Fixture {
            name: "an overlay key present in the base overrides it",
            role: ExecutionRole::Review,
            agent: Some(AgentId::new(codex::ADAPTER_ID)),
            overlay: vec![("LANG".to_owned(), "en_GB.UTF-8".to_owned())],
            expect: vec![
                ("LANG", Some("en_GB.UTF-8")),
                ("CODEX_HOME", Some("/home/upstroke/.codex")),
                ("CLAUDE_CONFIG_DIR", None),
                ("COPILOT_HOME", None),
                ("PATH", Some("/usr/bin:/bin")),
                ("HOME", Some("/home/upstroke")),
                ("USERPROFILE", Some("C:\\Users\\upstroke")),
            ],
        },
        Fixture {
            name: "the shell probe binds no agent and gets the base minus every credential",
            role: ExecutionRole::Probe(ProbeTarget::Shell),
            agent: None,
            overlay: Vec::new(),
            expect: vec![
                ("PATH", Some("/usr/bin:/bin")),
                ("HOME", Some("/home/upstroke")),
                ("LANG", Some("C.UTF-8")),
                ("CODEX_HOME", None),
                ("CLAUDE_CONFIG_DIR", None),
                ("COPILOT_HOME", None),
            ],
        },
        Fixture {
            name: "an agent probe composes what the worker will compose",
            role: ExecutionRole::Probe(ProbeTarget::Agent(AgentId::new(copilot::ADAPTER_ID))),
            agent: Some(AgentId::new(copilot::ADAPTER_ID)),
            overlay: vec![("COPILOT_MODEL".to_owned(), "gpt-x".to_owned())],
            expect: vec![
                ("COPILOT_HOME", Some("/home/upstroke/.copilot")),
                ("COPILOT_MODEL", Some("gpt-x")),
                ("CODEX_HOME", None),
                ("CLAUDE_CONFIG_DIR", None),
            ],
        },
        Fixture {
            name: "an unknown agent has no credential location and that is not an error",
            role: ExecutionRole::Implement,
            agent: Some(AgentId::new("gemini")),
            overlay: Vec::new(),
            expect: vec![
                ("PATH", Some("/usr/bin:/bin")),
                ("CLAUDE_CONFIG_DIR", None),
                ("COPILOT_HOME", None),
                ("CODEX_HOME", None),
            ],
        },
    ];

    let roles: BTreeSet<String> = fixtures.iter().map(|f| f.role.label()).collect();
    let agents: BTreeSet<Option<String>> = fixtures
        .iter()
        .map(|f| f.agent.as_ref().map(|a| a.as_str().to_owned()))
        .collect();
    let overlay_sizes: BTreeSet<usize> = fixtures.iter().map(|f| f.overlay.len()).collect();
    let overlay_keys: BTreeSet<String> = fixtures
        .iter()
        .flat_map(|f| f.overlay.iter().map(|(k, _)| k.clone()))
        .collect();
    assert_eq!(roles.len(), 5, "every role, both probe targets");
    assert_eq!(agents.len(), 5, "none, claude-code, codex, copilot, gemini");
    assert_eq!(overlay_sizes.len(), 2, "empty and non-empty overlays");
    assert_eq!(overlay_keys.len(), 3, "three distinct overlay keys");

    for case in KeyCase::ALL {
        let environment = HostEnvironment::with_base(synthetic_base(), *case);
        for fixture in &fixtures {
            let composed = environment
                .compose(
                    &fixture.role,
                    fixture.agent.as_ref(),
                    None,
                    &fixture.overlay,
                )
                .unwrap_or_else(|error| panic!("{} ({case:?}) was refused: {error}", fixture.name));
            for (key, expected) in &fixture.expect {
                assert_eq!(
                    value(&composed, key, *case).map(|v| v.to_string_lossy().into_owned()),
                    expected.map(str::to_owned),
                    "{} ({case:?}): {key}",
                    fixture.name
                );
            }
            let mut seen: Vec<&OsString> = Vec::new();
            for (name, _) in &composed {
                assert!(
                    !seen.iter().any(|other| case.same_key(other, name)),
                    "{} ({case:?}): `{}` appears twice",
                    fixture.name,
                    name.to_string_lossy()
                );
                seen.push(name);
            }
        }
    }
}

#[test]
fn a_reserved_key_the_base_does_not_carry_is_not_supplied() {
    let environment =
        HostEnvironment::with_base(vec![(os("PATH"), os("/usr/bin"))], KeyCase::Sensitive);
    let composed = environment
        .compose(&ExecutionRole::Gate, None, None, &[])
        .expect("compose");
    assert_eq!(
        value(&composed, "PATH", KeyCase::Sensitive),
        Some(OsStr::new("/usr/bin"))
    );
    assert_eq!(value(&composed, "HOME", KeyCase::Sensitive), None);
    assert_eq!(value(&composed, "USERPROFILE", KeyCase::Sensitive), None);
}

#[test]
fn a_reserved_key_in_the_overlay_is_a_preflight_error() {
    let expected_reserved = [
        "PATH",
        "HOME",
        "USERPROFILE",
        "CLAUDE_CONFIG_DIR",
        "COPILOT_HOME",
        "CODEX_HOME",
    ];
    assert_eq!(
        reserved_keys(),
        expected_reserved,
        "the reserved set moved away from the one DESIGN.md and capacity.rs name"
    );

    for case in KeyCase::ALL {
        let environment = HostEnvironment::with_base(synthetic_base(), *case);
        for key in expected_reserved {
            for role in ExecutionRole::all() {
                let overlay = vec![(key.to_owned(), "/tmp/hijacked".to_owned())];
                let error = environment
                    .compose(
                        &role,
                        Some(&AgentId::new(claude::ADAPTER_ID)),
                        None,
                        &overlay,
                    )
                    .expect_err(&format!("{key} was accepted for {role} ({case:?})"));
                let message = error.to_string();
                assert!(
                    message.contains(key),
                    "the refusal must name the key: {message}"
                );
            }
        }
    }
}

#[test]
fn a_reserved_key_is_refused_at_every_position_in_the_overlay() {
    const HARMLESS: [&str; 3] = ["UPSTROKE_ALPHA", "UPSTROKE_BETA", "UPSTROKE_GAMMA"];
    let agent = AgentId::new(claude::ADAPTER_ID);
    let mut refusals = 0_usize;
    for case in KeyCase::ALL {
        let environment = HostEnvironment::with_base(synthetic_base(), *case);
        let harmless: Vec<(String, String)> = HARMLESS
            .iter()
            .chain(std::iter::once(&"UPSTROKE_DELTA"))
            .map(|key| ((*key).to_owned(), "harmless".to_owned()))
            .collect();
        environment
            .compose(&ExecutionRole::Implement, Some(&agent), None, &harmless)
            .expect("four harmless pairs compose");

        for key in reserved_keys() {
            for position in 0..=HARMLESS.len() {
                let mut overlay: Vec<(String, String)> = HARMLESS
                    .iter()
                    .map(|key| ((*key).to_owned(), "harmless".to_owned()))
                    .collect();
                overlay.insert(position, (key.to_owned(), "/tmp/hijacked".to_owned()));
                assert_eq!(overlay.len(), 4);
                let error = environment
                    .compose(&ExecutionRole::Implement, Some(&agent), None, &overlay)
                    .expect_err(&format!(
                        "{key} at position {position} of {} was accepted ({case:?})",
                        overlay.len()
                    ));
                assert!(
                    error.to_string().contains(key),
                    "the refusal must name the key: {error}"
                );
                refusals += 1;
            }
        }
    }
    assert_eq!(refusals, 6 * 4 * KeyCase::ALL.len());
}

#[test]
fn an_overlay_that_restates_a_reserved_key_with_the_runners_own_value_is_still_refused() {
    for case in KeyCase::ALL {
        let environment = HostEnvironment::with_base(synthetic_base(), *case);
        let agent = AgentId::new(codex::ADAPTER_ID);
        let mut equal_values = 0_usize;
        for key in reserved_keys() {
            let ours = environment
                .lookup(key)
                .unwrap_or_else(|| panic!("the synthetic base carries {key}"))
                .to_string_lossy()
                .into_owned();
            let overlay = vec![(key.to_owned(), ours.clone())];
            for role in ExecutionRole::all() {
                let error = environment
                    .compose(&role, Some(&agent), None, &overlay)
                    .expect_err(&format!(
                        "{role} ({case:?}) accepted an overlay restating {key}={ours}"
                    ));
                assert!(error.to_string().contains(key), "{error}");
            }
            equal_values += 1;
        }
        assert_eq!(
            equal_values, 6,
            "all six reserved keys, each at its own value"
        );
    }
}

#[test]
fn windows_treats_reserved_keys_case_insensitively_and_unix_does_not() {
    let overlay = vec![("Path".to_owned(), "C:\\hijack".to_owned())];

    let insensitive = HostEnvironment::with_base(synthetic_base(), KeyCase::Insensitive);
    assert!(
        insensitive.preflight(&overlay).is_err(),
        "`Path` is `PATH` on Windows and must be refused"
    );

    let sensitive = HostEnvironment::with_base(synthetic_base(), KeyCase::Sensitive);
    assert!(
        sensitive.preflight(&overlay).is_ok(),
        "`Path` and `PATH` are two variables on Unix"
    );
    let composed = insensitive
        .compose(
            &ExecutionRole::Gate,
            None,
            None,
            &[("lang".to_owned(), "de".to_owned())],
        )
        .expect("compose");
    assert_eq!(
        composed
            .iter()
            .filter(|(name, _)| name.to_string_lossy().eq_ignore_ascii_case("LANG"))
            .count(),
        1,
        "`lang` and `LANG` are one variable on Windows"
    );
    let composed = sensitive
        .compose(
            &ExecutionRole::Gate,
            None,
            None,
            &[("lang".to_owned(), "de".to_owned())],
        )
        .expect("compose");
    assert_eq!(
        composed
            .iter()
            .filter(|(name, _)| name.to_string_lossy().eq_ignore_ascii_case("LANG"))
            .count(),
        2,
        "`lang` and `LANG` are two variables on Unix"
    );
}

#[test]
fn probe_and_execution_compose_the_same_environment() {
    let environment = HostEnvironment::with_base(synthetic_base(), KeyCase::current());
    let agent = AgentId::new(claude::ADAPTER_ID);
    let overlay = vec![(
        "CLAUDE_CODE_MAX_OUTPUT_TOKENS".to_owned(),
        "8000".to_owned(),
    )];
    let probe = environment
        .compose(
            &ExecutionRole::Probe(ProbeTarget::Agent(agent.clone())),
            Some(&agent),
            None,
            &overlay,
        )
        .expect("probe composes");
    let execution = environment
        .compose(&ExecutionRole::Implement, Some(&agent), None, &overlay)
        .expect("execution composes");
    assert_eq!(probe, execution);
}

pub(super) fn dumped_environment(runner: &HostRunner, request: &RunnerRequest) -> Vec<String> {
    let output = runner.run_blocking(request).expect("run the dump helper");
    assert_eq!(output.code, Some(0), "{output:?}");
    let body = output
        .stdout
        .split("<<ENV")
        .nth(1)
        .expect("the dump helper never ran")
        .split("ENV>>")
        .next()
        .expect("the dump was never terminated");
    body.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

pub(super) fn dump_command(overlay: &[(&str, &str)]) -> CommandSpec {
    let mut env = vec![("UPSTROKE_ENV_DUMP".to_owned(), "1".to_owned())];
    env.extend(
        overlay
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned())),
    );
    CommandSpec {
        program: std::env::current_exe()
            .expect("test executable")
            .to_string_lossy()
            .into_owned(),
        args: vec![
            "environment_dump_helper".to_owned(),
            "--ignored".to_owned(),
            "--nocapture".to_owned(),
        ],
        env,
        stdin: Vec::new(),
        settings_file: None,
    }
}

pub(super) fn received_common_dir(runner: &HostRunner, request: &RunnerRequest) -> Vec<String> {
    let prefix = format!("{COMMON_DIR}=");
    dumped_environment(runner, request)
        .into_iter()
        .filter(|entry| entry.starts_with(&prefix))
        .collect()
}

// `SWEEP-HOST-ENVIRONMENT-001`: `HostEnvironment` does not implement `Clone`. No caller clones
// the value (`HostRunner` owns the only field of that type and never clones it), so a `Clone`
// on a struct holding the whole environment `Vec` would be an unexplained non-trivial clone
// under §6. The check below is made by the trait system, not by reading source text.
// `CloneProbe<T>` has an inherent associated const `IMPLEMENTS_CLONE = true` that exists only
// when `T: Clone`; the blanket `DoesNotImplementClone` supplies `false` for every `T`. An
// inherent associated item shadows a trait one of the same name, so
// `<CloneProbe<T>>::IMPLEMENTS_CLONE` is `true` exactly when `T: Clone`, whatever the spelling:
// one derive attribute, a `#[derive(Clone)]` stacked above `#[derive(Debug)]`, or a hand-written
// `impl Clone`. Comments and string literals in `environment.rs` are invisible to it. This test
// deliberately does not read an explanation beside the derive: a justified `Clone` (§6: an owned
// snapshot or a transfer to another task, explained beside the derive) returns only by replacing
// the assertion in `host_environment_does_not_implement_clone` together with that explanation.
trait DoesNotImplementClone {
    const IMPLEMENTS_CLONE: bool = false;
}

impl<T: ?Sized> DoesNotImplementClone for T {}

struct CloneProbe<T: ?Sized>(PhantomData<T>);

impl<T: Clone> CloneProbe<T> {
    const IMPLEMENTS_CLONE: bool = true;
}

#[test]
#[expect(
    clippy::assertions_on_constants,
    reason = "the probe is decided by the trait system at compile time; the test exists to \
              report the answer under its own name with the diagnostic below"
)]
fn host_environment_does_not_implement_clone() {
    assert!(
        !<CloneProbe<HostEnvironment>>::IMPLEMENTS_CLONE,
        "`HostEnvironment` implements `Clone` again; no call site in the tree clones one, and a \
         clone of the whole environment is unexplained under §6 (SWEEP-HOST-ENVIRONMENT-001). A \
         justified `Clone` needs its owned-snapshot or cross-task-transfer explanation beside the \
         derive and a deliberate replacement of this assertion."
    );
}

#[test]
#[expect(
    clippy::assertions_on_constants,
    reason = "positive and negative controls of a compile-time probe are constants by design"
)]
fn the_clone_probe_reports_the_trait_however_it_was_implemented() {
    #[derive(Debug)]
    struct DebugOnly;

    #[derive(Debug, Clone)]
    struct DerivedInOneAttribute;

    #[derive(Clone)]
    // Deliberately a second attribute: the shape a nearest-derive-line scan misses.
    #[derive(Debug)]
    struct DerivedInStackedAttributes;

    #[derive(Debug)]
    struct ImplementedByHand;

    impl Clone for ImplementedByHand {
        fn clone(&self) -> Self {
            Self
        }
    }

    assert!(!<CloneProbe<DebugOnly>>::IMPLEMENTS_CLONE);
    assert!(<CloneProbe<DerivedInOneAttribute>>::IMPLEMENTS_CLONE);
    assert!(<CloneProbe<DerivedInStackedAttributes>>::IMPLEMENTS_CLONE);
    assert!(<CloneProbe<ImplementedByHand>>::IMPLEMENTS_CLONE);
    assert!(<CloneProbe<KeyCase>>::IMPLEMENTS_CLONE);
    assert!(!<CloneProbe<HostRunner>>::IMPLEMENTS_CLONE);
}
