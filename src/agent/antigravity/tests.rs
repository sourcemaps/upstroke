#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

#[cfg(test)]
mod suite {
    use std::path::Path;
    use std::sync::mpsc::{Sender, channel};

    use serde_json::{Value, json};

    use super::super::*;
    use crate::agent::AuthState;
    use crate::ir::WorkerProfile;
    use crate::runner::contract::tests::InlineRunner;
    use crate::runner::{RunnerError, RunnerRequest};

    const HELP: &str = concat!(
        "Usage of agy:\n",
        "  --disable-slash-commands        Disable slash command and skill expansion ",
        "in print mode\n",
        "  --effort                        Reasoning effort for the current CLI session ",
        "(none|low|medium|high|xhigh|max)\n",
        "  --input-format                  Input format for print mode (text, stream-json). ",
        "stream-json reads one NDJSON message per line from stdin and runs a turn for each; ",
        "it requires --output-format stream-json (default text)\n",
        "  --model                         Model for the current CLI session\n",
        "  --output-format                 Output format for print mode ",
        "(text, json, stream-json) (default text)\n",
        "  --resume                        Alias for --conversation\n",
        "  --settings                      Settings for this session only, never saved: ",
        "a JSON object of settings.json keys, inline or as a file path\n",
        "\nAvailable subcommands:\n",
        "  acp             Start the Agent Client Protocol (ACP) stdio server\n",
        "  models          List available models\n",
    );

    struct ScriptedAgy {
        version: Option<ProcessOutput>,
        help: ProcessOutput,
        asked: Sender<RunnerRequest>,
    }

    impl InlineRunner for ScriptedAgy {
        fn run_inline(&self, request: &RunnerRequest) -> Result<ProcessOutput, RunnerError> {
            self.asked
                .send(request.clone())
                .expect("the test still holds the receiver");
            assert_eq!(request.command.program, "agy");
            let answer = match request.command.args.join(" ").as_str() {
                "--version" => self.version.clone(),
                "--help" => Some(self.help.clone()),
                other => panic!("`agy {other}` is not scripted"),
            };
            answer.ok_or_else(|| {
                let cause = UpstrokeError::Agent {
                    message: "nothing of that name is in this boundary".to_owned(),
                };
                RunnerError::never_started(&request.invocation, cause)
            })
        }
    }

    fn answered(stdout: &str, stderr: &str) -> ProcessOutput {
        ProcessOutput {
            code: Some(0),
            stdout: stdout.to_owned(),
            stderr: stderr.to_owned(),
            duration: Duration::from_millis(7),
            timed_out: false,
            output_limited: false,
        }
    }

    fn known_version() -> Option<ProcessOutput> {
        Some(answered("1.5.30\n", ""))
    }

    fn certified() -> Caps {
        Caps {
            version: "1.5.30".to_owned(),
            json_output: true,
            session_resume: true,
            cost_reporting: false,
            read_only_mode: true,
            acp: true,
            model_list: true,
        }
    }

    fn probe(
        version: Option<ProcessOutput>,
        help: ProcessOutput,
    ) -> (Result<Caps, UpstrokeError>, Vec<RunnerRequest>) {
        let (asked, requests) = channel();
        let agy = ScriptedAgy {
            version,
            help,
            asked,
        };
        let caps = AntigravityAdapter.probe(&agy);
        (caps, requests.try_iter().collect())
    }

    fn refusal(version: Option<ProcessOutput>, help: ProcessOutput, asked: usize) -> String {
        let (caps, requests) = probe(version, help);
        assert_eq!(requests.len(), asked, "a refused probe asks nothing more");
        caps.expect_err("this probe must be refused").to_string()
    }

    fn assert_missing(help: &str, missing: &str) {
        let message = refusal(known_version(), answered("", help), 2);
        assert!(message.contains("agy 1.5.30 does not"), "{message}");
        let expected = format!("this adapter requires: {missing}. Refusing");
        assert!(message.contains(&expected), "{message}");
    }

    fn assert_certified(help: &str) {
        let (caps, _) = probe(known_version(), answered("", help));
        assert_eq!(caps.expect("this help certifies"), certified(), "{help}");
    }

    #[test]
    fn the_version_and_help_probes_carry_distinct_identities_in_order() {
        assert_ne!(probe_ordinal::VERSION, probe_ordinal::HELP);
        let (caps, requests) = probe(known_version(), answered("", HELP));
        caps.expect("the scripted CLI certifies");
        let ids: Vec<String> = requests
            .iter()
            .map(|request| request.invocation.render())
            .collect();
        assert_eq!(ids, ["p.agent-antigravity.o0", "p.agent-antigravity.o1"]);
        let flags: Vec<String> = requests
            .iter()
            .map(|request| request.command.args.join(" "))
            .collect();
        assert_eq!(flags, ["--version", "--help"]);
    }

    #[test]
    fn help_printed_only_on_stderr_certifies_the_cli() {
        for help in [
            answered("", HELP),
            answered(" \n", HELP),
            answered(HELP, "a warning"),
        ] {
            let (caps, _) = probe(known_version(), help);
            assert_eq!(caps.expect("this help certifies"), certified());
        }

        let renamed = HELP
            .replace("  acp ", "  agent ")
            .replace("  models ", "  plugin ");
        let (caps, _) = probe(known_version(), answered("", &renamed));
        let caps = caps.expect("neither subcommand is required");
        assert!(!caps.acp && !caps.model_list, "{caps:?}");
    }

    #[test]
    fn a_boundary_without_the_cli_is_refused_by_name() {
        let message = refusal(None, answered("", HELP), 1);
        for said in [
            "`agy` could not be executed by the runner this run uses",
            "nothing of that name is in this boundary",
            "installed inside the boundary that executes it",
            INSTALL_HINT,
        ] {
            assert!(message.contains(said), "{message}");
        }
    }

