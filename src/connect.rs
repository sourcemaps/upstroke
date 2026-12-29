// LEGACY-EFFECT: this module is in the frozen legacy section of
// `effects/allowlist.toml`, which carries its justification.

#![allow(clippy::disallowed_methods, clippy::disallowed_macros)]

mod discovery;
mod pools;
mod render;

use std::fs;
use std::path::PathBuf;

use self::pools::{
    codex_tables_kept, has_codex_pool, operator_keys, pool_for_agent, settings_match,
    stable_content,
};
use crate::agent::{AdapterSource, BuiltinAdapters, Discovery};
use crate::capacity::Pool;
use crate::error::UpstrokeError;
use crate::util;

#[derive(Debug, Clone, Default)]
pub struct ConnectOptions {
    pub pools_path: Option<PathBuf>,

    pub force: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wrote {
    Written,

    Unchanged,

    Refused,
}

#[derive(Debug)]
pub struct ConnectReport {
    pub path: PathBuf,
    pub outcome: Wrote,

    pub content: String,

    pub agents: Vec<AgentReport>,
    pub warnings: Vec<String>,
}

#[derive(Debug)]
pub struct AgentReport {
    pub agent: String,

    pub outcome: Result<Discovery, String>,
    pub pool: Option<Pool>,
}

pub fn run(opts: &ConnectOptions) -> Result<ConnectReport, UpstrokeError> {
    run_with(
        opts,
        &BuiltinAdapters,
        crate::agent::ADAPTERS.iter().map(|a| a.id()),
    )
}

pub fn run_with<'a>(
    opts: &ConnectOptions,
    adapters: &dyn AdapterSource,
    ids: impl IntoIterator<Item = &'a str>,
) -> Result<ConnectReport, UpstrokeError> {
    // The report and the UTF-8 error each need a path they can own beyond the options borrow.
    let path = match &opts.pools_path {
        Some(path) => path.clone(),
        None => util::user_upstroke_dir()
            .map(|dir| dir.join("pools.toml"))
            .ok_or_else(|| UpstrokeError::Refused {
                message:
                    "cannot find a home directory to write ~/.upstroke/pools.toml into — pass \
                          --pools <path> to say where it should go"
                        .to_owned(),
            })?,
    };

    let existing_bytes = read_pools(&path)?;
    let existing_text = existing_bytes
        .as_deref()
        .map(|bytes| {
            std::str::from_utf8(bytes).map_err(|_| UpstrokeError::Io {
                path: path.clone(),
                source: std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "stream did not contain valid UTF-8",
                ),
            })
        })
        .transpose()?;
    let discovery::Discovered {
        agents,
        warnings,
        short_codex_list,
    } = discovery::agent_reports(adapters, ids, existing_text);

    let content = render::pools_file(&agents);
    // `write_pools` empties the file first, so a write that is cut off can lose the saved Codex
    // pool. While the list is short, only `--force` takes that risk.
    let leave_file =
        !opts.force && short_codex_list.is_some() && existing_text.is_some_and(has_codex_pool);
    // The reason the list is short, where the new content would change a saved Codex table.
    let codex_change = short_codex_list
        .filter(|_| existing_text.is_some_and(|existing| !codex_tables_kept(existing, &content)));

    let outcome = match (existing_text, codex_change) {
        (Some(existing), _)
            if toml::from_str::<toml::Table>(existing).is_ok()
                && stable_content(existing) == stable_content(&content) =>
        {
            Wrote::Unchanged
        }
        (_, Some(reason)) => return Err(codex_table_refusal(&path, reason)),
        (Some(existing), None) if !settings_match(existing, &content) && !opts.force => {
            Wrote::Refused
        }
        _ => {
            if read_pools(&path)? != existing_bytes {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "{} changed during discovery; no pools file was written. Run connect \
                         again to read the saved settings; --force does not override this refusal",
                        path.display()
                    ),
                });
            }
            if leave_file {
                Wrote::Unchanged
            } else {
                write_pools(&path, &content)?;
                Wrote::Written
            }
        }
    };

    Ok(ConnectReport {
        path,
        outcome,
        content,
        agents,
        warnings,
    })
}

fn codex_table_refusal(path: &std::path::Path, reason: String) -> UpstrokeError {
    let error = UpstrokeError::CodexRosterUpgrade { message: reason };
    UpstrokeError::Refused {
        message: format!(
            "cannot rediscover the saved Codex pool: {error}. {} was left unchanged, including \
             its operator settings; --force does not override this roster upgrade refusal",
            path.display()
        ),
    }
}

fn read_pools(path: &std::path::Path) -> Result<Option<Vec<u8>>, UpstrokeError> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(UpstrokeError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

fn write_pools(path: &std::path::Path, content: &str) -> Result<(), UpstrokeError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|source| UpstrokeError::Filesystem {
            operation: "create directory",
            path: parent.to_path_buf(),
            source,
        })?;
    }
    fs::write(path, content).map_err(|source| UpstrokeError::Filesystem {
        operation: "write pools file",
        path: path.to_path_buf(),
        source,
    })
}

pub fn render_report(report: &ConnectReport) -> String {
    render::report(report)
}

impl ConnectReport {
    pub fn refused(&self) -> bool {
        self.outcome == Wrote::Refused
    }
}

#[cfg(test)]
mod tests {
    use super::pools::{OperatorKeys, default_pool_name};
    use super::*;
    #[cfg(unix)]
    use crate::agent::codex::fixture::{ConfiguredCodex, Roster};
    use crate::agent::{AgentAdapter, AuthState, Caps, ListedModel, ProcessOutput, TaskRun};
    use crate::capacity::{PoolKind, Source};
    use crate::ir::Outcome;
    use crate::rundir::scratch_tree::ScratchTree;
    use crate::runner::CommandSpec;
    use std::path::Path;

    struct FakeAdapter {
        id: &'static str,
        discovery: Option<Discovery>,
    }

    impl AgentAdapter for FakeAdapter {
        fn id(&self) -> &'static str {
            self.id
        }

        fn probe(&self, _runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
            if self.discovery.is_none() {
                return Err(UpstrokeError::Agent {
                    message: "binary not found on PATH".to_owned(),
                });
            }
            Ok(Caps {
                version: "0.0.0-fake".to_owned(),
                json_output: true,
                session_resume: true,
                cost_reporting: true,
                read_only_mode: true,
                acp: false,
                model_list: false,
                models: None,
            })
        }

        fn build(&self, _run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
            unreachable!("connect never spawns an attempt")
        }

        fn parse(&self, _out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
            unreachable!("connect never parses an attempt")
        }

