#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

mod output;
mod report;

use std::fmt;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use crate::ir::Effort;
use crate::planner::{MAX_BRIEF_BYTES, request, visible};
use crate::review::PassBinding;
use crate::topology::events::RunnerKind;

const STATE: &str = ".upstroke";

/// What `prepare` is asked to check.
pub struct Options {
    pub output: PathBuf,
    pub brief: Brief,
    /// The configuration file. `None` reads `upstroke.toml` in the starting directory, if any.
    pub config: Option<PathBuf>,
    /// The pools file. `None` finds the user's pools file as every command does; the command line
    /// has no flag for it.
    pub pools: Option<PathBuf>,
}

/// The brief: the text itself, or a file to read it from.
pub enum Brief {
    Text(String),
    File(PathBuf),
}

/// What was true at one moment: the output's parent was an existing directory outside Upstroke's
/// state, and nothing was at the output's path. Nothing is reserved, so a later writer must check
/// again and must create the file only if it is still absent. It also holds who a drafting call
/// would ask: the primary reviewer's binding, its effort and its pool.
#[derive(Debug)]
pub struct Prepared {
    output: PathBuf,
    parent: PathBuf,
    prompt: String,
    brief_bytes: usize,
    warnings: Vec<String>,
    binding: PassBinding,
    effort: Effort,
    pool: Option<String>,
}

impl Prepared {
    /// The resolved parent joined to the typed name: exactly the path that was checked.
    pub fn output(&self) -> &Path {
        &self.output
    }

    /// The output's parent directory, resolved once.
    pub fn parent(&self) -> &Path {
        &self.parent
    }

    /// The prompt built from the accepted brief.
    pub fn prompt(&self) -> &str {
        &self.prompt
    }

    /// The accepted brief's length in bytes.
    pub fn brief_bytes(&self) -> usize {
        self.brief_bytes
    }

    /// The configuration's warnings, in the order the loader gave them.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// The primary reviewer's binding, whether or not review is enabled.
    pub fn binding(&self) -> &PassBinding {
        &self.binding
    }

    /// The configuration's review effort, checked against the binding.
    pub fn effort(&self) -> Effort {
        self.effort
    }

    /// The name of the pool a reviewer on the binding's agent would use, if the agent has one.
    pub fn pool(&self) -> Option<&str> {
        self.pool.as_deref()
    }

    /// What `upstroke plan --dry-run` prints: a line for each warning, then five lines, each ending
    /// in a line feed. The two paths are printed so that none can break a line or read as another.
    pub fn report(&self) -> String {
        report::render(self)
    }
}

/// Why `prepare` refused. Each one prints as one line. Only the configuration's can name a path,
/// because it carries the loader's own message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    StartingDirectory(ErrorKind),
    OutputName,
    ProtectedLocation,
    OutputParent,
    StateDirectory(ErrorKind),
    OutputExists,
    OutputUnreadable(ErrorKind),
    BriefUnreadable(ErrorKind),
    BriefTooLarge,
    BriefNotUtf8,
    BriefBlank,
    Configuration(String),
    ContainerRunner,
    UnsupportedEffort(String),
    NoPlannerBinding,
}

impl fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = match self {
            Refusal::StartingDirectory(kind) => {
                format!("could not determine the starting directory: {kind}")
            }
            Refusal::OutputName => "the output needs an ordinary file name".to_string(),
            Refusal::ProtectedLocation => "the output is in a protected location".to_string(),
            Refusal::OutputParent => {
                "could not verify an existing output parent directory".to_string()
            }
            Refusal::StateDirectory(kind) => {
                format!("could not resolve an Upstroke state directory: {kind}")
            }
            Refusal::OutputExists => "the output already exists".to_string(),
            Refusal::OutputUnreadable(kind) => format!("could not inspect the output: {kind}"),
            Refusal::BriefUnreadable(kind) => format!("could not read the brief: {kind}"),
            Refusal::BriefTooLarge => format!("the brief exceeds {MAX_BRIEF_BYTES} bytes"),
            Refusal::BriefNotUtf8 => "the brief contains invalid UTF-8".to_string(),
            Refusal::BriefBlank => "the brief must contain non-whitespace text".to_string(),
            Refusal::Configuration(message) => {
                format!("could not load planner configuration: {message}")
            }
            Refusal::ContainerRunner => "upstroke plan requires a host runner".to_string(),
            Refusal::UnsupportedEffort(message) => {
                format!("the selected planner effort is unsupported: {message}")
            }
            Refusal::NoPlannerBinding => "no supported planner binding is available".to_string(),
        };
        let reason = visible(&reason);
        write!(formatter, "{reason}. Nothing was asked or spent.")
    }
}