    fn unfinished(stdout: &str, stderr: &str) -> [(ProcessOutput, &'static str); 4] {
        let out = || answered(stdout, stderr);
        let (mut limited, mut late, mut failed, mut killed) = (out(), out(), out(), out());
        limited.output_limited = true;
        late.timed_out = true;
        failed.code = Some(2);
        killed.code = None;
        [
            (limited, "exceeded the output limit"),
            (late, "timed out"),
            (failed, "exited with Some(2)"),
            (killed, "exited with None"),
        ]
    }

    #[test]
    fn a_probe_command_that_does_not_finish_cleanly_is_refused() {
        for (version, why) in unfinished("1.5.30\n", "") {
            let message = refusal(Some(version), answered("", HELP), 1);
            let expected = format!("`agy` --version {why}");
            assert!(message.contains(&expected), "{message}");
        }
        for (help, why) in unfinished("", HELP) {
            let message = refusal(known_version(), help, 2);
            let expected = format!("`agy` --help {why}");
            assert!(message.contains(&expected), "{message}");
        }
    }

    #[test]
    fn a_probe_command_that_prints_nothing_is_refused() {
        for silent in [answered("", "1.5.30"), answered(" \n", "")] {
            let message = refusal(Some(silent), answered("", HELP), 1);
            assert!(message.contains("printed no version"), "{message}");
        }
        for silent in [answered("", ""), answered(" \n", "\n")] {
            let message = refusal(known_version(), silent, 2);
            assert!(message.contains("--help printed nothing"), "{message}");
        }
    }

    #[test]
    fn help_without_a_required_flag_is_refused_by_name() {
        for (flag, also) in [
            ("--output-format", ", --output-format stream-json"),
            ("--input-format", ", --input-format text"),
            ("--disable-slash-commands", ""),
            ("--model", ""),
            (
                "--effort",
                ", --effort low, --effort medium, --effort high, --effort xhigh, --effort max",
            ),
            ("--settings", ""),
            ("--resume", ""),
        ] {
            let help = HELP.replace(flag, "--other");
            assert_missing(&help, &format!("{flag}{also}"));
        }
        for level in ["low", "medium", "high", "xhigh", "max"] {
            let narrowed = HELP.replace(&format!("|{level}"), "");
            assert_missing(&narrowed, &format!("--effort {level}"));
        }
    }

    #[test]
    fn an_option_must_advertise_its_value_in_its_own_block() {
        let narrowed = HELP.replace("(text, json, stream-json)", "(text, json)");
        assert!(narrowed.contains("requires --output-format stream-json"));
        assert_missing(&narrowed, "--output-format stream-json");
        let wrapped = narrowed.replace("requires --output", "requires\n        --output");
        assert_missing(&wrapped, "--output-format stream-json");
        let reference = "json), like\n        --input-format stream-json";
        let borrowed = HELP.replace("json, stream-json)", reference);
        assert_missing(&borrowed, "--output-format stream-json");

        let no_text = HELP
            .replace("(text, stream-json)", "(stream-json)")
            .replace("stream-json (default text)", "stream-json");
        assert_missing(&no_text, "--input-format text");

        let own_block = HELP.replace("Output format", "\n        Output format");
        validate_help("1.5.30", &own_block).expect("a wrapped description is the option's own");
    }

    #[test]
    fn a_longer_name_does_not_advertise_the_value_inside_it() {
        for longer in ["stream-json_v2", "my_stream-json"] {
            let renamed = format!("(text, json, {longer})");
            let help = HELP.replace("(text, json, stream-json)", &renamed);
            assert_missing(&help, "--output-format stream-json");
        }
        assert_missing(&HELP.replace("|max)", "|max_2)"), "--effort max");
    }

    #[test]
    fn only_an_item_of_the_first_parenthesised_list_advertises_a_value() {
        let listed = "(text, json, stream-json) (default text)";
        for described in [
            "(text, json); stream-json was removed",
            "(text, json) (default stream-json)",
            "stream-json was removed (text, json)",
            "(text, json, once stream-json)",
            "(text, json, stream-json",
            "(text, json,\n  stream-json)",
            "(text, json,\n        --input-format, stream-json)",
        ] {
            let help = HELP.replace(listed, described);
            assert_missing(&help, "--output-format stream-json");
        }

        let only_the_default = HELP.replace("(text, stream-json)", "(stream-json)");
        assert!(only_the_default.contains("stream-json (default text)"));
        assert_missing(&only_the_default, "--input-format text");
    }

    #[test]
    fn a_list_wrapped_across_lines_advertises_its_values() {
        for wrapped in [
            "\n        (text, json, stream-json)",
            "(text, json,\n        stream-json)",
            "(text,\n   json,\n        stream-json\n    )",
        ] {
            assert_certified(&HELP.replace("(text, json, stream-json)", wrapped));
        }
        assert_certified(&HELP.replace("medium|high", "medium|\n        high"));
    }

    #[test]
    fn an_option_is_declared_by_each_comma_separated_name_that_opens_its_entry() {
        let named = |names: &str| HELP.replace("  --model ", &format!("  {names} "));
        for names in [
            "-m, --model",
            "-m,--model",
            "--model, -m",
            "-m, --llm, --model=NAME",
            "-m, --model: NAME",
        ] {
            assert_certified(&named(names));
        }
        for names in [
            "--other --model",
            "--other, name, --model",
            "--other NAME, --model",
            "--other=NAME, --model",
        ] {
            assert_missing(&named(names), "--model");
        }
        assert_certified(&HELP.replace("  --output-format ", "  -o, --output-format "));
    }

    #[test]
    fn a_mention_in_another_options_description_declares_nothing() {
        let renamed = HELP
            .replace("--resume ", "--reopen ")
            .replace("Model for", "With --resume, the model for");
        let wrapped = HELP
            .replace("  --output-format ", "  --format ")
            .replace("requires --output", "requires\n        --output");
        let levels = "Like --effort (low|medium|high|xhigh|max), disable";
        let narrowed = HELP.replace("|xhigh", "").replace("Disable", levels);
        for (help, missing) in [
            (renamed, "--resume"),
            (wrapped, "--output-format, --output-format stream-json"),
            (narrowed, "--effort xhigh"),
        ] {
            let mentioned = |flag: &&str| crate::agent::advertises_flag(&help, flag);
            assert!(REQUIRED_FLAGS.iter().all(mentioned), "{help}");
            assert_eq!(crate::agent::missing_effort_levels(&help), [], "{help}");
            assert_missing(&help, missing);
        }
    }

    /// A path where nothing can be, because it lies below a scratch tree that this process made
    /// under a new name and has removed again; made once, so two runs name the same checkout.
    static ABSENT_CHECKOUT: std::sync::LazyLock<PathBuf> = std::sync::LazyLock::new(|| {
        crate::workspace_manager::fixture::scratch("absent-checkout")
            .path()
            .join("checkout")
    });

    fn task_run(permissions: PermissionMode) -> TaskRun {
        TaskRun {
            prompt: "Do the thing.".to_owned(),
            profile: WorkerProfile {
                name: "impl-mid".to_owned(),
                agent: ADAPTER_ID.to_owned(),
                model: "gemini-4-carbon".to_owned(),
                pool: "antigravity".to_owned(),
                permissions,
                effort: Some(Effort::Medium),
                max_turns: Some(30),
                extra_args: Vec::new(),
            },
            workspace: ABSENT_CHECKOUT.clone(),
            gate_cmds: vec!["cargo test".to_owned()],
            resume_session: None,
            settings_path: None,
        }
    }

    fn built(run: &TaskRun) -> Vec<String> {
        build_args(run).expect("this run builds")
    }

    fn flags_and_settings(run: &TaskRun) -> (Vec<String>, Value) {
        let mut args = built(run);
        let settings = args.pop().expect("an argument vector is never empty");
        let settings = serde_json::from_str(&settings).expect("the settings are JSON");
        (args, settings)
    }

    /// The deny rules of an edit run in `checkout`, on this machine.
    fn denials(checkout: &Path) -> Vec<String> {
        let names = [
            ".agents",
            ".agent",
            "_agents",
            "_agent",
            ".gemini",
            ".git",
            ".gitmodules",
        ];
        let upstroke = crate::util::user_upstroke_dir().expect("a home folder is set");
        let home = upstroke
            .parent()
            .expect("the folder lies in the home folder");
        let mut rules = [
            "command(curl)",
            "command(wget)",
            "mcp(*)",
            "read_url(*)",
            "execute_url(*)",
        ]
        .map(str::to_owned)
        .to_vec();
        rules.extend(names.map(|name| format!("write_file({name})")));
        rules.extend(names.map(|name| written(&checkout.join(name))));
        rules.push(written(
            &home
                .join(".gemini")
                .join("antigravity-cli")
                .join("worktrees"),
        ));
        rules.push(written(&std::env::temp_dir()));
        let system = "write_file(/tmp)".to_owned();
        if cfg!(unix) && !rules.contains(&system) {
            rules.push(system);
        }
        rules
    }

    /// `path` as a deny rule names it: with nothing after its last name.
    fn written(path: &Path) -> String {
        let text = path.to_str().expect("this machine's folders are UTF-8");
        format!(
            "write_file({})",
            text.trim_end_matches(std::path::MAIN_SEPARATOR)
        )
    }

    #[test]
    fn an_edit_run_is_granted_exactly_its_gate_commands() {
        let mut run = task_run(PermissionMode::Edit);
        let (flags, settings) = flags_and_settings(&run);
        let expected = "--output-format stream-json --input-format text --disable-slash-commands \
                        --model gemini-4-carbon --effort medium --settings";
        assert_eq!(flags, expected.split(' ').collect::<Vec<_>>());
        let mut expected = json!({
            "toolPermission": "request-review",
            "agentMode": "accept-edits",
            "allowNonWorkspaceAccess": false,
            "permissions": {
                "allow": ["command(cargo test)"],
                "deny": denials(&run.workspace),
            },
        });
        assert_eq!(settings, expected);

        run.gate_cmds.clear();
        expected["permissions"]["allow"] = json!([]);
        assert_eq!(flags_and_settings(&run).1, expected);
    }

    #[cfg(unix)]
    #[test]
    fn an_edit_run_may_write_neither_in_the_cli_folder_of_worktrees_nor_in_a_temporary_folder() {
        let checkout = Path::new("/private root/tasks/a*)\nb");
        let from_checkout = [
            "command(curl)",
            "command(wget)",
            "mcp(*)",
            "read_url(*)",
            "execute_url(*)",
            "write_file(.agents)",
            "write_file(.agent)",
            "write_file(_agents)",
            "write_file(_agent)",
            "write_file(.gemini)",
            "write_file(.git)",
            "write_file(.gitmodules)",
            "write_file(/private root/tasks/a*)\nb/.agents)",
            "write_file(/private root/tasks/a*)\nb/.agent)",
            "write_file(/private root/tasks/a*)\nb/_agents)",
            "write_file(/private root/tasks/a*)\nb/_agent)",
            "write_file(/private root/tasks/a*)\nb/.gemini)",
            "write_file(/private root/tasks/a*)\nb/.git)",
            "write_file(/private root/tasks/a*)\nb/.gitmodules)",
            "write_file(/home/someone/.gemini/antigravity-cli/worktrees)",
        ];
        for (home, temporary, last) in [
            ("/home/someone", "/tmp", &["write_file(/tmp)"][..]),
            ("/home/someone/", "/tmp/", &["write_file(/tmp)"]),
            (
                "/home//someone",
                "/var/scratch/",
                &["write_file(/var/scratch)", "write_file(/tmp)"],
            ),
        ] {
            let denied = edit_denials(checkout, Some(Path::new(home)), Path::new(temporary))
                .expect("every path can be named");
            assert_eq!(
                denied,
                [&from_checkout[..], last].concat(),
                "{home}, {temporary}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_edit_run_with_a_folder_no_rule_can_name_is_refused() {
        use std::os::unix::ffi::OsStrExt as _;

        let bytes = Path::new(std::ffi::OsStr::from_bytes(b"/a\xffb"));
        let (checkout, home, temporary) = (
            Path::new("/checkout"),
            Path::new("/home"),
            Path::new("/tmp"),
        );
        let worktrees = ".gemini/antigravity-cli/worktrees";
        for (checkout, home, temporary, named) in [
            (
                Path::new("a/checkout"),
                Some(home),
                temporary,
                "a/checkout/.agents".into(),
            ),
            (bytes, Some(home), temporary, bytes.join(".agents")),
            (checkout, None, temporary, PathBuf::from(worktrees)),
            (checkout, Some(Path::new("")), temporary, worktrees.into()),
            (
                checkout,
                Some(Path::new("home")),
                temporary,
                Path::new("home").join(worktrees),
            ),
            (checkout, Some(bytes), temporary, bytes.join(worktrees)),
            (checkout, Some(home), Path::new(""), PathBuf::new()),
            (checkout, Some(home), Path::new("scratch"), "scratch".into()),
            (checkout, Some(home), bytes, bytes.to_path_buf()),
        ] {
            let Err(UpstrokeError::Refused { message }) = edit_denials(checkout, home, temporary)
            else {
                panic!("a rule that names nothing keeps the file tools out of nothing: {named:?}");
            };
            assert_eq!(message, format!("{}.", unnameable(&named)));
        }
    }

    #[cfg(unix)]
    fn unnameable(path: &Path) -> String {
        format!(
            "an Antigravity worker cannot edit files here: its file tools must stay out of \
             {path:?}, and no rule can name that path, because it is not absolute or not UTF-8. \
             Antigravity can still review. Change the path (`HOME` and `TMPDIR` set two of \
             these), or pin another agent for this tier (`[[pins]]`), and start a new run"
        )
    }

    #[cfg(unix)]
    #[test]
    fn a_run_whose_checkouts_would_lie_in_a_closed_folder_is_closed_to_workers() {
        use std::os::unix::ffi::OsStrExt as _;

        use crate::workspace_manager::fixture::{create_dir, link_directory, scratch};

        let tree = scratch("antigravity-closed-root");
        let (real, link) = (tree.path().join("real"), tree.path().join("link"));
        create_dir(&real.join("runs"));
        link_directory(&real, &link);
        let system = crate::rundir::scratch_tree::acquire(Path::new("/tmp"), "antigravity-closed")
            .expect("a folder below /tmp");
        let below = system.path().join("runs/1");
        create_dir(&below);
        let home = Path::new("/home/someone");
        let worktrees = home.join(".gemini/antigravity-cli/worktrees");
        let scratch = Path::new("/scratch");
        for (root, temporary, folder) in [
            (Path::new("/scratch"), scratch, scratch),
            (Path::new("/scratch/runs/1"), scratch, scratch),
            (&below, scratch, Path::new("/tmp")),
            (&worktrees.join("1"), scratch, &worktrees),
            (&real.join("runs"), &link, &link),
            (&link.join("runs"), &real, &real),
        ] {
            let folder = folder.display();
            let expected = format!(
                "an Antigravity worker cannot edit files here: its checkout would lie in \
                 `{folder}`, which its file tools may not write to. upstroke keeps its checkouts \
                 in `~/.upstroke`, or in the system's temporary folder if no home folder is set. \
                 Set `HOME` to a folder outside `{folder}`, or pin another agent for this tier \
                 (`[[pins]]`), and start a new run"
            );
            let on_the_host = closed_below(root, Some(home), temporary, true);
            assert_eq!(on_the_host, Some(expected));
            let in_a_container = closed_below(root, Some(home), temporary, false);
            assert_eq!(in_a_container, None, "{folder} is not the container's");
        }

        let runs = Path::new("/upstroke/runs");
        for outside in [runs, Path::new("/scratch-2/runs"), home] {
            for on_the_host in [true, false] {
                let why = closed_below(outside, Some(home), scratch, on_the_host);
                assert_eq!(why, None);
            }
        }
        let bytes = Path::new(std::ffi::OsStr::from_bytes(b"/a\xffb"));
        let relative = Path::new(".gemini/antigravity-cli/worktrees");
        for (root, home, temporary, named) in [
            (bytes, Some(home), scratch, bytes),
            (Path::new("runs"), Some(home), scratch, Path::new("runs")),
            (runs, None, scratch, relative),
            (runs, Some(home), Path::new(""), Path::new("")),
        ] {
            for on_the_host in [true, false] {
                let why = closed_below(root, home, temporary, on_the_host);
                assert_eq!(why, Some(unnameable(named)), "{on_the_host}");
            }
        }
    }

    #[test]
    fn a_read_only_run_may_neither_write_nor_run_commands() {
        let (_, settings) = flags_and_settings(&task_run(PermissionMode::ReadOnly));
        let expected = json!({
            "toolPermission": "request-review",
            "agentMode": "",
            "allowNonWorkspaceAccess": false,
            "permissions": {
                "allow": [],
                "deny": [
                    "write_file(*)",
                    "command(*)",
                    "mcp(*)",
                    "read_url(*)",
                    "execute_url(*)",
                ],
            },
        });
        assert_eq!(settings, expected, "an empty list replaces the user's own");
    }

    #[test]
    fn no_run_bypasses_permissions_or_takes_its_prompt_from_a_flag() {
        for permissions in [PermissionMode::Edit, PermissionMode::ReadOnly] {
            let args = built(&task_run(permissions));
            for flag in ["--dangerously-skip-permissions", "--mode", "--print", "-p"] {
                let emitted = args.iter().any(|arg| arg.split('=').next() == Some(flag));
                assert!(!emitted, "{permissions:?} emitted {flag}: {args:?}");
            }
        }
    }

    #[test]
    fn the_prompt_travels_on_stdin_and_not_in_the_built_command() {
        let run = task_run(PermissionMode::ReadOnly);
        assert_eq!(AntigravityAdapter.stdin_payload(&run), "Do the thing.");
        let spec = AntigravityAdapter.build(&run).expect("this run builds");
        assert!(spec.stdin.is_empty(), "the runner adds the payload");
        assert_eq!(spec.program, "agy");
        assert_eq!(spec.args, built(&run));
        assert!(!spec.args.contains(&run.prompt), "{spec:?}");
    }

    #[test]
    fn a_resumed_session_and_extra_arguments_follow_the_settings() {
        let mut run = task_run(PermissionMode::Edit);
        let mut expected = built(&run);
        assert!(!expected.contains(&"--resume".to_owned()), "{expected:?}");

        run.resume_session = Some("conversation-7".to_owned());
        expected.extend(["--resume", "conversation-7"].map(str::to_owned));
        assert_eq!(built(&run), expected);

        run.profile.extra_args = ["--log-file", "a log file", "", "--modeled", "model"]
            .map(str::to_owned)
            .to_vec();
        expected.extend_from_slice(&run.profile.extra_args);
        assert_eq!(built(&run), expected);
    }

    fn refused(run: &TaskRun) -> String {
        match AntigravityAdapter.build(run) {
            Err(UpstrokeError::Refused { message }) => message,
            other => panic!("this run was not refused: {other:?}"),
        }
    }

    /// The eight runs an attempt in `checkout` can be: a worker's and a reviewer's, fresh and
    /// resumed, each as `task_run` makes it and with no gate command and no turn limit.
    fn attempts(checkout: &Path) -> Vec<(String, TaskRun)> {
        let sessions = [("fresh", None), ("resumed", Some("conversation-7"))];
        let shapes = [("from task_run", false), ("no gate, no turn limit", true)];
        let mut attempts = Vec::new();
        for permissions in [PermissionMode::Edit, PermissionMode::ReadOnly] {
            for (resumed, session) in sessions {
                for (made, bare) in shapes {
                    let mut run = task_run(permissions);
                    run.workspace = checkout.to_path_buf();
                    run.resume_session = session.map(str::to_owned);
                    if bare {
                        run.gate_cmds.clear();
                        run.profile.max_turns = None;
                    }
                    attempts.push((format!("{permissions:?}, {resumed}, {made}"), run));
                }
            }
        }
        attempts
    }

    const NAMES: [&str; 4] = [".agents", ".agent", "_agents", "_agent"];

    fn answer(run: &TaskRun) -> String {
        match AntigravityAdapter.build(run) {
            Err(UpstrokeError::Refused { message }) => message,
            other => format!("not refused: {other:?}"),
        }
    }

    /// The refusal of a checkout for what it `holds`, which the CLI `does` something with.
    fn checkout_refusal(holds: &str, does: &str) -> String {
        format!(
            "A worker must not add or remove the entry named here unless its task says so. The \
             checkout{holds}. The Antigravity CLI {does}. The person running upstroke can remove \
             it from the repository, or select a different agent."
        )
    }

    fn holds(entry: &Path, does: &str) -> String {
        checkout_refusal(&format!(" holds {entry:?}"), does)
    }

    fn names_programs(entry: &Path) -> String {
        holds(entry, STARTS_PROGRAMS)
    }

    const STARTS_PROGRAMS: &str =
        "starts the programs such a folder names, outside the limits upstroke sets";
    const NAMES_A_FOLDER: &str =
        "starts the programs of the folder such a file names, outside the limits upstroke sets";
    const RUNS_GIT: &str = "runs Git in a checkout, and Git can then start programs that a \
                            submodule's own configuration names, outside the limits upstroke sets";

    /// What every command of this adapter carries in its environment, and nothing else.
    fn git_settings() -> Vec<(String, String)> {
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
        .into()
    }

    #[test]
    fn every_command_carries_the_same_git_settings() {
        use crate::workspace_manager::fixture::{scratch, write_file};

        let (caps, probes) = probe(known_version(), answered("", HELP));
        caps.expect("the scripted CLI certifies");
        let probes = probes.into_iter().map(|request| request.command);
        let mut commands: Vec<_> = probes
            .map(|command| ("a probe".to_owned(), command))
            .collect();
        assert_eq!(commands.len(), 2, "both probes");

        let tree = scratch("antigravity-git-settings");
        let checkout = tree.path();
        write_file(&checkout.join(".git"), b"gitdir: away");
        let no_worker = finds_another_spelling(checkout);
        for (attempt, run) in attempts(checkout) {
            if no_worker && run.profile.permissions == PermissionMode::Edit {
                assert_eq!(answer(&run), EDIT_REFUSAL, "{attempt}");
                continue;
            }
            let command = AntigravityAdapter
                .build(&run)
                .unwrap_or_else(|error| panic!("{attempt}: {error}"));
            commands.push((attempt, command));
        }
        assert_eq!(commands.len(), if no_worker { 6 } else { 10 });
        for (what, command) in commands {
            assert_eq!(command.env, git_settings(), "{what}");
        }
    }

    #[test]
    fn a_container_hands_the_git_settings_on() {
        use crate::runner::container::env::{BoundaryLayout, ContainerEnvironment, RoleScope};
        use crate::runner::{AgentId, ExecutionRole, ProbeTarget};

        let image = [
            ("PATH", "/usr/local/bin:/usr/bin:/bin"),
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_CONFIG_KEY_0", "core.hooksPath"),
            ("GIT_CONFIG_VALUE_0", "/image/hooks"),
        ]
        .map(|(name, value)| (name.to_owned(), value.to_owned()));
        let environment = ContainerEnvironment::from_image(image.into());
        let agent = AgentId::new(ADAPTER_ID);
        let overlay = command(&cli(), &["--version".to_owned()])
            .expect("the program's name is Unicode")
            .env;
        for role in [
            ExecutionRole::Implement,
            ExecutionRole::Review,
            ExecutionRole::Probe(ProbeTarget::Agent(agent.clone())),
        ] {
            let composed = environment
                .compose(
                    &RoleScope {
                        role: &role,
                        agent: Some(&agent),
                        volumes: &std::collections::BTreeMap::new(),
                        layout: &BoundaryLayout::new(),
                    },
                    &overlay,
                )
                .unwrap_or_else(|error| panic!("{role}: {error}"));
            let mut git: Vec<_> = composed
                .into_iter()
                .filter(|(name, _)| name.starts_with("GIT_CONFIG_"))
                .collect();
            git.sort();
            let mut expected = git_settings();
            expected.sort();
            assert_eq!(git, expected, "{role}: the adapter's, not the image's");
        }
    }

    /// Checks that no attempt in `checkout` is refused for what the checkout holds. An edit attempt
    /// is still refused for its file system where that finds `.git` by another spelling.
    fn assert_passes(shape: &str, checkout: &Path) {
        crate::workspace_manager::fixture::write_file(&checkout.join(".git"), b"gitdir: away");
        let refused = finds_another_spelling(checkout);
        for (attempt, run) in attempts(checkout) {
            if refused && run.profile.permissions == PermissionMode::Edit {
                assert_eq!(answer(&run), EDIT_REFUSAL, "{shape}: {attempt}");
            } else {
                let spec = AntigravityAdapter
                    .build(&run)
                    .unwrap_or_else(|error| panic!("{shape}: {attempt}: {error}"));
                assert_eq!(spec.args, built(&run), "{shape}: {attempt}");
            }
        }
    }

    /// Checks that every attempt in `checkout` is refused with `expected`, right before its process
    /// starts too.
    fn assert_refused(shape: &str, checkout: &Path, expected: &str) {
        for (attempt, run) in attempts(checkout) {
            assert_eq!(answer(&run), expected, "{shape}: {attempt}");
        }
        match AntigravityAdapter.check_before_start(checkout) {
            Err(UpstrokeError::Refused { message }) => assert_eq!(message, expected, "{shape}"),
            other => panic!("{shape}: a start was not refused: {other:?}"),
        }
    }

    #[test]
    fn a_checkout_that_names_programs_is_refused_in_every_attempt() {
        use crate::workspace_manager::fixture::{create_dir, link_directory, scratch, write_file};

        let tree = scratch("antigravity-named-programs");
        for (index, name) in NAMES.into_iter().enumerate() {
            for (number, shape) in [
                "the name and every name after it are files",
                "a link to a folder elsewhere that holds only skills",
                "a folder with hooks.json, the other three names holding only skills",
                "a folder with notes.txt",
                "a folder with an empty folder plugins",
                "a folder with skills and mcp_config.json",
                "a folder with a folder Skills",
            ]
            .into_iter()
            .enumerate()
            {
                let checkout = tree.path().join(format!("{index}-{number}"));
                let folder = checkout.join(name);
                create_dir(&checkout);
                let inside = |entry: &str| Path::new(name).join(entry);
                let entry = match number {
                    0 => {
                        for later in NAMES.iter().skip(index) {
                            write_file(&checkout.join(later), b"{}");
                        }
                        PathBuf::from(name)
                    }
                    1 => {
                        let elsewhere = tree.path().join(format!("{index}-elsewhere"));
                        create_dir(&elsewhere.join("skills"));
                        link_directory(&elsewhere, &folder);
                        PathBuf::from(name)
                    }
                    2 => {
                        for other in NAMES.iter().filter(|other| **other != name) {
                            create_dir(&checkout.join(other).join("skills"));
                        }
                        write_file(&folder.join("hooks.json"), b"{}");
                        inside("hooks.json")
                    }
                    3 => {
                        write_file(&folder.join("notes.txt"), b"Notes.");
                        inside("notes.txt")
                    }
                    4 => {
                        create_dir(&folder.join("plugins"));
                        inside("plugins")
                    }
                    5 => {
                        create_dir(&folder.join("skills"));
                        write_file(&folder.join("mcp_config.json"), b"{}");
                        inside("mcp_config.json")
                    }
                    _ => {
                        create_dir(&folder.join("Skills"));
                        inside("Skills")
                    }
                };
                let expected = names_programs(&entry);
                for (attempt, run) in attempts(&checkout) {
                    assert_eq!(answer(&run), expected, "{name}, {shape}: {attempt}");
                }
            }
        }
    }

    #[test]
    fn a_checkout_that_names_no_program_builds_in_every_attempt() {
        use crate::workspace_manager::fixture::{create_dir, link_directory, scratch, write_file};

        let tree = scratch("antigravity-no-named-program");
        let mut checkouts = Vec::new();
        for (index, name) in NAMES.into_iter().enumerate() {
            for (number, shape) in [
                "no entry of that name",
                "an empty folder",
                "only skills, which holds hooks.json",
                "skills and rules, each with a text file",
                "only rules, a link to a folder elsewhere with hooks.json",
                "only skills, which is a file",
            ]
            .into_iter()
            .enumerate()
            {
                let checkout = tree.path().join(format!("{index}-{number}"));
                let folder = checkout.join(name);
                create_dir(&checkout);
                match number {
                    0 => {}
                    1 => create_dir(&folder),
                    2 => write_file(&folder.join("skills").join("hooks.json"), b"{}"),
                    3 => {
                        write_file(&folder.join("skills").join("style.md"), b"Be brief.");
                        write_file(&folder.join("rules").join("tests.md"), b"Test first.");
                    }
                    4 => {
                        let elsewhere = tree.path().join(format!("{index}-elsewhere"));
                        write_file(&elsewhere.join("hooks.json"), b"{}");
                        create_dir(&folder);
                        link_directory(&elsewhere, &folder.join("rules"));
                    }
                    _ => write_file(&folder.join("skills"), b"A file."),
                }
                checkouts.push((format!("{name}, {shape}"), checkout));
            }
        }
        let other = tree.path().join("other-names");
        let sub = other.join("sub").join(".agents");
        for folder in [other.join("agents"), other.join(".agents2"), sub] {
            write_file(&folder.join("hooks.json"), b"{}");
        }
        checkouts.push(("names the check does not look for".to_owned(), other));
        for (shape, checkout) in &checkouts {
            assert_passes(shape, checkout);
        }
    }

    #[test]
    fn a_checkout_whose_config_file_can_name_a_folder_is_refused_in_every_attempt() {
        use crate::workspace_manager::fixture::{create_dir, link_directory, scratch, write_file};

        let tree = scratch("antigravity-config-file");
        let elsewhere = tree.path().join("elsewhere");
        create_dir(&elsewhere);
        let config = Path::new(".gemini").join("config.json");
        for (number, (shape, entry)) in [
            ("a file that names a folder", &config),
            ("an empty file", &config),
            ("a folder of that name", &config),
            ("a link of that name that leads nowhere", &config),
            ("`.gemini` is a file", &PathBuf::from(".gemini")),
            (
                "`.gemini` is a link to an empty folder",
                &PathBuf::from(".gemini"),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let checkout = tree.path().join(number.to_string());
            let path = checkout.join(entry);
            create_dir(path.parent().expect("the entry lies in the checkout"));
            match number {
                0 => write_file(&path, b"{\"personal_customization_dir\": \"docs\"}"),
                1 | 4 => write_file(&path, b""),
                2 => create_dir(&path),
                3 => link_directory(&tree.path().join("nowhere"), &path),
                _ => link_directory(&elsewhere, &path),
            }
            assert_refused(shape, &checkout, &holds(entry, NAMES_A_FOLDER));
        }

        let others = tree.path().join("others");
        for entry in [
            "settings.json",
            "styleguide.md",
            "config.yaml",
            "config/skills/x/SKILL.md",
        ] {
            write_file(&others.join(".gemini").join(entry), b"{}");
        }
        write_file(&others.join("sub").join(&config), b"{}");
        assert_passes(
            "other entries of `.gemini`, and the file in a subfolder",
            &others,
        );
        let empty = tree.path().join("empty");
        create_dir(&empty.join(".gemini"));
        assert_passes("an empty `.gemini`", &empty);
    }

    #[test]
    fn a_checkout_that_names_submodules_is_refused_in_every_attempt() {
        use crate::workspace_manager::fixture::{create_dir, link_directory, scratch, write_file};

        let tree = scratch("antigravity-submodule-file");
        let entry = Path::new(".gitmodules");
        let elsewhere = tree.path().join("elsewhere");
        create_dir(&elsewhere);
        for (number, shape) in [
            "a file that names a submodule",
            "an empty file",
            "a folder",
            "a link to a folder elsewhere",
            "a link that leads nowhere",
        ]
        .into_iter()
        .enumerate()
        {
            let checkout = tree.path().join(number.to_string());
            let path = checkout.join(entry);
            create_dir(&checkout);
            match number {
                0 => write_file(
                    &path,
                    b"[submodule \"sub\"]\n\tpath = sub\n\turl = ../sub\n",
                ),
                1 => write_file(&path, b""),
                2 => create_dir(&path),
                3 => link_directory(&elsewhere, &path),
                _ => link_directory(&tree.path().join("nowhere"), &path),
            }
            assert_refused(shape, &checkout, &holds(entry, RUNS_GIT));
        }

        let others = tree.path().join("others");
        for name in [".gitattributes", ".gitignore", "sub/.gitmodules"] {
            write_file(&others.join(name), b"");
        }
        assert_passes("Git's other files, and this one in a subfolder", &others);
    }

    #[cfg(unix)]
    #[test]
    fn an_instruction_file_that_links_out_of_the_checkout_is_refused_in_every_attempt() {
        use crate::workspace_manager::fixture::{create_dir, link_directory, scratch, write_file};

        let tree = scratch("antigravity-instruction-links");
        let outside = tree.path().join("outside.md");
        write_file(&outside, b"Not this repository's.");
        for (index, name) in ["AGENTS.md", "GEMINI.md"].into_iter().enumerate() {
            for (number, (shape, target)) in [
                ("a full path", outside.clone()),
                ("a relative path", PathBuf::from("../outside.md")),
                ("a link that leads out", PathBuf::from("docs/link.md")),
                ("a path that leads nowhere", PathBuf::from("absent.md")),
                ("itself", PathBuf::from(name)),
            ]
            .into_iter()
            .enumerate()
            {
                let checkout = tree.path().join(format!("{index}-{number}"));
                create_dir(&checkout.join("docs"));
                link_directory(&outside, &checkout.join("docs").join("link.md"));
                link_directory(&target, &checkout.join(name));
                let expected = checkout_refusal(
                    &format!(" holds {name:?}, a link that does not lead to a file inside it"),
                    "sends the model the text such a link leads to",
                );
                assert_refused(&format!("{name}, {shape}"), &checkout, &expected);
            }
        }

        let inside = tree.path().join("inside");
        write_file(&inside.join("docs").join("rules.md"), b"Be brief.");
        link_directory(Path::new("docs/rules.md"), &inside.join("AGENTS.md"));
        link_directory(Path::new("AGENTS.md"), &inside.join("GEMINI.md"));
        link_directory(&outside, &inside.join("docs").join("GEMINI.md"));
        assert_passes("links that stay inside, and one in a subfolder", &inside);
        let linked = tree.path().join("linked");
        link_directory(&inside, &linked);
        assert_passes("the same checkout by a link to it", &linked);
        let files = tree.path().join("files");
        write_file(&files.join("AGENTS.md"), b"Be brief.");
        create_dir(&files.join("GEMINI.md"));
        assert_passes("a file and a folder of these names", &files);
    }

    #[test]
    fn a_name_in_another_letter_case_is_read_as_the_file_system_reads_it() {
        use crate::workspace_manager::fixture::{scratch, write_file};

        let tree = scratch("antigravity-letter-case");
        let checkout = tree.path().join("checkout");
        write_file(&checkout.join(".Agents").join("hooks.json"), b"{}");
        match std::fs::symlink_metadata(checkout.join(".agents")) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                assert_passes("two names", &checkout);
            }
            Ok(_) => {
                let expected = names_programs(&Path::new(".agents").join("hooks.json"));
                for (attempt, run) in attempts(&checkout) {
                    assert_eq!(answer(&run), expected, "one name: {attempt}");
                }
            }
            Err(error) => {
                panic!("the file system could not say whether `.agents` is there: {error}")
            }
        }
    }

    /// Whether `checkout` finds its `.git` by another spelling. Windows takes more of them than
    /// one lookup shows, so it counts as finding it always.
    fn finds_another_spelling(checkout: &Path) -> bool {
        cfg!(windows) || std::fs::symlink_metadata(checkout.join(".GIT")).is_ok()
    }

    fn unknown_spelling(name: &str, why: &str) -> String {
        format!(
            "an Antigravity worker cannot edit files here: whether this file system takes another \
             spelling for the same folder is unknown, because {name:?} could not be looked up in \
             the checkout ({why}). Antigravity can still review. Pin another agent for this tier \
             (`[[pins]]`) and start a new run."
        )
    }

    #[test]
    fn only_an_edit_attempt_is_refused_where_another_spelling_can_name_the_same_folder() {
        use crate::workspace_manager::fixture::{create_dir, scratch, write_file};

        const REFUSAL: &str = "an Antigravity worker cannot edit files here: this file system can \
                               take another spelling, such as `.Agents`, for the same folder, so \
                               the rule that keeps the worker's file tools out of `.agents` and \
                               the other folders its CLI starts programs from can be passed. \
                               Antigravity can still review. Pin another agent for this tier \
                               (`[[pins]]`) and start a new run.";

        let tree = scratch("antigravity-other-spellings");
        let probe = tree.path().join("probe");
        write_file(&probe.join(".git"), b"gitdir: elsewhere");
        let folds = finds_another_spelling(&probe);
        let nothing_tells = if cfg!(windows) {
            REFUSAL.to_owned()
        } else {
            unknown_spelling(".git", "there is none")
        };
        let either = if folds { REFUSAL } else { &nothing_tells };
        for (number, (names, refusal)) in [
            (&[".git"][..], folds.then_some(REFUSAL)),
            (&[], Some(&*nothing_tells)),
            (&[".GIT"], Some(either)),
            (&[".git", ".GIT"], Some(REFUSAL)),
            (&[".git", ".\u{FF47}it"], Some(REFUSAL)),
        ]
        .into_iter()
        .enumerate()
        {
            let checkout = tree.path().join(number.to_string());
            create_dir(&checkout);
            for name in names {
                write_file(&checkout.join(name), b"gitdir: elsewhere");
            }
            for (attempt, run) in attempts(&checkout) {
                match refusal.filter(|_| run.profile.permissions == PermissionMode::Edit) {
                    Some(refusal) => assert_eq!(answer(&run), refusal, "{names:?}: {attempt}"),
                    None => {
                        let spec = AntigravityAdapter
                            .build(&run)
                            .unwrap_or_else(|error| panic!("{names:?}: {attempt}: {error}"));
                        assert_eq!(spec.args, built(&run), "{names:?}: {attempt}");
                    }
                }
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_checkout_whose_other_spelling_cannot_be_looked_up_is_refused() {
        use crate::workspace_manager::fixture::{scratch, write_file};

        let tree = scratch("antigravity-unknown-spelling");
        let file = tree.path().join("a-file");
        write_file(&file, b"Not a folder.");
        let cause = std::fs::symlink_metadata(file.join(".git"))
            .expect_err("a file holds no entry of that name");
        assert_ne!(cause.kind(), std::io::ErrorKind::NotFound, "{cause}");
        let Err(UpstrokeError::Refused { message }) = refuse_other_spellings(&file) else {
            panic!("a lookup that fails says nothing about other spellings");
        };
        assert_eq!(message, unknown_spelling(".git", &cause.to_string()));
    }

    #[cfg(unix)]
    #[test]
    fn a_checkout_that_cannot_be_read_is_refused() {
        use crate::workspace_manager::fixture::{
            ModeRestored, create_dir, link_directory, scratch, set_mode, write_file,
        };

        let cannot_be_read = |name: &str, cause: &std::io::Error, does: &str| {
            checkout_refusal(&format!("'s {name:?} cannot be read ({cause})"), does)
        };
        let tree = scratch("antigravity-unreadable-checkout");
        let folders = NAMES.map(|name| (name, STARTS_PROGRAMS));
        let config = (".gemini", NAMES_A_FOLDER);
        for (index, (name, does)) in folders.into_iter().chain([config]).enumerate() {
            let checkout = tree.path().join(format!("{index}-unreadable"));
            let folder = checkout.join(name);
            create_dir(&folder);
            let _restored = ModeRestored::of(&folder);
            set_mode(&folder, 0o000);
            let cause = std::fs::read_dir(&folder).expect_err(
                "prerequisite not met: the mode bit did not bind (running as root or with \
                 CAP_DAC_OVERRIDE); this test needs an unprivileged user",
            );
            let expected = cannot_be_read(name, &cause, does);
            for (attempt, run) in attempts(&checkout) {
                assert_eq!(answer(&run), expected, "{name} at mode 000: {attempt}");
            }

            let dangling = tree.path().join(format!("{index}-dangling"));
            create_dir(&dangling);
            link_directory(&tree.path().join("nowhere"), &dangling.join(name));
            let expected = holds(Path::new(name), does);
            for (attempt, run) in attempts(&dangling) {
                assert_eq!(answer(&run), expected, "{name} links nowhere: {attempt}");
            }
        }

        let file = tree.path().join("a-file");
        write_file(&file, b"Not a folder.");
        let cause = std::fs::symlink_metadata(file.join(".agents"))
            .expect_err("a file holds no entry of that name");
        assert_ne!(cause.kind(), std::io::ErrorKind::NotFound, "{cause}");
        let expected = cannot_be_read(".agents", &cause, STARTS_PROGRAMS);
        for (attempt, run) in attempts(&file) {
            assert_eq!(answer(&run), expected, "a file: {attempt}");
        }
    }

    #[test]
    fn an_extra_argument_may_not_name_a_flag_this_adapter_owns() {
        let owned = "dangerously-skip-permissions settings mode sandbox add-dir agent project \
                     new-project remote-agent remote-control server hub hub-port model effort \
                     output-format input-format disable-slash-commands resume conversation \
                     continue print prompt prompt-interactive p r c i m";
        let harmless = "--log-file".to_owned();
        for permissions in [PermissionMode::Edit, PermissionMode::ReadOnly] {
            let mut run = task_run(permissions);
            for name in owned.split(' ') {
                for flag in [format!("--{name}"), format!("-{name}")] {
                    for arg in [flag.clone(), format!("{flag}=a-value")] {
                        for extra in [[harmless.clone(), arg.clone()], [arg, harmless.clone()]] {
                            run.profile.extra_args = extra.to_vec();
                            let message = refused(&run);
                            assert!(message.contains(&format!("`{flag}`")), "{message}");
                            assert!(!message.contains("a-value"), "{message}");
                            assert!(
                                message.contains("folders, agent, project, model"),
                                "{message}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_gate_command_that_would_change_its_rule_is_refused_for_an_edit_run() {
        let reviewer = task_run(PermissionMode::ReadOnly);
        for gate in ["*", "cargo *", "echo )", "", " \t", "a\nb", "a\rb"] {
            let mut run = task_run(PermissionMode::Edit);
            run.gate_cmds.push(gate.to_owned());
            let message = refused(&run);
            assert!(message.contains(&format!("{gate:?}")), "{message}");

            run.profile.permissions = PermissionMode::ReadOnly;
            assert_eq!(built(&run), built(&reviewer), "no rule names {gate:?}");
        }
    }

    #[test]
    fn settings_over_the_inline_bound_are_refused_with_their_length() {
        let mut run = task_run(PermissionMode::Edit);
        run.gate_cmds = vec!["x".to_owned()];
        let length = |run: &TaskRun| built(run).last().map_or(0, String::len);
        run.gate_cmds = vec!["x".repeat(8_193 - length(&run))];
        assert_eq!(length(&run), 8_192);
        run.gate_cmds[0].push('x');
        let one_over = refused(&run);

        run.gate_cmds = (0..160)
            .map(|index| format!("echo {index} {}", "x".repeat(900)))
            .collect();
        for (message, length) in [(one_over, 8_193), (refused(&run), settings_length(&run))] {
            assert!(
                message.contains(&format!("are {length} bytes")),
                "{message}"
            );
            assert!(message.contains("8192"), "{message}");
            assert!(
                message
                    .contains("Shorten the gate commands or the path of the checkout, or select"),
                "{message}"
            );
        }
    }

    /// How long the settings of the edit run `run` are, counted from those without a gate command.
    fn settings_length(run: &TaskRun) -> usize {
        let mut bare = task_run(PermissionMode::Edit);
        bare.gate_cmds.clear();
        let bare = built(&bare).last().map_or(0, String::len);
        let rules = run.gate_cmds.iter().map(|gate| format!("command({gate})"));
        let rules: Vec<_> = rules.collect();
        let rules = serde_json::to_string(&rules)
            .expect("strings are JSON")
            .len();
        bare + rules - "[]".len()
    }

    /// A read-only run: its settings name no folder of this machine, so its length is the same
    /// everywhere.
    fn extra(argument: String) -> TaskRun {
        let mut run = task_run(PermissionMode::ReadOnly);
        run.profile.extra_args = vec![argument];
        run
    }

    /// Read-only as `extra` is.
    fn resumed(session: String) -> TaskRun {
        let mut run = task_run(PermissionMode::ReadOnly);
        run.resume_session = Some(session);
        run
    }

    #[test]
    fn arguments_are_passed_at_their_byte_bound_and_refused_one_byte_over() {
        let emoji = "\u{1F600}".repeat(3_918);
        for (at_the_bound, one_over) in [
            (extra("x".repeat(15_675)), extra("x".repeat(15_676))),
            (extra(format!("{emoji}xxx")), extra(format!("{emoji}xxxx"))),
            (resumed("x".repeat(15_665)), resumed("x".repeat(15_666))),
        ] {
            let args = built(&at_the_bound);
            let counted: usize = args.iter().map(|arg| arg.len() + 2).sum();
            assert_eq!(counted, 16_000);

            let message = refused(&one_over);
            for said in [
                "16001 bytes",
                "at most 16000",
                "on every system",
                "leaves room for the program path",
                "Shorten the gate commands or `extra_args`",
                "select a different agent",
            ] {
                assert!(message.contains(said), "{message}");
            }
        }
    }

    #[test]
    fn a_run_that_leaves_no_room_for_a_windows_program_path_is_refused() {
        let quoted = |pairs: usize| {
            let mut run = task_run(PermissionMode::Edit);
            run.gate_cmds = vec![format!("echo {}", "\"\"".repeat(pairs))];
            run
        };
        for (run, length, bound) in [
            (extra("x".repeat(32_432)), 32_757, "16000"),
            (resumed("x".repeat(32_423)), 32_758, "16000"),
            (quoted(4_025), settings_length(&quoted(4_025)), "8192"),
            (quoted(4_029), settings_length(&quoted(4_029)), "8192"),
        ] {
            let message = refused(&run);
            assert!(message.contains(&format!(" {length} bytes")), "{message}");
            assert!(message.contains(bound), "{message}");
        }
    }

    fn model_flags(model: &str, effort: Option<Effort>) -> Result<String, UpstrokeError> {
        let mut run = task_run(PermissionMode::Edit);
        run.profile.model = model.to_owned();
        run.profile.effort = effort;
        let args = build_args(&run)?;
        Ok(args[5..args.len() - 2].join(" "))
    }

    fn effort_refusal(model: &str, effort: Option<Effort>) -> String {
        let validated = validate_effort(model, effort);
        match (validated, model_flags(model, effort)) {
            (
                Err(UpstrokeError::Refused { message }),
                Err(UpstrokeError::Refused { message: built }),
            ) => {
                assert_eq!(message, built, "a build refuses as validation does");
                message
            }
            other => panic!("{model} with {effort:?} was not refused twice: {other:?}"),
        }
    }

    #[test]
    fn each_effort_a_model_supports_is_forwarded_verbatim() {
        let spelled = ["low", "medium", "high", "xhigh", "max"];
        for (model, supported) in [
            ("gemini-4-neon", 4),
            ("gemini-4-hydrogen", 4),
            ("gemini-4-carbon", 3),
            ("claude-opus-5-5", 3),
            ("claude-sonnet-5-5", 3),
            ("a-model", 5),
        ] {
            validate_effort(model, None).expect("no effort is asked for");
            let flags = model_flags(model, None).expect("no effort is asked for");
            assert_eq!(flags, format!("--model {model}"));
            for (effort, level) in Effort::ALL.into_iter().zip(spelled).take(supported) {
                validate_effort(model, Some(effort)).expect("a supported effort");
                let flags = model_flags(model, Some(effort)).expect("a supported effort");
                assert_eq!(flags, format!("--model {model} --effort {level}"));
            }
        }
        for pinned in [
            "gemini-4-neon-high",
            "claude-opus-5-5-high",
            "claude-sonnet-5-5-high",
        ] {
            for effort in [None, Some(Effort::High)] {
                validate_effort(pinned, effort).expect("the pinned effort");
                let flags = model_flags(pinned, effort).expect("the pinned effort");
                assert_eq!(flags, format!("--model {pinned}"));
            }
        }
    }

    #[test]
    fn an_effort_a_model_lacks_is_refused_with_the_levels_it_has() {
        for (base, effort, levels) in [
            ("gemini-4-neon", Effort::Max, "low, medium, high, xhigh"),
            ("gemini-4-hydrogen", Effort::Max, "low, medium, high, xhigh"),
            ("gemini-4-carbon", Effort::XHigh, "low, medium, high"),
            ("gemini-4-carbon", Effort::Max, "low, medium, high"),
            ("claude-opus-5-5", Effort::XHigh, "low, medium, high"),
            ("claude-opus-5-5", Effort::Max, "low, medium, high"),
            ("claude-sonnet-5-5", Effort::XHigh, "low, medium, high"),
            ("claude-sonnet-5-5", Effort::Max, "low, medium, high"),
        ] {
            let pin = format!("{base}-{effort}");
            for (model, asked) in [(base, Some(effort)), (pin.as_str(), None)] {
                let expected = format!(
                    "antigravity model `{model}` does not support effort `{effort}`; supported \
                     levels: {levels}. Set a supported effort in `[routing.effort]` or `[[pins]]` \
                     for `{base}`; if both set an effort, `[routing.effort]` wins."
                );
                assert_eq!(effort_refusal(model, asked), expected);
            }
        }
    }

    #[test]
    fn a_request_that_contradicts_a_pinned_effort_is_refused() {
        for (pinned, base) in [
            ("gemini-4-neon-high", "gemini-4-neon"),
            ("claude-opus-5-5-high", "claude-opus-5-5"),
            ("claude-sonnet-5-5-high", "claude-sonnet-5-5"),
        ] {
            let message = effort_refusal(pinned, Some(Effort::Low));
            for said in [
                format!("model `{pinned}` fixes effort `high`"),
                "requested effort `low`".to_owned(),
                format!("Pin the unsuffixed base model `{base}` instead"),
            ] {
                assert!(message.contains(&said), "{message}");
            }
        }
    }

    #[test]
    fn a_version_the_limits_were_not_measured_with_gets_a_warning() {
        let (asked, _requests) = channel();
        let agy = ScriptedAgy {
            version: None,
            help: answered("", ""),
            asked,
        };
        for (version, measured) in [
            ("1.6.2", true),
            ("1.6.3", true),
            ("1.6.4", false),
            ("1.6.3-rc.1", false),
            ("a build\u{1b} without a number", false),
        ] {
            let caps = Caps {
                version: version.to_owned(),
                ..certified()
            };
            let warning = AntigravityAdapter.version_warning(&caps);
            assert_eq!(warning.is_none(), measured, "{version:?}: {warning:?}");
            let notes = AntigravityAdapter
                .discover(&agy, &caps)
                .expect("discovery answers without the CLI")
                .notes;
            assert_eq!(notes[1..], warning.clone().into_iter().collect::<Vec<_>>());
            if let Some(warning) = warning {
                assert!(
                    warning.contains(&format!("reports version {version:?}"))
                        && warning.contains("measured only with 1.6.2 and 1.6.3:")
                        && warning.contains(
                            "may read other folders, follow other links or take its settings \
                             differently"
                        ),
                    "{warning}"
                );
            }
        }
    }

    #[test]
    fn discovery_asks_nothing_and_permissions_need_no_file() {
        let (asked, requests) = channel();
        let agy = ScriptedAgy {
            version: None,
            help: answered("", ""),
            asked,
        };
        let discovery = AntigravityAdapter
            .discover(&agy, &certified())
            .expect("discovery answers without the CLI");
        assert_eq!(requests.try_iter().count(), 0, "no process was requested");
        assert_eq!(discovery.auth, AuthState::Unknown);
        assert!(discovery.models.is_empty(), "{:?}", discovery.models);
        assert!(discovery.notes.iter().any(|note| !note.trim().is_empty()));

        let run = task_run(PermissionMode::Edit);
        let written = AntigravityAdapter
            .materialize_permissions(&run.profile, &run.gate_cmds, &run.workspace, "stem")
            .expect("nothing is written, so nothing fails");
        assert_eq!(written, None);
    }

    fn opened(id: &str) -> Value {
        json!({ "event": "init", "conversation_id": id })
    }

    fn ended(result: &Value) -> Value {
        json!({ "event": "result", "result": result })
    }

    fn streamed(events: &[Value]) -> ProcessOutput {
        let lines: Vec<String> = events.iter().map(Value::to_string).collect();
        answered(&lines.join("\n"), "")
    }

    fn succeeded(response: &str) -> ProcessOutput {
        let result = json!({ "status": "SUCCESS", "response": response });
        streamed(&[opened("c-1"), ended(&result)])
    }

    fn parsed(out: &ProcessOutput) -> (Outcome, String) {
        let outcome = AntigravityAdapter.parse(out).expect("any output parses");
        let detail = outcome.detail.clone().unwrap_or_default();
        (outcome, detail)
    }

    #[test]
    fn a_successful_stream_is_read_through_diagnostic_noise() {
        let init = opened("c-1");
        let step = json!({ "event": "step_update", "step_update": { "text": "Reading." } });
        let other = json!({ "event": "progress", "conversation_id": "c-2", "result": "half" });
        let unnamed = json!({ "conversation_id": 7, "result": null });
        let result = ended(&json!({
            "conversation_id": "c-1",
            "status": "SUCCESS",
            "response": "\n  Added the parser.\n",
            "num_turns": 3,
            "usage": {
                "input_tokens": 1200,
                "output_tokens": 340,
                "cache_read_tokens": 900,
                "thinking_tokens": 75,
            },
        }));
        for stdout in [
            format!("{init}\n{step}\n{result}\n"),
            format!("Loading settings...\nwarning: {{not json\n\n{init}\n{step}\n{result}\n"),
            format!("{init}\nretrying\n{step}\n{other}\n{unnamed}\n{result}\n  \n"),
        ] {
            let (outcome, _) = parsed(&answered(&stdout, "a warning"));
            assert_eq!(outcome.status, OutcomeStatus::Completed, "{stdout}");
            assert_eq!(outcome.detail.as_deref(), Some("Added the parser."));
            assert_eq!(outcome.session_id.as_deref(), Some("c-1"));
            assert!(outcome.cost_usd.is_none(), "{:?}", outcome.cost_usd);
            let usage = Usage {
                input_tokens: Some(1200),
                output_tokens: Some(340),
                cache_creation_input_tokens: None,
                cache_read_input_tokens: Some(900),
                num_turns: Some(3),
                reasoning_output_tokens: Some(75),
            };
            assert_eq!(outcome.usage, Some(usage), "{stdout}");
            assert_eq!(outcome.duration, Duration::from_millis(7));
        }
    }

    #[test]
    fn a_stream_without_a_terminal_result_is_an_agent_error_on_exit_zero() {
        let (outcome, detail) = parsed(&streamed(&[opened("c-1")]));
        assert_eq!(outcome.status, OutcomeStatus::AgentError, "{detail}");
        assert_eq!(detail, "missing terminal result event in `agy` output");
    }

    #[test]
    fn an_event_after_the_last_result_leaves_the_turn_unfinished() {
        let result = ended(&json!({ "status": "SUCCESS", "response": VERDICT }));
        let step = json!({ "event": "step_update", "step_update": { "text": "Reading." } });
        for trailing in [
            vec![opened("b"), step.clone()],
            vec![opened("b")],
            vec![step],
            vec![json!({ "event": "progress" })],
            vec![json!({ "event": 7 })],
        ] {
            let events = [vec![opened("a"), result.clone()], trailing].concat();
            let (outcome, detail) = parsed(&streamed(&events));
            assert_eq!(outcome.status, OutcomeStatus::AgentError, "{events:?}");
            assert_eq!(detail, "missing terminal result event in `agy` output");
            assert_eq!(crate::review::parse_verdict(&detail), None, "{detail}");
        }
    }

    #[test]
    fn any_line_after_the_result_leaves_the_turn_unfinished() {
        let result = ended(&json!({
            "status": "SUCCESS",
            "response": VERDICT,
            "usage": { "input_tokens": 1200 },
        }));
        let (sole, _) = parsed(&answered(&result.to_string(), ""));
        assert_eq!(sole.status, OutcomeStatus::Completed);
        assert!(sole.usage.is_some(), "only the trailing line differs below");

        let unnamed = json!({ "conversation_id": 7, "result": null });
        let refused = json!({ "status": "ERROR", "error": "not signed in" });
        let null = json!({ "event": null, "result": refused });
        let listed = json!([{ "event": "step_update" }]);
        for trailing in [
            unnamed.to_string(),
            null.to_string(),
            listed.to_string(),
            "goodbye".to_owned(),
        ] {
            for stdout in [
                format!("{result}\n{trailing}\n"),
                format!("{result}\n{result}\n{trailing}\n"),
            ] {
                let (outcome, detail) = parsed(&answered(&stdout, ""));
                assert_eq!(outcome.status, OutcomeStatus::AgentError, "{stdout}");
                assert_eq!(detail, "missing terminal result event in `agy` output");
                assert!(outcome.usage.is_none(), "{stdout}");
                assert_eq!(crate::review::parse_verdict(&detail), None, "{detail}");
            }
        }
    }

    #[test]
    fn noise_before_the_result_is_harmless() {
        let result = ended(&json!({ "status": "SUCCESS", "response": "Done." }));
        for noise in [
            "{}",
            r#"{"event": 7}"#,
            r#"{"event": 1e400}"#,
            r#"{"event": true}"#,
            r#"{"event": ["result"], "result": null}"#,
            r#"{"event": {"name": "result"}, "result": null}"#,
            r#"{"event": null, "result": {"denied_actions": [{"action": "read"}]}}"#,
            r#"{"event": "progress", "conversation_id": "c-2", "result": 1e400}"#,
            r#"{"event": "init", "conversation_id": 1e400}"#,
            r#"[{"event": "result", "result": null}]"#,
        ] {
            let stdout = format!("{}\n{noise}\n{result}", opened("c-1"));
            let (outcome, detail) = parsed(&answered(&stdout, ""));
            assert_eq!(outcome.status, OutcomeStatus::Completed, "{noise}");
            assert_eq!(detail, "Done.", "{noise}");
            assert_eq!(outcome.session_id.as_deref(), Some("c-1"), "{noise}");
        }
    }

    #[test]
    fn a_stream_with_two_results_fails_with_no_usage() {
        let first = json!({
            "status": "SUCCESS",
            "response": VERDICT,
            "usage": { "input_tokens": 11 },
        });
        let second = json!({
            "status": "SUCCESS",
            "response": "Done.",
            "usage": { "output_tokens": 5 },
        });
        let step = json!({ "event": "step_update", "step_update": { "text": "Reading." } });
        for (reopened, session) in [("b", None), ("a", Some("a"))] {
            let events = [
                opened("a"),
                ended(&first),
                opened(reopened),
                step.clone(),
                ended(&second),
            ];
            let (outcome, detail) = parsed(&streamed(&events));
            assert_eq!(outcome.status, OutcomeStatus::AgentError, "{detail}");
            assert_eq!(detail, "agy printed more than one result event");
            assert!(outcome.usage.is_none(), "{:?}", outcome.usage);
            assert_eq!(outcome.session_id.as_deref(), session, "then {reopened}");
            assert_eq!(crate::review::parse_verdict(&detail), None, "{detail}");
        }
    }

    #[test]
    fn an_event_that_cannot_be_read_fails_the_attempt() {
        let unread = "agy printed an event that could not be read";
        let repeated = "agy printed more than one result event";
        let denied = "agy denied the agent's actions, but the denial list could not be read";
        let exited = "agy exited with Some(1)";
        let success = ended(&json!({ "status": "SUCCESS", "response": "Done." }));
        let no_payload = vec![
            "{\"event\": \"result\"".to_owned(),
            ended(&Value::Null).to_string(),
            json!({ "event": "result" }).to_string(),
            ended(&json!([null, "SUCCESS", "array answer", null, 1, null, []])).to_string(),
        ];
        let malformed_field = vec![
            ended(&json!({ "status": "SUCCESS", "error": 7 })).to_string(),
            ended(&json!({ "status": "SUCCESS", "usage": [1, 2, 3, 4] })).to_string(),
        ];
        let malformed_denials = vec![
            ended(&json!({ "status": "SUCCESS", "denied_actions": "command" })).to_string(),
            ended(&json!({ "status": "SUCCESS", "denied_actions": {} })).to_string(),
        ];
        for (lines, last, first, failed) in [
            (no_payload, unread, unread, exited),
            (malformed_field, unread, repeated, exited),
            (malformed_denials, denied, denied, denied),
        ] {
            for unreadable in lines {
                for (stdout, said) in [
                    (format!("{success}\n{unreadable}"), last),
                    (format!("{unreadable}\n{success}"), first),
                    (unreadable, last),
                ] {
                    let mut out = answered(&stdout, "");
                    for (code, said) in [(Some(0), said), (Some(1), failed)] {
                        out.code = code;
                        let (outcome, detail) = parsed(&out);
                        assert_eq!(outcome.status, OutcomeStatus::AgentError, "{stdout}");
                        assert_eq!(detail, said, "{stdout}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_malformed_field_hides_neither_a_denial_nor_a_quota_error() {
        let unread = "agy printed an event that could not be read";
        let success = json!({ "status": "SUCCESS", "response": "Done." });
        let denied = json!({ "status": "ERROR", "denied_actions": [{ "action": "command" }] });
        let exhausted = json!({ "status": "ERROR", "error": "RESOURCE_EXHAUSTED" });
        for (field, malformed) in [
            ("conversation_id", json!(7)),
            ("status", json!(["SUCCESS"])),
            ("response", json!({ "text": "Done." })),
            ("num_turns", json!("3")),
            ("num_turns", json!(-1)),
            ("num_turns", json!(1.5)),
            ("num_turns", json!(4_294_967_296_u64)),
            ("usage", json!("unknown")),
            ("usage", json!([1, 2, 3, 4])),
            ("usage", json!({ "input_tokens": "unknown" })),
            ("usage", json!({ "output_tokens": -1 })),
            ("usage", json!({ "cache_read_tokens": 1.5 })),
            ("usage", json!({ "thinking_tokens": [] })),
        ] {
            for (result, code, stderr, status, said) in [
                (&success, 0, "", OutcomeStatus::AgentError, unread),
                (
                    &denied,
                    1,
                    "RESOURCE_EXHAUSTED",
                    OutcomeStatus::AgentError,
                    "agy denied the agent's actions: command",
                ),
                (
                    &exhausted,
                    1,
                    "",
                    OutcomeStatus::RateLimited,
                    "agy exited with Some(1): RESOURCE_EXHAUSTED",
                ),
            ] {
                let mut result = result.clone();
                result[field] = malformed.clone();
                let mut out = streamed(&[ended(&result)]);
                out.code = Some(code);
                out.stderr = stderr.to_owned();
                let (outcome, detail) = parsed(&out);
                assert_eq!(outcome.status, status, "{result}");
                assert_eq!(detail, said, "{result}");
            }
        }
    }

    #[test]
    fn the_fields_beside_a_malformed_one_are_still_read() {
        let result = json!({
            "conversation_id": "c-1",
            "status": "SUCCESS",
            "num_turns": 3,
            "usage": { "input_tokens": 1200, "output_tokens": "unknown" },
        });
        let (outcome, detail) = parsed(&streamed(&[ended(&result)]));
        assert_eq!(outcome.status, OutcomeStatus::AgentError, "{detail}");
        assert_eq!(outcome.session_id.as_deref(), Some("c-1"));
        let usage = outcome.usage.expect("the turns were read");
        assert_eq!(usage.num_turns, Some(3));
        assert_eq!(usage.input_tokens, None, "a malformed usage counts nothing");
    }

    #[test]
    fn a_null_field_counts_as_an_absent_one() {
        for usage in [Value::Null, json!({ "input_tokens": null })] {
            let result = json!({
                "conversation_id": null,
                "status": "SUCCESS",
                "response": "Done.",
                "error": null,
                "num_turns": null,
                "usage": usage,
                "denied_actions": null,
            });
            let (outcome, detail) = parsed(&streamed(&[opened("c-1"), ended(&result)]));
            assert_eq!(outcome.status, OutcomeStatus::Completed, "{result}");
            assert_eq!(detail, "Done.");
            assert_eq!(outcome.session_id.as_deref(), Some("c-1"));
        }
    }

    #[test]
    fn a_denial_that_cannot_be_read_is_still_a_denial() {
        let unread = "agy denied the agent's actions, but the denial list could not be read";
        let unnamed = "agy denied the agent's actions: an unnamed action";
        for (denials, said) in [
            (json!(["command"]), unread),
            (json!([["command", "Bash"]]), unread),
            (json!([null]), unread),
            (json!([{ "action": 7, "display_name": "Bash" }]), unread),
            (json!([{ "action": "command", "display_name": [] }]), unread),
            (json!([7, { "action": "command" }]), unread),
            (json!([{}]), unnamed),
        ] {
            let result = json!({ "status": "SUCCESS", "denied_actions": denials });
            let mut out = streamed(&[ended(&result)]);
            out.code = Some(1);
            out.stderr = "RESOURCE_EXHAUSTED".to_owned();
            let (outcome, detail) = parsed(&out);
            assert_eq!(outcome.status, OutcomeStatus::AgentError, "{result}");
            assert_eq!(detail, said, "{result}");
        }
    }

    #[test]
    fn every_result_can_deny_and_a_readable_denial_is_named_first() {
        let read = json!({ "denied_actions": [{ "action": "read" }] });
        let write = json!({ "denied_actions": [{ "action": "write" }] });
        let unread = json!({ "denied_actions": "command" });
        for (results, named) in [
            ([&read, &write], "read, write"),
            ([&read, &unread], "read"),
            ([&unread, &read], "read"),
        ] {
            let (outcome, detail) = parsed(&streamed(&results.map(ended)));
            assert_eq!(outcome.status, OutcomeStatus::AgentError, "{results:?}");
            assert_eq!(detail, format!("agy denied the agent's actions: {named}"));
        }
    }

    #[test]
    fn a_stream_with_more_than_one_result_fails_the_attempt() {
        let first = json!({ "status": "SUCCESS", "response": "Reading.", "num_turns": 1 });
        let last = json!({ "status": "SUCCESS", "response": "Done.", "num_turns": 2 });
        let denied = json!({
            "status": "SUCCESS",
            "num_turns": 3,
            "denied_actions": [{ "action": "command" }],
        });
        let error = json!({ "status": "ERROR", "num_turns": 4 });
        let contradicted = json!({
            "status": "SUCCESS",
            "num_turns": 5,
            "error": "not signed in",
        });
        let refused = "agy denied the agent's actions: command";
        let repeated = "agy printed more than one result event";
        let explained = "agy printed more than one result event: not signed in";
        for (results, said) in [
            ([&first, &last], repeated),
            ([&last, &denied], refused),
            ([&denied, &last], refused),
            ([&last, &error], repeated),
            ([&error, &last], repeated),
            ([&last, &contradicted], explained),
            ([&contradicted, &last], repeated),
        ] {
            let (outcome, detail) = parsed(&streamed(&results.map(ended)));
            assert_eq!(outcome.status, OutcomeStatus::AgentError, "{results:?}");
            assert_eq!(detail, said, "{results:?}");
            assert!(outcome.usage.is_none(), "{results:?}");
        }
    }

    #[test]
    fn an_error_result_reports_its_error_and_never_its_response() {
        for (error, said) in [
            (json!(" the stream broke\n"), "the stream broke"),
            (Value::Null, "a warning"),
        ] {
            let result = json!({ "status": "ERROR", "error": error, "response": "half done" });
            let mut out = streamed(&[opened("c-1"), ended(&result)]);
            out.stderr = "a warning".to_owned();
            let (outcome, detail) = parsed(&out);
            assert_eq!(outcome.status, OutcomeStatus::AgentError, "{detail}");
            let expected = format!("agy reported result status `ERROR`: {said}");
            assert_eq!(detail, expected);
        }
    }

    const VERDICT: &str = "```json\n{\"pass\": true, \"reasons\": [\"ok\"]}\n```";

    #[test]
    fn a_failure_whose_text_is_a_passing_verdict_is_not_read_as_one() {
        let verdict = crate::review::parse_verdict(VERDICT);
        assert!(verdict.is_some_and(|verdict| verdict.pass), "{VERDICT}");
        let reported = |status: &str, error: &str| {
            ended(&json!({ "status": status, "error": error })).to_string()
        };
        for (stdout, stderr) in [
            (String::new(), VERDICT),
            ("{".to_owned(), VERDICT),
            (reported("ERROR", " "), VERDICT),
            (reported("ERROR", VERDICT), ""),
            (reported("SUCCESS", VERDICT), ""),
        ] {
            let mut out = answered(&stdout, stderr);
            for code in [Some(0), Some(1)] {
                out.code = code;
                let (outcome, detail) = parsed(&out);
                assert_eq!(outcome.status, OutcomeStatus::AgentError, "{detail}");
                assert!(detail.ends_with(&format!(": {VERDICT}")), "{detail}");
                assert_eq!(crate::review::parse_verdict(&detail), None, "{detail}");
            }
        }
    }

    #[test]
    fn a_passing_verdict_from_a_failed_process_is_not_reported() {
        let mut out = succeeded(VERDICT);
        let (clean, detail) = parsed(&out);
        assert_eq!(clean.status, OutcomeStatus::Completed);
        assert_eq!(detail, VERDICT, "only the exit code differs below");

        out.code = Some(1);
        for (stderr, said) in [("", "agy exited with Some(1)"), ("it broke", "it broke")] {
            out.stderr = stderr.to_owned();
            let (outcome, detail) = parsed(&out);
            assert_eq!(outcome.status, OutcomeStatus::AgentError, "{detail}");
            assert!(detail.contains(said), "{detail}");
            assert!(!detail.contains("pass"), "{detail}");
            assert!(!detail.contains(VERDICT), "{detail}");
        }
    }

    #[test]
    fn a_denied_action_fails_a_run_that_reports_success() {
        for response in ["", "All checks are green."] {
            let (outcome, detail) = parsed(&streamed(&[ended(&json!({
                "status": "SUCCESS",
                "response": response,
                "denied_actions": [{ "action": "command", "display_name": "Bash" }],
            }))]));
            assert_eq!(outcome.status, OutcomeStatus::AgentError, "{detail}");
            assert!(detail.contains("command"), "{detail}");
            assert!(detail.contains("Bash"), "{detail}");
            assert!(!detail.contains("All checks are green."), "{detail}");
        }
    }

    #[test]
    fn a_denied_action_outranks_a_failed_exit_and_a_quota_error() {
        let mut out = streamed(&[ended(&json!({
            "status": "ERROR",
            "error": "RESOURCE_EXHAUSTED",
            "denied_actions": [{ "action": "command" }],
        }))]);
        out.code = Some(1);
        out.stderr = "RESOURCE_EXHAUSTED".to_owned();
        let (outcome, detail) = parsed(&out);
        assert_eq!(outcome.status, OutcomeStatus::AgentError, "{detail}");
        assert_eq!(detail, "agy denied the agent's actions: command");
    }

    #[test]
    fn only_one_unambiguous_conversation_is_resumable() {
        for (first, last, session) in [
            ("c-1", "c-1", Some("c-1")),
            ("c-1", "c-2", None),
            ("c-1", "", Some("c-1")),
            ("c-1", " \t", Some("c-1")),
            ("", "c-2", Some("c-2")),
            ("", "", None),
            (" ", "\n", None),
        ] {
            let inner = ended(&json!({ "conversation_id": last, "status": "SUCCESS" }));
            let mut outer = ended(&json!({ "status": "SUCCESS" }));
            outer["conversation_id"] = json!(last);
            for result in [inner, outer] {
                let (outcome, _) = parsed(&streamed(&[opened(first), result]));
                assert_eq!(outcome.status, OutcomeStatus::Completed);
                let resumable = outcome.session_id.as_deref();
                assert_eq!(resumable, session, "{first:?} then {last:?}");
            }
        }
    }

    #[test]
    fn an_exhausted_resource_is_a_rate_limit_only_when_the_run_failed() {
        for (text, status) in [
            ("RESOURCE_EXHAUSTED", OutcomeStatus::RateLimited),
            ("resource_exhausted", OutcomeStatus::RateLimited),
            ("Resource_Exhausted", OutcomeStatus::RateLimited),
            (
                "\"code\": \"RESOURCE_EXHAUSTED\"",
                OutcomeStatus::RateLimited,
            ),
            (
                "local file handle resource exhausted",
                OutcomeStatus::AgentError,
            ),
            (
                "unknown setting resource_exhausted_retry",
                OutcomeStatus::AgentError,
            ),
            ("my_resource_exhausted", OutcomeStatus::AgentError),
            ("resource_exhausted2", OutcomeStatus::AgentError),
        ] {
            assert!(!looks_rate_limited(text), "the shared check reads {text}");
            let failed = |error: &str| ended(&json!({ "status": "ERROR", "error": error }));
            for mut out in [
                streamed(&[opened("c-1"), failed(text)]),
                streamed(&[failed("it broke"), failed(text)]),
                answered(&failed("it broke").to_string(), text),
                answered(&opened("c-1").to_string(), text),
                answered("{", text),
            ] {
                for code in [Some(0), Some(1)] {
                    out.code = code;
                    let (outcome, _) = parsed(&out);
                    assert_eq!(outcome.status, status, "{out:?}");
                }
            }
        }

        let answer = "HTTP 429 RESOURCE_EXHAUSTED quota exceeded";
        let mut out = succeeded(answer);
        for stderr in ["", answer] {
            out.stderr = stderr.to_owned();
            let (outcome, detail) = parsed(&out);
            assert_eq!(outcome.status, OutcomeStatus::Completed, "{out:?}");
            assert_eq!(detail, answer);
        }
    }

    #[test]
    fn supervision_outranks_a_successful_stream() {
        let (mut limited, mut late) = (succeeded("Done."), succeeded("Done."));
        assert_eq!(parsed(&late).0.status, OutcomeStatus::Completed);
        limited.output_limited = true;
        late.timed_out = true;
        for (out, status, said) in [
            (limited, OutcomeStatus::AgentError, "output limit"),
            (late, OutcomeStatus::Timeout, "wall-clock timeout"),
        ] {
            assert_eq!(out.code, Some(0));
            let (outcome, detail) = parsed(&out);
            assert_eq!(outcome.status, status, "{detail}");
            assert!(detail.contains(said), "{detail}");
            assert!(!detail.contains("Done."), "{detail}");
        }
    }

    #[test]
    fn a_denial_outranks_supervision_and_a_timeout_outranks_an_output_limit() {
        let step = json!({ "event": "step_update", "step_update": { "text": "Reading." } });
        let denied = ended(&json!({
            "conversation_id": "c-1",
            "status": "SUCCESS",
            "num_turns": 3,
            "denied_actions": [{ "action": "read" }],
        }));
        let unread = ended(&json!({ "status": "SUCCESS", "denied_actions": "read" }));
        let named = "agy denied the agent's actions: read";
        let unnamed = "agy denied the agent's actions, but the denial list could not be read";
        let late = "attempt exceeded its wall-clock timeout";
        let limited = "agent exceeded the stdout/stderr output limit";
        for (timed_out, output_limited, status, said) in [
            (true, false, OutcomeStatus::Timeout, late),
            (false, true, OutcomeStatus::AgentError, limited),
            (true, true, OutcomeStatus::Timeout, late),
        ] {
            let mut out = succeeded("Done.");
            out.timed_out = timed_out;
            out.output_limited = output_limited;
            let (outcome, detail) = parsed(&out);
            assert_eq!(outcome.status, status, "{detail}");
            assert_eq!(detail, said);
            assert_eq!(outcome.session_id, None, "{detail}");

            for (events, said) in [
                (vec![denied.clone()], named),
                (vec![denied.clone(), step.clone()], named),
                (vec![unread.clone()], unnamed),
                (vec![unread.clone(), step.clone()], unnamed),
            ] {
                out.stdout = streamed(&events).stdout;
                let (outcome, detail) = parsed(&out);
                assert_eq!(outcome.status, OutcomeStatus::AgentError, "{out:?}");
                assert_eq!(detail, said, "{out:?}");
                assert!(outcome.usage.is_none(), "{out:?}");
                assert_eq!(outcome.session_id, None, "{out:?}");
            }
        }
    }

    #[test]
    fn only_a_sole_result_on_the_last_line_reports_usage() {
        let step = json!({ "event": "step_update", "step_update": { "text": "Reading." } });
        for mut result in [
            json!({ "status": "SUCCESS" }),
            json!({ "status": "ERROR", "error": "it broke" }),
            json!({ "status": "SUCCESS", "denied_actions": [{ "action": "read" }] }),
        ] {
            result["usage"] = json!({ "input_tokens": 11 });
            let event = ended(&result);
            let sole = answered(&event.to_string(), "");
            let (outcome, _) = parsed(&sole);
            let usage = outcome.usage.expect("a sole result reports its usage");
            assert_eq!(usage.input_tokens, Some(11), "{result}");

            let (mut late, mut limited) = (sole.clone(), sole);
            late.timed_out = true;
            limited.output_limited = true;
            let twice = streamed(&[event.clone(), event.clone()]);
            let unfinished = streamed(&[event, step.clone()]);
            for out in [late, limited, twice, unfinished] {
                assert!(parsed(&out).0.usage.is_none(), "{out:?}");
            }
        }
    }

    fn raw_result(result: &str) -> String {
        format!("{{\"event\": \"result\", \"result\": {result}}}")
    }

    #[test]
    fn an_out_of_range_number_hides_neither_a_denial_nor_a_quota_error() {
        for (result, stderr, status, said) in [
            (
                r#"{"usage": {"input_tokens": 1e400}, "denied_actions": [{"action": "read"}]}"#,
                "RESOURCE_EXHAUSTED",
                OutcomeStatus::AgentError,
                "agy denied the agent's actions: read",
            ),
            (
                r#"{"usage": {"input_tokens": 1e400}, "error": "RESOURCE_EXHAUSTED"}"#,
                "",
                OutcomeStatus::RateLimited,
                "agy printed an event that could not be read: RESOURCE_EXHAUSTED",
            ),
        ] {
            let (outcome, detail) = parsed(&answered(&raw_result(result), stderr));
            assert_eq!(outcome.status, status, "{result}");
            assert_eq!(detail, said, "{result}");
        }
    }

    #[test]
    fn a_declared_key_given_twice_is_refused_whatever_its_values() {
        let assert_refused = |stdout: &str, said: &str| {
            let (outcome, detail) = parsed(&answered(stdout, ""));
            assert_eq!(outcome.status, OutcomeStatus::AgentError, "{stdout}");
            assert_eq!(detail, said, "{stdout}");
        };
        let unread = "agy printed an event that could not be read";
        for result in [
            r#"{"status": "ERROR", "status": "SUCCESS"}"#,
            r#"{"status": null, "status": "SUCCESS"}"#,
            r#"{"status": "SUCCESS", "error": "bad", "error": null}"#,
            r#"{"status": "SUCCESS", "error": null, "error": null}"#,
            r#"{"status": "SUCCESS", "usage": {"input_tokens": 11}, "usage": null}"#,
            r#"{"status": "SUCCESS", "usage": {"input_tokens": null, "input_tokens": 11}}"#,
        ] {
            assert_refused(&raw_result(result), unread);
        }
        let denied = "agy denied the agent's actions, but the denial list could not be read";
        for result in [
            r#"{"denied_actions": [{"action": "read"}], "denied_actions": []}"#,
            r#"{"denied_actions": null, "denied_actions": []}"#,
            r#"{"denied_actions": [{"action": null, "action": "read"}]}"#,
        ] {
            assert_refused(&raw_result(result), denied);
        }
        let success = raw_result(r#"{"status": "SUCCESS", "response": "Done."}"#);
        for event in [
            r#"{"event": "step_update", "event": "init"}"#,
            r#"{"event": "init", "conversation_id": null, "conversation_id": "c-1"}"#,
            r#"{"event": "result", "result": null, "result": {"status": "SUCCESS"}}"#,
        ] {
            assert_refused(&format!("{event}\n{success}"), unread);
        }
    }

    #[test]
    fn keys_this_adapter_does_not_declare_are_ignored() {
        let mut event = ended(&json!({
            "status": "SUCCESS",
            "response": "Done.",
            "duration_seconds": 1.5,
            "finished_reason": "stop",
            "total_tokens": 16,
            "usage": { "input_tokens": 11, "total_tokens": 16 },
        }));
        event["sequence"] = json!(4);
        let (outcome, detail) = parsed(&answered(&event.to_string(), ""));
        assert_eq!(outcome.status, OutcomeStatus::Completed, "{detail}");
        assert_eq!(detail, "Done.");
        let usage = outcome.usage.expect("the declared usage was read");
        assert_eq!(usage.input_tokens, Some(11));
    }

    #[test]
    fn antigravity_tests_fixtures_stay_outside_the_production_region() {
        const EXPECTED_HEADER: &str = concat!(
            "#![forbid(\n",
            "    clippy::disallowed_methods,\n",
            "    clippy::disallowed_types,\n",
            "    clippy::disallowed_macros\n",
            ")]",
        );

        let source = include_str!("tests.rs");
        let region = crate::effects::production_region(source).replace("\r\n", "\n");
        assert_eq!(
            region.trim(),
            EXPECTED_HEADER,
            "the entire `effects::production_region` of `antigravity/tests.rs` must consist \
             solely of the `#![forbid(...)]` fence header with zero fixtures or items above \
             `#[cfg(test)] mod suite`"
        );
        let code = crate::effects::production_code(source);
        assert!(
            code.bytes().any(|byte| !byte.is_ascii_whitespace()),
            "extracted Antigravity test file must keep a non-empty `production_code` header \
             (the `#![forbid(...)]` fence) so `census_returns_the_only_token_that_reaches_a_consumer` \
             still counts it"
        );

        let normalized = source.replace("\r\n", "\n");
        let unguarded = normalized.replacen("#[cfg(test)]\nmod suite {", "mod suite {", 1);
        assert_ne!(
            unguarded, normalized,
            "inner `#[cfg(test)]` guard marker must be present"
        );
        assert_ne!(
            crate::effects::production_region(&unguarded).trim(),
            EXPECTED_HEADER,
            "positive control: removing the inner `#[cfg(test)]` guard leaks test code into \
             `production_region`"
        );

        let hoisted_fixture = normalized.replacen(
            "#[cfg(test)]\nmod suite {",
            "const VERDICT: &str = \"{}\";\n\n#[cfg(test)]\nmod suite {",
            1,
        );
        assert_ne!(
            crate::effects::production_region(&hoisted_fixture).trim(),
            EXPECTED_HEADER,
            "positive control: hoisting any fixture above `#[cfg(test)] mod suite` leaks it \
             into `production_region`"
        );
    }
}