        fn discover(
            &self,
            _runner: &dyn crate::runner::Runner,
            _caps: &Caps,
        ) -> Result<Discovery, UpstrokeError> {
            self.discovery.clone().ok_or_else(|| UpstrokeError::Agent {
                message: "binary not found on PATH".to_owned(),
            })
        }
    }

    struct Machine {
        adapters: Vec<FakeAdapter>,
    }

    impl AdapterSource for Machine {
        fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
            self.adapters
                .iter()
                .find(|a| a.id == id)
                .map(|a| a as &dyn AgentAdapter)
        }
    }

    fn machine() -> Machine {
        Machine {
            adapters: vec![
                FakeAdapter {
                    id: "claude-code",
                    discovery: Some(Discovery {
                        auth: AuthState::Authenticated,
                        models: Vec::new(),
                        shape: Some(PoolKind::SubscriptionWindow),
                        notes: vec!["auth method `subscription`".to_owned()],
                    }),
                },
                FakeAdapter {
                    id: "copilot",
                    discovery: None,
                },
            ],
        }
    }

    /// A scratch tree for one test, guarded by the token that authorises
    /// its deletion. The caller joins `pools.toml` onto `tree.path()`.
    ///
    /// The helper here built `temp_dir()/upstroke-connect-<tag>-<pid>` and
    /// pre-cleaned it with a discarded `remove_dir_all` before it had any
    /// claim on the name, then returned a path under a root nothing
    /// reclaimed (`PR64-CLEANUP-003-SCRATCH-PRECLEAN`,
    /// `PR7-SCRATCH-FIXTURE-LEAK`). `acquire` refuses an occupied root
    /// rather than emptying it, keys on a ULID no recycled pid can supply,
    /// and reclaims on drop. It returns the tree rather than the file path
    /// because a guard dropped at the end of the calling statement takes
    /// the file with it.
    fn scratch(tag: &str) -> ScratchTree {
        let parent = std::env::temp_dir();
        match crate::rundir::scratch_tree::acquire(&parent, tag) {
            Ok(tree) => tree,
            Err(refusal) => panic!(
                "a scratch tree for `{tag}` under {}: {refusal:?}",
                parent.display()
            ),
        }
    }

    fn connect(path: &Path, force: bool) -> ConnectReport {
        run_with(
            &ConnectOptions {
                pools_path: Some(path.to_path_buf()),
                force,
            },
            &machine(),
            ["claude-code", "copilot"],
        )
        .expect("connect runs")
    }

    #[test]
    fn quoted_pool_renames_preserve_every_string_byte_without_force() {
        let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "connect-quoted")
            .expect("acquire an isolated pools directory");
        let path = tree.path().join("pools.toml");
        let machine = Machine {
            adapters: vec![FakeAdapter {
                id: "x y",
                discovery: Some(Discovery {
                    auth: AuthState::Authenticated,
                    models: Vec::new(),
                    shape: Some(PoolKind::Credits),
                    notes: Vec::new(),
                }),
            }],
        };
        let options = ConnectOptions {
            pools_path: Some(path.clone()),
            force: false,
        };
        let first = run_with(&options, &machine, ["x y"]).expect("generate a quoted pool key");
        assert_eq!(first.outcome, Wrote::Written);
        for header in [
            "[pools.\"x  y\"]",
            "[pools.\"x\ty\"]",
            "[pools.\"x\u{a0}y\"]",
            "[pools.'x  y']",
            "[pools.'x\ty']",
            "[pools.\" x y\"]",
            "[pools.\"x y \"]",
        ] {
            let renamed = first.content.replace("[pools.\"x y\"]", header);
            assert_ne!(renamed, first.content, "the header replacement must apply");
            let parsed: toml::Table = toml::from_str(&renamed).expect("a valid TOML rename");
            assert!(parsed.get("pools").is_some(), "the renamed pool exists");
            fs::write(&path, &renamed).expect("write the operator's rename");
            let next = run_with(&options, &machine, ["x y"]).expect("compare the renamed pool");
            assert_eq!(next.outcome, Wrote::Refused, "header {header:?}");
            assert_eq!(
                fs::read_to_string(&path).expect("read after refusal"),
                renamed
            );
        }
    }

    #[test]
    fn review_168_force_replaces_a_malformed_generated_header() {
        let tree = crate::rundir::scratch_tree::acquire(
            &std::env::temp_dir(),
            "review-168-malformed-header",
        )
        .expect("acquire isolated review fixture");
        let path = tree.path().join("pools.toml");
        let first = connect(&path, false);
        let (header, rest) = first
            .content
            .split_once('\n')
            .expect("generated file has a first header line");
        let malformed = format!("{header}\u{1}\n{rest}");
        assert!(toml::from_str::<toml::Table>(&malformed).is_err());
        fs::write(&path, &malformed).expect("corrupt only the generated header");
        assert_eq!(connect(&path, false).outcome, Wrote::Refused);
        assert_eq!(
            fs::read_to_string(&path).expect("read refusal bytes"),
            malformed
        );

        let forced = connect(&path, true);
        let persisted = fs::read_to_string(&path).expect("read forced result");
        let mut warnings = Vec::new();
        let loaded = crate::config::load(None, tree.path(), Some(&path), &mut warnings);
        assert_eq!(
            forced.outcome,
            Wrote::Written,
            "--force must repair malformed TOML; original bytes retained: {}; config reader: {loaded:?}",
            persisted == malformed,
        );
        assert!(loaded.is_ok(), "the repaired file must load: {loaded:?}");
        assert_ne!(persisted, malformed);
    }

    #[test]
    fn equivalent_toml_spellings_refresh_without_force() {
        let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "connect-spelling")
            .expect("acquire an isolated pools directory");
        let path = tree.path().join("pools.toml");
        let first = connect(&path, false);
        for (from, to) in [
            ("reserve = 0.20", "reserve = 0.2"),
            ("[pools.claude-code]", "[pools.'claude-code']"),
            ("[\"signals\", \"self\"]", "[ 'signals' ,\n 'self',\n]"),
            ("agent = \"claude-code\"", "agent = '''claude-code'''"),
        ] {
            let edited = first.content.replace(from, to);
            assert_ne!(edited, first.content, "the spelling change must apply");
            fs::write(&path, edited).expect("write an equivalent TOML spelling");
            assert_eq!(connect(&path, false).outcome, Wrote::Written, "{to}");
            assert_eq!(connect(&path, false).outcome, Wrote::Unchanged, "{to}");
        }
    }

    #[test]
    fn a_changed_multiline_string_is_refused_without_force() {
        let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "connect-multiline")
            .expect("acquire an isolated pools directory");
        let path = tree.path().join("pools.toml");
        let first = connect(&path, false);
        for spelling in ["'''claude-\ncode'''", "\"\"\"claude-\ncode\"\"\""] {
            let edited = first
                .content
                .replace("agent = \"claude-code\"", &format!("agent = {spelling}"));
            assert_ne!(edited, first.content, "the multiline change must apply");
            toml::from_str::<toml::Table>(&edited).expect("valid multiline TOML string");
            fs::write(&path, &edited).expect("write a changed multiline string");
            assert_eq!(connect(&path, false).outcome, Wrote::Refused);
            assert_eq!(
                fs::read_to_string(&path).expect("read after refusal"),
                edited
            );
        }
    }

    #[test]
    fn an_old_integer_allowance_requires_force_once_when_the_writer_uses_a_float() {
        let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "connect-integer")
            .expect("acquire an isolated pools directory");
        let path = tree.path().join("pools.toml");
        let first = connect(&path, false);

        let old = first.content.replace(
            "agent = \"claude-code\"",
            "agent = \"claude-code\"\nmonthly_allowance = 10000000000000000",
        );
        assert_ne!(old, first.content, "insert the previous allowance spelling");
        fs::write(&path, &old).expect("write the old renderer's integer spelling");
        assert_eq!(connect(&path, false).outcome, Wrote::Refused);
        assert_eq!(fs::read_to_string(&path).expect("read after refusal"), old);
        assert_eq!(connect(&path, true).outcome, Wrote::Written);
        let mut warnings = Vec::new();
        let config = crate::config::load(None, tree.path(), Some(&path), &mut warnings)
            .expect("the real config reader accepts the rewritten allowance");
        assert_eq!(
            config.pools.first().expect("one pool").monthly_allowance,
            crate::capacity::Allowance::Units(1e16)
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(connect(&path, false).outcome, Wrote::Unchanged);
    }

    #[test]
    fn force_rejects_invalid_allowances_and_preserves_other_operator_keys() {
        let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "connect-allowance")
            .expect("acquire an isolated pools directory");
        let path = tree.path().join("pools.toml");
        for allowance in [
            "nan", "inf", "-inf", "0", "-1", "0.0", "-0.0", "-1.5", "true", "'bad'",
        ] {
            let existing = format!(
                "[pools.claude-code]\nkind = 'subscription-window'\nagent = 'claude-code'\n\
                 profile = 'work'\nendpoint = 'http://host/#work'\nmonthly_allowance = {allowance}\n"
            );
            fs::write(&path, &existing).expect("write an invalid allowance with other valid keys");
            let mut warnings = Vec::new();
            assert!(
                crate::config::load(None, tree.path(), Some(&path), &mut warnings).is_err(),
                "the real reader rejects {allowance}"
            );
            assert_eq!(connect(&path, false).outcome, Wrote::Refused);
            assert_eq!(
                fs::read_to_string(&path).expect("read after refusal"),
                existing
            );
            let forced = connect(&path, true);
            assert_eq!(forced.outcome, Wrote::Written);
            let mut warnings = Vec::new();
            let config = crate::config::load(None, tree.path(), Some(&path), &mut warnings)
                .expect("the real reader accepts what --force wrote");
            let pool = config.pools.first().expect("one pool");
            assert_eq!(pool.monthly_allowance, crate::capacity::Allowance::Auto);
            assert_eq!(pool.profile.as_deref(), Some("work"));
            assert_eq!(pool.endpoint.as_deref(), Some("http://host/#work"));
            assert!(warnings.is_empty(), "{warnings:?}");
            assert!(
                forced
                    .warnings
                    .iter()
                    .any(|warning| warning.contains("monthly_allowance")),
                "the rejection of {allowance} is visible: {:?}",
                forced.warnings
            );
        }
    }

    #[test]
    fn force_keeps_positive_allowances_the_config_reader_accepts() {
        let tree =
            crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "connect-valid-allowance")
                .expect("acquire an isolated pools directory");
        let path = tree.path().join("pools.toml");
        for (spelling, expected) in [
            ("1e-300", 1e-300),
            ("0.5", 0.5),
            ("300", 300.0),
            ("1e16", 1e16),
            ("1e300", 1e300),
        ] {
            fs::write(
                &path,
                format!("[pools.claude-code]\nmonthly_allowance = {spelling}\n"),
            )
            .expect("write a valid allowance");
            let report = connect(&path, true);
            assert_eq!(report.outcome, Wrote::Written);
            assert!(report.warnings.is_empty(), "{:?}", report.warnings);
            let mut warnings = Vec::new();
            let config = crate::config::load(None, tree.path(), Some(&path), &mut warnings)
                .expect("the real reader accepts the carried allowance");
            assert_eq!(
                config.pools.first().expect("one pool").monthly_allowance,
                crate::capacity::Allowance::Units(expected),
                "{spelling}"
            );
            assert!(warnings.is_empty(), "{warnings:?}");
        }
    }

    #[test]
    fn invalid_toml_in_a_comment_is_refused_without_force() {
        let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "connect-comment")
            .expect("acquire an isolated pools directory");
        let path = tree.path().join("pools.toml");
        let first = connect(&path, false);
        let invalid = format!("# operator note with \u{1} control\n{}", first.content);
        assert!(toml::from_str::<toml::Table>(&invalid).is_err());
        fs::write(&path, &invalid).expect("write a malformed comment");
        assert_eq!(connect(&path, false).outcome, Wrote::Refused);
        assert_eq!(
            fs::read_to_string(&path).expect("read after refusal"),
            invalid
        );
        assert_eq!(connect(&path, true).outcome, Wrote::Written);
    }

    #[test]
    fn a_different_header_timestamp_is_unchanged_and_keeps_the_existing_bytes() {
        let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "connect-timestamp")
            .expect("acquire an isolated pools directory");
        let path = tree.path().join("pools.toml");
        let first = connect(&path, false);
        let old = render::pools_file_at(&first.agents, "1900-01-01T00:00:00Z");
        assert_ne!(old, first.content, "the timestamp must differ");
        fs::write(&path, &old).expect("write a controlled older timestamp");
        assert_eq!(connect(&path, false).outcome, Wrote::Unchanged);
        assert_eq!(fs::read_to_string(&path).expect("read unchanged file"), old);
    }

    #[test]
    fn the_timestamp_prefix_on_a_later_comment_does_not_hide_a_content_change() {
        let tree =
            crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "connect-later-prefix")
                .expect("acquire an isolated pools directory");
        let path = tree.path().join("pools.toml");
        let first = connect(&path, false);

        let annotated = format!("{}{} operator note\n", first.content, render::WRITTEN_BY);
        fs::write(&path, annotated).expect("append a comment using the header prefix");
        assert_eq!(connect(&path, false).outcome, Wrote::Written);
    }

    #[test]
    fn an_unreadable_existing_file_is_an_error_even_with_force() {
        let tree =
            crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "connect-read-error")
                .expect("acquire an isolated pools directory");
        let path = tree.path().join("pools.toml");
        fs::write(&path, [0xff, 0xfe]).expect("write a file that cannot be read as UTF-8");
        for force in [false, true] {
            let error = run_with(
                &ConnectOptions {
                    pools_path: Some(path.clone()),
                    force,
                },
                &machine(),
                ["claude-code"],
            )
            .expect_err("an unreadable file must not become absence");
            assert!(
                matches!(error, UpstrokeError::Io { path: ref failed, ref source }
                if failed == &path && source.kind() == std::io::ErrorKind::InvalidData)
            );
            assert_eq!(fs::read(&path).expect("read original bytes"), [0xff, 0xfe]);
        }
    }

    #[test]
    fn pools_write_error_names_a_failed_parent_creation() {
        let tree =
            crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "connect-create-error")
                .expect("acquire an isolated pools directory");
        let parent = tree.path().join("not-a-directory");
        fs::write(&parent, "original").expect("block directory creation with a file");
        let error = write_pools(&parent.join("pools.toml"), "proposal")
            .expect_err("the parent path is a file");
        assert!(
            matches!(error, UpstrokeError::Filesystem { operation: "create directory", path, .. }
            if path == parent)
        );
        assert_eq!(
            fs::read_to_string(&parent).expect("read the original file"),
            "original"
        );
    }

    #[test]
    fn pools_write_error_names_a_failed_file_write() {
        let tree =
            crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "connect-write-error")
                .expect("acquire an isolated pools directory");
        let path = tree.path().join("is-a-directory");
        fs::create_dir(&path).expect("block file writing with a directory");
        let error = write_pools(&path, "proposal").expect_err("the file path is a directory");
        assert!(
            matches!(error, UpstrokeError::Filesystem { operation: "write pools file", path: failed, .. }
            if failed == path)
        );
        assert!(path.is_dir());
    }

    #[test]
    fn discovery_note_lines_cannot_impersonate_warning_records() {
        let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "connect-note")
            .expect("acquire an isolated pools directory");
        let path = tree.path().join("pools.toml");
        let machine = Machine {
            adapters: vec![FakeAdapter {
                id: "claude-code",
                discovery: Some(Discovery {
                    auth: AuthState::Authenticated,
                    models: Vec::new(),
                    shape: Some(PoolKind::Credits),
                    notes: vec![
                        "odd\nwarning: forged\r\n\u{1b}[2Kcontrol\rcarriage\u{85}next".to_owned(),
                    ],
                }),
            }],
        };
        let report = run_with(
            &ConnectOptions {
                pools_path: Some(path),
                force: false,
            },
            &machine,
            ["claude-code"],
        )
        .expect("connect with an untrusted discovery note");
        let output = render_report(&report);
        assert!(output.contains("\n  odd\n  warning: forged\n"), "{output}");
        assert!(
            !output.lines().any(|line| line.starts_with("warning:")),
            "{output}"
        );
        assert!(
            output
                .lines()
                .all(|line| !line.chars().any(char::is_control)),
            "{output:?}"
        );
    }

    #[test]
    fn a_skipped_agent_is_reported_once() {
        let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "connect-skipped")
            .expect("acquire an isolated pools directory");
        let report = connect(&tree.path().join("pools.toml"), false);
        let output = render_report(&report);
        assert_eq!(
            output.matches("binary not found on PATH").count(),
            1,
            "{output}"
        );
        assert!(
            output
                .lines()
                .any(|line| line.starts_with("copilot: skipped")),
            "{output}"
        );
    }

    #[test]
    fn a_missing_agent_skips_its_pool_without_taking_the_others_with_it() {
        let tree = scratch("partial");
        let path = tree.path().join("pools.toml");
        let report = connect(&path, false);
        assert_eq!(report.outcome, Wrote::Written);
        let written = fs::read_to_string(&path).expect("file");
        assert!(written.contains("[pools.claude-code]"), "{written}");
        assert!(
            !written.contains("[pools.copilot]"),
            "no pool for a CLI that is not installed: {written}"
        );
        assert!(
            written.contains("# copilot: not usable"),
            "and it says why: {written}"
        );
        assert!(
            report.warnings.is_empty(),
            "warnings: {:?}",
            report.warnings
        );
    }

    #[test]
    fn what_connect_writes_parses_back_into_the_pools_it_describes() {
        let tree = scratch("roundtrip");
        let path = tree.path().join("pools.toml");
        connect(&path, false);
        let mut warnings = Vec::new();
        let hermetic = path.parent().expect("parent").to_path_buf();
        let cfg = crate::config::load(None, &hermetic, Some(&path), &mut warnings)
            .expect("the written file parses");
        assert_eq!(cfg.pools.len(), 1);
        let pool = &cfg.pools[0];
        assert_eq!(pool.name, "claude-code");
        assert_eq!(pool.kind, PoolKind::SubscriptionWindow);
        assert_eq!(pool.agent, "claude-code");
        assert_eq!(pool.sources, [Source::Signals, Source::SelfMetered]);
        assert_eq!(pool.safety_margin, crate::capacity::DEFAULT_SAFETY_MARGIN);
        assert_eq!(pool.reserve, crate::capacity::DEFAULT_RESERVE);
        assert_eq!(pool.profile, None, "connect never invents a profile");
        assert!(warnings.is_empty(), "warnings: {warnings:?}");
    }

    #[test]
    fn the_pool_keys_and_the_default_pool_names_are_frozen() {
        let tree = scratch("frozen");
        let path = tree.path().join("pools.toml");
        fs::write(
            &path,
            "[pools.frozen]\n\
             kind = \"subscription-window\"\n\
             agent = \"claude-code\"\n\
             window = \"5h\"\n\
             weekly = true\n\
             sources = [\"signals\"]\n\
             safety_margin = 0.25\n\
             reserve = 0.1\n\
             monthly_allowance = 300\n\
             endpoint = \"http://homeserver:11434/v1\"\n\
             profile = \"/profiles/frozen\"\n",
        )
        .expect("write a pool that sets every frozen key");
        let rule = "DESIGN.md §17 freezes the pool keys and the default pool name: a change adds \
                    a new key beside the old one, which is still read, and the default pool name \
                    never changes";
        let mut warnings = Vec::new();
        let cfg = crate::config::load(None, tree.path(), Some(&path), &mut warnings)
            .unwrap_or_else(|error| panic!("{rule}; the reader refused the frozen keys: {error}"));
        let pool = cfg.pools.first().expect("the one pool");
        let read = [
            ("kind", pool.kind == PoolKind::SubscriptionWindow),
            ("agent", pool.agent == "claude-code"),
            (
                "window",
                pool.window == Some(std::time::Duration::from_secs(5 * 3600)),
            ),
            ("weekly", pool.weekly),
            ("sources", pool.sources == [Source::Signals]),
            ("safety_margin", pool.safety_margin == 0.25),
            ("reserve", pool.reserve == 0.1),
            (
                "monthly_allowance",
                pool.monthly_allowance == crate::capacity::Allowance::Units(300.0),
            ),
            (
                "endpoint",
                pool.endpoint.as_deref() == Some("http://homeserver:11434/v1"),
            ),
            (
                "profile",
                pool.profile.as_deref() == Some("/profiles/frozen"),
            ),
        ];
        let unread: Vec<&str> = read
            .iter()
            .filter(|(_, held)| !held)
            .map(|(key, _)| *key)
            .collect();
        let names: Vec<(&str, &str)> = ["claude-code", "copilot", "codex", "antigravity"]
            .map(|agent| (agent, default_pool_name(agent)))
            .to_vec();

        assert_eq!(
            (unread, warnings, names),
            (
                Vec::<&str>::new(),
                Vec::<String>::new(),
                vec![
                    ("claude-code", "claude-code"),
                    ("copilot", "copilot"),
                    ("codex", "codex"),
                    ("antigravity", "antigravity"),
                ],
            ),
            "{rule}: (pool keys the reader no longer reads, its warnings, the default pool \
             name for each agent)"
        );
    }

    #[test]
    fn an_existing_file_that_differs_is_never_clobbered() {
        let tree = scratch("clobber");
        let path = tree.path().join("pools.toml");
        let mine = "[pools.claude-code]\nkind = \"subscription-window\"\nagent = \
                    \"claude-code\"\nprofile = \"work\"\nmonthly_allowance = 300\n";
        fs::write(&path, mine).expect("hand-written file");

        let report = connect(&path, false);
        assert_eq!(report.outcome, Wrote::Refused);
        assert!(report.refused());
        assert_eq!(
            fs::read_to_string(&path).expect("still there"),
            mine,
            "the hand-written file is untouched"
        );
        let rendered = render_report(&report);
        assert!(rendered.contains("--force"), "{rendered}");
        assert!(
            rendered.contains("[pools.claude-code]"),
            "it shows what it would have written: {rendered}"
        );

        let forced = connect(&path, true);
        assert_eq!(forced.outcome, Wrote::Written);
        let after = fs::read_to_string(&path).expect("file");
        assert!(
            after.contains("profile = \"work\"") && after.contains("monthly_allowance = 300"),
            "--force keeps operator keys:
{after}"
        );
        assert!(
            after.contains("weekly = true"),
            "and still refreshes the rest:
{after}"
        );
    }

    #[test]
    fn operator_keys_with_toml_escapes_survive_a_force_and_read_back_unchanged() {
        let tree = scratch("escapes");
        let path = tree.path().join("pools.toml");
        let mine = "[pools.claude-code]\nkind = \"subscription-window\"\nagent = \"claude-code\"\n\
                    profile = 'C:\\Users\\me\\.claude-work'\nendpoint = \"http://host/#frag \\\"q\\\"\"\n";
        fs::write(&path, mine).expect("hand-written file");

        let forced = connect(&path, true);
        assert_eq!(forced.outcome, Wrote::Written);
        let mut warnings = Vec::new();
        let hermetic = path.parent().expect("parent").to_path_buf();
        let cfg = crate::config::load(None, &hermetic, Some(&path), &mut warnings)
            .expect("the file --force wrote parses");
        let pool = cfg.pools.first().expect("one pool");
        assert_eq!(pool.profile.as_deref(), Some(r"C:\Users\me\.claude-work"));
        assert_eq!(pool.endpoint.as_deref(), Some(r#"http://host/#frag "q""#));
        assert!(warnings.is_empty(), "warnings: {warnings:?}");

        let again = connect(&path, false);
        assert_eq!(again.outcome, Wrote::Unchanged, "{}", again.content);
        assert!(
            again
                .content
                .contains("profile = \"C:\\\\Users\\\\me\\\\.claude-work\""),
            "{}",
            again.content
        );
    }

    #[test]
    fn a_renamed_pool_whose_key_carries_an_escaped_quote_is_refused_not_overwritten() {
        let machine = Machine {
            adapters: vec![FakeAdapter {
                id: "x\"#A",
                discovery: Some(Discovery {
                    auth: AuthState::Authenticated,
                    models: Vec::new(),
                    shape: Some(PoolKind::Credits),
                    notes: Vec::new(),
                }),
            }],
        };
        let tree = scratch("escaped-key");
        let path = tree.path().join("pools.toml");
        let opts = ConnectOptions {
            pools_path: Some(path.clone()),
            force: false,
        };
        let first = run_with(&opts, &machine, ["x\"#A"]).expect("first connect");
        assert_eq!(first.outcome, Wrote::Written);
        let written = fs::read_to_string(&path).expect("file");
        assert!(
            written.contains("[pools.\"x\\\"#A\"]"),
            "the key is quoted and escaped: {written}"
        );

        let renamed = written.replace("[pools.\"x\\\"#A\"]", "[pools.\"x\\\"#B\"]");
        assert_ne!(renamed, written, "the rename changed the file");
        fs::write(&path, &renamed).expect("renamed by hand");
        let second = run_with(&opts, &machine, ["x\"#A"]).expect("second connect");
        assert_eq!(
            second.outcome,
            Wrote::Refused,
            "a renamed pool is a settings difference"
        );
        assert_eq!(
            fs::read_to_string(&path).expect("file"),
            renamed,
            "the operator's rename is untouched"
        );
    }

    #[test]
    fn a_file_connect_cannot_parse_carries_nothing_and_the_refusal_does_not_claim_otherwise() {
        let tree = scratch("unparseable");
        let path = tree.path().join("pools.toml");
        let mine = "[pools.claude-code]\nkind = \"subscription-window\"\nagent = \"claude-code\"\n\
                    profile = \"work\"\nthis line is not toml\n";
        fs::write(&path, mine).expect("hand-written file");
        let report = connect(&path, false);
        assert_eq!(report.outcome, Wrote::Refused);
        assert!(
            !report.content.contains("profile = "),
            "nothing was carried out of a file that does not parse:\n{}",
            report.content
        );
        let rendered = render_report(&report);
        assert!(
            !rendered.contains("profile = \"work\""),
            "the proposed text shows the profile is gone: {rendered}"
        );
        assert!(
            rendered.contains("only when it can parse the existing file"),
            "the refusal says when keys are carried, not that they were: {rendered}"
        );
        assert_eq!(
            fs::read_to_string(&path).expect("file"),
            mine,
            "and nothing was written"
        );
    }

    #[test]
    fn re_connecting_an_unchanged_machine_reports_unchanged_rather_than_a_conflict() {
        let tree = scratch("idempotent");
        let path = tree.path().join("pools.toml");
        connect(&path, false);
        let first = fs::read_to_string(&path).expect("file");

        let again = connect(&path, false);
        assert_eq!(again.outcome, Wrote::Unchanged, "{:?}", again.outcome);
        assert_eq!(
            fs::read_to_string(&path).expect("file"),
            first,
            "nothing changed, so nothing was rewritten — including the date it says it was written"
        );

        fs::write(&path, format!("# my own note\n{first}")).expect("annotate");
        assert_eq!(connect(&path, false).outcome, Wrote::Written);
    }

    #[test]
    fn a_login_between_connects_updates_the_file() {
        let tree = scratch("relogin");
        let path = tree.path().join("pools.toml");
        let with = |auth: AuthState| Machine {
            adapters: vec![FakeAdapter {
                id: "claude-code",
                discovery: Some(Discovery {
                    auth,
                    models: Vec::new(),
                    shape: Some(PoolKind::SubscriptionWindow),
                    notes: Vec::new(),
                }),
            }],
        };
        let opts = |force| ConnectOptions {
            pools_path: Some(path.clone()),
            force,
        };
        run_with(
            &opts(false),
            &with(AuthState::NotAuthenticated),
            ["claude-code"],
        )
        .expect("first connect");
        assert!(
            fs::read_to_string(&path)
                .expect("file")
                .contains("NOT signed in"),
            "precondition"
        );

        let second = run_with(
            &opts(false),
            &with(AuthState::Authenticated),
            ["claude-code"],
        )
        .expect("second connect");
        assert_eq!(second.outcome, Wrote::Written, "the auth state changed");
        assert!(
            !fs::read_to_string(&path)
                .expect("file")
                .contains("NOT signed in"),
            "the file must not still say the operator is signed out:\n{}",
            fs::read_to_string(&path).expect("file")
        );
    }

    #[test]
    fn a_cli_that_lists_models_is_cross_checked_against_the_catalog() {
        let machine = Machine {
            adapters: vec![FakeAdapter {
                id: "copilot",
                discovery: Some(Discovery {
                    auth: AuthState::Authenticated,

                    models: [
                        "gpt-5-mini",
                        "gemini-3.1-pro",
                        "claude-sonnet-5",
                        "claude-opus-5",
                    ]
                    .map(str::to_owned)
                    .to_vec(),
                    shape: Some(PoolKind::Credits),
                    notes: Vec::new(),
                }),
            }],
        };
        let tree = scratch("crosscheck");
        let report = run_with(
            &ConnectOptions {
                pools_path: Some(tree.path().join("pools.toml")),
                force: false,
            },
            &machine,
            ["copilot"],
        )
        .expect("connect runs");
        let warning = report
            .warnings
            .iter()
            .find(|w| w.contains("does not advertise"))
            .unwrap_or_else(|| panic!("expected a cross-check warning: {:?}", report.warnings));
        assert!(
            warning.contains("gpt-5.3-codex"),
            "names the frontier slug the second opinion depends on: {warning}"
        );
    }

    #[test]
    fn an_undetectable_plan_shape_takes_a_default_and_says_so() {
        let machine = Machine {
            adapters: vec![FakeAdapter {
                id: "copilot",
                discovery: Some(Discovery::unknown().with_note("no auth query exists")),
            }],
        };
        let tree = scratch("shape");
        let path = tree.path().join("pools.toml");
        let report = run_with(
            &ConnectOptions {
                pools_path: Some(path),
                force: false,
            },
            &machine,
            ["copilot"],
        )
        .expect("connect runs");
        assert!(
            report.content.contains("kind = \"credits\""),
            "{}",
            report.content
        );
        assert!(
            report.content.contains("kind below is a default"),
            "the default is visible in the file: {}",
            report.content
        );
        assert!(
            report
                .content
                .contains("auth state could not be determined"),
            "unknown auth never renders as 'not connected': {}",
            report.content
        );
    }

    #[test]
    fn discovery_against_the_real_claude_binary_when_present() {
        let runner = crate::runner::host::HostRunner::new();
        let Ok(caps) = crate::agent::claude::ClaudeCodeAdapter.probe(&runner) else {
            eprintln!("skipped: no claude on PATH");
            return;
        };
        let discovery = crate::agent::claude::ClaudeCodeAdapter
            .discover(&runner, &caps)
            .expect("discovery never fails on a CLI that probes");

        assert!(
            !discovery.notes.is_empty(),
            "discovery always says how it worked it out"
        );
        assert!(
            discovery.models.is_empty() || caps.model_list,
            "models may only be reported by a CLI whose --help advertises listing"
        );
    }

    const USAGE_KEYS: &str = "usage_provider = \"anthropic-cost\"\n\
                              usage_token_env = \"ANTHROPIC_ADMIN_KEY\"\n";

    fn the_one_pool(path: &Path) -> Pool {
        let mut warnings = Vec::new();
        let hermetic = path.parent().expect("the pools file is in a directory");
        let mut cfg = crate::config::load(None, hermetic, Some(path), &mut warnings)
            .unwrap_or_else(|error| panic!("the written file loads: {error}"));
        assert_eq!(cfg.pools.len(), 1, "one usable agent, one pool");
        cfg.pools.remove(0)
    }

    #[test]
    fn connect_writes_no_usage_key_of_its_own() {
        let tree = scratch("usage-none");
        let path = tree.path().join("pools.toml");
        let report = connect(&path, false);
        assert_eq!(report.outcome, Wrote::Written);
        let settings: Vec<&str> = report
            .content
            .lines()
            .filter(|line| !line.starts_with('#'))
            .collect();
        assert!(
            !settings.iter().any(|line| line.contains("usage_")),
            "which provider to ask, and with what credential, is the operator's to say: \
             {settings:?}"
        );
        assert_eq!(the_one_pool(&path).usage, None);
    }

    #[test]
    fn usage_keys_an_operator_added_survive_a_connect_without_force() {
        let tree = scratch("usage-carried");
        let path = tree.path().join("pools.toml");
        let first = connect(&path, false);
        fs::write(&path, format!("{}{USAGE_KEYS}", first.content)).expect("the operator's edit");

        let second = connect(&path, false);
        assert_ne!(
            second.outcome,
            Wrote::Refused,
            "keys connect carries are not a conflict with what it would write"
        );
        assert!(second.warnings.is_empty(), "{:?}", second.warnings);
        assert_eq!(connect(&path, false).outcome, Wrote::Unchanged);

        let pool = the_one_pool(&path);
        assert_eq!(
            pool.usage,
            Some(crate::capacity::UsageSource {
                provider: crate::capacity::UsageProvider::AnthropicCost,
                token_env: Some("ANTHROPIC_ADMIN_KEY".to_owned()),
                account: None,
            })
        );
        assert!(
            pool.sources.contains(&Source::ProviderEndpoint),
            "the reader takes the provider as the source's opt-in: {:?}",
            pool.sources
        );
        let written = fs::read_to_string(&path).expect("the file");
        assert!(
            written.contains("sources = [\"signals\", \"self\"]"),
            "connect still writes the two sources it discovers: {written}"
        );
    }

    #[test]
    fn force_carries_the_usage_keys_with_the_other_operator_keys() {
        let tree = scratch("usage-forced");
        let path = tree.path().join("pools.toml");
        fs::write(
            &path,
            "[pools.claude-code]\nkind = \"api-key\"\nagent = \"claude-code\"\nreserve = 0.5\n\
             monthly_allowance = 250\nusage_provider = \"github-ai-credits\"\n\
             usage_token_env = \"GH_PLAN_TOKEN\"\nusage_account = \"octo-cat\"\n",
        )
        .expect("a hand-written file");
        assert_eq!(connect(&path, false).outcome, Wrote::Refused);

        let forced = connect(&path, true);
        assert_eq!(forced.outcome, Wrote::Written);
        assert!(forced.warnings.is_empty(), "{:?}", forced.warnings);
        let pool = the_one_pool(&path);
        assert_eq!(
            pool.reserve,
            crate::capacity::DEFAULT_RESERVE,
            "not an operator key"
        );
        assert_eq!(
            pool.monthly_allowance,
            crate::capacity::Allowance::Units(250.0)
        );
        assert_eq!(
            pool.usage,
            Some(crate::capacity::UsageSource {
                provider: crate::capacity::UsageProvider::GithubAiCredits,
                token_env: Some("GH_PLAN_TOKEN".to_owned()),
                account: Some("octo-cat".to_owned()),
            })
        );
    }

    #[test]
    fn usage_keys_the_reader_would_refuse_are_not_carried_and_a_credential_is_not_repeated() {
        for (keys, says) in [
            (
                "usage_provider = \"anthropic-cost\"\nusage_token_env = \"sk-ant-admin01-LEAK\"\n",
                "NAME of an environment variable",
            ),
            (
                "usage_provider = \"claude-subscription\"\nusage_token_env = \"TOKEN\"\n",
                "is not recognized",
            ),
            ("usage_token_env = \"TOKEN\"\n", "no `usage_provider`"),
            (
                "usage_provider = \"github-ai-credits\"\nusage_token_env = \"TOKEN\"\n\
                 usage_account = \"../orgs/acme\"\n",
                "`usage_account` must be an account name",
            ),
        ] {
            let tree = scratch("usage-invalid");
            let path = tree.path().join("pools.toml");
            fs::write(
                &path,
                format!(
                    "[pools.claude-code]\nkind = \"subscription-window\"\nagent = \
                     \"claude-code\"\nprofile = \"/profiles/work\"\n{keys}"
                ),
            )
            .expect("a hand-written file");

            let forced = connect(&path, true);
            assert_eq!(forced.outcome, Wrote::Written, "{keys}");
            assert_eq!(forced.warnings.len(), 1, "{:?}", forced.warnings);
            let warning = &forced.warnings[0];
            assert!(warning.contains(says), "{warning}");
            assert!(warning.contains("were not carried"), "{warning}");
            assert!(!warning.contains("LEAK"), "{warning}");
            assert!(!forced.content.contains("LEAK"), "{}", forced.content);
            assert!(
                !forced
                    .content
                    .lines()
                    .any(|line| !line.starts_with('#') && line.contains("usage_")),
                "{}",
                forced.content
            );
            let pool = the_one_pool(&path);
            assert_eq!(pool.usage, None);
            assert_eq!(
                pool.profile.as_deref(),
                Some("/profiles/work"),
                "a valid operator key beside the refused ones is still carried"
            );
        }
    }

    fn both_agents_signed_in() -> Machine {
        let signed_in = |id: &'static str, shape: PoolKind| FakeAdapter {
            id,
            discovery: Some(Discovery {
                auth: AuthState::Authenticated,
                models: Vec::new(),
                shape: Some(shape),
                notes: Vec::new(),
            }),
        };
        Machine {
            adapters: vec![
                signed_in("claude-code", PoolKind::SubscriptionWindow),
                signed_in("copilot", PoolKind::Credits),
            ],
        }
    }

    const OTHER_POOL: &str = "[pools.claude-code]\nkind = \"subscription-window\"\nagent = \
                              \"claude-code\"\nprofile = \"/profiles/work\"\n\
                              monthly_allowance = 300\nendpoint = \"http://homeserver:11434/v1\"\n";

    fn force_both_pools(path: &Path, copilot_keys: &str) -> (ConnectReport, Vec<Pool>) {
        fs::write(
            path,
            format!(
                "{OTHER_POOL}[pools.copilot]\nkind = \"credits\"\nagent = \"copilot\"\n\
                 {copilot_keys}"
            ),
        )
        .expect("a hand-written file with two pools");
        let forced = run_with(
            &ConnectOptions {
                pools_path: Some(path.to_path_buf()),
                force: true,
            },
            &both_agents_signed_in(),
            ["claude-code", "copilot"],
        )
        .expect("connect runs");
        let mut warnings = Vec::new();
        let hermetic = path.parent().expect("the pools file is in a directory");
        let cfg = crate::config::load(None, hermetic, Some(path), &mut warnings)
            .unwrap_or_else(|error| panic!("the file --force wrote loads: {error}"));
        assert!(warnings.is_empty(), "{warnings:?}");
        (forced, cfg.pools)
    }

    fn assert_the_other_pool_kept_its_keys(pools: &[Pool]) {
        let other = pools
            .iter()
            .find(|pool| pool.name == "claude-code")
            .unwrap_or_else(|| panic!("no claude-code pool in {pools:?}"));
        assert_eq!(other.profile.as_deref(), Some("/profiles/work"));
        assert_eq!(
            other.monthly_allowance,
            crate::capacity::Allowance::Units(300.0)
        );
        assert_eq!(
            other.endpoint.as_deref(),
            Some("http://homeserver:11434/v1")
        );
    }

    #[test]
    fn mistyped_usage_key_must_not_delete_other_pools_profiles() {
        let tree = scratch("usage-mistyped-beside");
        let (forced, pools) =
            force_both_pools(&tree.path().join("pools.toml"), "usage_provider = 42\n");
        assert_eq!(forced.outcome, Wrote::Written);
        assert_eq!(pools.len(), 2, "{pools:?}");
        assert_the_other_pool_kept_its_keys(&pools);
        assert_eq!(
            forced.warnings,
            ["pool `copilot`: `usage_provider` must be a string; it was not carried"]
        );
        let rendered = render_report(&forced);
        assert!(
            rendered.lines().any(|line| line
                == "warning: pool `copilot`: `usage_provider` must be a string; it was not \
                    carried"),
            "{rendered}"
        );
    }

    #[test]
    fn review409_bad_usage_type_preserves_other_pools_operator_keys() {
        for key in ["usage_provider", "usage_token_env", "usage_account"] {
            for (value, spelled) in [
                ("424242", "424242"),
                ("42.5", "42.5"),
                ("true", "true"),
                ("1979-05-27T07:32:00Z", "1979"),
                ("[\"LEAK\"]", "LEAK"),
                ("{ token = \"LEAK\" }", "LEAK"),
            ] {
                let tree = scratch("usage-mistyped-each");
                let (forced, pools) = force_both_pools(
                    &tree.path().join("pools.toml"),
                    &format!("{key} = {value}\n"),
                );
                assert_eq!(forced.outcome, Wrote::Written, "{key} = {value}");
                assert_the_other_pool_kept_its_keys(&pools);
                assert_eq!(
                    forced.warnings.len(),
                    1,
                    "{key} = {value}: {:?}",
                    forced.warnings
                );
                let warning = &forced.warnings[0];
                assert!(warning.starts_with("pool `copilot`: "), "{warning}");
                assert!(
                    warning.contains(&format!("`{key}` must be a string")),
                    "{warning}"
                );
                assert!(!warning.contains(spelled), "{warning}");
                assert!(
                    !forced
                        .content
                        .lines()
                        .any(|line| !line.starts_with('#') && line.contains("usage_")),
                    "{}",
                    forced.content
                );
            }
        }
    }

    #[test]
    fn a_pool_whose_own_usage_account_is_mistyped_keeps_its_own_profile() {
        let tree = scratch("usage-account-mistyped");
        let path = tree.path().join("pools.toml");
        fs::write(
            &path,
            "[pools.claude-code]\nkind = \"subscription-window\"\nagent = \"claude-code\"\n\
             profile = \"/profiles/work\"\nusage_provider = \"github-ai-credits\"\n\
             usage_token_env = \"GH_PLAN_TOKEN\"\nusage_account = 424242\n",
        )
        .expect("a hand-written file");

        let forced = connect(&path, true);
        assert_eq!(forced.outcome, Wrote::Written);
        assert_eq!(
            forced.warnings,
            ["pool `claude-code`: `usage_account` must be a string; it was not carried"]
        );
        let pool = the_one_pool(&path);
        assert_eq!(pool.profile.as_deref(), Some("/profiles/work"));
        assert_eq!(
            pool.usage,
            Some(crate::capacity::UsageSource {
                provider: crate::capacity::UsageProvider::GithubAiCredits,
                token_env: Some("GH_PLAN_TOKEN".to_owned()),
                account: None,
            })
        );
    }

    #[test]
    fn force_carries_nothing_from_a_pool_that_names_another_agent() {
        for name in ["antigravity", "copilot"] {
            let tree = scratch("another-agent");
            let path = tree.path().join("pools.toml");
            let saved = OTHER_POOL.replace("pools.claude-code", &format!("pools.{name}"));
            fs::write(&path, format!("{saved}usage_provider = 42\n")).expect("a renamed pool");
            let found = |id| FakeAdapter {
                id,
                discovery: Some(Discovery::unknown()),
            };
            let forced = run_with(
                &ConnectOptions {
                    pools_path: Some(path.clone()),
                    force: true,
                },
                &Machine {
                    adapters: vec![found("claude-code"), found(name)],
                },
                ["claude-code", name],
            )
            .expect("connect runs");
            assert_eq!(forced.outcome, Wrote::Written);
            assert_eq!(
                forced.warnings,
                [format!(
                    "pool `{name}`: its operator settings belong to agent `claude-code` and were \
                     not carried"
                )],
                "one warning, and none about the mistyped `usage_provider`"
            );
            let pools = crate::config::load(None, tree.path(), Some(&path), &mut Vec::new())
                .expect("the file --force wrote loads")
                .pools;
            assert!(pools.iter().all(|pool| pool.profile.is_none()), "{pools:?}");
            assert_eq!(
                pools,
                ["claude-code", name].map(|id| pool_for_agent(id, &Discovery::unknown())),
                "nothing was carried: each pool is as discovered"
            );
        }
    }

    #[test]
    fn force_carries_the_keys_of_a_pool_that_names_the_same_agent_or_none() {
        let (head, keys) = OTHER_POOL
            .split_once("agent = \"claude-code\"\n")
            .expect("the fixture names its agent");
        for agent in ["agent = \"claude-code\"\n", "agent = 42\n", ""] {
            let tree = scratch("same-agent");
            let path = tree.path().join("pools.toml");
            fs::write(&path, format!("{head}{agent}{keys}")).expect("a hand-written file");
            let forced = connect(&path, true);
            assert_eq!(forced.outcome, Wrote::Written, "{agent}");
            assert!(forced.warnings.is_empty(), "{agent}{:?}", forced.warnings);
            assert_the_other_pool_kept_its_keys(&[the_one_pool(&path)]);
        }
    }

    #[test]
    fn a_saved_agent_with_control_characters_stays_on_one_warning_line() {
        let agent = "old\nwarning: forged\r\u{1b}[2Kteam\u{85}next";
        let saved = format!(
            "[pools.claude-code]\nkind = \"credits\"\nagent = {}\nmonthly_allowance = 73\n",
            toml::Value::String(agent.to_owned())
        );
        assert_eq!(
            operator_keys(&saved)
                .get("claude-code")
                .and_then(|keys| keys.agent.as_deref()),
            Some(agent),
            "the saved file decodes to an agent that holds each control character"
        );
        let tree = scratch("agent-control");
        let path = tree.path().join("pools.toml");
        fs::write(&path, &saved).expect("a saved pool whose agent holds control characters");

        let mut report = connect(&path, true);
        assert_eq!(report.outcome, Wrote::Written);
        let warning = "pool `claude-code`: its operator settings belong to agent \
                       `old\\nwarning: forged\\r\\u{1b}[2Kteam\\u{85}next` and were not carried";
        assert_eq!(report.warnings, [warning]);
        let rendered = render_report(&report);
        assert!(
            rendered
                .split('\n')
                .all(|line| !line.chars().any(char::is_control)),
            "{rendered:?}"
        );
        report.warnings.clear();
        assert_eq!(
            rendered.replacen(&format!("warning: {warning}\n"), "", 1),
            render_report(&report),
            "the agent's text reaches the report inside one `warning:` line and nowhere else"
        );
    }

    #[test]
    fn force_carries_the_keys_of_a_pool_whose_agent_is_an_empty_string() {
        let keys = "monthly_allowance = 73\nendpoint = \"http://homeserver:11434/v1\"\n\
                    usage_provider = \"github-ai-credits\"\nusage_token_env = \"GH_PLAN_TOKEN\"\n\
                    usage_account = \"octo-cat\"\n";
        let tree = scratch("empty-agent");
        let path = tree.path().join("pools.toml");
        fs::write(
            &path,
            format!(
                "[pools.claude-code]\nkind = \"credits\"\nagent = \"\"\n\
                 profile = \"/profiles/work\"\n{keys}\
                 [pools.copilot]\nkind = \"credits\"\nagent = \"\"\n{keys}"
            ),
        )
        .expect("two saved pools whose agent is an empty string");
        let forced = run_with(
            &ConnectOptions {
                pools_path: Some(path.clone()),
                force: true,
            },
            &both_agents_signed_in(),
            ["claude-code", "copilot"],
        )
        .expect("connect runs");
        assert_eq!(forced.outcome, Wrote::Written);
        assert!(forced.warnings.is_empty(), "{:?}", forced.warnings);
        let mut warnings = Vec::new();
        let pools = crate::config::load(None, tree.path(), Some(&path), &mut warnings)
            .expect("the file --force wrote loads")
            .pools;
        assert!(warnings.is_empty(), "{warnings:?}");
        for (name, profile) in [("claude-code", Some("/profiles/work")), ("copilot", None)] {
            let pool = pools
                .iter()
                .find(|pool| pool.name == name)
                .unwrap_or_else(|| panic!("no {name} pool in {pools:?}"));
            assert_eq!(pool.profile.as_deref(), profile, "{name}");
            assert_eq!(
                pool.monthly_allowance,
                crate::capacity::Allowance::Units(73.0),
                "{name}"
            );
            assert_eq!(
                pool.endpoint.as_deref(),
                Some("http://homeserver:11434/v1"),
                "{name}"
            );
            assert_eq!(
                pool.usage,
                Some(crate::capacity::UsageSource {
                    provider: crate::capacity::UsageProvider::GithubAiCredits,
                    token_env: Some("GH_PLAN_TOKEN".to_owned()),
                    account: Some("octo-cat".to_owned()),
                }),
                "{name}"
            );
        }
    }

    struct EveryProbeAnswers;

    impl crate::runner::contract::tests::InlineRunner for EveryProbeAnswers {
        fn run_inline(
            &self,
            _request: &crate::runner::RunnerRequest,
        ) -> Result<ProcessOutput, crate::runner::RunnerError> {
            Ok(ProcessOutput {
                code: Some(0),
                stdout: String::new(),
                stderr: String::new(),
                duration: std::time::Duration::ZERO,
                timed_out: false,
                output_limited: false,
            })
        }
    }

    #[test]
    fn a_profile_in_an_antigravity_pool_is_not_carried_and_a_claude_only_run_certifies() {
        use crate::engine::topology::preflight::RunPreflight;
        use crate::runner::container::resolve::RunnerPreflight;

        let tree = scratch("ownerless-profile");
        let path = tree.path().join("pools.toml");
        fs::write(
            &path,
            "[pools.antigravity]\nprofile = '/invented/work'\nmonthly_allowance = 73\n",
        )
        .expect("a saved pool that names no agent");
        let found = |id| FakeAdapter {
            id,
            discovery: Some(Discovery::unknown()),
        };
        let machine = Machine {
            adapters: vec![found("claude-code"), found("antigravity")],
        };
        let forced = run_with(
            &ConnectOptions {
                pools_path: Some(path.clone()),
                force: true,
            },
            &machine,
            ["claude-code", "antigravity"],
        )
        .expect("connect runs");
        assert_eq!(forced.outcome, Wrote::Written);
        let warning = "pool `antigravity`: profile is supported for Claude Code pools only; it \
                       was not carried";
        assert_eq!(forced.warnings, [warning]);
        let mut warnings = Vec::new();
        let pools = crate::config::load(None, tree.path(), Some(&path), &mut warnings)
            .expect("the file --force wrote loads")
            .pools;
        assert!(warnings.is_empty(), "{warnings:?}");
        let antigravity = pools
            .iter()
            .find(|pool| pool.name == "antigravity")
            .unwrap_or_else(|| panic!("no antigravity pool in {pools:?}"));
        assert_eq!(antigravity.profile, None);
        assert_eq!(
            antigravity.monthly_allowance,
            crate::capacity::Allowance::Units(73.0)
        );

        RunPreflight::new(
            &EveryProbeAnswers,
            &machine,
            crate::gates::ShellKind::native(),
            tree.path(),
            vec!["claude-code".to_owned()],
        )
        .with_pools(&pools)
        .certify(&crate::runner::policy::host_policy())
        .expect("a Claude-only run passes pre-flight with the file --force wrote");
    }

    #[test]
    fn a_rewrite_that_drops_the_usage_keys_does_not_promise_to_carry_them() {
        let tree = scratch("usage-another-agent");
        let path = tree.path().join("pools.toml");
        fs::write(
            &path,
            "[pools.claude-code]\nkind = \"credits\"\nagent = \"codex\"\n\
             usage_provider = \"openai-cost\"\nusage_token_env = \"BILLING_TEST\"\n",
        )
        .expect("a saved pool that names another agent");

        let forced = connect(&path, true);
        assert_eq!(forced.outcome, Wrote::Written);
        let warning = "pool `claude-code`: its operator settings belong to agent `codex` and \
                       were not carried";
        assert_eq!(forced.warnings, [warning]);
        assert_eq!(the_one_pool(&path).usage, None);
        let written = fs::read_to_string(&path).expect("the file --force wrote");
        assert!(
            !written
                .lines()
                .any(|line| !line.starts_with('#') && line.contains("usage_")),
            "{written}"
        );
        let prose = written.replace("\n# ", " ");
        assert!(
            !prose.contains("carries them across --force."),
            "the file whose usage keys were just dropped must not promise to carry them: {written}"
        );
    }

    #[test]
    fn operator_keys_are_read_pool_by_pool_and_key_by_key() {
        let read = operator_keys(
            "[pools]\nnot-a-table = 7\n\
             [pools.mistyped]\nkind = \"credits\"\nprofile = 42\nendpoint = [\"http://a/v1\"]\n\
             monthly_allowance = \"auto\"\nusage_provider = \"anthropic-cost\"\n\
             usage_account = { name = \"LEAK\" }\nagent = 7\n\
             [pools.valid]\nprofile = \"/profiles/valid\"\nendpoint = \"http://b/v1\"\n\
             monthly_allowance = 300\nagent = \"codex\"\n\
             [pools.no-operator-keys]\nkind = \"credits\"\nagent = \"copilot\"\n",
        );
        assert_eq!(
            read.into_iter().collect::<Vec<_>>(),
            [
                (
                    "mistyped".to_owned(),
                    OperatorKeys {
                        agent: None,
                        monthly_allowance: Some(toml::Value::String("auto".to_owned())),
                        usage_provider: Some("anthropic-cost".to_owned()),
                        mistyped: vec!["profile", "endpoint", "usage_account"],
                        ..OperatorKeys::default()
                    },
                ),
                (
                    "valid".to_owned(),
                    OperatorKeys {
                        agent: Some("codex".to_owned()),
                        profile: Some("/profiles/valid".to_owned()),
                        monthly_allowance: Some(toml::Value::Integer(300)),
                        endpoint: Some("http://b/v1".to_owned()),
                        ..OperatorKeys::default()
                    },
                ),
            ]
        );
        for document in [
            "pools = 42\n",
            "[pools.valid]\nprofile = \"/profiles/valid\"\nthis line is not toml\n",
        ] {
            assert!(operator_keys(document).is_empty(), "{document}");
        }
    }

    #[cfg(unix)]
    const SAVED_CODEX_POOL: &str = "# operator settings, keep these bytes on refusal\r\n\
        [pools.codex]\r\nkind = \"api-key\"\r\nagent = \"codex\"\r\n\
        reserve = 0.47\r\nsafety_margin = 0.29\r\n\
        profile = \"/profiles/operator\"\r\nmonthly_allowance = 275\r\n\
        endpoint = \"http://localhost:11434/v1\"\r\n\
        usage_provider = \"openai-cost\"\r\nusage_token_env = \"FIXTURE_COST_KEY\"\r\n";

    /// Runs `connect` where the saved file must be kept: the refusal gives the way on, and the file
    /// has the bytes it had. Returns the text of the refusal.
    #[cfg(unix)]
    fn assert_refused_and_kept(
        path: &Path,
        force: bool,
        adapters: &dyn AdapterSource,
        ids: &[&str],
        case: &str,
    ) -> String {
        let saved = fs::read(path).expect("the saved file");
        let error = run_with(
            &ConnectOptions {
                pools_path: Some(path.to_path_buf()),
                force,
            },
            adapters,
            ids.iter().copied(),
        )
        .map(|report| report.outcome)
        .expect_err(case);
        assert!(
            matches!(&error, UpstrokeError::Refused { .. }),
            "{case}: {error:?}"
        );
        let message = error.to_string();
        for part in [
            "codex roster upgrade: ",
            "Run `upstroke connect --pools <new-path>` to write the discovery to another file, \
             and copy what you need by hand",
            "was left unchanged, including its operator settings",
            "--force does not override",
        ] {
            assert!(message.contains(part), "{case}: {part:?} in {message}");
        }
        assert_eq!(
            fs::read(path).expect("the kept file"),
            saved,
            "{case}, force {force}"
        );
        message
    }

    #[cfg(unix)]
    #[test]
    fn a_named_codex_pool_with_only_settings_survives_roster_upgrades() {
        let tree = scratch("codex-partial-pool");
        let path = tree.path().join("pools.toml");
        let codex = ConfiguredCodex::new(&tree.path().join("cli"));
        let operator_keys = "[pools.codex]\r\nmonthly_allowance = 275\r\n\
                             endpoint = \"http://localhost:11434/v1\"\r\n";
        for mismatch in Roster::WITH_THE_REVIEWER
            .into_iter()
            .chain([Roster::ReviewerRetired])
        {
            codex.roster(mismatch);
            for saved in [operator_keys, "[pools.codex]\nreserve = 0.47\n"] {
                fs::write(&path, saved).expect("save partial Codex settings without an agent");
                for force in [false, true] {
                    let case = format!("{mismatch:?}, a named pool without an agent: {saved:?}");
                    assert_refused_and_kept(&path, force, &codex, &["codex"], &case);
                }
            }
        }

        fs::write(&path, operator_keys).expect("restore the partial operator settings");
        codex.roster(Roster::Full);
        let report = run_with(
            &ConnectOptions {
                pools_path: Some(path.clone()),
                force: true,
            },
            &codex,
            ["codex"],
        )
        .expect("the full roster permits a deliberate force rewrite");
        assert_eq!(report.outcome, Wrote::Written);
        let pool = the_one_pool(&path);
        assert_eq!(pool.agent, "codex");
        assert_eq!(
            pool.monthly_allowance,
            crate::capacity::Allowance::Units(275.0)
        );
        assert_eq!(pool.endpoint.as_deref(), Some("http://localhost:11434/v1"));
    }

    /// How the CLI behind a [`SavingAdapter`] answers its probe.
    #[derive(Clone, Copy)]
    enum SavingCli {
        FullList,
        ShortList,
        Absent,
    }

    struct SavingAdapter<'a> {
        path: &'a Path,
        saved: Option<&'a [u8]>,
        cli: SavingCli,
    }

    impl AgentAdapter for SavingAdapter<'_> {
        fn id(&self) -> &'static str {
            "codex"
        }

        fn probe(&self, _runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
            match self.saved {
                Some(bytes) => fs::write(self.path, bytes).expect("save pools during the probe"),
                None => fs::remove_file(self.path).expect("remove pools during the probe"),
            }
            let mut models: Vec<ListedModel> = crate::catalog::known_models("codex")
                .into_iter()
                .map(|slug| ListedModel {
                    name: slug.to_owned(),
                    efforts: crate::ir::Effort::ALL.to_vec(),
                    retirement_at: None,
                })
                .collect();
            match self.cli {
                SavingCli::FullList => {}
                SavingCli::ShortList => models.truncate(1),
                SavingCli::Absent => {
                    return Err(UpstrokeError::Agent {
                        message: "binary not found on PATH".to_owned(),
                    });
                }
            }
            Ok(Caps {
                version: "0.0.0-saving-fixture".to_owned(),
                json_output: true,
                session_resume: true,
                cost_reporting: true,
                read_only_mode: true,
                acp: false,
                model_list: true,
                models: Some(models),
            })
        }

        fn build(&self, _run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
            panic!("connect never spawns an attempt")
        }

        fn parse(&self, _out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
            panic!("connect never parses an attempt")
        }

        /// The second reading of the list gives the names that the probe reported.
        fn discover(
            &self,
            _runner: &dyn crate::runner::Runner,
            caps: &Caps,
        ) -> Result<Discovery, UpstrokeError> {
            let mut discovery = Discovery::unknown();
            discovery.models = caps
                .models
                .iter()
                .flatten()
                .map(|model| model.name.clone())
                .collect();
            Ok(discovery)
        }
    }

    impl AdapterSource for SavingAdapter<'_> {
        fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
            (id == self.id()).then_some(self)
        }
    }

    #[test]
    fn saves_during_discovery_are_preserved_even_with_force() {
        let saved = b"[pools.codex]\nmonthly_allowance = 275\nreserve = 0.47\n".as_slice();
        for (tag, initial, replacement, force, cli) in [
            (
                "comment-only-absent-cli",
                Some("# no pools yet\n"),
                Some(saved),
                false,
                SavingCli::Absent,
            ),
            (
                "missing-pools",
                None,
                Some(saved),
                false,
                SavingCli::FullList,
            ),
            (
                "forced-rewrite",
                Some("[pools.codex]\nreserve = 0.35\n"),
                Some(saved),
                true,
                SavingCli::FullList,
            ),
            (
                "forced-short-list",
                Some("# no pools yet\n"),
                Some(saved),
                true,
                SavingCli::ShortList,
            ),
            (
                "comment-only-edit",
                Some("# before\n"),
                Some(b"# after\n".as_slice()),
                false,
                SavingCli::Absent,
            ),
            (
                "empty-file-created",
                None,
                Some(b"".as_slice()),
                true,
                SavingCli::FullList,
            ),
            (
                "empty-file-removed",
                Some(""),
                None,
                true,
                SavingCli::FullList,
            ),
            (
                "non-utf8-save",
                Some("# before\n"),
                Some([0xff, 0xfe].as_slice()),
                true,
                SavingCli::FullList,
            ),
        ] {
            let tree = scratch(tag);
            let path = tree.path().join("pools.toml");
            if let Some(initial) = initial {
                fs::write(&path, initial).expect("save the initial pools file");
            }
            let error = run_with(
                &ConnectOptions {
                    pools_path: Some(path.clone()),
                    force,
                },
                &SavingAdapter {
                    path: &path,
                    saved: replacement,
                    cli,
                },
                ["codex"],
            )
            .expect_err("a save during discovery must prevent every write");
            assert!(
                matches!(&error, UpstrokeError::Refused { .. }),
                "{tag}: {error}"
            );
            let message = error.to_string();
            assert!(
                message.contains("changed during discovery"),
                "{tag}: {message}"
            );
            assert!(message.contains("Run connect again"), "{tag}: {message}");
            assert!(
                message.contains("--force does not override"),
                "{tag}: {message}"
            );
            match replacement {
                Some(bytes) => {
                    assert_eq!(fs::read(&path).expect("saved pools bytes"), bytes, "{tag}")
                }
                None => assert_eq!(
                    fs::read(&path)
                        .expect_err("the pools file stays absent")
                        .kind(),
                    std::io::ErrorKind::NotFound,
                    "{tag}"
                ),
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn force_preserves_saved_codex_pool_bytes_on_roster_upgrade_and_allows_restored_retry() {
        for mismatch in Roster::WITH_THE_REVIEWER
            .into_iter()
            .chain([Roster::ReviewerRetired])
        {
            let tree = scratch("codex-roster-pool");
            let path = tree.path().join("pools.toml");
            let codex = ConfiguredCodex::new(&tree.path().join("cli"));
            codex.roster(mismatch);
            for name in ["codex", "operator-codex"] {
                let saved = SAVED_CODEX_POOL.replace("pools.codex", &format!("pools.{name}"));
                fs::write(&path, &saved).expect("saved operator configuration");
                for force in [false, true] {
                    let case = format!("{mismatch:?}, the pool `{name}`");
                    assert_refused_and_kept(&path, force, &codex, &["codex"], &case);
                }
            }

            fs::write(&path, SAVED_CODEX_POOL).expect("the established default pool name");
            codex.roster(Roster::Full);
            let opts = ConnectOptions {
                pools_path: Some(path.clone()),
                force: false,
            };
            assert_eq!(
                run_with(&opts, &codex, ["codex"])
                    .expect("ordinary conflict")
                    .outcome,
                Wrote::Refused
            );
            assert_eq!(
                fs::read(&path).expect("still saved"),
                SAVED_CODEX_POOL.as_bytes()
            );
            let report = run_with(
                &ConnectOptions {
                    force: true,
                    ..opts
                },
                &codex,
                ["codex"],
            )
            .expect("a compatible deliberate force rewrite remains allowed");
            assert_eq!(report.outcome, Wrote::Written);
            let warning = "pool `codex`: profile is supported for Claude Code pools only; it was \
                           not carried";
            assert_eq!(report.warnings, [warning]);
            let pool = the_one_pool(&path);
            assert_eq!(pool.agent, "codex");
            assert_eq!(pool.kind, PoolKind::SubscriptionWindow);
            assert_eq!(pool.reserve, crate::capacity::DEFAULT_RESERVE);
            assert!(pool.profile.is_none(), "{:?}", pool.profile);
            assert_eq!(pool.endpoint.as_deref(), Some("http://localhost:11434/v1"));
            assert_eq!(
                pool.monthly_allowance,
                crate::capacity::Allowance::Units(275.0)
            );
            assert_eq!(
                pool.usage
                    .expect("operator usage settings retained")
                    .token_env
                    .as_deref(),
                Some("FIXTURE_COST_KEY")
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn fresh_discovery_and_unrelated_provider_failures_keep_ordinary_force_behavior() {
        let tree = scratch("codex-roster-controls");
        let codex = ConfiguredCodex::new(&tree.path().join("cli"));
        let short = Roster::WITH_THE_REVIEWER
            .into_iter()
            .chain(Roster::WITHOUT_THE_REVIEWER);
        // Whether the CLI gives a list that can be read, and whether that list is short.
        let rosters = [
            (Roster::Full, true, false),
            (Roster::UnrelatedFailure, false, false),
            (Roster::Malformed, false, false),
            (Roster::Absent, false, false),
        ]
        .into_iter()
        .chain(short.map(|roster| (roster, true, true)));
        for (index, (roster, readable, short)) in rosters.enumerate() {
            codex.roster(roster);
            let path = tree.path().join(format!("fresh-{index}.toml"));
            let opts = ConnectOptions {
                pools_path: Some(path.clone()),
                force: true,
            };
            let report = run_with(&opts, &codex, ["codex"]).expect("fresh discovery");
            assert_eq!(report.outcome, Wrote::Written);
            assert_eq!(has_codex_pool(&report.content), readable, "{roster:?}");

            fs::write(&path, OTHER_POOL).expect("an unrelated saved pool");
            let report = run_with(&opts, &codex, ["codex"])
                .expect("a Codex mismatch does not protect an unrelated provider");
            assert_eq!(report.outcome, Wrote::Written);

            fs::write(&path, SAVED_CODEX_POOL).expect("saved Codex configuration");
            if short {
                let case = format!("{roster:?}, a pool that would change");
                assert_refused_and_kept(&path, true, &codex, &["codex"], &case);
            } else {
                let report = run_with(&opts, &codex, ["codex"])
                    .expect("only a short list changes force behavior");
                assert_eq!(report.outcome, Wrote::Written);
                assert_eq!(has_codex_pool(&report.content), readable, "{roster:?}");
            }
        }

        let path = tree.path().join("unrelated-provider.toml");
        fs::write(&path, SAVED_CODEX_POOL).expect("saved Codex pool");
        let report = run_with(
            &ConnectOptions {
                pools_path: Some(path),
                force: true,
            },
            &Machine {
                adapters: vec![FakeAdapter {
                    id: "copilot",
                    discovery: None,
                }],
            },
            ["copilot"],
        )
        .expect("an unrelated provider's failure is not the Codex upgrade refusal");
        assert_eq!(report.outcome, Wrote::Written);
    }

    /// Codex from the stand-in CLI, and every other agent from a [`Machine`].
    #[cfg(unix)]
    struct CodexAndOthers<'a> {
        codex: &'a ConfiguredCodex,
        others: Machine,
    }

    #[cfg(unix)]
    impl AdapterSource for CodexAndOthers<'_> {
        fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
            self.codex.get(id).or_else(|| self.others.get(id))
        }
    }

    /// The Codex table of a file that `connect` wrote, which ends at an empty line or with the file.
    #[cfg(unix)]
    fn generated_codex_table(text: &str) -> &str {
        let start = text.find("[pools.codex]\n").expect("a Codex table");
        let table = &text[start..];
        table
            .find("\n\n")
            .map_or(table, |last_line| &table[..=last_line])
    }

    #[cfg(unix)]
    #[test]
    fn a_generated_codex_table_is_kept_while_the_list_is_short() {
        let tree = scratch("codex-table-kept");
        let path = tree.path().join("pools.toml");
        let codex = ConfiguredCodex::new(&tree.path().join("cli"));
        let machine = CodexAndOthers {
            codex: &codex,
            others: both_agents_signed_in(),
        };
        let connect = |ids: &[&str], force: bool| {
            run_with(
                &ConnectOptions {
                    pools_path: Some(path.clone()),
                    force,
                },
                &machine,
                ids.iter().copied(),
            )
            .expect("nothing would change the Codex table")
            .outcome
        };
        for first in [Roster::Full, Roster::EarlierModelMissing] {
            for short in [Roster::EarlierModelMissing, Roster::ReviewerRetired] {
                let case = format!("{first:?}, then {short:?}");
                if path.exists() {
                    fs::remove_file(&path).expect("no saved file");
                }
                codex.roster(first);
                assert_eq!(connect(&["codex"], false), Wrote::Written, "{case}");
                let text = fs::read_to_string(&path).expect("the first file");
                let table = generated_codex_table(&text);
                assert!(table.contains("reserve = 0.20 "), "{case}: {table}");
                assert!(!text.contains("confirmed against this CLI"), "{text}");
                let holds_the_table = |ids: &[&str]| {
                    let renewed = fs::read_to_string(&path).expect("the renewed file");
                    assert_eq!(generated_codex_table(&renewed), table, "{case}, {ids:?}");
                    let parsed: toml::Table = toml::from_str(&renewed).expect("it parses");
                    let pools = parsed["pools"].as_table().expect("its pools");
                    assert!(ids.iter().all(|id| pools.contains_key(*id)), "{pools:?}");
                    assert_eq!(pools.len(), ids.len(), "{case}: {pools:?}");
                };

                codex.roster(short);
                for force in [false, true] {
                    fs::write(&path, &text).expect("the first file again");
                    assert_eq!(connect(&["codex"], force), Wrote::Unchanged, "{case}");
                    assert_eq!(fs::read_to_string(&path).expect("the file"), text);
                }

                let commented = text.replace("[pools.codex]", "# an old note\n[pools.codex]");
                fs::write(&path, &commented).expect("a changed comment above the table");
                assert_eq!(connect(&["codex"], false), Wrote::Unchanged, "{case}");
                assert_eq!(fs::read_to_string(&path).expect("the file"), commented);
                for (roster, force) in [(short, true), (Roster::Full, false)] {
                    codex.roster(roster);
                    fs::write(&path, &commented).expect("the same file again");
                    assert_eq!(
                        connect(&["codex"], force),
                        Wrote::Written,
                        "{case}, {roster:?}"
                    );
                    holds_the_table(&["codex"]);
                    let renewed = fs::read_to_string(&path).expect("the renewed file");
                    assert!(!renewed.contains("an old note"), "{renewed}");
                }

                codex.roster(short);
                for ids in [["claude-code", "codex"], ["codex", "copilot"]] {
                    fs::write(&path, &text).expect("the first file again");
                    assert_eq!(connect(&ids, false), Wrote::Refused, "{case}, {ids:?}");
                    assert_eq!(fs::read_to_string(&path).expect("the file"), text);
                    assert_eq!(connect(&ids, true), Wrote::Written, "{case}, {ids:?}");
                    holds_the_table(&ids);
                }

                // Pools of others that have no place of their own say nothing about Codex.
                for others in [
                    "pools.copilot.kind = \"credits\"\n",
                    "[pools.copilot.extra]\nnote = 1\n",
                ] {
                    fs::write(&path, format!("{others}{text}")).expect("another pool");
                    assert_eq!(connect(&["codex"], true), Wrote::Written, "{others}");
                    holds_the_table(&["codex"]);
                }
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_codex_table_that_would_change_is_refused_while_the_list_is_short() {
        let tree = scratch("codex-table-changed");
        let path = tree.path().join("pools.toml");
        let codex = ConfiguredCodex::new(&tree.path().join("cli"));
        run_with(
            &ConnectOptions {
                pools_path: Some(path.clone()),
                force: false,
            },
            &codex,
            ["codex"],
        )
        .expect("the first file");
        let text = fs::read_to_string(&path).expect("the first file");
        let table = generated_codex_table(&text);
        let above = text.strip_suffix(table).expect("the table ends the file");
        let edited = |from: &str, to: &str| {
            let edited = text.replacen(from, to, 1);
            assert_ne!(edited, text, "the edit applies: {to:?}");
            edited
        };
        let parsed: toml::Table = toml::from_str(&text).expect("the first file parses");
        let settings = &parsed["pools"]["codex"];
        let dotted: String = settings
            .as_table()
            .expect("the Codex settings")
            .iter()
            .map(|(key, value)| format!("pools.codex.{key} = {value}\n"))
            .collect();
        let crlf = text.replace('\n', "\r\n");
        let same_settings = [
            (
                "a comment inside the table",
                edited("weekly = true\n", "# my note\nweekly = true\n"),
            ),
            (
                "a comment directly below the table",
                format!("{text}# my note\n"),
            ),
            (
                "an indented comment directly below the table",
                format!("{text} \t# my note"),
            ),
            (
                "an inline table",
                format!("{above}[pools]\ncodex = {settings}\n"),
            ),
            (
                "an inline table in one line",
                format!("{above}pools.codex = {settings}\n"),
            ),
            ("dotted keys", format!("{above}{dotted}")),
        ];
        for (case, saved) in &same_settings {
            let saved: toml::Table = toml::from_str(saved).expect(case);
            assert_eq!(saved, parsed, "{case}: only the spelling differs");
        }
        let others = [
            (
                "CRLF and one changed setting",
                crlf.replace("reserve = 0.20", "reserve = 0.47"),
            ),
            ("another name", edited("[pools.codex]", "[pools.work]")),
            (
                "a second Codex pool",
                format!("{text}\n[pools.work]\nagent = \"codex\"\n"),
            ),
            (
                "a further table inside the pool",
                format!("{text}\n[pools.codex.extra]\nnote = 1\n"),
            ),
            (
                "a further table inside the pool, above it",
                edited(
                    "[pools.codex]",
                    "[pools.codex.extra]\nnote = 1\n\n[pools.codex]",
                ),
            ),
            (
                "a control character in the first comment line",
                edited("\n", "\u{1}\n"),
            ),
            (
                "an array of tables",
                edited("[pools.codex]", "[[pools.codex]]"),
            ),
            ("pools as a string", "pools = \"codex\"\n".to_owned()),
        ];
        for short in [Roster::EarlierModelMissing, Roster::ReviewerRetired] {
            codex.roster(short);
            for (case, saved) in same_settings.iter().chain(&others) {
                fs::write(&path, saved).expect("the saved file");
                for force in [false, true] {
                    let case = format!("{short:?}, {case}");
                    assert_refused_and_kept(&path, force, &codex, &["codex"], &case);
                }
            }
            fs::write(&path, &crlf).expect("only the line ends differ");
            for force in [false, true] {
                let report = run_with(
                    &ConnectOptions {
                        pools_path: Some(path.clone()),
                        force,
                    },
                    &codex,
                    ["codex"],
                )
                .expect("the lines are the same");
                assert_eq!(report.outcome, Wrote::Unchanged, "{short:?}");
                assert_eq!(fs::read_to_string(&path).expect("the file"), crlf);
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_short_codex_list_is_never_silent() {
        let tree = scratch("codex-short-list");
        let cli = tree.path().join("cli");
        let codex = ConfiguredCodex::new(&cli);
        let path = tree.path().join("pools.toml");
        let warnings = || {
            run_with(
                &ConnectOptions {
                    pools_path: Some(path.clone()),
                    force: true,
                },
                &codex,
                ["codex"],
            )
            .expect("no saved Codex pool")
            .warnings
        };
        let assert_warns = |case: &str, expected: &[&str]| {
            let warnings = warnings();
            assert_eq!(warnings.len(), expected.len(), "{case}: {warnings:?}");
            for (warning, part) in warnings.iter().zip(expected) {
                assert!(warning.contains(part), "{case}: {part:?} in {warning}");
            }
            fs::remove_file(&path).expect("no saved file for the next case");
        };

        let not_listed = "short: codex 0.147.0 does not list model `gpt-6-astra`";
        for (roster, expected) in [
            (Roster::Full, None),
            (
                Roster::Earlier,
                Some("does not advertise catalogued model(s): gpt-6.2-sol, gpt-6.2-astra"),
            ),
            (
                Roster::AddedEffortMissing,
                Some("lists model `gpt-6.2-astra` without the effort level `max`"),
            ),
            (
                Roster::Astra63Missing,
                Some("does not advertise catalogued model(s): gpt-6.3-astra."),
            ),
            (
                Roster::Astra63EffortMissing,
                Some("lists model `gpt-6.3-astra` without the effort level `max`"),
            ),
            (
                Roster::EarlierModelMissing,
                Some(
                    "does not advertise catalogued model(s): gpt-5.6-sol. A run that binds one of \
                     these models is refused before it starts work",
                ),
            ),
            (
                Roster::EarlierEffortMissing,
                Some("lists model `gpt-5.6-sol` without the effort level `max`"),
            ),
            (
                Roster::ReviewerMissing,
                Some("does not advertise catalogued model(s): gpt-6-astra."),
            ),
            (
                Roster::ReviewerEffortMissing,
                Some("lists model `gpt-6-astra` without the effort level `high`"),
            ),
            (
                Roster::ReviewerRetired,
                Some("model `gpt-6-astra` was retired on 2020-01-01T00:00:00Z"),
            ),
        ] {
            codex.roster(roster);
            assert_warns(&format!("{roster:?}"), expected.as_slice());
        }

        codex.roster(Roster::ReviewerRetired);
        let list = fs::read_to_string(cli.join("models.json")).expect("the list");
        let without_sol = list.replace("\"gpt-5.6-sol\"", "\"gpt-5.4\"");
        let renamed = |name: &str| {
            codex.roster(Roster::Full);
            let list = fs::read_to_string(cli.join("models.json")).expect("the list");
            list.replace("\"gpt-6-astra\"", name)
        };
        for (case, list, expected) in [
            (
                "one model retired and another missing",
                without_sol,
                [
                    "does not advertise catalogued model(s): gpt-5.6-sol.",
                    "model `gpt-6-astra` was retired on",
                ]
                .as_slice(),
            ),
            (
                "a name that matches only once it is normalized",
                renamed("\"GPT-6-Astra\""),
                &[not_listed],
            ),
            (
                "an empty list",
                r#"{"models":[]}"#.to_owned(),
                &[not_listed],
            ),
            (
                "no catalogued model",
                r#"{"models":[{"slug":"gpt-5.4"}]}"#.to_owned(),
                &[not_listed],
            ),
        ] {
            assert_ne!(list, renamed("\"gpt-6-astra\""), "{case}");
            fs::write(cli.join("models.json"), list).expect("the list of this case");
            assert_warns(case, expected);
        }
    }

    /// The probe reads the short list, and then the second reading of the list fails.
    #[cfg(unix)]
    #[test]
    fn a_short_list_protects_the_codex_table_when_a_later_question_fails() {
        let tree = scratch("codex-later-failure");
        let cli = tree.path().join("cli");
        let codex = ConfiguredCodex::new(&cli);
        let script = fs::read_to_string(cli.join("cli.sh")).expect("the stand-in CLI");
        let failing = script.replace(
            "'login status') ",
            "'login status') echo 'no list' > \"$CODEX_FIXTURE/failure\"; ",
        );
        assert_ne!(failing, script);
        fs::write(cli.join("cli.sh"), failing).expect("a CLI that fails after its probe");
        let path = tree.path().join("pools.toml");
        fs::write(&path, SAVED_CODEX_POOL).expect("saved Codex configuration");

        for force in [false, true] {
            codex.roster(Roster::EarlierModelMissing);
            assert_refused_and_kept(&path, force, &codex, &["codex"], "a short list");
        }
        codex.roster(Roster::Full);
        let report = run_with(
            &ConnectOptions {
                pools_path: Some(path.clone()),
                force: true,
            },
            &codex,
            ["codex"],
        )
        .expect("a full list protects nothing");
        assert_eq!(report.outcome, Wrote::Written);
        assert!(!has_codex_pool(&report.content), "{}", report.content);

        codex.roster(Roster::EarlierModelMissing);
        fs::write(&path, "# no pools yet\n").expect("a file that holds no pool");
        let report = run_with(
            &ConnectOptions {
                pools_path: Some(path),
                force: false,
            },
            &codex,
            ["codex"],
        )
        .expect("a short list protects no file without a Codex pool");
        assert_eq!(report.outcome, Wrote::Written);
        let [warning] = report.warnings.as_slice() else {
            panic!("one warning in {:?}", report.warnings);
        };
        assert!(warning.contains("is short"), "{warning}");
    }

    /// The probe reads the full list, and then the second reading gives another one.
    #[cfg(unix)]
    #[test]
    fn a_short_second_reading_protects_the_codex_table() {
        let tree = scratch("codex-second-reading");
        let cli = tree.path().join("cli");
        let codex = ConfiguredCodex::new(&cli);
        let script = fs::read_to_string(cli.join("cli.sh")).expect("the stand-in CLI");
        let changing = script.replace(
            "'login status') ",
            "'login status') cat \"$CODEX_FIXTURE/second.json\" > \"$CODEX_FIXTURE/models.json\"; ",
        );
        assert_ne!(changing, script);
        fs::write(cli.join("cli.sh"), changing).expect("a CLI whose list changes after its probe");
        let path = tree.path().join("pools.toml");
        let list = |roster: Roster| {
            codex.roster(roster);
            fs::read_to_string(cli.join("models.json")).expect("the list")
        };
        let connect = |force: bool| {
            codex.roster(Roster::Full);
            run_with(
                &ConnectOptions {
                    pools_path: Some(path.clone()),
                    force,
                },
                &codex,
                ["codex"],
            )
            .expect("nothing protects the pools file")
        };

        let full = list(Roster::Full);
        for (case, second, missing, warned) in [
            (
                "one catalogued model missing",
                list(Roster::EarlierModelMissing),
                "gpt-5.6-sol",
                "does not advertise",
            ),
            (
                "one catalogued name in other letters",
                full.replace("\"gpt-6.2-sol\"", "\"GPT-6.2-SOL\""),
                "gpt-6.2-sol",
                "is short",
            ),
            (
                "no catalogued model",
                r#"{"models":[{"slug":"gpt-5.4"}]}"#.to_owned(),
                "gpt-6-astra",
                "is short",
            ),
            (
                "an empty list",
                r#"{"models":[]}"#.to_owned(),
                "gpt-6-astra",
                "is short",
            ),
        ] {
            assert_ne!(second, full, "{case}");
            fs::write(cli.join("second.json"), second).expect("the list of the second reading");
            fs::write(&path, SAVED_CODEX_POOL).expect("saved Codex configuration");
            let reason =
                format!("the second reading of the Codex model list lacks model `{missing}`. ");
            for force in [false, true] {
                codex.roster(Roster::Full);
                let refusal = assert_refused_and_kept(&path, force, &codex, &["codex"], case);
                assert!(refusal.contains(&reason), "{case}: {refusal}");
            }

            fs::remove_file(&path).expect("no saved file");
            let report = connect(false);
            assert_eq!(report.outcome, Wrote::Written, "{case}");
            assert!(has_codex_pool(&report.content), "{case}");
            let [warning] = report.warnings.as_slice() else {
                panic!("{case}: one warning in {:?}", report.warnings);
            };
            assert!(warning.contains(warned), "{case}: {warning}");
            assert!(warning.contains(missing), "{case}: {warning}");
        }

        fs::write(cli.join("second.json"), &full).expect("the full list again");
        fs::write(&path, SAVED_CODEX_POOL).expect("saved Codex configuration");
        let report = connect(true);
        assert_eq!(report.outcome, Wrote::Written);
        assert!(has_codex_pool(&report.content), "{}", report.content);
        assert_eq!(
            report.warnings,
            ["pool `codex`: profile is supported for Claude Code pools only; it was not carried"]
        );
        let written = fs::read_to_string(&path).expect("the rewritten file");
        assert_eq!(written, report.content);
        assert_ne!(written, SAVED_CODEX_POOL);
    }
}