impl std::error::Error for Refusal {}

/// Checks the output in four steps, in this order: the path as typed, the starting directory, the
/// parent outside every state directory, and nothing at the target. Only then is the brief read.
/// After it, in this order: the configuration, a host runner, the primary reviewer's binding, its
/// effort, its pool and its adapter. The prompt is built last. Nothing is started, and no program
/// is looked up.
pub fn prepare(options: &Options) -> Result<Prepared, Refusal> {
    let name = output::typed_name(&options.output)?;
    let start = match std::env::current_dir() {
        Ok(start) => start,
        Err(error) => return Err(Refusal::StartingDirectory(error.kind())),
    };
    let home = crate::util::user_upstroke_dir().unwrap_or_else(|| PathBuf::from(STATE));
    let states = state_directories(&home, Path::new(STATE));
    let target = output::target(&options.output, name, &states)?;
    let brief = match &options.brief {
        Brief::Text(text) => accepted(text.as_bytes())?,
        // Opened once and read once, whatever its type: a pipe works, and a pipe that nobody
        // writes to makes the command wait, as `cat` does. That is intended, and the command
        // holds no lock while it waits.
        Brief::File(path) => match std::fs::File::open(path) {
            Ok(file) => accepted(file)?,
            Err(error) => return Err(Refusal::BriefUnreadable(error.kind())),
        },
    };
    let mut warnings = Vec::new();
    let (file, pools) = (options.config.as_deref(), options.pools.as_deref());
    let config = match crate::config::load(file, &start, pools, &mut warnings) {
        Ok(config) => config,
        Err(error) => return Err(Refusal::Configuration(error.to_string())),
    };
    if config.runner.kind == RunnerKind::Container {
        return Err(Refusal::ContainerRunner);
    }
    // Planning asks the primary reviewer even where review is turned off.
    let binding = crate::review::primary_binding(&config);
    let effort = config.review_effort();
    if let Err(error) = crate::review::check_primary_effort(&binding, effort) {
        return Err(Refusal::UnsupportedEffort(error.to_string()));
    }
    let pool = crate::engine::assembly::pool_for(&binding.agent, &config.pools);
    let pool = pool.map(|pool| pool.name.clone());
    if !crate::validate::builtin_adapter(&binding.agent) {
        return Err(Refusal::NoPlannerBinding);
    }
    Ok(Prepared {
        output: target.output,
        parent: target.parent,
        prompt: request::prompt(&brief),
        brief_bytes: brief.len(),
        warnings,
        binding,
        effort,
        pool,
    })
}

/// The brief's text, by the same rules for both forms, in this order: more than `MAX_BRIEF_BYTES`
/// is refused, then bytes that are not UTF-8, then text that is empty or only whitespace. At most
/// one byte more than the limit is taken from the source, in one pass.
fn accepted(source: impl Read) -> Result<String, Refusal> {
    let mut bytes = Vec::new();
    let most = MAX_BRIEF_BYTES as u64 + 1;
    if let Err(error) = source.take(most).read_to_end(&mut bytes) {
        return Err(Refusal::BriefUnreadable(error.kind()));
    }
    if bytes.len() > MAX_BRIEF_BYTES {
        return Err(Refusal::BriefTooLarge);
    }
    let Ok(text) = String::from_utf8(bytes) else {
        return Err(Refusal::BriefNotUtf8);
    };
    if text.trim().is_empty() {
        return Err(Refusal::BriefBlank);
    }
    Ok(text)
}

/// The four state directories: the per-user root, the project's root, and the `runs` of each.
fn state_directories(home: &Path, project: &Path) -> [PathBuf; 4] {
    [
        home.to_path_buf(),
        home.join("runs"),
        project.to_path_buf(),
        project.join("runs"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::planner::refused_character;
    use crate::workspace_manager::fixture::{create_dir, scratch, write_file};

    /// An absent output in the scratch tree, the brief, and the test's own empty configuration.
    fn options(tree: &Path, brief: Brief) -> Options {
        configured(tree, "", brief)
    }

    /// As `options`, with `config` as the text of the test's own config file and an empty pools
    /// file beside it, so that no test reads the machine's own settings.
    fn configured(tree: &Path, config: &str, brief: Brief) -> Options {
        let file = tree.join("planner.toml");
        write_file(&file, config.as_bytes());
        let pools = tree.join("pools.toml");
        write_file(&pools, b"");
        Options {
            output: tree.join("plan.md"),
            brief,
            config: Some(file),
            pools: Some(pools),
        }
    }

    /// A refusal's whole line for `reason`.
    fn told(reason: &str) -> String {
        format!("{reason}. Nothing was asked or spent.")
    }

    /// A source that never ends, counting the bytes taken from it.
    struct Endless {
        taken: usize,
    }

    impl Read for Endless {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            buf.fill(b'a');
            self.taken += buf.len();
            Ok(buf.len())
        }
    }

    /// A source that hands out its bytes one at a time.
    struct Trickle<'a>(&'a [u8]);

    impl Read for Trickle<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            match (self.0.split_first(), buf.first_mut()) {
                (Some((&byte, rest)), Some(slot)) => {
                    *slot = byte;
                    self.0 = rest;
                    Ok(1)
                }
                _ => Ok(0),
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_brief_that_is_not_a_regular_file_is_read_like_any_other() {
        let tree = scratch("prepare-brief-device");
        let brief = Brief::File(PathBuf::from("/dev/null"));
        let refused = prepare(&options(tree.path(), brief)).err();
        assert_eq!(refused, Some(Refusal::BriefBlank));
    }

    #[test]
    fn a_brief_is_read_in_one_pass_of_at_most_one_byte_over_the_limit() {
        let mut endless = Endless { taken: 0 };
        assert_eq!(accepted(&mut endless), Err(Refusal::BriefTooLarge));
        let taken = endless.taken;
        assert!(taken <= MAX_BRIEF_BYTES + 1, "{taken} bytes were taken");

        let text = "plan \u{e9} \u{2713}\n".repeat(1_000);
        let read = accepted(Trickle(text.as_bytes()));
        assert_eq!(read, Ok(text));
        let over = "a".repeat(MAX_BRIEF_BYTES + 1);
        let read = accepted(Trickle(over.as_bytes()));
        assert_eq!(read, Err(Refusal::BriefTooLarge));
    }

    #[test]
    fn a_brief_of_exactly_the_limit_is_accepted_as_text_and_as_a_file() {
        let tree = scratch("prepare-brief-limit");
        let file = tree.path().join("brief.md");
        let at_limit = "a".repeat(MAX_BRIEF_BYTES);
        write_file(&file, at_limit.as_bytes());
        for brief in [Brief::Text(at_limit.clone()), Brief::File(file.clone())] {
            let prepared = prepare(&options(tree.path(), brief)).expect("the limit is accepted");
            assert_eq!(prepared.brief_bytes(), MAX_BRIEF_BYTES);
            assert_eq!(prepared.prompt(), request::prompt(&at_limit));
        }

        let over = format!("{at_limit}a");
        write_file(&file, over.as_bytes());
        for brief in [Brief::Text(over), Brief::File(file)] {
            let refused = prepare(&options(tree.path(), brief)).err();
            assert_eq!(refused, Some(Refusal::BriefTooLarge));
        }
    }

    #[test]
    fn an_unusable_brief_is_refused_without_its_text_or_file_name() {
        let tree = scratch("prepare-brief-unusable");
        let invalid = tree.path().join("secret-invalid.md");
        write_file(&invalid, b"secret text \xff\xfe");
        let blank = tree.path().join("secret-blank.md");
        write_file(&blank, b" \t\r\n \n");
        let absent = tree.path().join("secret-absent.md");
        let kind = ErrorKind::NotFound;
        let cases = [
            (Brief::File(invalid), Refusal::BriefNotUtf8),
            (Brief::Text(" \t\r\n ".to_string()), Refusal::BriefBlank),
            (Brief::File(blank), Refusal::BriefBlank),
            (Brief::File(absent), Refusal::BriefUnreadable(kind)),
        ];
        for (brief, refusal) in cases {
            let shown = refusal.to_string();
            assert_eq!(prepare(&options(tree.path(), brief)).err(), Some(refusal));
            assert!(!shown.contains("secret"), "{shown}");
        }

        let shown = [
            Refusal::BriefNotUtf8.to_string(),
            Refusal::BriefBlank.to_string(),
            Refusal::BriefUnreadable(kind).to_string(),
        ];
        let expected = [
            told("the brief contains invalid UTF-8"),
            told("the brief must contain non-whitespace text"),
            told(&format!("could not read the brief: {kind}")),
        ];
        assert_eq!(shown, expected);
    }

    #[test]
    fn the_primary_binding_is_used_with_review_disabled() {
        let tree = scratch("prepare-config-review-off");
        let config = concat!(
            "[routing]\nreview = { enabled = false }\n\n",
            "[[pins]]\ntier = \"frontier\"\nagent = \"antigravity\"\n",
            "model = \"gemini-4-neon\"\neffort = \"low\"\n",
        );
        let brief = Brief::Text("Plan the work.".to_string());
        let prepared = prepare(&configured(tree.path(), config, brief));
        let prepared = prepared.expect("the pinned reviewer is chosen with review off");
        let pinned = PassBinding::new("antigravity", "gemini-4-neon");
        assert_eq!(prepared.binding(), &pinned);
        assert_eq!(prepared.effort(), Effort::Low);
        assert_eq!(prepared.pool(), None);
    }

    #[test]
    fn a_container_runner_is_refused() {
        let tree = scratch("prepare-config-container");
        let config = "[runner]\nkind = \"container\"\nimage = \"upstroke/ci:3.2\"\n";
        let brief = Brief::Text("Plan the work.".to_string());
        let options = configured(tree.path(), config, brief);
        let mut warnings = Vec::new();
        let loaded = crate::config::load(
            options.config.as_deref(),
            tree.path(),
            options.pools.as_deref(),
            &mut warnings,
        );
        let loaded = loaded.expect("the loader accepts a container runner");
        assert_eq!(loaded.runner.kind, RunnerKind::Container);

        let refused = prepare(&options).err();
        assert_eq!(refused, Some(Refusal::ContainerRunner));
        let shown = Refusal::ContainerRunner.to_string();
        assert_eq!(shown, told("upstroke plan requires a host runner"));
    }

    /// What the loader itself answers for the options' files: its warnings, or its message.
    fn loaded(options: &Options, start: &Path) -> Result<Vec<String>, String> {
        let mut warnings = Vec::new();
        let (file, pools) = (options.config.as_deref(), options.pools.as_deref());
        match crate::config::load(file, start, pools, &mut warnings) {
            Ok(_) => Ok(warnings),
            Err(error) => Err(error.to_string()),
        }
    }

    /// Every name below `root`, with the bytes of each file, in sorted order.
    fn contents(root: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
        let mut found = Vec::new();
        let mut pending = vec![root.to_path_buf()];
        while let Some(directory) = pending.pop() {
            let entries = std::fs::read_dir(directory).expect("a scratch directory is listed");
            for entry in entries {
                let path = entry.expect("a scratch entry is read").path();
                if path.is_dir() {
                    pending.push(path.clone());
                    found.push((path, None));
                } else {
                    let bytes = std::fs::read(&path).expect("a scratch file is read");
                    found.push((path, Some(bytes)));
                }
            }
        }
        found.sort();
        found
    }

    #[test]
    fn refusals_come_in_the_documented_order() {
        let tree = scratch("prepare-order");
        let missing = tree.path().join("missing");
        let brief = tree.path().join("brief.md");
        let mut options = configured(tree.path(), "[routing\n", Brief::File(brief.clone()));
        let Err(message) = loaded(&options, tree.path()) else {
            panic!("the configuration must not parse");
        };
        options.output = missing.join("upstroke.toml");
        assert_eq!(prepare(&options).err(), Some(Refusal::OutputName));

        options.output = missing.join("plan.md");
        assert_eq!(prepare(&options).err(), Some(Refusal::OutputParent));

        create_dir(&missing);
        let absent = Refusal::BriefUnreadable(ErrorKind::NotFound);
        assert_eq!(prepare(&options).err(), Some(absent));

        write_file(&brief, b"Plan the work.");
        let unparsed = Refusal::Configuration(message);
        assert_eq!(prepare(&options).err(), Some(unparsed));

        write_file(&tree.path().join("planner.toml"), b"");
        let prepared = prepare(&options).expect("every input is repaired");
        let parent = std::fs::canonicalize(missing).expect("the parent resolves");
        assert_eq!(prepared.parent(), parent);
        assert_eq!(prepared.output(), parent.join("plan.md"));
    }

    #[test]
    fn a_configuration_refusal_carries_the_loaders_message_on_one_line() {
        let tree = scratch("prepare-config-unparsed");
        let file = tree.path().join("planner.toml");
        let named = format!("config error in {}: ", file.display());
        // A table header left open, and a name that holds a line feed.
        let cases = [
            ("[routing\n", "invalid table header<U+000A>expected "),
            ("\"one\\ntwo\" = 1\n", "field `one<U+000A>two`"),
        ];
        for (config, part) in cases {
            let brief = Brief::Text("Plan the work.".to_string());
            let options = configured(tree.path(), config, brief);
            let Err(message) = loaded(&options, tree.path()) else {
                panic!("{config:?} must not parse");
            };
            assert!(message.contains('\n'), "{message}");
            let refused = prepare(&options).err();
            assert_eq!(refused, Some(Refusal::Configuration(message.clone())));

            let shown = Refusal::Configuration(message.clone()).to_string();
            let reason = format!("could not load planner configuration: {message}");
            assert_eq!(shown, told(&visible(&reason)));
            let broken = shown.chars().any(|c| c == '\n' || refused_character(c));
            assert!(!broken && shown.lines().count() == 1, "{shown}");
            assert!(shown.contains(&named) && shown.contains(part), "{shown}");
            assert!(shown.ends_with("Nothing was asked or spent."), "{shown}");
        }
    }

    #[test]
    fn an_unsupported_effort_is_refused_with_review_disabled() {
        let tree = scratch("prepare-config-effort");
        let config = concat!(
            "[routing]\nreview = { enabled = false }\n\n",
            "[[pins]]\ntier = \"frontier\"\nagent = \"antigravity\"\n",
            "model = \"gemini-4-neon\"\neffort = \"max\"\n",
        );
        let neon = PassBinding::new("antigravity", "gemini-4-neon");
        let Err(error) = crate::review::check_primary_effort(&neon, Effort::Max) else {
            panic!("gemini-4-neon has no `max` effort");
        };
        let message = error.to_string();
        assert!(
            message.starts_with("the `primary` review role cannot run: "),
            "{message}"
        );
        assert!(message.contains("effort `max`"), "{message}");

        let brief = Brief::Text("Plan the work.".to_string());
        let refused = prepare(&configured(tree.path(), config, brief)).err();
        assert_eq!(refused, Some(Refusal::UnsupportedEffort(message.clone())));
        let shown = Refusal::UnsupportedEffort(message.clone()).to_string();
        let reason = format!("the selected planner effort is unsupported: {message}");
        assert_eq!(shown, told(&reason));

        let supported = config.replace("\"max\"", "\"xhigh\"");
        let brief = Brief::Text("Plan the work.".to_string());
        let prepared = prepare(&configured(tree.path(), &supported, brief));
        let prepared = prepared.expect("gemini-4-neon supports `xhigh`");
        assert_eq!(prepared.effort(), Effort::XHigh);
    }

    #[test]
    fn warnings_and_the_pool_reach_the_report() {
        let tree = scratch("prepare-config-warned");
        let config = concat!(
            "[engine]\nshell = \"fish\"\n\n",
            "[[pins]]\ntier = \"frontier\"\nagent = \"antigravity\"\n",
            "model = \"gemini-4-neon\"\neffort = \"low\"\n",
        );
        let brief = Brief::Text("Plan the work.".to_string());
        let options = configured(tree.path(), config, brief);
        let pool = concat!(
            "[pools.nightly]\nkind = \"subscription-window\"\n",
            "agent = \"antigravity\"\n",
        );
        write_file(&tree.path().join("pools.toml"), pool.as_bytes());
        let file = tree.path().join("planner.toml");
        let warning = format!(
            "unknown [engine] shell `fish` in {} (using the platform default; known: cmd, sh, \
             bash, powershell, pwsh)",
            file.display()
        );
        let Ok(warned) = loaded(&options, tree.path()) else {
            panic!("the configuration loads");
        };
        assert_eq!(warned.first(), Some(&warning));

        let prepared = prepare(&options).expect("a warning refuses nothing");
        assert_eq!(prepared.warnings(), warned);
        assert_eq!(prepared.pool(), Some("nightly"));
        let report = prepared.report();
        let lines: Vec<&str> = report.split_inclusive('\n').collect();
        let first = format!("warning: {warning}\n");
        let chosen = concat!(
            "Prospective agent: antigravity, model: gemini-4-neon, effort: low, ",
            "pool: nightly\n",
        );
        assert_eq!(lines.first(), Some(&first.as_str()));
        assert_eq!(lines.get(warned.len()), Some(&chosen));
        assert_eq!(lines.len(), warned.len() + 5, "{report}");
    }

    #[test]
    fn preparing_creates_and_changes_nothing() {
        let tree = scratch("prepare-nothing-changes");
        let brief = tree.path().join("brief.md");
        write_file(&brief, b"Plan the work.\n");
        let notes = tree.path().join("notes");
        create_dir(&notes);
        write_file(&notes.join("kept.md"), b"kept\n");
        let ready = options(tree.path(), Brief::File(brief.clone()));
        let container = tree.path().join("container.toml");
        let runner = "[runner]\nkind = \"container\"\nimage = \"upstroke/ci:3.2\"\n";
        write_file(&container, runner.as_bytes());
        let refusing = Options {
            output: notes.join("plan.md"),
            brief: Brief::File(brief),
            config: Some(container),
            pools: ready.pools.clone(),
        };
        let before = contents(tree.path());

        let prepared = prepare(&ready).expect("the request is prepared");
        let resolved = std::fs::canonicalize(tree.path()).expect("the tree resolves");
        assert_eq!(prepared.parent(), resolved);
        assert_eq!(contents(tree.path()), before);

        assert_eq!(prepare(&refusing).err(), Some(Refusal::ContainerRunner));
        assert_eq!(contents(tree.path()), before);
    }

    /// Prepares with `pools` for the agent `antigravity`, each pool a name and a kind in file
    /// order, and checks that `chosen` is the pool `Prepared::pool` answers and the report names.
    fn reports_pool(tree: &Path, pools: &[(&str, &str)], chosen: &str) {
        let config = concat!(
            "[[pins]]\ntier = \"frontier\"\nagent = \"antigravity\"\n",
            "model = \"gemini-4-neon\"\neffort = \"low\"\n",
        );
        let brief = Brief::Text("Plan the work.".to_string());
        let options = configured(tree, config, brief);
        let mut listed = String::new();
        for (name, kind) in pools {
            listed.push_str(&format!("[pools.{name}]\nkind = \"{kind}\"\n"));
            listed.push_str("agent = \"antigravity\"\n");
        }
        write_file(&tree.join("pools.toml"), listed.as_bytes());
        let prepared = prepare(&options).expect("the pools load");
        assert!(prepared.warnings().is_empty(), "{listed}");
        assert_eq!(prepared.pool(), Some(chosen), "{listed}");
        let line = format!(
            "Prospective agent: antigravity, model: gemini-4-neon, effort: low, pool: {chosen}\n"
        );
        let report = prepared.report();
        let first = report.split_inclusive('\n').next();
        assert_eq!(first, Some(line.as_str()), "{report}");
    }

    #[test]
    fn the_pool_reported_is_the_one_a_reviewer_would_use() {
        let tree = scratch("prepare-config-pools");
        let paid_first = [("paid", "credits"), ("window", "subscription-window")];
        reports_pool(tree.path(), &paid_first, "window");
        let key_first = [("key", "api-key"), ("open", "unmetered")];
        reports_pool(tree.path(), &key_first, "open");
        reports_pool(tree.path(), &[("paid", "credits")], "paid");
        let windows = [
            ("west", "subscription-window"),
            ("east", "subscription-window"),
        ];
        reports_pool(tree.path(), &windows, "west");
    }
}
